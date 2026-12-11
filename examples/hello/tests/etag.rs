//! `ETag` automático (ADR 0163): `200` de `GET` com `ETag`, `304` sem corpo quando o
//! `If-None-Match` traz a mesma etiqueta, e `web.etag = false` desliga.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::TestApp;

fn get(uri: &str, if_none_match: &str) -> Request<Body> {
    Request::get(uri).header("if-none-match", if_none_match).body(Body::empty()).expect("requisição válida")
}

#[tokio::test]
async fn get_responses_carry_an_etag_and_a_matching_if_none_match_gets_304() {
    let app = TestApp::new(hello::app());
    let first = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    let etag = first.header("etag").expect("ETag na resposta").to_owned();
    assert!(etag.starts_with('"') && etag.ends_with('"'), "etiqueta forte: {etag}");
    assert_eq!(app.get("/ola/Ana").await.header("etag"), Some(etag.as_str()), "o mesmo corpo, a mesma etiqueta");
    assert_ne!(app.get("/ola/Bia").await.header("etag"), Some(etag.as_str()), "outro corpo, outra etiqueta");

    let cached = app.request(get("/ola/Ana", &etag)).await.assert_status(StatusCode::NOT_MODIFIED);
    assert!(cached.text().is_empty(), "304 sem corpo");
    assert_eq!(cached.header("etag"), Some(etag.as_str()));
    assert!(matches!(cached.header("content-length"), None | Some("0")), "o tamanho do 200 não vai no 304");
    assert!(cached.header("x-request-id").is_some(), "os demais cabeçalhos continuam");

    // Comparação fraca, lista e `*`; outra etiqueta recebe o corpo inteiro.
    app.request(get("/ola/Ana", &format!("W/{etag}"))).await.assert_status(StatusCode::NOT_MODIFIED);
    app.request(get("/ola/Ana", &format!("\"outra\", {etag}"))).await.assert_status(StatusCode::NOT_MODIFIED);
    app.request(get("/ola/Ana", "*")).await.assert_status(StatusCode::NOT_MODIFIED);
    let changed = app.request(get("/ola/Ana", "\"outra\"")).await.assert_status(StatusCode::OK);
    assert_eq!(changed.text(), first.text());
}

#[tokio::test]
async fn only_successful_gets_are_tagged() {
    let app = TestApp::new(hello::app());
    // A página HTML do Bridge sai com `Cache-Control: no-store` (o nonce da CSP muda a cada vez).
    let page = app.get("/").await.assert_status(StatusCode::OK);
    assert_eq!(page.header("cache-control"), Some("no-store"));
    assert_eq!(page.header("etag"), None);
    let missing = app.get("/rota-que-nao-existe").await;
    assert_ne!(missing.status, StatusCode::OK);
    assert_eq!(missing.header("etag"), None, "erros não recebem ETag");
    let refused = app.delete("/").await;
    assert_eq!(refused.header("etag"), None, "só GET: {}", refused.status);
}

#[tokio::test]
async fn etag_can_be_turned_off() {
    let app = TestApp::new(hello::app().set("web.etag", false));
    let response = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(response.header("etag"), None);
    app.request(get("/ola/Ana", "*")).await.assert_status(StatusCode::OK);
}
