//! SQL das operações de Record. Identificadores sempre entre aspas; valores sempre como
//! parâmetros (`?` no SQLite, `$n` no PostgreSQL).

use crate::db::Dialect;

/// Identificador entre aspas duplas, com aspas internas duplicadas. O derive já recusa nomes
/// fora de `[a-z_][a-z0-9_]*`; isto protege implementações manuais de `Record`.
pub(crate) fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn list(columns: &[&str]) -> String {
    columns.iter().map(|c| quote(c)).collect::<Vec<_>>().join(", ")
}

fn placeholder(dialect: Dialect, n: usize) -> String {
    match dialect {
        Dialect::Postgres => format!("${n}"),
        _ => "?".to_owned(),
    }
}

pub(crate) fn select_by_id(dialect: Dialect, table: &str, columns: &[&str]) -> String {
    format!("SELECT {} FROM {} WHERE \"id\" = {}", list(columns), quote(table), placeholder(dialect, 1))
}

/// Todas as linhas em ordem de `id`; `page` é `(limite, deslocamento)`.
pub(crate) fn select_all(table: &str, columns: &[&str], page: Option<(u32, u64)>) -> String {
    let mut sql = format!("SELECT {} FROM {} ORDER BY \"id\"", list(columns), quote(table));
    if let Some((limit, offset)) = page {
        // Números calculados pelo framework, não entrada externa: seguros no texto.
        sql.push_str(&format!(" LIMIT {limit} OFFSET {offset}"));
    }
    sql
}

pub(crate) fn count(table: &str) -> String {
    format!("SELECT COUNT(*) AS \"count\" FROM {}", quote(table))
}

pub(crate) fn insert(dialect: Dialect, table: &str, set: &[&str], returning: &[&str]) -> String {
    if set.is_empty() {
        return format!("INSERT INTO {} DEFAULT VALUES RETURNING {}", quote(table), list(returning));
    }
    format!("{} RETURNING {}", insert_values(dialect, table, set), list(returning))
}

/// `INSERT INTO t (a, b) VALUES (?, ?), (?, ?) RETURNING …`, com `rows` linhas.
pub(crate) fn insert_rows(dialect: Dialect, table: &str, set: &[&str], rows: usize, returning: &[&str]) -> String {
    let mut n = 0;
    let tuples: Vec<String> = (0..rows)
        .map(|_| {
            let values: Vec<String> = set
                .iter()
                .map(|_| {
                    n += 1;
                    placeholder(dialect, n)
                })
                .collect();
            format!("({})", values.join(", "))
        })
        .collect();
    format!("INSERT INTO {} ({}) VALUES {} RETURNING {}", quote(table), list(set), tuples.join(", "), list(returning))
}

/// `INSERT INTO t (a, b) VALUES (?, ?)`, sem `RETURNING` (o upsert acrescenta o `ON CONFLICT`).
pub(crate) fn insert_values(dialect: Dialect, table: &str, set: &[&str]) -> String {
    let values: Vec<String> = (1..=set.len()).map(|n| placeholder(dialect, n)).collect();
    format!("INSERT INTO {} ({}) VALUES ({})", quote(table), list(set), values.join(", "))
}

/// `UPDATE` com os parâmetros na ordem de `set` e o `id` por último.
pub(crate) fn update(dialect: Dialect, table: &str, set: &[&str], returning: &[&str]) -> String {
    let assignments: Vec<String> =
        set.iter().enumerate().map(|(i, c)| format!("{} = {}", quote(c), placeholder(dialect, i + 1))).collect();
    format!(
        "UPDATE {} SET {} WHERE \"id\" = {} RETURNING {}",
        quote(table),
        assignments.join(", "),
        placeholder(dialect, set.len() + 1),
        list(returning)
    )
}

/// `UPDATE … SET deleted_at = NULL` da linha apagada por soft delete, devolvendo-a (ADR 0148).
pub(crate) fn restore(dialect: Dialect, table: &str, returning: &[&str]) -> String {
    format!(
        "UPDATE {} SET \"deleted_at\" = NULL WHERE \"id\" = {} AND \"deleted_at\" IS NOT NULL RETURNING {}",
        quote(table),
        placeholder(dialect, 1),
        list(returning)
    )
}

pub(crate) fn delete(dialect: Dialect, table: &str) -> String {
    format!("DELETE FROM {} WHERE \"id\" = {}", quote(table), placeholder(dialect, 1))
}

/// Acrescenta `AND "<coluna>" = <parâmetro n>` ao `WHERE` de um comando por `id` deste módulo,
/// antes do `RETURNING` se houver (o tenant, ADR 0387). O `n` é o do parâmetro novo, o último.
pub(crate) fn and_tenant(dialect: Dialect, statement: &str, column: &str, n: usize) -> String {
    let condition = format!(" AND {} = {}", quote(column), placeholder(dialect, n));
    match statement.split_once(" RETURNING ") {
        Some((head, returning)) => format!("{head}{condition} RETURNING {returning}"),
        None => format!("{statement}{condition}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLS: &[&str] = &["id", "name"];

    #[test]
    fn the_tenant_condition_goes_before_returning_with_the_last_placeholder() {
        let update = update(Dialect::Postgres, "posts", &["title"], COLS);
        assert_eq!(
            and_tenant(Dialect::Postgres, &update, "account_id", 3),
            r#"UPDATE "posts" SET "title" = $1 WHERE "id" = $2 AND "account_id" = $3 RETURNING "id", "name""#
        );
        assert_eq!(
            and_tenant(Dialect::Sqlite, &delete(Dialect::Sqlite, "posts"), "account_id", 2),
            r#"DELETE FROM "posts" WHERE "id" = ? AND "account_id" = ?"#
        );
    }

    #[test]
    fn statements_quote_identifiers_and_use_dialect_placeholders() {
        assert_eq!(
            select_by_id(Dialect::Sqlite, "products", COLS),
            r#"SELECT "id", "name" FROM "products" WHERE "id" = ?"#
        );
        assert_eq!(
            insert(Dialect::Postgres, "products", &["name", "slug"], COLS),
            r#"INSERT INTO "products" ("name", "slug") VALUES ($1, $2) RETURNING "id", "name""#
        );
        assert_eq!(
            insert(Dialect::Sqlite, "products", &[], COLS),
            r#"INSERT INTO "products" DEFAULT VALUES RETURNING "id", "name""#
        );
        assert_eq!(
            update(Dialect::Postgres, "products", &["name", "updated_at"], COLS),
            r#"UPDATE "products" SET "name" = $1, "updated_at" = $2 WHERE "id" = $3 RETURNING "id", "name""#
        );
        assert_eq!(delete(Dialect::Sqlite, "products"), r#"DELETE FROM "products" WHERE "id" = ?"#);
        assert_eq!(
            select_all("products", COLS, Some((20, 40))),
            r#"SELECT "id", "name" FROM "products" ORDER BY "id" LIMIT 20 OFFSET 40"#
        );
        assert_eq!(count("products"), r#"SELECT COUNT(*) AS "count" FROM "products""#);
    }

    #[test]
    fn hostile_identifiers_stay_inside_their_quotes() {
        assert_eq!(quote(r#"x"; DROP TABLE users; --"#), r#""x""; DROP TABLE users; --""#);
    }
}
