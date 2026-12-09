//! O plano de um SQL com marcadores de parâmetro, sem executá-lo (ADR 0171).
//!
//! O painel `/_rors` guarda o texto de cada consulta (com `$1` ou `?`), mas não os valores. O
//! plano sai sem eles: `EXPLAIN QUERY PLAN` no SQLite (os marcadores sem valor valem `NULL`) e
//! `EXPLAIN (GENERIC_PLAN)` no PostgreSQL 16 ou mais novo. Nenhum dos dois executa o comando.

use std::time::Duration;

use crate::db::{Db, Pool};
use crate::error::DbError;

/// Maior tamanho aceito para o SQL.
const MAX_SQL: usize = 10_000;

/// Prazo do `EXPLAIN`.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Confere que `sql` é um único comando que o `EXPLAIN` aceita e o devolve sem o `;` final.
pub(crate) fn validate(sql: &str) -> Result<&str, DbError> {
    let refuse = |why: &str| {
        DbError::Plan(format!(
            "o plano foi recusado: {why}. Passe um único `SELECT`, `WITH`, `INSERT`, `UPDATE` ou `DELETE`, sem `;` no meio, com até {MAX_SQL} caracteres"
        ))
    };
    if sql.len() > MAX_SQL {
        return Err(refuse("o texto é grande demais"));
    }
    let body = sql.trim().trim_end_matches(';').trim_end();
    if body.contains(';') {
        return Err(refuse("há mais de um comando (`;`)"));
    }
    let first: String = body.chars().take_while(char::is_ascii_alphabetic).collect();
    if !["select", "with", "insert", "update", "delete"].iter().any(|k| first.eq_ignore_ascii_case(k)) {
        return Err(refuse("ele não começa por um comando de dados"));
    }
    Ok(body)
}

/// O plano de `sql`, um passo por linha.
pub(crate) async fn plan(db: &Db, sql: &str) -> Result<String, DbError> {
    let body = validate(sql)?;
    let work = async {
        match &db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(pool) => sqlite(pool, body).await,
            #[cfg(feature = "postgres")]
            Pool::Postgres(pool) => postgres(pool, body).await,
        }
    };
    tokio::time::timeout(TIMEOUT, work)
        .await
        .map_err(|_| DbError::Plan(format!("o plano passou de {} s e foi interrompido", TIMEOUT.as_secs())))?
}

/// Erro do banco: a mensagem dele, sem o SQL.
fn failed(e: sqlx::Error) -> DbError {
    match e {
        sqlx::Error::Database(db) => DbError::Plan(format!("o banco não deu o plano: {}", db.message())),
        other => DbError::driver("plano de consulta", other),
    }
}

#[cfg(feature = "sqlite")]
async fn sqlite(pool: &sqlx::SqlitePool, body: &str) -> Result<String, DbError> {
    use sqlx::{Row as _, SqlSafeStr as _};
    // A quebra de linha no fim fecha um comentário `--` do próprio SQL.
    let explain = format!("EXPLAIN QUERY PLAN \n{body}\n");
    let rows = sqlx::query(sqlx::AssertSqlSafe(explain).into_sql_str()).fetch_all(pool).await.map_err(failed)?;
    let steps: Vec<String> = rows.iter().filter_map(|row| row.try_get::<String, _>("detail").ok()).collect();
    Ok(steps.join("\n"))
}

#[cfg(feature = "postgres")]
async fn postgres(pool: &sqlx::PgPool, body: &str) -> Result<String, DbError> {
    use sqlx::{Row as _, SqlSafeStr as _};
    // Sem `ANALYZE`, o `EXPLAIN` não executa; a transação somente leitura é a segunda barreira.
    let mut tx = pool.begin().await.map_err(failed)?;
    sqlx::query("SET TRANSACTION READ ONLY").execute(&mut *tx).await.map_err(failed)?;
    // Protocolo simples (`raw_sql`): no estendido, o banco exigiria um valor para cada `$n`.
    let explain = format!("EXPLAIN (GENERIC_PLAN) \n{body}\n");
    let rows = sqlx::raw_sql(sqlx::AssertSqlSafe(explain).into_sql_str()).fetch_all(&mut *tx).await.map_err(failed)?;
    tx.rollback().await.map_err(failed)?;
    let steps: Vec<String> = rows.iter().filter_map(|row| row.try_get::<String, _>("QUERY PLAN").ok()).collect();
    Ok(steps.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_data_command_is_accepted() {
        assert_eq!(validate("SELECT * FROM t WHERE id = $1;").ok(), Some("SELECT * FROM t WHERE id = $1"));
        assert!(validate("update t set a = ?").is_ok());
        for bad in ["", "DROP TABLE t", "SELECT 1; DELETE FROM t", "PRAGMA writable_schema = 1", "VACUUM"] {
            assert!(validate(bad).is_err(), "{bad}");
        }
        assert!(validate(&"x".repeat(MAX_SQL + 1)).is_err());
        let err = validate("VACUUM").unwrap_err().to_string();
        assert!(err.contains("RORS-DB-039"), "{err}");
    }

    #[tokio::test]
    async fn sqlite_plans_with_placeholders_and_never_runs_the_command() {
        use rors_core::config::DatabaseSection;
        let dir = tempfile::tempdir().unwrap();
        let section = DatabaseSection { url: "sqlite://p.sqlite3".into(), ..Default::default() };
        let db = Db::connect_lazy(&section, dir.path()).unwrap();
        let pool = db.as_sqlite().unwrap();
        sqlx::raw_sql("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT); CREATE INDEX t_name ON t (name); INSERT INTO t (name) VALUES ('a')")
            .execute(pool)
            .await
            .unwrap();

        let steps = plan(&db, "SELECT id FROM t WHERE name = ? -- comentário").await.unwrap();
        assert!(steps.contains("USING COVERING INDEX t_name") || steps.contains("USING INDEX t_name"), "{steps}");
        // O plano de um `DELETE` não apaga nada.
        plan(&db, "DELETE FROM t WHERE id = ?").await.unwrap();
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM t").fetch_one(pool).await.unwrap();
        assert_eq!(left, 1);
        let err = plan(&db, "SELECT * FROM nada").await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-039") && err.contains("nada"), "{err}");
        db.close().await;
    }

    #[tokio::test]
    async fn postgres_plans_with_placeholders_in_a_read_only_transaction() {
        use rors_core::config::DatabaseSection;
        let Some(url) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
            eprintln!("PostgreSQL pulado: defina RORS_TEST_POSTGRES_URL para rodar");
            return;
        };
        let db = Db::connect_lazy(&DatabaseSection { url, ..Default::default() }, std::path::Path::new(".")).unwrap();
        let steps = plan(&db, "SELECT relname FROM pg_catalog.pg_class WHERE oid = $1").await.unwrap();
        assert!(steps.contains("Index Scan"), "{steps}");
        // Sem `ANALYZE`, o plano de uma escrita sai mesmo na transação somente leitura.
        let steps = plan(&db, "DELETE FROM pg_catalog.pg_description WHERE objoid = $1").await.unwrap();
        assert!(steps.contains("Delete on pg_description"), "{steps}");
        db.close().await;
    }
}
