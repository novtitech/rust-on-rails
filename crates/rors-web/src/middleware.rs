//! Pilha de middleware padrão (ordem de fora para dentro):
//!
//! 1. camadas opcionais: painel, consultas por requisição e métricas
//! 2. `request_id`: propaga ou gera o identificador da requisição
//! 3. `trace`: span por requisição com método, path e request id
//! 4. `security`: recusa CSRF (`RORS-SEC-002`), gera o nonce da CSP e aplica os cabeçalhos de
//!    segurança a toda resposta, inclusive às de erro
//! 5. `rate_limit`: `429 RORS-SEC-005` acima do limite (GCRA), antes de qualquer trabalho
//! 6. `timeout`: responde 503 em problem+json quando `web.timeout` estoura
//! 7. sessão: carrega antes e grava depois, inclusive depois de um pânico
//! 8. `catch_panic`: converte panic em 500 sem derrubar o processo
//! 9. Bridge: transforma a `Page` da action em HTML ou JSON

use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::trace::TraceLayer;

use crate::bridge::Bridge;
use crate::error::AppError;
use crate::extract::RequestId;
use crate::metrics::HttpMetrics;
use crate::panel::Recorder;
use crate::queries::QueryTracking;
use crate::rate_limit::RateLimiter;
use crate::security::Security;
use crate::session::Sessions;

/// Camadas da pilha padrão, montadas pelo boot.
pub(crate) struct DefaultStack {
    pub(crate) timeout: Duration,
    pub(crate) request_id_header: HeaderName,
    pub(crate) security: Arc<Security>,
    pub(crate) rate_limiter: Option<Arc<RateLimiter>>,
    pub(crate) bridge: Arc<Bridge>,
    pub(crate) sessions: Arc<Sessions>,
    /// Por fora de toda a pilha: mede também as respostas da segurança e do limite (403, 429).
    pub(crate) metrics: Option<Arc<HttpMetrics>>,
    /// Consultas por requisição e detector de N+1.
    pub(crate) queries: Option<Arc<QueryTracking>>,
    /// Painel de desenvolvimento: a camada mais externa.
    pub(crate) panel: Option<Arc<Recorder>>,
}

/// Aplica a pilha padrão a um roteador já com estado.
///
/// Todas as camadas entram num único `ServiceBuilder` e num único `Router::layer`: cada
/// `Router::layer` encaixa as rotas numa nova caixa (`Route`), e uma chamada por camada custava
/// cerca de 0,4 µs por camada em toda requisição (ADR 0056). A ordem é a mesma de antes, de fora
/// para dentro: painel, consultas, métricas, request id, trace, segurança, limite, prazo, sessão,
/// catch panic e Bridge.
pub(crate) fn apply_default_stack(router: Router, stack: DefaultStack) -> Router {
    let DefaultStack { timeout, request_id_header, security, rate_limiter, bridge, sessions, metrics, queries, panel } =
        stack;
    let layers = ServiceBuilder::new()
        .option_layer(
            panel
                .map(|recorder| middleware::from_fn(move |req: Request, next: Next| recorder.clone().track(req, next))),
        )
        .option_layer(
            queries
                .map(|tracking| middleware::from_fn(move |req: Request, next: Next| tracking.clone().track(req, next))),
        )
        .option_layer(
            metrics
                .map(|registry| middleware::from_fn(move |req: Request, next: Next| registry.clone().track(req, next))),
        )
        .layer(middleware::from_fn(move |mut req: Request, next: Next| {
            let header = request_id_header.clone();
            async move {
                let id = req
                    .headers()
                    .get(&header)
                    .and_then(|v| v.to_str().ok())
                    .filter(|v| !v.is_empty() && v.len() <= 128)
                    .map(str::to_owned)
                    .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
                req.extensions_mut().insert(RequestId(id.clone()));
                let mut response = next.run(req).await;
                if let Ok(value) = HeaderValue::from_str(&id) {
                    response.headers_mut().insert(header, value);
                }
                response
            }
        }))
        .layer(TraceLayer::new_for_http().make_span_with(|req: &Request| {
            let request_id = req.extensions().get::<RequestId>().map(|r| r.0.as_str()).unwrap_or("-");
            tracing::info_span!(
                "request",
                method = %req.method(),
                path = %req.uri().path(),
                request_id = %request_id,
            )
        }))
        .layer(middleware::from_fn(move |req: Request, next: Next| security.clone().handle(req, next)))
        .option_layer(
            rate_limiter
                .map(|limiter| middleware::from_fn(move |req: Request, next: Next| limiter.clone().handle(req, next))),
        )
        .layer(middleware::from_fn(move |req: Request, next: Next| async move {
            match tokio::time::timeout(timeout, next.run(req)).await {
                Ok(response) => response,
                Err(_) => AppError::service_unavailable(format!(
                    "A requisição excedeu o tempo limite de {}",
                    rors_core::HumanDuration(timeout)
                ))
                .into_response(),
            }
        }))
        // A sessão fica por fora do `CatchPanic` (grava mesmo depois de um pânico virar `500`) e
        // por dentro do prazo (o armazenamento lento também é cortado).
        .layer(middleware::from_fn(move |req: Request, next: Next| sessions.clone().handle(req, next)))
        .layer(CatchPanicLayer::custom(panic_response))
        // A camada do Bridge fica junto da action: lê a `Page` da resposta e o nonce da requisição.
        .layer(middleware::from_fn(move |req: Request, next: Next| bridge.clone().handle(req, next)));
    router.layer(layers)
}

fn panic_response(payload: Box<dyn Any + Send + 'static>) -> Response {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("panic sem mensagem");
    AppError::internal(format!("panic: {message}")).with_code("RORS-WEB-PANIC").into_response()
}
