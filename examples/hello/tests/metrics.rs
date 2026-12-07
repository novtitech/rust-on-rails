//! Métricas Prometheus (ADR 0028): rota pelo modelo, acesso por token, `404` para os demais.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::TestApp;

const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";

async fn scrape(app: &TestApp, auth: Option<&str>) -> rors::testing::TestResponse {
    let mut req = Request::builder().uri("/metrics");
    if let Some(value) = auth {
        req = req.header(header::AUTHORIZATION, value);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn requests_are_measured_by_route_template() {
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    app.get("/products/1").await.assert_status(StatusCode::OK);
    app.get("/products/2").await.assert_status(StatusCode::OK);
    app.get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);

    let res = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK);
    let text = res.text();
    let labels = r#"http_request_method="GET",http_route="/products/{id}",http_response_status_code="200""#;
    assert!(text.contains(&format!("http_server_request_duration_seconds_count{{{labels}}} 2")), "{text}");
    assert!(!text.contains("/products/1"), "nunca o caminho real");
    assert!(!text.contains("nao-existe"), "rota inexistente sem o caminho");
    assert!(text.contains(r#"http_request_method="GET",http_response_status_code="404""#), "{text}");
    assert!(text.contains(r#"app="hello",env="test"} 1"#), "{text}");
}

#[tokio::test]
async fn metrics_are_hidden_without_access() {
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    // O `TestApp` não tem IP de conexão: sem token, nenhuma rede libera.
    scrape(&app, None).await.assert_status(StatusCode::NOT_FOUND);
    scrape(&app, Some("Bearer token-errado")).await.assert_status(StatusCode::NOT_FOUND);
    // Outros métodos também recebem `404`, não `405`: nada revela que o endpoint existe.
    let post = Request::builder()
        .method("POST")
        .uri("/metrics")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("requisição");
    app.request(post).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn metrics_can_be_turned_off() {
    let app = TestApp::new(hello::app().set("metrics.enabled", false).set("metrics.token", TOKEN));
    scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_short_token_fails_at_boot() {
    let err = hello::app().env("test").set("metrics.token", "curto").build().expect_err("boot");
    assert!(err.to_string().contains("metrics.token"), "{err}");
}
