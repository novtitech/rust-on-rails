//! Contrato da camada de dados (M2.1): `.database()`, `ctx.db()`, `#[migration]` e o boot.

use rors::axum::http::StatusCode;
use rors::record::{CtxDbExt as _, DatabaseAdmin, MigrationState};
use rors::testing::TestApp;
use serde_json::{Value, json};

#[tokio::test]
async fn migrations_declared_with_the_macro_are_discovered_and_applied() {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");

    let before = admin.status().await.unwrap();
    let ids: Vec<_> = before.iter().map(|m| (m.version, m.name.as_str())).collect();
    assert_eq!(
        ids,
        [
            (20261205120000, "create_products"),
            (20261205130000, "create_categories"),
            (20261205140000, "add_parent_to_categories"),
            (20261207120000, "create_rors_sessions"),
            (20261207130000, "create_rors_jobs"),
            (20261207140000, "create_audit_entries"),
            (20261208090000, "add_job_uniqueness"),
            (20261208100000, "create_rors_job_schedules"),
            (20261208110000, "add_job_priority"),
            (20261209120000, "create_rors_idempotency"),
            (20261211120000, "create_rors_audits"),
            (20261212090000, "add_job_tenant"),
            (20261224120000, "create_rors_cache"),
        ]
    );
    assert!(before.iter().all(|m| m.state == MigrationState::Pending));

    let applied = admin.migrate().await.unwrap();
    assert_eq!(applied.len(), 13);
    assert!(admin.status().await.unwrap().iter().all(|m| m.state == MigrationState::Applied));

    // a tabela existe e aceita linhas
    let pool = app.ctx().db();
    let pool = pool.as_sqlite().unwrap();
    rors::record::sqlx::query("INSERT INTO products (name, slug) VALUES ('Café', 'cafe')").execute(pool).await.unwrap();

    let undone = admin.rollback(13).await.unwrap();
    assert_eq!(undone.len(), 13);
    assert!(admin.status().await.unwrap().iter().all(|m| m.state == MigrationState::Pending));
}

#[tokio::test]
async fn actions_reach_the_database_through_ctx() {
    let res = TestApp::new(hello::app()).get("/health/db").await.assert_status(StatusCode::OK);
    assert_eq!(res.json::<Value>(), json!({ "database": "sqlite", "status": "ok" }));
}

#[tokio::test]
async fn boot_fails_without_a_database_url() {
    let err = hello::app().env("test").set("database.url", "").build().unwrap_err().to_string();
    assert!(err.contains("[RORS-DB-001]") && err.contains("RORS__DATABASE__URL"), "{err}");
}

/// Em produção, o mailer só sobe com SMTP (o transporte conecta só ao enviar).
const PRODUCTION_MAILER: [(&str, &str); 2] =
    [("RORS__MAILER__DELIVERY", "smtp"), ("RORS__MAILER__SMTP__HOST", "smtp.exemplo.invalid")];

#[tokio::test]
async fn production_requires_the_url_from_the_environment() {
    let err = hello::app().env("production").env_vars(Vec::<(String, String)>::new()).build().unwrap_err();
    assert!(err.to_string().contains("[RORS-DB-001]"), "{err}");

    let ok = hello::app()
        .env("production")
        .env_vars([("RORS__DATABASE__URL", "sqlite::memory:")].into_iter().chain(PRODUCTION_MAILER))
        .build()
        .expect("com a URL no ambiente, a aplicação sobe");
    assert_eq!(ok.ctx().db().dialect().as_str(), "sqlite");
}

#[tokio::test]
async fn remote_postgres_outside_development_requires_verified_tls() {
    let build = |url: &str, extra: Option<(&str, &str)>| {
        let mut vars = vec![("RORS__DATABASE__URL".to_owned(), url.to_owned())];
        vars.extend(PRODUCTION_MAILER.map(|(k, v)| (k.to_owned(), v.to_owned())));
        vars.extend(extra.map(|(k, v)| (k.to_owned(), v.to_owned())));
        hello::app().env("production").env_vars(vars).build()
    };

    let err = build("postgres://app:s3nh4@db.interno/loja", None).unwrap_err().to_string();
    assert!(err.contains("[RORS-DB-011]") && err.contains("verify-full") && !err.contains("s3nh4"), "{err}");
    let err = build("postgres://app:s3nh4@db.interno/loja?sslmode=require", None).unwrap_err().to_string();
    assert!(err.contains("[RORS-DB-011]"), "{err}");

    // TLS verificado, banco local ou risco aceito explicitamente: sobe (o pool é preguiçoso)
    build("postgres://app:s3nh4@db.interno/loja?sslmode=verify-full", None).expect("TLS verificado");
    build("postgres://app:s3nh4@localhost/loja", None).expect("banco local");
    build("postgres://app:s3nh4@db.interno/loja", Some(("RORS__DATABASE__ALLOW_INSECURE_TLS", "true")))
        .expect("opt-in explícito");
    // A réplica de leitura (ADR 0157) passa pela mesma exigência.
    let primary = "postgres://app:s3nh4@db.interno/loja?sslmode=verify-full";
    let err = build(primary, Some(("RORS__DATABASE__READER_URL", "postgres://app:s3nh4@replica.interno/loja")))
        .unwrap_err()
        .to_string();
    assert!(err.contains("[RORS-DB-011]") && err.contains("replica.interno") && !err.contains("s3nh4"), "{err}");
    build(
        primary,
        Some(("RORS__DATABASE__READER_URL", "postgres://app:s3nh4@replica.interno/loja?sslmode=verify-full")),
    )
    .expect("réplica com TLS verificado");
}

#[tokio::test]
async fn boot_hooks_run_in_order_and_their_errors_stop_the_boot() {
    struct First;
    let app = hello::app()
        .on_boot(|_, services| {
            services.insert(std::sync::Arc::new(First));
            Ok::<(), std::convert::Infallible>(())
        })
        .on_boot(|_, services| if services.contains::<First>() { Ok(()) } else { Err("ordem errada") })
        .env("test")
        .build();
    assert!(app.is_ok(), "{:?}", app.err());

    let err = hello::app().on_boot(|_, _| Err("[APP-001] serviço X indisponível")).env("test").build().unwrap_err();
    assert!(matches!(err, rors::BootError::Hook(_)));
    assert_eq!(err.to_string(), "[APP-001] serviço X indisponível");
}

#[tokio::test]
async fn unsupported_database_is_a_boot_error_without_leaking_the_password() {
    let err =
        hello::app().env("test").set("database.url", "mysql://app:s3nh4@db/loja").build().unwrap_err().to_string();
    assert!(err.contains("[RORS-DB-002]"), "{err}");
    assert!(!err.contains("s3nh4"), "{err}");
}
