//! Prazo por action (ADR 0140): `#[action(.., timeout = "…")]` troca o `web.timeout` só na rota
//! da action, para mais ou para menos.

use std::time::Duration;

use rors::axum::http::StatusCode;
use rors::prelude::*;
use rors::testing::TestApp;

/// Um relatório lento: precisa de mais que o `web.timeout` do teste.
#[action(GET "/relatorio-lento", name = "test.slow_report", timeout = "5s")]
pub async fn slow_report() -> Json<&'static str> {
    tokio::time::sleep(Duration::from_millis(300)).await;
    Json("pronto")
}

/// Uma action com prazo menor que o global.
#[action(GET "/busca-rapida", name = "test.quick_search", timeout = "50ms")]
pub async fn quick_search() -> Json<&'static str> {
    tokio::time::sleep(Duration::from_millis(300)).await;
    Json("tarde demais")
}

/// Sem `timeout`: vale o `web.timeout`.
#[action(GET "/sem-prazo-proprio", name = "test.default_timeout")]
pub async fn default_timeout() -> Json<&'static str> {
    tokio::time::sleep(Duration::from_millis(300)).await;
    Json("tarde demais")
}

#[tokio::test]
async fn an_action_timeout_replaces_web_timeout_only_on_its_route() {
    let app = TestApp::new(hello::app().set("web.timeout", "100ms"));
    let res = app.get("/relatorio-lento").await.assert_status(StatusCode::OK);
    assert!(res.text().contains("pronto"), "o prazo da action vence o global: {}", res.text());

    let res = app.get("/busca-rapida").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.text().contains("50ms"), "o prazo menor também vale: {}", res.text());

    let res = app.get("/sem-prazo-proprio").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.text().contains("100ms"), "{}", res.text());

    let routes = app.app().routes().infos();
    let slow = routes.iter().find(|r| r.name == "test.slow_report").expect("rota registrada");
    assert_eq!(slow.timeout_ms, Some(5_000));
}
