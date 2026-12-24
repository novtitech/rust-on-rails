//! Compressão gzip por `Accept-Encoding` (ADR 0388): só texto de tamanho conhecido acima de
//! 1 KiB, com `Vary: Accept-Encoding`, o `ETag` do corpo sem compressão e `web.compression =
//! false` para desligar.
#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::io::Read as _;

use rors::axum::body::Body;
use rors::axum::http::{Request, header};
use rors::prelude::*;
use rors::testing::{TestApp, TestResponse};

/// Um relatório em JSON de uns 5 KiB.
#[action(GET "/compression/report", name = "compression.report")]
pub async fn report() -> Json<Vec<String>> {
    Json((0..100).map(|i| format!("linha {i} do relatório de vendas")).collect())
}

#[action(GET "/compression/tiny", name = "compression.tiny")]
pub async fn tiny() -> &'static str {
    "pequeno demais para comprimir"
}

#[action(GET "/compression/image", name = "compression.image")]
pub async fn image() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], vec![0_u8; 4096])
}

/// O mesmo relatório, numa action que não quer gzip (ADR 0406).
#[action(GET "/compression/plain", name = "compression.plain", compress = false)]
pub async fn plain_report() -> Json<Vec<String>> {
    Json((0..100).map(|i| format!("linha {i} do relatório de vendas")).collect())
}

/// Um erro grande da mesma forma: a marca vale também nas respostas de erro da action.
#[action(GET "/compression/plain-error", name = "compression.plain_error", compress = false)]
pub async fn plain_error() -> Result<String> {
    Err(AppError::bad_request("x".repeat(4096)))
}

#[action(GET "/compression/raw", name = "compression.raw")]
pub async fn raw() -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-transform")], "texto ".repeat(500))
}

fn get(uri: &str, accept_encoding: &str) -> Request<Body> {
    Request::get(uri).header("accept-encoding", accept_encoding).body(Body::empty()).expect("requisição válida")
}

fn gunzip(response: &TestResponse) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&response.body[..]).read_to_end(&mut out).expect("corpo em gzip");
    out
}

fn varies_on_encoding(response: &TestResponse) -> bool {
    response
        .headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("accept-encoding")))
}

#[tokio::test]
async fn text_is_gzipped_when_the_client_accepts_and_keeps_the_same_etag() {
    let app = TestApp::new(hello::app());
    let plain = app.get("/compression/report").await.assert_status(StatusCode::OK);
    assert_eq!(plain.header("content-encoding"), None, "sem `Accept-Encoding`, sem gzip");
    assert!(varies_on_encoding(&plain), "a resposta comprimível declara o `Vary`");

    let gzipped = app.request(get("/compression/report", "br, gzip;q=0.8")).await.assert_status(StatusCode::OK);
    assert_eq!(gzipped.header("content-encoding"), Some("gzip"));
    assert!(varies_on_encoding(&gzipped));
    assert!(gzipped.body.len() < plain.body.len() / 2, "{} de {}", gzipped.body.len(), plain.body.len());
    assert_eq!(gunzip(&gzipped), plain.body.to_vec(), "o mesmo corpo, comprimido");
    assert_eq!(
        gzipped.header("content-length").map(str::to_owned),
        Some(gzipped.body.len().to_string()),
        "o tamanho é o do corpo comprimido"
    );

    // O `ETag` é o do corpo sem compressão: o `304` vale nas duas formas.
    let etag = plain.header("etag").expect("ETag").to_owned();
    assert_eq!(gzipped.header("etag"), Some(etag.as_str()));
    let cached = Request::get("/compression/report")
        .header("accept-encoding", "gzip")
        .header("if-none-match", &etag)
        .body(Body::empty())
        .expect("requisição válida");
    let cached = app.request(cached).await.assert_status(StatusCode::NOT_MODIFIED);
    assert_eq!(cached.header("content-encoding"), None, "o `304` não tem corpo");
    assert!(cached.body.is_empty());

    // `gzip;q=0` recusa; `*` aceita.
    let refused = app.request(get("/compression/report", "gzip;q=0")).await;
    assert_eq!(refused.header("content-encoding"), None);
    let any = app.request(get("/compression/report", "*")).await;
    assert_eq!(any.header("content-encoding"), Some("gzip"));
}

#[tokio::test]
async fn small_binary_no_transform_and_head_responses_pass_untouched() {
    let app = TestApp::new(hello::app());
    for uri in ["/compression/tiny", "/compression/image", "/compression/raw"] {
        let response = app.request(get(uri, "gzip")).await.assert_status(StatusCode::OK);
        assert_eq!(response.header("content-encoding"), None, "{uri}");
        assert!(!varies_on_encoding(&response), "{uri}: não elegível, sem `Vary`");
    }
    let head = Request::head("/compression/report")
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .expect("requisição válida");
    let head = app.request(head).await.assert_status(StatusCode::OK);
    assert_eq!(head.header("content-encoding"), None, "`HEAD` sem gzip");
}

#[tokio::test]
async fn compression_can_be_turned_off() {
    let app = TestApp::new(hello::app().set("web.compression", false));
    let response = app.request(get("/compression/report", "gzip")).await.assert_status(StatusCode::OK);
    assert_eq!(response.header("content-encoding"), None);
    assert!(!varies_on_encoding(&response));
}

#[tokio::test]
async fn an_action_with_compress_false_is_never_gzipped() {
    let app = TestApp::new(hello::app());
    let compressed = app.request(get("/compression/report", "gzip")).await.assert_status(StatusCode::OK);
    assert_eq!(compressed.header("content-encoding"), Some("gzip"), "a mesma resposta sem a marca é comprimida");

    let plain = app.request(get("/compression/plain", "gzip")).await.assert_status(StatusCode::OK);
    assert_eq!(plain.header("content-encoding"), None);
    assert!(!varies_on_encoding(&plain), "sem compressão possível, sem `Vary`");
    let lines: Vec<String> = plain.json();
    assert_eq!(lines.len(), 100);

    let error = app.request(get("/compression/plain-error", "gzip")).await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(error.header("content-encoding"), None);
}
