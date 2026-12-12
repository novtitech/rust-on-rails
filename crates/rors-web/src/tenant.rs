//! O tenant da requisição (ADR 0389): a camada `Tenant` da pilha padrão (docs/08 §8.2, linha 13)
//! resolve o tenant com o [`ResolveTenant`] do app e roda a action dentro de
//! `rors::record::tenant::with_tenant`, para os Records com `#[record(tenant = "..")]`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use rors_core::Ctx;

use crate::AppError;
use crate::middleware::{Inner, Next};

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
///         let Some(host) = parts.headers.get("host").and_then(|h| h.to_str().ok()) else { return Ok(None) };
///         let Some(slug) = host.split('.').next() else { return Ok(None) };
///         let account = Account::query().filter(accounts::slug.eq(slug)).first(ctx.db()?).await?;
///         Ok(account.map(|a| a.id.get()))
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

    /// A camada, com o `Ctx` do boot.
    pub(crate) fn layer(self, ctx: &Ctx) -> TenantLayer {
        TenantLayer { type_name: self.type_name, resolve: self.resolve, ctx: ctx.clone() }
    }
}

/// A camada `Tenant` da pilha padrão, que roda dentro da sessão.
#[derive(Clone)]
pub(crate) struct TenantLayer {
    type_name: &'static str,
    resolve: Arc<ResolveFn>,
    ctx: Ctx,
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
            Ok(Some(id)) => rors_core::tenant::with_tenant(id, next.run(req)).await,
            Ok(None) => next.run(req).await,
            Err(error) => error.into_response(),
        }
    }
}
