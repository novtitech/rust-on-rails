//! Readiness (ADR 0029): banco acessível e migrations aplicadas; detalhes só no log.

use std::time::Duration;

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

#[tokio::test]
async fn ready_only_after_the_migrations_are_applied() {
    let app = TestApp::new(hello::app());
    let res = app.get("/ready").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = res.json();
    assert_eq!(
        body,
        json!({"status": "not_ready", "checks": [
            {"name": "database", "status": "ok"},
            {"name": "migrations", "status": "pending"},
        ]})
    );

    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    // O resultado anterior vale por 1 s.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let body: Value = app.get("/ready").await.assert_status(StatusCode::OK).json();
    assert_eq!(body["status"], "ready");
    // O liveness não depende do banco.
    app.get("/up").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn the_ready_path_is_configurable_and_reserved() {
    let app = TestApp::new(hello::app().set("web.ready_path", "/_prontidao"));
    app.get("/_prontidao").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let err = hello::app().env("test").set("web.ready_path", "/up").build().expect_err("boot");
    assert!(err.to_string().contains("web.ready_path"), "{err}");
}
