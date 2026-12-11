//! A resposta `Download` (ADR 0177): `200` com o arquivo, `Content-Disposition: attachment`
//! com o nome limpo e `Cache-Control: no-store`.

use rors::axum::http::StatusCode;
use rors::testing::TestApp;

#[tokio::test]
async fn the_file_is_sent_as_an_attachment_with_safe_defaults() {
    let app = TestApp::new(hello::app());
    let res = app.get("/notas/compras.txt").await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.text(), "Nota: compras.txt\n");
    assert_eq!(res.header("content-disposition"), Some("attachment; filename=\"compras.txt\""));
    assert_eq!(res.header("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!(res.header("cache-control"), Some("no-store"));
    assert_eq!(res.header("etag"), None, "`no-store` fica sem `ETag`");
}

#[tokio::test]
async fn a_hostile_name_is_cleaned() {
    let app = TestApp::new(hello::app());
    // `%2F` chega como `/` no parâmetro, e `%22` como aspas: só o nome final vale, sem aspas.
    let res = app.get("/notas/..%2F..%2Fsegredo%22%3B%20x.txt").await;
    assert_eq!(
        res.header("content-disposition"),
        Some("attachment; filename=\"segredo_; x.txt\"; filename*=UTF-8''segredo%22%3B%20x.txt")
    );
    let res = app.get("/notas/relat%C3%B3rio.txt").await;
    assert_eq!(
        res.header("content-disposition"),
        Some("attachment; filename=\"relat_rio.txt\"; filename*=UTF-8''relat%C3%B3rio.txt")
    );
}

/// `Download::file` (ADR 0206): o arquivo do disco, lido em blocos, com `Content-Length` e os
/// mesmos cabeçalhos do `Download::new`.
#[tokio::test]
async fn a_file_from_disk_is_streamed_with_its_length() {
    let app = TestApp::new(hello::app());
    let res = app.get("/arquivos/rors.toml").await;
    assert_eq!(res.status, StatusCode::OK);
    let expected = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/rors.toml")).expect("rors.toml");
    assert_eq!(res.text(), expected);
    assert_eq!(res.header("content-length"), Some(expected.len().to_string().as_str()));
    assert_eq!(res.header("content-disposition"), Some("attachment; filename=\"rors.toml\""));
    assert_eq!(res.header("content-type"), Some("application/octet-stream"));
    assert_eq!(res.header("cache-control"), Some("no-store"));
    // ADR 0342: a data do arquivo vai no `Last-Modified`, mas com `no-store` não há `304`.
    let modified = res.header("last-modified").expect("Last-Modified da data do arquivo").to_owned();
    assert_eq!(Some(modified), file_date("rors.toml"));
    let res = since(&app, "/arquivos/rors.toml", &file_date("rors.toml").unwrap()).await;
    assert_eq!(res.status, StatusCode::OK, "`no-store`: a resposta segue inteira");
}

/// `GET uri` com `If-Modified-Since: date`.
#[expect(clippy::expect_used, reason = "auxiliar de teste: falhar cedo é a asserção")]
async fn since(app: &TestApp, uri: &str, date: &str) -> rors::testing::TestResponse {
    let req = rors::axum::http::Request::get(uri)
        .header("if-modified-since", date)
        .body(rors::axum::body::Body::empty())
        .expect("requisição");
    app.request(req).await
}

/// A data de modificação de um arquivo do `hello`, como data HTTP.
fn file_date(name: &str) -> Option<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    rors::LastModified::from_system_time(modified).map(|m| m.to_string())
}

/// `Download::revalidate` (ADR 0342): `private, no-cache` no lugar de `no-store`, e o
/// `If-Modified-Since` com a data do arquivo dá `304` sem corpo.
#[tokio::test]
async fn a_revalidated_file_answers_304_while_it_does_not_change() {
    let app = TestApp::new(hello::app());
    let res = app.get("/arquivos/Cargo.toml").await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.header("cache-control"), Some("private, no-cache"));
    let modified = file_date("Cargo.toml").expect("data do Cargo.toml");
    assert_eq!(res.header("last-modified"), Some(modified.as_str()));
    assert_eq!(res.header("content-disposition"), Some("attachment; filename=\"Cargo.toml\""));

    let res = since(&app, "/arquivos/Cargo.toml", &modified).await;
    assert_eq!(res.status, StatusCode::NOT_MODIFIED);
    assert_eq!(res.text(), "");
    assert_eq!(res.header("last-modified"), Some(modified.as_str()));

    // Uma data anterior à do arquivo: ele mudou depois, a resposta vem inteira.
    let res = since(&app, "/arquivos/Cargo.toml", "Thu, 01 Jan 1970 00:00:00 GMT").await;
    assert_eq!(res.status, StatusCode::OK);
    assert!(res.text().contains("[package]"));
}
