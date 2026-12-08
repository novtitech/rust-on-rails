//! Lint de migrations (ADR 0043): mudanças que quebram o deploy ou travam o banco, encontradas
//! sem banco, só pelas operações declaradas.
//!
//! Uma tabela criada numa migration anterior pode ter dados e estar em uso pela release que roda
//! durante o deploy. As regras valem para ela; para a tabela criada na própria migration, não.

use std::collections::HashSet;

use rors_core::admin::{LintSeverity, MigrationLint};

use super::MigrationDef;
use super::dsl::Op;
use super::sql;
use crate::db::Dialect;

/// Um risco que o lint aponta. Uma migration revisada o aceita com [`Migration::allow`](super::Migration::allow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Lint {
    /// Renomear tabela: a release anterior, ainda no ar durante o deploy, usa o nome antigo.
    RenameTable,
    /// Renomear coluna: a release anterior usa o nome antigo.
    RenameColumn,
    /// Apagar tabela: apaga os dados, e a release anterior ainda pode lê-la.
    DropTable,
    /// Apagar coluna: apaga os dados, e a release anterior ainda pode lê-la.
    DropColumn,
    /// Índice numa tabela existente: no PostgreSQL, bloqueia as escritas na tabela até terminar.
    IndexOnExistingTable,
}

impl Lint {
    /// Identificador estável da regra, usado no relatório e no `--json`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Lint::RenameTable => "rename_table",
            Lint::RenameColumn => "rename_column",
            Lint::DropTable => "drop_table",
            Lint::DropColumn => "drop_column",
            Lint::IndexOnExistingTable => "index_on_existing_table",
        }
    }
}

/// `src/../db/migrations/m.rs` → `db/migrations/m.rs`: o `file!()` de um módulo com `#[path]`
/// mantém o `..`, que só atrapalha quem lê o relatório.
fn tidy_path(file: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in file.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let tidy = parts.join("/");
    if file.starts_with('/') { format!("/{tidy}") } else { tidy }
}

/// Regra da definição que o `db migrate` recusa.
const INVALID_DEFINITION: &str = "invalid_definition";

/// Regra dos `allow` sem motivo.
const ALLOW_WITHOUT_REASON: &str = "allow_without_reason";

/// Confere as migrations, na ordem das versões.
pub(crate) fn lint(migrations: &[MigrationDef], dialect: Dialect) -> Vec<MigrationLint> {
    let mut findings = Vec::new();
    for def in migrations {
        let migration = def.build();
        let finding = |rule: &str, severity, message: String, fix: String| {
            MigrationLint::new(def.id(), tidy_path(def.file), rule, severity, message, fix)
        };
        // a mesma validação do `db migrate` (`RORS-DB-009`): nenhum `allow` a aceita, porque a
        // migration não aplica
        if let Err(message) = sql::up(&migration, dialect) {
            findings.push(finding(
                INVALID_DEFINITION,
                LintSeverity::Error,
                message,
                "corrija a definição; o `db migrate` a recusa (`RORS-DB-009`)".to_owned(),
            ));
        }
        for (lint, reason) in &migration.allows {
            if reason.trim().is_empty() {
                findings.push(finding(
                    ALLOW_WITHOUT_REASON,
                    LintSeverity::Error,
                    format!("`m.allow(Lint::{lint:?}, ..)` sem motivo"),
                    "diga por que o risco é aceitável: `m.allow(Lint::DropColumn, \"nenhuma release lê a coluna desde a v1.4\")`"
                        .to_owned(),
                ));
            }
        }
        // tabelas criadas nesta migration: ainda vazias e fora de uso
        let mut new_tables: HashSet<&str> = HashSet::new();
        for op in &migration.ops {
            let found = match op {
                Op::CreateTable { name, .. } => {
                    new_tables.insert(name);
                    None
                }
                Op::RenameTable { from, to } if !new_tables.contains(from.as_str()) => Some((
                    Lint::RenameTable,
                    format!("renomear `{from}` para `{to}` quebra a release anterior, que ainda roda durante o deploy"),
                    "crie a tabela nova, copie os dados e passe o código para ela; apague a antiga num deploy seguinte \
                     (expand/contract, docs/04 §4.11)"
                        .to_owned(),
                )),
                Op::RenameColumn { table, from, to } if !new_tables.contains(table.as_str()) => Some((
                    Lint::RenameColumn,
                    format!(
                        "renomear `{table}.{from}` para `{to}` quebra a release anterior, que ainda roda durante o deploy"
                    ),
                    "adicione a coluna nova, grave nas duas, copie os dados e só então apague a antiga num deploy \
                     seguinte (expand/contract, docs/04 §4.11)"
                        .to_owned(),
                )),
                Op::DropTable { name } if !new_tables.contains(name.as_str()) => Some((
                    Lint::DropTable,
                    format!("apagar `{name}` apaga os dados, e a release anterior ainda pode usá-la durante o deploy"),
                    "tire do código todo uso da tabela num deploy e só então a apague".to_owned(),
                )),
                Op::DropColumn { table, column } if !new_tables.contains(table.as_str()) => Some((
                    Lint::DropColumn,
                    format!(
                        "apagar `{table}.{column}` apaga os dados, e a release anterior ainda pode lê-la durante o deploy"
                    ),
                    "tire a coluna do Record e de todo SQL num deploy e só então a apague".to_owned(),
                )),
                Op::AddIndex(index) if !index.concurrently && !new_tables.contains(index.table.as_str()) => Some((
                    Lint::IndexOnExistingTable,
                    format!(
                        "o índice `{}` em `{}` bloqueia as escritas na tabela enquanto é criado no PostgreSQL{}",
                        index.name(),
                        index.table,
                        if index.unique { ", e falha se já houver valores repetidos" } else { "" }
                    ),
                    "use `m.add_index_concurrently(..)`, que não bloqueia as escritas, numa migration só para ele; numa \
                     tabela pequena, aceite com `m.allow(rors::record::Lint::IndexOnExistingTable, \"motivo\")`"
                        .to_owned(),
                )),
                _ => None,
            };
            if let Some((lint, message, fix)) = found {
                let mut item = finding(lint.id(), LintSeverity::Warning, message, fix);
                if let Some((_, reason)) = migration.allows.iter().find(|(l, r)| *l == lint && !r.trim().is_empty()) {
                    item = item.allowed(reason.trim());
                }
                findings.push(item);
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migration::Migration;

    fn def(version: i64, name: &'static str, define: fn(&mut Migration)) -> MigrationDef {
        MigrationDef { version, name, file: "db/migrations/m.rs", define }
    }

    fn rules(findings: &[MigrationLint]) -> Vec<(&str, &str, bool)> {
        findings.iter().map(|f| (f.migration.as_str(), f.rule.as_str(), f.allowed.is_some())).collect::<Vec<_>>()
    }

    fn create(m: &mut Migration) {
        m.create_table("products", |t| {
            t.string("name");
            t.integer("stock");
        });
        m.add_index("products", &["name"]);
        m.alter_table("products", |t| {
            t.string("sku").nullable();
        });
        m.rename_column("products", "stock", "quantity");
    }

    #[test]
    fn a_table_created_in_the_same_migration_is_safe_to_change() {
        assert!(lint(&[def(1, "create_products", create)], Dialect::Sqlite).is_empty());
    }

    #[test]
    fn risky_changes_to_existing_tables_are_reported_with_the_fix() {
        fn change(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.string("sku");
                t.string("note").nullable();
                t.integer("views").default(0);
            });
            m.rename_column("products", "name", "title");
            m.add_unique_index("products", &["sku"]);
            m.drop_column("products", "stock");
            m.rename_table("products", "items");
            m.drop_table("legacy");
        }
        let findings = lint(&[def(1, "create_products", create), def(2, "change_products", change)], Dialect::Postgres);
        assert_eq!(
            rules(&findings),
            [
                ("2_change_products", "invalid_definition", false),
                ("2_change_products", "rename_column", false),
                ("2_change_products", "index_on_existing_table", false),
                ("2_change_products", "drop_column", false),
                ("2_change_products", "rename_table", false),
                ("2_change_products", "drop_table", false),
            ]
        );
        let first = findings.first().unwrap();
        assert_eq!(first.severity, LintSeverity::Error);
        assert_eq!(first.file, "db/migrations/m.rs");
        // a mesma mensagem do `db migrate`, que recusa a migration antes de tocar no banco
        assert!(
            first.message.contains("a coluna `sku` adicionada a `products` é NOT NULL sem valor padrão"),
            "{}",
            first.message
        );
        assert!(first.message.contains(".nullable()") && first.fix.contains("RORS-DB-009"));
        assert!(findings.get(2).unwrap().message.contains("falha se já houver valores repetidos"));
        assert!(findings.iter().skip(1).all(|f| f.severity == LintSeverity::Warning));
    }

    #[test]
    fn a_concurrent_index_is_not_a_risk_but_must_be_alone() {
        fn concurrent(m: &mut Migration) {
            m.add_index_concurrently("products", &["name"]);
        }
        fn mixed(m: &mut Migration) {
            m.add_index_concurrently("products", &["name"]);
            m.drop_column("products", "stock");
        }
        let findings = lint(&[def(1, "create_products", create), def(2, "index_name", concurrent)], Dialect::Postgres);
        assert!(findings.is_empty(), "{findings:?}");
        let findings = lint(&[def(1, "create_products", create), def(2, "mixed", mixed)], Dialect::Postgres);
        assert_eq!(rules(&findings).first().map(|r| r.1), Some("invalid_definition"));
        assert!(findings.first().unwrap().message.contains("sozinho"));
    }

    #[test]
    fn an_allowed_risk_keeps_its_reason_and_an_allow_needs_one() {
        fn allowed(m: &mut Migration) {
            m.allow(Lint::DropColumn, "  nenhuma release lê a coluna desde a v1.4 ");
            m.allow(Lint::RenameColumn, " ");
            m.drop_column("products", "stock");
            m.rename_column("products", "name", "title");
        }
        let findings = lint(&[def(1, "create_products", create), def(2, "cleanup", allowed)], Dialect::Sqlite);
        assert_eq!(
            rules(&findings),
            [
                ("2_cleanup", "allow_without_reason", false),
                ("2_cleanup", "drop_column", true),
                ("2_cleanup", "rename_column", false)
            ]
        );
        assert_eq!(findings.get(1).unwrap().allowed.as_deref(), Some("nenhuma release lê a coluna desde a v1.4"));
        assert_eq!(findings.first().unwrap().severity, LintSeverity::Error);
    }

    #[test]
    fn paths_from_file_macro_are_tidied() {
        assert_eq!(tidy_path("src/../db/migrations/m1.rs"), "db/migrations/m1.rs");
        assert_eq!(tidy_path("src\\..\\db\\migrations\\m1.rs"), "db/migrations/m1.rs");
        assert_eq!(tidy_path("../x/./m.rs"), "../x/m.rs");
        assert_eq!(tidy_path("/abs/src/../m.rs"), "/abs/m.rs");
    }

    #[test]
    fn allows_do_not_change_the_sql() {
        let mut plain = Migration::default();
        create(&mut plain);
        let mut acknowledged = Migration::default();
        acknowledged.allow(Lint::RenameColumn, "tabela nova");
        create(&mut acknowledged);
        assert_eq!(plain.ops, acknowledged.ops);
    }
}
