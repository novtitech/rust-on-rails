//! O extrator [`ClientIp`]: o IP do cliente, atrás de proxies declarados ou não (ADR 0169).

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRef, FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use rors_core::Ctx;

use crate::error::AppError;
use crate::rate_limit::{Cidr, canonical, forwarded_client};

/// O IP do cliente da requisição.
///
/// É o IP da conexão. Só quando a conexão vem de um proxy declarado em
/// `security.rate_limit.trusted_proxies`, o mesmo usado pelo limite de requisições, vale o
/// `X-Forwarded-For` (ou o `for=` do `Forwarded`, com `security.rate_limit.forwarded_header =
/// "forwarded"`), lido da direita para a esquerda até o primeiro endereço não confiável.
/// Sem proxies declarados, o cabeçalho é ignorado: qualquer cliente poderia escrevê-lo.
///
/// ```ignore
/// #[action(POST "/login", name = "sessions.create")]
/// pub async fn create(ClientIp(ip): ClientIp, ..) -> Result<..> {
///     tracing::info!(%ip, "tentativa de login");
///     ..
/// }
/// ```
///
/// # Errors
///
/// `500` se o servidor não informa o IP da conexão (um roteador servido fora do `App::serve`,
/// sem `into_make_service_with_connect_info::<SocketAddr>()`). `Option<ClientIp>` dá `None`
/// nesse caso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

impl ClientIp {
    fn resolve(parts: &Parts, ctx: &Ctx) -> Option<Self> {
        let ConnectInfo(peer) = parts.extensions.get::<ConnectInfo<SocketAddr>>()?;
        let peer = canonical(peer.ip());
        let config = ctx.config();
        // Os CIDRs já foram conferidos no boot (`RateLimiter::from_config`); a lista é curta.
        let trusted: Vec<Cidr> =
            config.framework().security.rate_limit.trusted_proxies.iter().filter_map(|p| Cidr::parse(p)).collect();
        let ip = if trusted.iter().any(|c| c.contains(peer)) {
            forwarded_client(peer, &parts.headers, &trusted, config.framework().security.rate_limit.forwarded_header)
        } else {
            peer
        };
        Some(Self(ip))
    }
}

impl<S> FromRequestParts<S> for ClientIp
where
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Self::resolve(parts, &Ctx::from_ref(state)).ok_or_else(|| {
            AppError::internal(
                "IP da conexão indisponível: sirva com `App::serve` ou com `into_make_service_with_connect_info::<SocketAddr>()`",
            )
        })
    }
}

impl<S> OptionalFromRequestParts<S> for ClientIp
where
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Option<Self>, Self::Rejection> {
        Ok(Self::resolve(parts, &Ctx::from_ref(state)))
    }
}

impl std::fmt::Display for ClientIp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
