//! O tenant da tarefa (ADR 0387 e ADR 0389): o escopo que `#[record(tenant = "..")]` usa para
//! filtrar as consultas e escritas, aberto pela camada `Tenant` da requisição, por um job ou à
//! mão com [`with_tenant`].
//!
//! Tasks criadas com `tokio::spawn` ficam fora do escopo, como o ator ([`crate::actor`]).

use std::future::Future;

/// O escopo de tenant da tarefa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TenantScope {
    /// Nenhum escopo aberto: as operações de um Record com tenant falham.
    Missing,
    /// O tenant da requisição (ou do job).
    One(i64),
    /// [`across_tenants`]: o filtro não se aplica.
    All,
}

tokio::task_local! {
    static TENANT: TenantScope;
}

/// Executa `work` com `tenant` como o tenant de todas as operações dos Records com
/// `#[record(tenant = "..")]`. Um escopo de dentro vence o de fora.
pub async fn with_tenant<F: Future>(tenant: impl Into<i64>, work: F) -> F::Output {
    TENANT.scope(TenantScope::One(tenant.into()), work).await
}

/// Executa `work` sem o filtro de tenant: lê e altera as linhas de todos os tenants. Use só
/// onde atravessar tenants é a intenção, e deixe isso visível no código.
pub async fn across_tenants<F: Future>(work: F) -> F::Output {
    TENANT.scope(TenantScope::All, work).await
}

/// O escopo atual.
pub fn current() -> TenantScope {
    TENANT.try_with(|scope| *scope).unwrap_or(TenantScope::Missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_scope_lives_in_the_future_and_the_inner_one_wins() {
        assert_eq!(current(), TenantScope::Missing);
        let seen = with_tenant(7_i64, async {
            let outer = current();
            let inner = across_tenants(async { current() }).await;
            let nested = with_tenant(8_i64, async { current() }).await;
            (outer, inner, nested, current())
        })
        .await;
        assert_eq!(seen, (TenantScope::One(7), TenantScope::All, TenantScope::One(8), TenantScope::One(7)));
        assert_eq!(current(), TenantScope::Missing, "o escopo termina com o futuro");
    }
}
