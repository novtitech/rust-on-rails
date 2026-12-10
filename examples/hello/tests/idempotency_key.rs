//! O extrator `IdempotencyKey` (ADR 0174): a action que o exige recusa a requisição sem a chave
//! com `428`, e a repetição com a mesma chave recebe a resposta guardada.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

const KEY: &str = "5d2c8e1a-9b47-4f3e-8a61-0c7d2e9f4b18";

async fn receipt(app: &TestApp, key: Option<&str>) -> TestResponse {
    let mut req = Request::post("/recibos");
    if let Some(key) = key {
        req = req.header("idempotency-key", key);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn an_action_that_requires_the_key_refuses_a_request_without_it() {
    let app = TestApp::new(hello::app());
    let res = receipt(&app, None).await;
    assert_eq!(res.status, StatusCode::PRECONDITION_REQUIRED, "{}", res.text());
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-008"));
    let res = receipt(&app, Some("curta")).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_action_receives_the_key_and_a_repetition_is_replayed() {
    let app = TestApp::new(hello::app());
    let first = receipt(&app, Some(KEY)).await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{}", first.text());
    assert_eq!(first.json::<Value>(), json!({ "chave": KEY }));
    assert_eq!(first.header("idempotent-replayed"), None);
    let again = receipt(&app, Some(KEY)).await;
    assert_eq!(again.status, StatusCode::ACCEPTED);
    assert_eq!(again.header("idempotent-replayed"), Some("true"));
}

#[tokio::test]
async fn without_the_middleware_the_action_still_gets_the_key() {
    let app = TestApp::new(hello::app().set("web.idempotency.enabled", false));
    let res = receipt(&app, Some(KEY)).await;
    assert_eq!(res.json::<Value>(), json!({ "chave": KEY }));
    assert_eq!(receipt(&app, None).await.problem_code().as_deref(), Some("RORS-WEB-008"));
}
