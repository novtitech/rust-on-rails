//! Pilha de middleware padrão (ordem de fora para dentro):
//!
//! 1. `request_id`: propaga ou gera o identificador da requisição
//! 2. `trace`: span por requisição com método, path e request id
//! 3. `security`: recusa CSRF (`RORS-SEC-002`), gera o nonce da CSP e aplica os cabeçalhos de
//!    segurança a toda resposta, inclusive às de erro
//! 4. `rate_limit`: `429 RORS-SEC-005` acima do limite (GCRA), antes de qualquer trabalho
//! 5. `timeout`: responde 503 em problem+json quando `web.timeout` estoura
//! 6. `catch_panic`: converte panic em 500 sem derrubar o processo

use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::trace::TraceLayer;

use crate::bridge::Bridge;
use crate::error::AppError;
use crate::extract::RequestId;
use crate::rate_limit::RateLimiter;
use crate::security::Security;
use crate::session::Sessions;

/// Aplica a pilha padrão a um roteador já com estado.
pub(crate) fn apply_default_stack(
    router: Router,
    timeout: Duration,
    request_id_header: HeaderName,
    security: Arc<Security>,
    rate_limiter: Option<Arc<RateLimiter>>,
    bridge: Arc<Bridge>,
    sessions: Arc<Sessions>,
) -> Router {
    // A camada do Bridge fica junto da action: lê a `Page` da resposta e o nonce da requisição.
    let router = router.layer(middleware::from_fn(move |req: Request, next: Next| bridge.clone().handle(req, next)));
    // A sessão fica por fora do `CatchPanic` (grava mesmo depois de um pânico virar `500`) e
    // por dentro do prazo (o armazenamento lento também é cortado).
    let router = router
        .layer(CatchPanicLayer::custom(panic_response))
        .layer(middleware::from_fn(move |req: Request, next: Next| sessions.clone().handle(req, next)))
        .layer(middleware::from_fn(move |req: Request, next: Next| async move {
            match tokio::time::timeout(timeout, next.run(req)).await {
                Ok(response) => response,
                Err(_) => AppError::service_unavailable(format!(
                    "A requisição excedeu o tempo limite de {}",
                    rors_core::HumanDuration(timeout)
                ))
                .into_response(),
            }
        }));
    let router = match rate_limiter {
        Some(limiter) => {
            router.layer(middleware::from_fn(move |req: Request, next: Next| limiter.clone().handle(req, next)))
        }
        None => router,
    };
    router
        .layer(middleware::from_fn(move |req: Request, next: Next| security.clone().handle(req, next)))
        .layer(TraceLayer::new_for_http().make_span_with(|req: &Request| {
            let request_id = req.extensions().get::<RequestId>().map(|r| r.0.as_str()).unwrap_or("-");
            tracing::info_span!(
                "request",
                method = %req.method(),
                path = %req.uri().path(),
                request_id = %request_id,
            )
        }))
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
}

fn panic_response(payload: Box<dyn Any + Send + 'static>) -> Response {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("panic sem mensagem");
    AppError::internal(format!("panic: {message}")).with_code("RORS-WEB-PANIC").into_response()
}
