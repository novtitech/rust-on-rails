//! Réplica de leitura (ADR 0157): `database.reader_url` e `db.reader()`.

#![expect(clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors_core::config::DatabaseSection;
use rors_record::{Db, DbError};

/// Cria a tabela `marks` no banco e grava `who` nela.
async fn mark(db: &Db, who: &str) {
    let pool = db.as_sqlite().unwrap();
    sqlx::query("CREATE TABLE marks (who TEXT NOT NULL)").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO marks (who) VALUES (?)").bind(who).execute(pool).await.unwrap();
}

async fn who(db: &Db) -> String {
    sqlx::query_scalar("SELECT who FROM marks").fetch_one(db.as_sqlite().unwrap()).await.unwrap()
}

#[tokio::test]
async fn reads_go_to_the_replica_when_one_is_configured() {
    let dir = tempfile::tempdir().unwrap();
    let section = DatabaseSection {
        url: "sqlite://db/primary.sqlite3".into(),
        reader_url: "sqlite://db/replica.sqlite3".into(),
        ..Default::default()
    };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    assert!(db.has_reader());
    mark(&db, "primário").await;
    mark(db.reader(), "réplica").await;

    assert_eq!(who(&db).await, "primário");
    assert_eq!(who(db.reader()).await, "réplica");
    assert!(db.reader().masked_url().contains("replica"), "{db:?}");
    db.ping().await.unwrap();
    db.close().await;
}

#[tokio::test]
async fn without_a_replica_the_reader_is_the_primary() {
    let dir = tempfile::tempdir().unwrap();
    let section = DatabaseSection { url: "sqlite://db/app.sqlite3".into(), ..Default::default() };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    assert!(!db.has_reader());
    assert!(std::ptr::eq(db.reader(), &db));
    mark(&db, "primário").await;
    assert_eq!(who(db.reader()).await, "primário");
}

#[tokio::test]
async fn a_replica_of_another_database_is_refused() {
    let section = DatabaseSection {
        url: "sqlite://db/app.sqlite3".into(),
        reader_url: "postgres://app:s3nh4@replica.interno/loja".into(),
        ..Default::default()
    };
    let err = Db::connect_lazy(&section, std::path::Path::new(".")).unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, DbError::Url(_)), "{err:?}");
    assert!(text.contains("[RORS-DB-001]") && text.contains("database.reader_url"), "{text}");
    assert!(!text.contains("s3nh4"), "a senha da réplica não aparece: {text}");
}

#[tokio::test]
async fn ping_fails_when_the_replica_cannot_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("not-a-file")).unwrap();
    let section = DatabaseSection {
        url: "sqlite://db/app.sqlite3".into(),
        reader_url: "sqlite://not-a-file".into(),
        ..Default::default()
    };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    let err = db.ping().await.unwrap_err().to_string();
    assert!(err.contains("not-a-file"), "{err}");
}

/// *Sticky reads* (ADR 0207): no escopo de uma escrita, o `reader()` é o primário.
#[tokio::test]
async fn inside_a_primary_scope_the_reader_is_the_primary() {
    let dir = tempfile::tempdir().unwrap();
    let section = DatabaseSection {
        url: "sqlite://db/primary.sqlite3".into(),
        reader_url: "sqlite://db/replica.sqlite3".into(),
        ..Default::default()
    };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    mark(&db, "primário").await;
    mark(db.reader(), "réplica").await;
    let inside = rors_core::read_routing::on_primary(async { who(db.reader()).await }).await;
    assert_eq!(inside, "primário");
    assert_eq!(who(db.reader()).await, "réplica", "fora do escopo, a réplica de novo");
    db.close().await;
}
