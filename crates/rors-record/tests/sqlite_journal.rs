//! Modo do journal do SQLite em arquivo (ADR 0473): `database.sqlite_journal_mode`.

#![expect(clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors_core::config::{DatabaseSection, SqliteJournalMode};
use rors_record::Db;

fn db(dir: &tempfile::TempDir, mode: SqliteJournalMode) -> Db {
    let section =
        DatabaseSection { url: "sqlite://db/app.sqlite3".into(), sqlite_journal_mode: mode, ..Default::default() };
    Db::connect_lazy(&section, dir.path()).unwrap()
}

async fn journal_mode(db: &Db) -> String {
    sqlx::query_scalar("PRAGMA journal_mode").fetch_one(db.as_sqlite().unwrap()).await.unwrap()
}

#[tokio::test]
async fn file_databases_use_wal_by_default_and_delete_when_configured() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(journal_mode(&db(&dir, SqliteJournalMode::default())).await, "wal");
    let other = tempfile::tempdir().unwrap();
    assert_eq!(journal_mode(&db(&other, SqliteJournalMode::Delete)).await, "delete");
}

/// Uma conexão que leu o schema antes de uma tabela nova existir enxerga a tabela mesmo com
/// outra conexão no meio de uma escrita. No journal de reversão, ela não conseguia conferir o
/// schema e respondia `no such table`.
#[tokio::test]
async fn a_connection_from_before_a_new_table_sees_it_while_another_writes() {
    let dir = tempfile::tempdir().unwrap();
    let db = db(&dir, SqliteJournalMode::default());
    let pool = db.as_sqlite().unwrap();

    let mut old = pool.acquire().await.unwrap();
    let _: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master").fetch_one(&mut *old).await.unwrap();

    let mut migrator = pool.acquire().await.unwrap();
    sqlx::raw_sql("CREATE TABLE products (name TEXT NOT NULL)").execute(&mut *migrator).await.unwrap();

    let mut writer = pool.acquire().await.unwrap();
    sqlx::raw_sql("BEGIN EXCLUSIVE").execute(&mut *writer).await.unwrap();
    sqlx::raw_sql("PRAGMA busy_timeout = 20").execute(&mut *old).await.unwrap();

    let found: i64 = sqlx::query_scalar("SELECT count(*) FROM products").fetch_one(&mut *old).await.unwrap();
    assert_eq!(found, 0);
    sqlx::raw_sql("ROLLBACK").execute(&mut *writer).await.unwrap();
}
