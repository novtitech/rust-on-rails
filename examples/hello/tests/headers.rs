//! O extrator `Headers` (ADR 0184): os cabeçalhos da requisição como texto, com todos os
//! valores repetidos na ordem de chegada; um valor fora do ASCII visível conta como ausente.

use rors::axum::body::Body;
use rors::axum::http::{HeaderValue, Request, StatusCode};
use rors::testing::TestApp;
use serde_json::{Value, json};

#[tokio::test]
async fn the_action_reads_headers_as_text() {
    let app = TestApp::new(hello::app());
    let req = Request::get("/cabecalhos")
        .header("user-agent", "teste/1.0")
        .header("x-tag", "a")
        .header("x-tag", "b")
        .header("authorization", "Bearer ficticio")
        .body(Body::empty())
        .expect("requisição");
    let res = app.request(req).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>(), json!({ "user_agent": "teste/1.0", "tags": ["a", "b"], "authorization": true }));
}

#[tokio::test]
async fn a_value_that_is_not_text_counts_as_missing() {
    let app = TestApp::new(hello::app());
    let req = Request::get("/cabecalhos")
        .header("user-agent", HeaderValue::from_bytes(b"caf\xc3\xa9").expect("valor"))
        .body(Body::empty())
        .expect("requisição");
    let res = app.request(req).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>(), json!({ "user_agent": null, "tags": [], "authorization": false }));
}
