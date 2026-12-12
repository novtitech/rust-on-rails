//! Multi-tenant por linha (ADR 0387): `#[record(tenant = "account_id")]` faz toda consulta e
//! escrita do Record valer só para o tenant do escopo aberto por [`with_tenant`].
//!
//! - Sem escopo, as operações do Record falham com `RORS-DB-044`, em vez de ler ou alterar as
//!   linhas de todos os tenants. Onde o erro não alcança (o lado ligado de um `join`, o `with`),
//!   a condição vira `"id" IS NULL`, que nenhuma linha satisfaz: falha fechada.
//! - [`across_tenants`] é a saída explícita para tarefas que atravessam tenants (relatórios de
//!   administração, jobs de manutenção): dentro dele, o filtro não se aplica.
//! - Tasks criadas com `tokio::spawn` ficam fora do escopo, como o ator da auditoria.

use std::future::Future;

use crate::error::DbError;
use crate::record::value::Param;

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

/// O escopo de um Record com a coluna de tenant `column`: o erro `RORS-DB-044` sem escopo.
pub(crate) fn require(table: &'static str, column: &'static str) -> Result<TenantScope, DbError> {
    match current() {
        TenantScope::Missing => Err(DbError::TenantMissing { table, column }),
        scope => Ok(scope),
    }
}

/// As colunas de uma inclusão num Record com tenant: sem a coluna, entra o tenant do escopo;
/// com ela, precisa ser o mesmo (`RORS-DB-045`). Em [`across_tenants`], vale o que veio.
pub(crate) fn fill_insert(
    table: &'static str,
    column: &'static str,
    params: &mut Vec<(&'static str, Param)>,
) -> Result<(), DbError> {
    let TenantScope::One(id) = require(table, column)? else { return Ok(()) };
    match params.iter().find(|(c, _)| *c == column) {
        None => params.push((column, Param::I64(id))),
        Some((_, value)) => same_tenant(table, column, value, id)?,
    }
    Ok(())
}

/// As colunas de uma alteração num Record com tenant: a coluna do tenant, se vier, precisa ser a
/// do escopo (`RORS-DB-045`). Devolve o escopo, para o `WHERE` da alteração.
pub(crate) fn check_update(
    table: &'static str,
    column: &'static str,
    params: &[(&'static str, Param)],
) -> Result<TenantScope, DbError> {
    let scope = require(table, column)?;
    if let TenantScope::One(id) = scope
        && let Some((_, value)) = params.iter().find(|(c, _)| *c == column)
    {
        same_tenant(table, column, value, id)?;
    }
    Ok(scope)
}

/// `RORS-DB-045` se `value` não é o tenant `id`.
pub(crate) fn same_tenant(table: &'static str, column: &'static str, value: &Param, id: i64) -> Result<(), DbError> {
    if matches!(value, Param::I64(v) if *v == id) { Ok(()) } else { Err(DbError::TenantMismatch { table, column }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_scope_is_per_task_and_the_inner_one_wins() {
        assert_eq!(current(), TenantScope::Missing);
        assert!(require("posts", "account_id").is_err());
        let seen = with_tenant(7_i64, async {
            let outer = current();
            let inner = across_tenants(async { current() }).await;
            (outer, inner, current())
        })
        .await;
        assert_eq!(seen, (TenantScope::One(7), TenantScope::All, TenantScope::One(7)));
        assert_eq!(current(), TenantScope::Missing, "o escopo termina com o futuro");
    }
}
