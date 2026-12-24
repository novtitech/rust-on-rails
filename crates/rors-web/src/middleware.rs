//! Pilha de middleware padrão (ordem de fora para dentro):
//!
//! 1. camadas opcionais: painel, consultas por requisição e métricas
//! 2. `request_id`: propaga ou gera o identificador da requisição
//! 3. `trace`: span por requisição com método, path e request id
//! 4. `security`: recusa CSRF (`RORS-SEC-002`), gera o nonce da CSP e aplica os cabeçalhos de
//!    segurança a toda resposta, inclusive às de erro
//! 5. `rate_limit`: `429 RORS-SEC-005` acima do limite (GCRA), antes de qualquer trabalho
//! 6. `timeout`: recusa com 503 acima de `web.max_concurrent_requests` simultâneas e responde
//!    503 em problem+json quando o prazo (da action ou `web.timeout`) estoura; dentro dele, o
//!    corpo em gzip é descomprimido (`web.request_decompression`)
//! 7. `etag`: `ETag` nas respostas `200` de `GET` e `304` com `If-None-Match` (`web.etag`); depois
//!    dele, o gzip por `Accept-Encoding` (`web.compression`)
//! 8. sessão: carrega antes e grava depois, inclusive depois de um pânico
//! 9. `catch_panic`: converte panic em 500 sem derrubar o processo
//! 10. Bridge: transforma a `Page` da action em HTML ou JSON

use std::any::Any;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use tower::{Layer, Service, ServiceBuilder, ServiceExt as _};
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
    /// `web.max_concurrent_requests` (ADR 0142) e o path que não conta (health check).
    pub(crate) concurrency: Option<(usize, String)>,
    pub(crate) timeout: Duration,
    /// `web.etag` (ADR 0163).
    pub(crate) etag: bool,
    /// `web.compression` (ADR 0388).
    pub(crate) compression: bool,
    /// `web.request_decompression` (ADR 0408) e o `decompress` das actions (ADR 0409), com os
    /// limites de corpo; `None` quando nenhuma rota descomprime.
    pub(crate) decompression: Option<Arc<crate::decompression::Decompression>>,
    /// `web.idempotency` (ADR 0167); `None` quando desligado.
    pub(crate) idempotency: Option<Arc<crate::idempotency::Idempotency>>,
    /// Prazos por action (ADR 0140), que trocam `timeout` na rota delas.
    pub(crate) route_timeouts: RouteTimeouts,
    pub(crate) request_id_header: HeaderName,
    /// `web.traceparent` (ADR 0183): o `trace_id` da requisição no span.
    pub(crate) traceparent: bool,
    pub(crate) security: Arc<Security>,
    pub(crate) rate_limiter: Option<Arc<RateLimiter>>,
    pub(crate) bridge: Arc<Bridge>,
    pub(crate) sessions: Arc<Sessions>,
    /// *Sticky reads* (ADR 0207); `None` sem réplica ou com `database.sticky_reads = "0s"`.
    pub(crate) sticky_reads: Option<Arc<crate::sticky_reads::StickyReads>>,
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
/// para dentro: painel, consultas, métricas, request id, trace, segurança, limite, prazo, `ETag`,
/// *sticky reads*, sessão, catch panic e Bridge.
pub(crate) fn apply_default_stack(router: Router, stack: DefaultStack) -> Router {
    let DefaultStack {
        concurrency,
        timeout,
        etag,
        compression,
        decompression,
        idempotency,
        route_timeouts,
        request_id_header,
        traceparent,
        security,
        rate_limiter,
        bridge,
        sessions,
        sticky_reads,
        metrics,
        queries,
        panel,
    } = stack;
    let layers = ServiceBuilder::new()
        .option_layer(panel.map(MiddlewareLayer))
        .option_layer(queries.map(MiddlewareLayer))
        .option_layer(metrics.map(MiddlewareLayer))
        .layer(MiddlewareLayer(RequestIdLayer { header: request_id_header }))
        .layer(TraceLayer::new_for_http().make_span_with(move |req: &Request| {
            let request_id = req.extensions().get::<RequestId>().map(|r| r.0.as_str()).unwrap_or("-");
            // Só o `trace-id` de um `traceparent` válido, emprestado do cabeçalho: sem alocar.
            let trace_id = if traceparent { crate::trace_context::trace_id(req.headers()) } else { None };
            tracing::info_span!(
                "request",
                method = %req.method(),
                path = %req.uri().path(),
                request_id = %request_id,
                trace_id = %trace_id.unwrap_or("-"),
            )
        }))
        .layer(MiddlewareLayer(security))
        .option_layer(rate_limiter.map(MiddlewareLayer))
        // O limite de simultâneas vive na camada do prazo: uma camada a mais custaria alocações em
        // toda requisição (ADR 0062).
        .layer(MiddlewareLayer(TimeoutLayer {
            timeout,
            routes: Arc::new(route_timeouts),
            concurrency: concurrency.map(|(max, exempt)| Concurrency::new(max, exempt)),
            etag,
            compression,
            decompression,
            idempotency,
        }))
        // A sessão fica por fora do `CatchPanic` (grava mesmo depois de um pânico virar `500`) e
        // por dentro do prazo (o armazenamento lento também é cortado).
        // Por fora da sessão e da action: o escopo cobre todas as leituras das duas.
        .option_layer(sticky_reads.map(MiddlewareLayer))
        .layer(MiddlewareLayer(sessions))
        .layer(CatchPanicLayer::custom(panic_response))
        // A camada do Bridge fica junto da action: lê a `Page` da resposta e o nonce da requisição.
        .layer(MiddlewareLayer(bridge));
    router.layer(layers)
}

/// O serviço por dentro de uma camada: o restante da pilha até a action.
pub(crate) trait Inner:
    Service<Request, Response: IntoResponse, Error = Infallible, Future: Send> + Clone + Send + Sync + 'static
{
}

impl<S> Inner for S where
    S: Service<Request, Response: IntoResponse, Error = Infallible, Future: Send> + Clone + Send + Sync + 'static
{
}

/// O restante da pilha, entregue a uma camada (o papel do `Next` do Axum).
///
/// Guarda o serviço interno com o tipo concreto. O `axum::middleware::from_fn` o põe numa caixa a
/// cada requisição, e o futuro dele noutra (ADR 0062).
///
/// Cada camada fica com a própria caixa de propósito. Encadear as camadas seguidas num futuro só
/// já foi medido duas vezes (ADR 0371): tira 8 alocações, mas o futuro único, bem maior, custa
/// de 1,2 a 1,8 µs a mais por requisição para ser copiado. Para reduzir alocações, encolha o
/// futuro de cada camada ou tire alocações de dentro dela.
pub(crate) struct Next<S> {
    inner: S,
}

impl<S: Inner> Next<S> {
    /// Passa a requisição adiante e devolve a resposta.
    pub(crate) async fn run(mut self, req: Request) -> Response {
        let Ok(inner) = self.inner.ready().await;
        let Ok(response) = inner.call(req).await;
        response.into_response()
    }
}

/// Uma camada da pilha padrão: recebe a requisição e o [`Next`].
pub(crate) trait Middleware: Clone + Send + Sync + 'static {
    fn call<S: Inner>(&self, req: Request, next: Next<S>) -> impl Future<Output = Response> + Send + 'static;
}

/// Põe um [`Middleware`] na pilha, com uma alocação por requisição: a do futuro da camada.
#[derive(Clone)]
pub(crate) struct MiddlewareLayer<M>(pub(crate) M);

impl<M: Clone, S> Layer<S> for MiddlewareLayer<M> {
    type Service = MiddlewareService<M, S>;

    fn layer(&self, inner: S) -> Self::Service {
        MiddlewareService { middleware: self.0.clone(), inner }
    }
}

#[derive(Clone)]
pub(crate) struct MiddlewareService<M, S> {
    middleware: M,
    inner: S,
}

impl<M: Middleware, S: Inner> Service<Request> for MiddlewareService<M, S> {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // A prontidão do serviço interno é conferida no `Next::run`, no clone que vai adiante.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let next = Next { inner: self.inner.clone() };
        let future = self.middleware.call(req, next);
        Box::pin(async move { Ok(future.await) })
    }
}

macro_rules! arc_middleware {
    ($($ty:ty => $method:ident),* $(,)?) => {$(
        impl Middleware for Arc<$ty> {
            fn call<S: Inner>(&self, req: Request, next: Next<S>) -> impl Future<Output = Response> + Send + 'static {
                Arc::clone(self).$method(req, next)
            }
        }
    )*};
}

arc_middleware! {
    Recorder => track,
    QueryTracking => track,
    crate::sticky_reads::StickyReads => handle,
    HttpMetrics => track,
    Security => handle,
    RateLimiter => handle,
    Sessions => handle,
    Bridge => handle,
}

/// Limite de requisições simultâneas (ADR 0142): acima de `web.max_concurrent_requests` em
/// atendimento, `503` com `Retry-After: 1` na hora, sem esperar vaga. O health check não conta:
/// sob sobrecarga, o processo continua vivo para o orquestrador.
#[derive(Clone)]
struct Concurrency {
    permits: Arc<tokio::sync::Semaphore>,
    max: usize,
    exempt: Arc<str>,
}

impl Concurrency {
    fn new(max: usize, exempt: String) -> Self {
        Self { permits: Arc::new(tokio::sync::Semaphore::new(max)), max, exempt: exempt.into() }
    }

    /// Uma vaga (`Ok(None)` para o caminho isento) ou a resposta de sobrecarga.
    fn acquire(&self, path: &str) -> Result<Option<tokio::sync::OwnedSemaphorePermit>, Response> {
        if path == &*self.exempt {
            return Ok(None);
        }
        Arc::clone(&self.permits).try_acquire_owned().map(Some).map_err(|_| {
            let max = self.max;
            tracing::warn!(target: "rors.overload", max, "requisição recusada: limite de requisições simultâneas");
            let mut response = AppError::service_unavailable(format!(
                "O servidor está atendendo o máximo de {max} requisições ao mesmo tempo; tente de novo em instantes"
            ))
            .into_response();
            response.headers_mut().insert(axum::http::header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        })
    }
}

/// Propaga ou gera o identificador da requisição e o devolve no cabeçalho da resposta.
#[derive(Clone)]
struct RequestIdLayer {
    header: HeaderName,
}

impl Middleware for RequestIdLayer {
    fn call<S: Inner>(&self, mut req: Request, next: Next<S>) -> impl Future<Output = Response> + Send + 'static {
        let header = self.header.clone();
        async move {
            let incoming = req.headers().get(&header).and_then(|value| {
                let id = value.to_str().ok().filter(|v| !v.is_empty() && v.len() <= 128)?;
                Some((id.to_owned(), value.clone()))
            });
            // O UUID é escrito num buffer na pilha: uma alocação para o texto e outra para o
            // cabeçalho, sem a cópia intermediária (ADR 0062).
            let (id, value) = incoming.unwrap_or_else(|| {
                let mut buf = uuid::Uuid::encode_buffer();
                let id = uuid::Uuid::now_v7().hyphenated().encode_lower(&mut buf);
                let value = HeaderValue::from_str(id).unwrap_or_else(|_| HeaderValue::from_static("-"));
                (id.to_owned(), value)
            });
            req.extensions_mut().insert(RequestId(id));
            let mut response = next.run(req).await;
            response.headers_mut().insert(header, value);
            response
        }
    }
}

/// Um valor declarado pela action (prazo, limite de corpo) por path modelo (o `MatchedPath`) e
/// método.
#[derive(Debug)]
pub(crate) struct PerRoute<T>(std::collections::HashMap<&'static str, Vec<(&'static str, T)>>);

impl<T> Default for PerRoute<T> {
    fn default() -> Self {
        Self(std::collections::HashMap::new())
    }
}

/// Prazos de `#[action(.., timeout = "…")]` (ADR 0140).
pub(crate) type RouteTimeouts = PerRoute<Duration>;

/// Limites de `#[action(.., body_limit = "…")]`, para a descompressão (ADR 0408).
pub(crate) type RouteBodyLimits = PerRoute<usize>;

impl<T: Copy + Ord> PerRoute<T> {
    pub(crate) fn insert(&mut self, path: &'static str, method: &'static str, value: T) {
        self.0.entry(path).or_default().push((method, value));
    }

    /// O valor da action de `method` em `path`, se ela declarou um.
    /// `HEAD` sem action própria usa o do `GET`, como o roteador.
    pub(crate) fn get(&self, path: &str, method: &str) -> Option<T> {
        let routes = self.0.get(path)?;
        let find = |wanted: &str| routes.iter().find(|(m, _)| *m == wanted).map(|(_, t)| *t);
        find(method).or_else(|| if method == "HEAD" { find("GET") } else { None })
    }

    /// O valor da action que casou com `req`. O `Router::layer` envolve cada rota já casada: o
    /// path modelo está nas extensões.
    pub(crate) fn of(&self, req: &Request) -> Option<T> {
        let matched = req.extensions().get::<axum::extract::MatchedPath>()?;
        self.get(matched.as_str(), req.method().as_str())
    }

    /// Se algum valor declarado passa em `test`.
    pub(crate) fn any(&self, test: impl Fn(T) -> bool) -> bool {
        self.0.values().flatten().any(|(_, t)| test(*t))
    }

    /// O maior valor declarado por uma action, se algum foi.
    pub(crate) fn max(&self) -> Option<T> {
        self.0.values().flatten().map(|(_, t)| *t).max()
    }
}

/// Responde `503` em problem+json quando o prazo estoura: o da action, se ela declarou
/// `timeout`, ou `web.timeout`. Antes, aplica o limite de requisições simultâneas.
#[derive(Clone)]
struct TimeoutLayer {
    timeout: Duration,
    routes: Arc<RouteTimeouts>,
    concurrency: Option<Concurrency>,
    /// `web.etag` (ADR 0163). Fica nesta camada, por fora da sessão: o `304` leva o `Set-Cookie`
    /// que ela grava, e o hash vê o corpo final, já convertido pelo Bridge.
    etag: bool,
    /// `web.compression` (ADR 0388): o gzip vem depois do `ETag`, que fica o do corpo sem
    /// compressão; a resposta guardada pela idempotência também é a sem compressão.
    compression: bool,
    /// `web.request_decompression` (ADR 0408). Por dentro do prazo e antes da idempotência e da
    /// sessão: o hash da chave, o token do formulário e a action veem o corpo descomprimido.
    decompression: Option<Arc<crate::decompression::Decompression>>,
    /// `Idempotency-Key` (ADR 0167). Por dentro do prazo: a leitura do corpo tem o mesmo prazo, e
    /// a requisição cortada libera a chave.
    idempotency: Option<Arc<crate::idempotency::Idempotency>>,
}

impl Middleware for TimeoutLayer {
    fn call<S: Inner>(&self, req: Request, next: Next<S>) -> impl Future<Output = Response> + Send + 'static {
        let timeout = self.routes.of(&req).unwrap_or(self.timeout);
        // Só a requisição com `Content-Encoding` paga a consulta à rota.
        let decompress = self.decompression.as_deref().and_then(|d| d.limit(&req));
        let permit = match &self.concurrency {
            Some(limit) => limit.acquire(req.uri().path()),
            None => Ok(None),
        };
        let conditional = crate::etag::Conditional::of(&req, self.etag);
        let negotiated = crate::compression::Negotiated::of(req.method(), req.headers(), self.compression);
        // Só `POST` e `PATCH` com o cabeçalho pagam a idempotência: o resto não clona nada.
        let idempotency =
            self.idempotency.as_ref().filter(|_| crate::idempotency::Idempotency::applies(&req)).map(Arc::clone);
        async move {
            // A vaga é devolvida quando a resposta termina (o `_permit` sai de escopo).
            let _permit = match permit {
                Ok(permit) => permit,
                Err(overloaded) => return overloaded,
            };
            let work = async move {
                let req = match decompress {
                    Some(limit) => match crate::decompression::decompress(req, limit).await {
                        Ok(req) => req,
                        Err(refused) => return refused,
                    },
                    None => req,
                };
                let Some(store) = idempotency else { return next.run(req).await };
                match store.begin(req).await {
                    crate::idempotency::Begin::Respond(response) => response,
                    crate::idempotency::Begin::Run(req, ticket) => {
                        let response = next.run(req).await;
                        match ticket {
                            Some(ticket) => ticket.finish(response).await,
                            None => response,
                        }
                    }
                }
            };
            match tokio::time::timeout(timeout, work).await {
                Ok(response) => negotiated.apply(conditional.apply(response).await).await,
                Err(_) => AppError::service_unavailable(format!(
                    "A requisição excedeu o tempo limite de {}",
                    rors_core::HumanDuration(timeout)
                ))
                .into_response(),
            }
        }
    }
}

fn panic_response(payload: Box<dyn Any + Send + 'static>) -> Response {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("panic sem mensagem");
    AppError::internal(format!("panic: {message}")).with_code("RORS-WEB-PANIC").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_timeouts_match_path_and_method_and_head_follows_get() {
        let mut t = RouteTimeouts::default();
        t.insert("/reports/{id}", "GET", Duration::from_secs(60));
        t.insert("/reports/{id}", "DELETE", Duration::from_secs(2));
        assert_eq!(t.get("/reports/{id}", "GET"), Some(Duration::from_secs(60)));
        assert_eq!(t.get("/reports/{id}", "DELETE"), Some(Duration::from_secs(2)));
        assert_eq!(t.get("/reports/{id}", "HEAD"), Some(Duration::from_secs(60)), "HEAD usa o GET");
        assert_eq!(t.get("/reports/{id}", "POST"), None);
        assert_eq!(t.get("/reports/42", "GET"), None, "só o path modelo casa");
    }

    #[test]
    fn the_longest_route_timeout_bounds_the_idempotency_lease() {
        let mut t = RouteTimeouts::default();
        assert_eq!(t.max(), None);
        t.insert("/a", "GET", Duration::from_secs(2));
        t.insert("/b", "POST", Duration::from_secs(90));
        t.insert("/b", "GET", Duration::from_secs(5));
        assert_eq!(t.max(), Some(Duration::from_secs(90)));
    }
}
