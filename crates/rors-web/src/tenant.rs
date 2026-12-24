//! O tenant da requisição (ADR 0389): a camada `Tenant` da pilha padrão (docs/08 §8.2, linha 13)
//! resolve o tenant com o [`ResolveTenant`] do app e roda a action dentro de
//! `rors::record::tenant::with_tenant`, para os Records com `#[record(tenant = "..")]`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use rors_core::Ctx;

use crate::AppError;
use crate::middleware::{Inner, Next};
use crate::rate_limit::RateLimiter;

/// Descobre o tenant da requisição: pelo subdomínio, por um cabeçalho ou pelo usuário da sessão.
///
/// Registrado com [`AppBuilder::tenant`](crate::AppBuilder::tenant), roda em toda requisição,
/// por dentro da sessão (o usuário logado já está disponível) e antes da action.
///
/// ```ignore
/// pub struct AccountTenant;
///
/// impl ResolveTenant for AccountTenant {
///     async fn resolve(ctx: &Ctx, parts: &mut Parts) -> Result<Option<i64>> {
///         // `acme.loja.com` com `app.url = "https://loja.com"`; o próprio `loja.com` não tem tenant.
///         let Some(slug) = rors::tenant_subdomain(ctx, parts)? else { return Ok(None) };
///         let account = Account::query().filter(accounts::slug.eq(slug)).first(&ctx.db()).await?;
///         let account = account.ok_or_else(|| AppError::not_found("Conta não encontrada."))?;
///         Ok(Some(account.id.get()))
///     }
/// }
/// ```
pub trait ResolveTenant: Send + Sync + 'static {
    /// O id do tenant; `Ok(None)` quando a requisição não tem tenant (a página pública, o login),
    /// e então a action roda sem escopo: um Record com tenant falha com `RORS-DB-044`.
    ///
    /// # Errors
    ///
    /// O erro que a resolução quiser devolver ao cliente, como `404` para um subdomínio que não
    /// existe. A action não roda.
    fn resolve(ctx: &Ctx, parts: &mut Parts) -> impl Future<Output = Result<Option<i64>, AppError>> + Send;
}

type Resolved = Pin<Box<dyn Future<Output = (Parts, Result<Option<i64>, AppError>)> + Send>>;
type ResolveFn = dyn Fn(Parts, Ctx) -> Resolved + Send + Sync;

/// O resolvedor do app, sem o tipo dele, guardado pelo builder até o boot.
#[derive(Clone)]
pub(crate) struct TenantResolver {
    type_name: &'static str,
    resolve: Arc<ResolveFn>,
}

impl fmt::Debug for TenantResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TenantResolver").field("type", &self.type_name).finish_non_exhaustive()
    }
}

impl TenantResolver {
    pub(crate) fn of<T: ResolveTenant>() -> Self {
        let resolve = |mut parts: Parts, ctx: Ctx| -> Resolved {
            Box::pin(async move {
                let tenant = T::resolve(&ctx, &mut parts).await;
                (parts, tenant)
            })
        };
        Self { type_name: std::any::type_name::<T>(), resolve: Arc::new(resolve) }
    }

    /// O nome do tipo do resolvedor, para o `check tenant` (ADR 0391).
    pub(crate) fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// A camada, com o `Ctx` do boot. Com `panel`, a resposta leva o tenant resolvido para as
    /// requisições recentes do painel (ADR 0410).
    ///
    /// Com `limiter`, as regras de `security.rate_limit.rules` com a parte `tenant` são
    /// conferidas aqui, com o tenant resolvido (ADR 0419).
    pub(crate) fn layer(self, ctx: &Ctx, panel: bool, limiter: Option<Arc<RateLimiter>>) -> TenantLayer {
        let limiter = limiter.filter(|l| l.has_rules_in(crate::rate_limit::Phase::Tenant));
        TenantLayer { type_name: self.type_name, resolve: self.resolve, ctx: ctx.clone(), panel, limiter }
    }
}

/// O tenant em que a requisição rodou, nas extensões da resposta, para o painel (ADR 0410).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RequestTenant(pub(crate) i64);

/// A camada `Tenant` da pilha padrão, que roda dentro da sessão.
#[derive(Clone)]
pub(crate) struct TenantLayer {
    type_name: &'static str,
    resolve: Arc<ResolveFn>,
    ctx: Ctx,
    /// O painel está ligado: só então a resposta leva o [`RequestTenant`], que custa uma
    /// alocação.
    panel: bool,
    /// O limitador, se alguma regra usa `tenant` na chave (ADR 0419).
    limiter: Option<Arc<RateLimiter>>,
}

impl fmt::Debug for TenantLayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TenantLayer").field("type", &self.type_name).finish_non_exhaustive()
    }
}

impl TenantLayer {
    /// Resolve o tenant e roda o resto da pilha (a action) no escopo dele.
    pub(crate) async fn run<S: Inner>(&self, req: Request, next: Next<S>) -> Response {
        let (parts, body) = req.into_parts();
        let (parts, tenant) = (self.resolve)(parts, self.ctx.clone()).await;
        let req = Request::from_parts(parts, body);
        match tenant {
            Ok(Some(id)) => {
                // Antes da action: a recusa não consome nada do tenant além da cota.
                if let Some(limiter) = &self.limiter {
                    let user = req.extensions().get::<crate::Session>().and_then(crate::Session::subject);
                    if let Some(denied) = limiter.check_tenant(&req, id, user.as_deref()) {
                        return denied;
                    }
                }
                let mut response = rors_core::tenant::with_tenant(id, next.run(req)).await;
                if self.panel {
                    response.extensions_mut().insert(RequestTenant(id));
                }
                response
            }
            Ok(None) => next.run(req).await,
            Err(error) => error.into_response(),
        }
    }
}

/// O subdomínio do tenant no host da requisição, debaixo do host de `app.url` (ADR 0403).
///
/// Com `app.url = "https://loja.com"`, a requisição para `acme.loja.com` dá `Some("acme")`. O
/// próprio `loja.com`, um host que não termina em `.loja.com` e mais de um rótulo antes dele
/// (`a.b.loja.com`) dão `None`. O rótulo vem em minúsculas e só com letras ASCII, dígitos e `-`
/// (até 63, sem `-` nas pontas); um domínio internacional chega como `xn--…`. A porta e o ponto
/// final do host são ignorados. O host vem do cabeçalho `Host` ou, no HTTP/2, da `:authority`;
/// o `X-Forwarded-Host` nunca é lido, porque o cliente o escolhe.
///
/// O subdomínio diz só qual tenant a requisição pede. Se o usuário logado pertence a ele é
/// decisão do app, no [`ResolveTenant`] ou na policy.
///
/// # Errors
///
/// `500` com `RORS-WEB-013` quando `app.url` está vazia ou tem um IP como host: não há domínio
/// para o subdomínio. Em desenvolvimento, `app.url = "http://localhost:3000"` aceita
/// `acme.localhost:3000`.
pub fn tenant_subdomain(ctx: &Ctx, parts: &Parts) -> Result<Option<String>, AppError> {
    let Some(base) = domain_of_url(&ctx.config().framework().app.url) else {
        return Err(AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "RORS-WEB-013",
            "`rors::tenant_subdomain` lê o subdomínio debaixo do host de `app.url`, que está vazia ou tem um IP; \
             defina o domínio da aplicação (ex.: `RORS__APP__URL=https://loja.com`, ou `http://localhost:3000` em \
             desenvolvimento)",
        ));
    };
    let host = match parts.headers.get(header::HOST) {
        Some(value) => value.to_str().ok(),
        None => parts.uri.authority().map(|a| a.as_str()),
    };
    Ok(host.and_then(|host| subdomain_of(host, &base)))
}

/// O host de `http(s)://host[:porta][/caminho]` (o formato que a configuração garante), em
/// minúsculas; `None` se vazio ou um IP.
fn domain_of_url(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = without_port(authority)?.trim_end_matches('.').to_ascii_lowercase();
    let ip = host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    (!host.is_empty() && !ip).then_some(host)
}

/// O host sem a porta; `None` para um IPv6 (`[::1]`), que não tem subdomínio.
fn without_port(authority: &str) -> Option<&str> {
    if authority.starts_with('[') {
        return None;
    }
    Some(match authority.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    })
}

/// O rótulo único antes de `.{base}` em `host`, se for um rótulo DNS válido.
fn subdomain_of(host: &str, base: &str) -> Option<String> {
    let host = without_port(host.trim())?.trim_end_matches('.').to_ascii_lowercase();
    let label = host.strip_suffix(base)?.strip_suffix('.')?;
    let valid = (1..=63).contains(&label.len())
        && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-');
    valid.then(|| label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_comes_from_the_host_of_app_url() {
        assert_eq!(domain_of_url("https://Loja.com").as_deref(), Some("loja.com"));
        assert_eq!(domain_of_url("http://localhost:3000/app").as_deref(), Some("localhost"));
        assert_eq!(domain_of_url("https://loja.com./").as_deref(), Some("loja.com"));
        for none in ["", "  ", "http://127.0.0.1:3000", "http://[::1]:3000"] {
            assert_eq!(domain_of_url(none), None, "{none:?}");
        }
    }

    #[test]
    fn only_one_valid_label_under_the_domain_is_a_subdomain() {
        let sub = |host: &str| subdomain_of(host, "loja.com");
        assert_eq!(sub("acme.loja.com").as_deref(), Some("acme"));
        assert_eq!(sub("ACME.Loja.com:8443").as_deref(), Some("acme"), "minúsculas, sem a porta");
        assert_eq!(sub("acme.loja.com.").as_deref(), Some("acme"), "ponto final");
        assert_eq!(sub("xn--caf-dma.loja.com").as_deref(), Some("xn--caf-dma"), "domínio internacional");
        assert_eq!(sub("a-1.loja.com").as_deref(), Some("a-1"));
        let long = format!("{}.loja.com", "a".repeat(64));
        for none in [
            "loja.com",
            "loja.com:443",
            "acmeloja.com",
            "acme.outra.com",
            "loja.com.evil.com",
            "a.b.loja.com",
            ".loja.com",
            "-acme.loja.com",
            "acme-.loja.com",
            "ac_me.loja.com",
            "ac me.loja.com",
            long.as_str(),
            "[::1]:443",
        ] {
            assert_eq!(sub(none), None, "{none:?}");
        }
    }
}
