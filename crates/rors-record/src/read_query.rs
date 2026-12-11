//! Consulta avulsa somente leitura (`db query`, ADR 0144).
//!
//! Três barreiras, da mais fraca à mais forte:
//! 1. o texto precisa ser uma única consulta que comece por `SELECT` ou `WITH`, sem `;`;
//! 2. o banco executa a consulta em modo somente leitura (`SET TRANSACTION READ ONLY` no
//!    PostgreSQL, `PRAGMA query_only` no SQLite), então nem um `WITH … DELETE` grava;
//! 3. as linhas são limitadas no próprio banco (cursor no PostgreSQL, `LIMIT` externo no SQLite)
//!    e a consulta tem prazo, para não estourar memória nem prender o processo.

use std::time::Duration;

use rors_core::admin::QueryResult;

use crate::db::{Db, Pool};
use crate::error::DbError;

/// Maior número de linhas que uma consulta pode pedir.
pub(crate) const MAX_ROWS: usize = 1000;

/// Prazo da consulta.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Maior tamanho aceito para o texto da consulta.
const MAX_SQL: usize = 10_000;

/// Confere que `sql` é uma única consulta de leitura e a devolve sem o `;` final.
///
/// É só a primeira barreira: o que a protege de verdade é o modo somente leitura do banco.
pub(crate) fn validate(sql: &str) -> Result<&str, DbError> {
    let refuse = |why: &str| {
        DbError::ReadOnlyQuery(format!(
            "`db query` recusou a consulta: {why}. Passe uma única consulta `SELECT` ou `WITH`, \
             sem `;` no meio, com até {MAX_SQL} caracteres; para alterar dados, use uma migration ou `db console --write`"
        ))
    };
    if sql.len() > MAX_SQL {
        return Err(refuse("o texto é grande demais"));
    }
    let body = sql.trim().trim_end_matches(';').trim_end();
    if body.is_empty() {
        return Err(refuse("a consulta está vazia"));
    }
    if body.contains(';') {
        return Err(refuse("há mais de um comando (`;`)"));
    }
    let first: String = body.chars().take_while(char::is_ascii_alphabetic).collect();
    if !first.eq_ignore_ascii_case("select") && !first.eq_ignore_ascii_case("with") {
        return Err(refuse("ela não começa por `SELECT` nem por `WITH`"));
    }
    Ok(body)
}

/// Executa `sql` em modo somente leitura e devolve até `limit` linhas (no máximo [`MAX_ROWS`]).
pub(crate) async fn run(db: &Db, sql: &str, limit: usize) -> Result<QueryResult, DbError> {
    let body = validate(sql)?;
    let limit = limit.clamp(1, MAX_ROWS);
    let work = async {
        match &db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(pool) => sqlite::run(pool, body, limit).await,
            #[cfg(feature = "postgres")]
            Pool::Postgres(pool) => postgres::run(pool, body, limit).await,
        }
    };
    tokio::time::timeout(TIMEOUT, work).await.map_err(|_| {
        DbError::ReadOnlyQuery(format!(
            "`db query` passou de {} s e foi interrompida; restrinja a consulta (`WHERE`, índices)",
            TIMEOUT.as_secs()
        ))
    })?
}

/// Erro do banco ao executar a consulta do usuário: a mensagem dele, sem o SQL.
fn failed(e: sqlx::Error) -> DbError {
    match e {
        sqlx::Error::Database(db) => DbError::ReadOnlyQuery(format!("`db query` falhou no banco: {}", db.message())),
        other => DbError::driver("execução do `db query`", other),
    }
}

/// Separa as `limit` primeiras linhas e diz se havia mais.
fn truncate<T>(mut rows: Vec<T>, limit: usize) -> (Vec<T>, bool) {
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    (rows, truncated)
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use rors_core::admin::{QueryResult, QueryValue};
    use sqlx::sqlite::SqliteRow;
    use sqlx::{Column as _, Row as _, SqlSafeStr as _};

    use super::{failed, truncate};
    use crate::error::DbError;

    pub(super) async fn run(pool: &sqlx::SqlitePool, body: &str, limit: usize) -> Result<QueryResult, DbError> {
        let mut conn = pool.acquire().await.map_err(failed)?;
        sqlx::query("PRAGMA query_only = ON").execute(&mut *conn).await.map_err(failed)?;
        // A quebra de linha antes do `)` fecha um comentário `--` no fim da consulta.
        let wrapped = format!("SELECT * FROM (\n{body}\n) AS rors_query LIMIT {}", limit.saturating_add(1));
        let result = sqlx::query(sqlx::AssertSqlSafe(wrapped).into_sql_str()).fetch_all(&mut *conn).await;
        // A conexão volta ao pool: sem desligar o modo, ela recusaria escritas do app. Se o
        // `PRAGMA` falhar, a conexão é fechada em vez de devolvida.
        if sqlx::query("PRAGMA query_only = OFF").execute(&mut *conn).await.is_err() {
            drop(conn.detach());
        }
        let rows = result.map_err(failed)?;
        let columns =
            rows.first().map(|r| r.columns().iter().map(|c| c.name().to_owned()).collect()).unwrap_or_default();
        let (rows, truncated) = truncate(rows, limit);
        Ok(QueryResult::new(columns, rows.iter().map(values).collect(), truncated))
    }

    fn values(row: &SqliteRow) -> Vec<QueryValue> {
        (0..row.len()).map(|i| value(row, i)).collect()
    }

    /// No SQLite o tipo é do valor, não da coluna: tenta do mais estrito ao mais geral.
    fn value(row: &SqliteRow, i: usize) -> QueryValue {
        if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
            return v.map_or(QueryValue::Null, QueryValue::Int);
        }
        if let Ok(Some(v)) = row.try_get::<Option<f64>, _>(i) {
            return QueryValue::Float(v);
        }
        if let Ok(Some(v)) = row.try_get::<Option<String>, _>(i) {
            return QueryValue::Text(v);
        }
        match row.try_get::<Option<Vec<u8>>, _>(i) {
            Ok(Some(bytes)) => QueryValue::Text(format!("<{} bytes>", bytes.len())),
            _ => QueryValue::Null,
        }
    }
}

#[cfg(feature = "postgres")]
mod postgres {
    use rors_core::admin::{QueryResult, QueryValue};
    use sqlx::postgres::PgRow;
    use sqlx::{Column as _, Row as _, SqlSafeStr as _, TypeInfo as _};

    use super::{TIMEOUT, failed, truncate};
    use crate::error::DbError;

    pub(super) async fn run(pool: &sqlx::PgPool, body: &str, limit: usize) -> Result<QueryResult, DbError> {
        let mut tx = pool.begin().await.map_err(failed)?;
        sqlx::query("SET TRANSACTION READ ONLY").execute(&mut *tx).await.map_err(failed)?;
        let timeout = format!("SET LOCAL statement_timeout = {}", TIMEOUT.as_millis());
        sqlx::query(sqlx::AssertSqlSafe(timeout).into_sql_str()).execute(&mut *tx).await.map_err(failed)?;
        // O cursor devolve as linhas na ordem da consulta, sem buscar mais que `limit + 1`.
        let declare = format!("DECLARE rors_query NO SCROLL CURSOR FOR \n{body}\n");
        sqlx::query(sqlx::AssertSqlSafe(declare).into_sql_str()).execute(&mut *tx).await.map_err(failed)?;
        let fetch = format!("FETCH FORWARD {} FROM rors_query", limit.saturating_add(1));
        let rows = sqlx::query(sqlx::AssertSqlSafe(fetch).into_sql_str()).fetch_all(&mut *tx).await.map_err(failed)?;
        // Nada foi gravado (a transação é somente leitura); o rollback só a encerra.
        tx.rollback().await.map_err(failed)?;
        let columns =
            rows.first().map(|r| r.columns().iter().map(|c| c.name().to_owned()).collect()).unwrap_or_default();
        let (rows, truncated) = truncate(rows, limit);
        Ok(QueryResult::new(columns, rows.iter().map(values).collect(), truncated))
    }

    fn values(row: &PgRow) -> Vec<QueryValue> {
        (0..row.len()).map(|i| value(row, i)).collect()
    }

    /// No PostgreSQL a decodificação é estrita: escolhe o tipo Rust pelo tipo da coluna.
    fn value(row: &PgRow, i: usize) -> QueryValue {
        let ty = row.columns().get(i).map(|c| c.type_info().name().to_owned()).unwrap_or_default();
        let get = |v: Option<QueryValue>| v.unwrap_or(QueryValue::Null);
        let decoded = match ty.as_str() {
            "BOOL" => row.try_get::<Option<bool>, _>(i).map(|v| get(v.map(QueryValue::Bool))),
            "INT2" => row.try_get::<Option<i16>, _>(i).map(|v| get(v.map(|n| QueryValue::Int(n.into())))),
            "INT4" => row.try_get::<Option<i32>, _>(i).map(|v| get(v.map(|n| QueryValue::Int(n.into())))),
            "INT8" => row.try_get::<Option<i64>, _>(i).map(|v| get(v.map(QueryValue::Int))),
            "FLOAT4" => row.try_get::<Option<f32>, _>(i).map(|v| get(v.map(|n| QueryValue::Float(n.into())))),
            "FLOAT8" => row.try_get::<Option<f64>, _>(i).map(|v| get(v.map(QueryValue::Float))),
            "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CHAR" => {
                row.try_get::<Option<String>, _>(i).map(|v| get(v.map(QueryValue::Text)))
            }
            "TIMESTAMPTZ" => {
                row.try_get::<Option<time::OffsetDateTime>, _>(i).map(|v| get(v.map(|t| QueryValue::Text(rfc3339(t)))))
            }
            "TIMESTAMP" => row
                .try_get::<Option<time::PrimitiveDateTime>, _>(i)
                .map(|v| get(v.map(|t| QueryValue::Text(rfc3339(t.assume_utc()))))),
            "DATE" => row.try_get::<Option<time::Date>, _>(i).map(|v| get(v.map(|d| QueryValue::Text(d.to_string())))),
            "BYTEA" => row
                .try_get::<Option<Vec<u8>>, _>(i)
                .map(|v| get(v.map(|b| QueryValue::Text(format!("<{} bytes>", b.len()))))),
            _ => return QueryValue::Text(format!("<{ty}>")),
        };
        decoded.unwrap_or_else(|_| QueryValue::Text(format!("<{ty}>")))
    }

    fn rfc3339(t: time::OffsetDateTime) -> String {
        t.format(&time::format_description::well_known::Rfc3339).unwrap_or_else(|_| t.to_string())
    }
}

#[cfg(test)]
mod tests {
    use rors_core::admin::QueryValue;
    use rors_core::config::DatabaseSection;

    use super::{run, truncate, validate};
    use crate::db::Db;

    #[test]
    fn validate_accepts_a_single_select_or_with() {
        assert_eq!(validate("  SELECT 1 ;  ").unwrap(), "SELECT 1");
        assert_eq!(validate("with x as (select 1) select * from x").unwrap(), "with x as (select 1) select * from x");
        assert!(validate("select\n1").is_ok());
    }

    #[test]
    fn validate_refuses_writes_and_multiple_statements() {
        for sql in ["", " ; ", "DELETE FROM users", "update t set a = 1", "select 1; drop table users", "PRAGMA x"] {
            let err = validate(sql).unwrap_err().to_string();
            assert!(err.contains("RORS-DB-037"), "{sql}: {err}");
        }
        assert!(validate(&"select 1 ".repeat(2000)).is_err(), "texto grande demais");
    }

    fn lite(dir: &std::path::Path) -> Db {
        // Uma conexão só: o teste confere que ela volta ao pool aceitando escritas.
        let mut section = DatabaseSection { url: "sqlite://q.sqlite3".into(), ..Default::default() };
        section.pool.max_connections = 1;
        Db::connect_lazy(&section, dir).unwrap()
    }

    #[tokio::test]
    async fn sqlite_query_limits_rows_and_keeps_the_connection_writable() {
        let dir = tempfile::tempdir().unwrap();
        let db = lite(dir.path());
        let pool = db.as_sqlite().unwrap();
        sqlx::raw_sql("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, score REAL, blob BLOB)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO t (name, score, blob) VALUES ('a', 1.5, x'0102'), ('b', NULL, NULL), ('c', 3, NULL)",
        )
        .execute(pool)
        .await
        .unwrap();

        let r = run(&db, "SELECT id, name, score, blob FROM t ORDER BY id DESC -- comentário", 2).await.unwrap();
        assert_eq!(r.columns, ["id", "name", "score", "blob"]);
        assert!(r.truncated);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0][0], QueryValue::Int(3));
        assert_eq!(r.rows[1][1], QueryValue::Text("b".into()));
        assert_eq!(r.rows[1][2], QueryValue::Null);

        let all = run(&db, "select name, blob from t where id = 1", 100).await.unwrap();
        assert!(!all.truncated);
        assert_eq!(all.rows, [vec![QueryValue::Text("a".into()), QueryValue::Text("<2 bytes>".into())]]);

        let err = run(&db, "delete from t", 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-037"), "{err}");
        let err = run(&db, "select * from nada", 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-037") && err.contains("nada"), "{err}");

        // `query_only` foi desligado antes de a conexão voltar ao pool.
        sqlx::raw_sql("INSERT INTO t (name) VALUES ('d')").execute(pool).await.unwrap();
        db.close().await;
    }

    #[tokio::test]
    async fn postgres_query_runs_read_only_through_a_cursor() {
        let Some(url) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
            eprintln!("PostgreSQL pulado: defina RORS_TEST_POSTGRES_URL para rodar");
            return;
        };
        let db = Db::connect_lazy(&DatabaseSection { url, ..Default::default() }, std::path::Path::new(".")).unwrap();

        let sql = "SELECT n, n::int4 AS i, n * 1.5::float8 AS f, n % 2 = 0 AS par, 'x' || n AS s, \
                   DATE '2026-12-08' AS d, NULL::text AS vazio, 1::numeric AS num \
                   FROM generate_series(1, 5) AS n ORDER BY n DESC";
        let r = run(&db, sql, 3).await.unwrap();
        assert_eq!(r.columns, ["n", "i", "f", "par", "s", "d", "vazio", "num"]);
        assert!(r.truncated);
        assert_eq!(r.rows.len(), 3);
        assert_eq!(
            r.rows[0],
            [
                QueryValue::Int(5),
                QueryValue::Int(5),
                QueryValue::Float(7.5),
                QueryValue::Bool(false),
                QueryValue::Text("x5".into()),
                QueryValue::Text("2026-12-08".into()),
                QueryValue::Null,
                QueryValue::Text("<NUMERIC>".into()),
            ]
        );

        // Um `WITH` que grava nem chega a rodar: o cursor não aceita escrita no `WITH` (e o
        // `WHERE false` garante que nada seria apagado mesmo sem a barreira).
        let write = "WITH d AS (DELETE FROM pg_catalog.pg_description WHERE false RETURNING 1) SELECT * FROM d";
        let err = run(&db, write, 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-037"), "{err}");
        // Uma função que grava é barrada pela transação somente leitura (e seria desfeita).
        let err = run(&db, "SELECT lo_create(0)", 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-037") && err.contains("read-only"), "{err}");
        db.close().await;
    }

    #[test]
    fn truncate_reports_extra_rows() {
        assert_eq!(truncate(vec![1, 2, 3], 2), (vec![1, 2], true));
        assert_eq!(truncate(vec![1, 2], 2), (vec![1, 2], false));
    }
}
