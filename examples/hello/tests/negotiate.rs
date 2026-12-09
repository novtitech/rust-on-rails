//! `Accept` e `Negotiate` (ADR 0182): a mesma rota responde HTML ou JSON conforme o `Accept`,
//! sempre com `Vary: Accept`, e `406` quando o cliente não aceita nenhum dos dois.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::{TestApp, TestResponse};
use serde_json::Value;

async fn about(app: &TestApp, accept: Option<&str>) -> TestResponse {
    let mut req = Request::get("/sobre");
    if let Some(accept) = accept {
        req = req.header("accept", accept);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn the_browser_gets_html_and_an_api_client_gets_json() {
    let app = TestApp::new(hello::app());
    let html = about(&app, Some("text/html,application/xhtml+xml,*/*;q=0.8")).await;
    assert_eq!(html.status, StatusCode::OK);
    assert!(
        html.header("content-type").is_some_and(|c| c.starts_with("text/html")),
        "{:?}",
        html.header("content-type")
    );
    assert!(html.text().starts_with("<h1>"), "{}", html.text());
    assert_eq!(html.header("vary").map(str::to_ascii_lowercase).as_deref(), Some("accept"));

    let json = about(&app, Some("application/json")).await;
    assert_eq!(json.header("content-type"), Some("application/json"));
    assert!(json.json::<Value>().get("loja").is_some_and(Value::is_string));
    assert_eq!(json.header("vary").map(str::to_ascii_lowercase).as_deref(), Some("accept"));

    assert!(about(&app, None).await.text().starts_with("<h1>"), "sem `Accept`, HTML");
}

#[tokio::test]
async fn a_client_that_accepts_neither_gets_a_406() {
    let app = TestApp::new(hello::app());
    let res = about(&app, Some("image/png")).await;
    assert_eq!(res.status, StatusCode::NOT_ACCEPTABLE);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-406"));
}
