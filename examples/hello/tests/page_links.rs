//! `PageLinks` (ADR 0178): a página por cursor leva o endereço da seguinte em `Link`, com a
//! query preservada; a última página não leva. Fora da primeira, `rel="first"` aponta para a
//! mesma query sem o `cursor` (ADR 0305).

use rors::axum::http::StatusCode;
use rors::testing::TestApp;
use serde_json::{Value, json};

#[tokio::test]
async fn each_page_links_to_the_next_until_the_last() {
    let app = TestApp::new(hello::app());
    let first = app.get("/numeros?limit=4").await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.json::<Value>()["items"], json!([1, 2, 3, 4]));
    assert_eq!(first.header("link"), Some("</numeros?limit=4&cursor=4>; rel=\"next\""));

    let second = app.get("/numeros?limit=4&cursor=4").await;
    assert_eq!(second.json::<Value>()["items"], json!([5, 6, 7, 8]));
    assert_eq!(
        second.header("link"),
        Some("</numeros?limit=4>; rel=\"first\", </numeros?limit=4&cursor=8>; rel=\"next\""),
        "troca o cursor e aponta para a primeira"
    );

    let last = app.get("/numeros?cursor=8&limit=4").await;
    assert_eq!(last.json::<Value>()["items"], json!([9, 10]));
    assert_eq!(last.header("link"), Some("</numeros?limit=4>; rel=\"first\""), "a última página não tem `next`");

    // Sem outra query, o `first` é o caminho sozinho.
    assert_eq!(app.get("/numeros?cursor=8").await.header("link"), Some("</numeros>; rel=\"first\""));
}
