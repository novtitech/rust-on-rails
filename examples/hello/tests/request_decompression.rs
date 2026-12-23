//! Corpo da requisição em gzip (`web.request_decompression`, ADR 0408): descomprimido antes da
//! action, até o limite de corpo da rota; outra codificação é `415` e um gzip corrompido, `400`.
#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::io::Write as _;

use rors::axum::body::{Body, Bytes};
use rors::axum::http::{Request, header};
use rors::prelude::*;
use rors::testing::TestApp;

/// Devolve o corpo que a action recebeu, como veio a ela.
#[action(POST "/decompression/echo", name = "decompression.echo", skip_authz = "eco de teste", body_limit = "1KiB")]
pub async fn echo(body: Bytes) -> Vec<u8> {
    body.to_vec()
}

/// Só esta action descomprime com a chave desligada (ADR 0409).
#[action(
    POST "/decompression/bulk",
    name = "decompression.bulk",
    skip_authz = "eco de teste",
    body_limit = "1KiB",
    decompress = true
)]
pub async fn bulk(body: Bytes) -> Vec<u8> {
    body.to_vec()
}

/// Esta action recebe o corpo como veio, mesmo com a chave ligada (ADR 0409).
#[action(POST "/decompression/raw", name = "decompression.raw", skip_authz = "eco de teste", decompress = false)]
pub async fn raw(body: Bytes) -> Vec<u8> {
    body.to_vec()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).expect("comprime");
    encoder.finish().expect("comprime")
}

fn post(encoding: Option<&str>, body: Vec<u8>) -> Request<Body> {
    post_to("/decompression/echo", encoding, body)
}

fn post_to(path: &str, encoding: Option<&str>, body: Vec<u8>) -> Request<Body> {
    let mut req = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    if let Some(encoding) = encoding {
        req = req.header(header::CONTENT_ENCODING, encoding);
    }
    req.body(Body::from(body)).expect("requisição válida")
}

fn on() -> TestApp {
    TestApp::new(hello::app().set("web.request_decompression", true))
}

#[tokio::test]
async fn a_gzip_body_reaches_the_action_already_decompressed() {
    let app = on();
    let json = br#"{"nome":"Ana","itens":[1,2,3]}"#.to_vec();
    let echoed = app.request(post(Some("gzip"), gzip(&json))).await.assert_status(StatusCode::OK);
    assert_eq!(echoed.body.to_vec(), json);
    // Sem `Content-Encoding`, ou só `identity`, o corpo passa como veio.
    let plain = app.request(post(Some("identity"), json.clone())).await.assert_status(StatusCode::OK);
    assert_eq!(plain.body.to_vec(), json);
    assert_eq!(app.request(post(None, json.clone())).await.assert_status(StatusCode::OK).body.to_vec(), json);
}

#[tokio::test]
async fn the_route_body_limit_counts_the_decompressed_size() {
    let app = on();
    // Uns 40 bytes em gzip que viram 4 KiB: acima do `body_limit = "1KiB"` da action.
    let bomb = gzip(&[b'a'; 4096]);
    assert!(bomb.len() < 1024, "o gzip cabe no limite: {}", bomb.len());
    let refused = app.request(post(Some("gzip"), bomb)).await.assert_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(refused.problem_code().as_deref(), Some("RORS-WEB-413"));
    // Exatamente no limite, passa.
    let fits = app.request(post(Some("gzip"), gzip(&[b'a'; 1024]))).await.assert_status(StatusCode::OK);
    assert_eq!(fits.body.len(), 1024);
}

#[tokio::test]
async fn other_encodings_and_a_broken_gzip_are_refused() {
    let app = on();
    for encoding in ["br", "deflate", "gzip, gzip"] {
        let refused = app.request(post(Some(encoding), b"{}".to_vec())).await;
        assert_eq!(refused.status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{encoding}");
        assert_eq!(refused.problem_code().as_deref(), Some("RORS-WEB-415"), "{encoding}");
    }
    let broken = app.request(post(Some("gzip"), b"isto nao e gzip".to_vec())).await;
    assert_eq!(broken.status, StatusCode::BAD_REQUEST);
    assert_eq!(broken.problem_code().as_deref(), Some("RORS-WEB-400"));
}

#[tokio::test]
async fn without_the_key_the_body_reaches_the_action_as_it_came() {
    let app = TestApp::new(hello::app());
    let packed = gzip(br#"{"nome":"Ana"}"#);
    let echoed = app.request(post(Some("gzip"), packed.clone())).await.assert_status(StatusCode::OK);
    assert_eq!(echoed.body.to_vec(), packed, "desligada por padrão: o corpo comprimido chega à action");
    let other = app.request(post(Some("br"), b"{}".to_vec())).await.assert_status(StatusCode::OK);
    assert_eq!(other.body.to_vec(), b"{}");
}

#[tokio::test]
async fn an_action_can_turn_decompression_on_or_off_for_itself() {
    let packed = gzip(br#"{"lote":[1,2,3]}"#);
    // Chave desligada: só a action com `decompress = true` descomprime, com o limite dela.
    let app = TestApp::new(hello::app());
    let bulk = app.request(post_to("/decompression/bulk", Some("gzip"), packed.clone())).await;
    assert_eq!(bulk.assert_status(StatusCode::OK).body.to_vec(), br#"{"lote":[1,2,3]}"#);
    let bomb = app.request(post_to("/decompression/bulk", Some("gzip"), gzip(&[b'a'; 4096]))).await;
    assert_eq!(bomb.assert_status(StatusCode::PAYLOAD_TOO_LARGE).problem_code().as_deref(), Some("RORS-WEB-413"));
    let echo = app.request(post(Some("gzip"), packed.clone())).await.assert_status(StatusCode::OK);
    assert_eq!(echo.body.to_vec(), packed, "as outras seguem a chave");

    // Chave ligada: a action com `decompress = false` recebe o corpo como veio.
    let app = on();
    let raw = app.request(post_to("/decompression/raw", Some("gzip"), packed.clone())).await;
    assert_eq!(raw.assert_status(StatusCode::OK).body.to_vec(), packed);
    let echo = app.request(post(Some("gzip"), packed)).await.assert_status(StatusCode::OK);
    assert_eq!(echo.body.to_vec(), br#"{"lote":[1,2,3]}"#);
}
