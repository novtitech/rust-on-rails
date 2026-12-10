//! Migrations: DSL, registro com `#[migration]` e execução (`Migrator`).

mod data;
mod dsl;
mod lint;
mod migrator;
pub(crate) mod sql;

pub use data::{DATA_MIGRATIONS, DataMigrationDef, DataMigrationInfo, DataMigrator, DataStep, StepFuture};
pub use dsl::{Column, ColumnType, DefaultValue, Migration, OnDelete, TableBuilder};
pub use lint::Lint;
pub use migrator::Migrator;

use crate::error::DbError;

/// Uma migration registrada: versão, nome e a função que descreve as mudanças.
///
/// Normalmente criada pela macro `#[migration("AAAAMMDDhhmmss_nome")]`.
#[derive(Clone, Copy)]
pub struct MigrationDef {
    /// Versão `AAAAMMDDhhmmss`; define a ordem de execução.
    pub version: i64,
    /// Nome em snake_case (parte após o `_` da versão).
    pub name: &'static str,
    /// Arquivo onde a migration foi declarada (para mensagens).
    pub file: &'static str,
    /// Descreve as mudanças de schema.
    pub define: fn(&mut Migration),
}

impl std::fmt::Debug for MigrationDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MigrationDef")
            .field("version", &self.version)
            .field("name", &self.name)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl MigrationDef {
    /// Identificador completo (`20261205120000_create_products`).
    pub fn id(&self) -> String {
        format!("{}_{}", self.version, self.name)
    }

    pub(crate) fn build(&self) -> Migration {
        let mut migration = Migration::default();
        (self.define)(&mut migration);
        migration
    }
}

/// Todas as migrations declaradas com `#[migration]` no binário (preenchido no link).
#[linkme::distributed_slice]
pub static MIGRATIONS: [MigrationDef];

/// Valida um identificador `AAAAMMDDhhmmss_nome` e devolve `(versão, nome)`.
///
/// # Errors
///
/// [`DbError::InvalidVersion`] (`RORS-DB-005`) com o motivo.
pub fn parse_id(id: &str) -> Result<(i64, &str), DbError> {
    let invalid = |reason: &str| DbError::InvalidVersion { id: id.to_owned(), reason: reason.to_owned() };
    let (version, name) = id.split_once('_').ok_or_else(|| invalid("falta o `_` entre a versão e o nome"))?;
    if version.len() != 14 || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("a versão precisa ter 14 dígitos (AAAAMMDDhhmmss)"));
    }
    let part = |from: usize, to: usize| version.get(from..to).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let (month, day, hour, minute, second) = (part(4, 6), part(6, 8), part(8, 10), part(10, 12), part(12, 14));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return Err(invalid("a versão não é uma data e hora válidas"));
    }
    let mut chars = name.chars();
    let valid_name = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid_name {
        return Err(invalid("o nome precisa estar em snake_case minúsculo e começar com letra"));
    }
    let version = version.parse::<i64>().map_err(|_| invalid("versão fora do intervalo"))?;
    Ok((version, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ids() {
        assert_eq!(parse_id("20261205120000_create_products").unwrap(), (20261205120000, "create_products"));
    }

    #[test]
    fn rejects_invalid_ids() {
        for bad in [
            "create_products",
            "2026120512000_x",
            "20261305120000_x",
            "20261200120000_x",
            "20261205240000_x",
            "20261205120000_",
            "20261205120000_CreateProducts",
            "20261205120000_1x",
            "2026120512000a_x",
        ] {
            let err = parse_id(bad).unwrap_err().to_string();
            assert!(err.starts_with("[RORS-DB-005]"), "{bad}: {err}");
        }
    }
}
