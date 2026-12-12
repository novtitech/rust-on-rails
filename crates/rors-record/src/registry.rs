//! Registro dos Records declarados com `#[derive(Record)]`, para `explain model` (ADR 0054).

use rors_core::admin::{RecordAssociation, RecordColumn, RecordInfo, RecordQuery};

use crate::db::Dialect;
use crate::record::sql;

/// Um Record registrado pelo derive. Detalhe de implementação das macros.
#[doc(hidden)]
#[derive(Debug)]
pub struct RecordDef {
    pub name: &'static str,
    pub table: &'static str,
    /// `(coluna, tipo Rust do campo)`, na ordem do struct.
    pub columns: &'static [(&'static str, &'static str)],
    pub timestamps: bool,
    /// `(tipo, nome, Record alvo, chave estrangeira)`.
    pub associations: &'static [(&'static str, &'static str, &'static str, &'static str)],
    /// `#[record(dual_write(campo = "coluna"))]`: `(campo, coluna nova)` (ADR 0350).
    pub dual_writes: &'static [(&'static str, &'static str)],
    /// `#[record(deprecated_column = "coluna")]`: colunas que o Record deixou de ler (ADR 0369).
    pub deprecated_columns: &'static [&'static str],
    /// `#[record(tenant = "coluna")]` (ADR 0387).
    pub tenant: Option<&'static str>,
    pub file: &'static str,
    pub line: u32,
}

/// Uma consulta escrita com `sql!`, registrada para o `check sql` (ADR 0068). Detalhe de
/// implementação da macro.
#[doc(hidden)]
#[derive(Debug)]
pub struct SqlDef {
    pub file: &'static str,
    pub line: u32,
    pub sqlite: &'static str,
    pub postgres: &'static str,
}

/// Todas as consultas `sql!` do binário.
#[doc(hidden)]
#[linkme::distributed_slice]
pub static SQL_QUERIES: [SqlDef];

/// As consultas do binário, em ordem de arquivo e linha, sem repetir o mesmo local.
pub(crate) fn sql_queries() -> Vec<&'static SqlDef> {
    let mut defs: Vec<&SqlDef> = SQL_QUERIES.iter().collect();
    defs.sort_by_key(|d| (d.file, d.line));
    defs.dedup_by_key(|d| (d.file, d.line, d.sqlite));
    defs
}

/// Todos os Records do binário.
#[doc(hidden)]
#[linkme::distributed_slice]
pub static RECORDS: [RecordDef];

/// Os Records do binário, em ordem de nome, com o SQL de cada operação em `dialect`.
pub(crate) fn records(dialect: Dialect) -> Vec<RecordInfo> {
    let mut defs: Vec<&RecordDef> = RECORDS.iter().collect();
    defs.sort_by_key(|d| d.name);
    defs.into_iter().map(|def| describe(def, dialect)).collect()
}

fn describe(def: &RecordDef, dialect: Dialect) -> RecordInfo {
    let mut info = RecordInfo::new(def.name, def.table, def.file.replace('\\', "/"), def.line);
    info.timestamps = def.timestamps;
    info.tenant = def.tenant.map(str::to_owned);
    info.columns = def.columns.iter().map(|(name, ty)| RecordColumn::new(*name, *ty)).collect();
    info.associations = def
        .associations
        .iter()
        .map(|(kind, name, target, fk)| RecordAssociation::new(*kind, *name, *target, *fk))
        .collect();
    let columns: Vec<&str> = def.columns.iter().map(|(c, _)| *c).collect();
    // `create` e `update` gravam as colunas do changeset; aqui, todas menos o `id`.
    let writable: Vec<&str> = columns.iter().copied().filter(|c| *c != "id").collect();
    let without_created: Vec<&str> = writable.iter().copied().filter(|c| *c != "created_at").collect();
    info.queries = vec![
        RecordQuery::new("find", sql::select_by_id(dialect, def.table, &columns)),
        RecordQuery::new("all", sql::select_all(def.table, &columns, None)),
        RecordQuery::new("count", sql::count(def.table)),
        RecordQuery::new("create", sql::insert(dialect, def.table, &writable, &columns)),
        RecordQuery::new("update", sql::update(dialect, def.table, &without_created, &columns)),
        RecordQuery::new("delete", sql::delete(dialect, def.table)),
    ];
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_description_carries_the_tenant_column() {
        let def = RecordDef {
            name: "Ticket",
            table: "tickets",
            columns: &[("id", "TicketId"), ("account_id", "AccountId")],
            timestamps: false,
            associations: &[],
            dual_writes: &[],
            deprecated_columns: &[],
            tenant: Some("account_id"),
            file: "src/tickets.rs",
            line: 1,
        };
        assert_eq!(describe(&def, Dialect::Sqlite).tenant.as_deref(), Some("account_id"));
        let plain = RecordDef { tenant: None, ..def };
        assert_eq!(describe(&plain, Dialect::Sqlite).tenant, None);
    }
}
