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
