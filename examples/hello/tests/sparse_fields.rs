//! Campos esparsos aninhados de ponta a ponta (ADR 0199): `?fields=id,author.name` escolhe os
//! campos de um objeto aninhado e de cada objeto de uma lista aninhada.

use rors::prelude::*;
use rors::testing::TestApp;
use serde_json::{Value, json};

/// Um post com autor, etiquetas e revisor vazio, como um Resource com associações.
#[action(GET "/sparse/post", name = "sparse.post", skip_authz = "exemplo sem dados")]
pub async fn post(fields: Fields) -> Result<Sparse<Value>> {
    Ok(fields.select(json!({
        "id": 1,
        "title": "Oi",
        "author": { "id": 7, "name": "Ana", "email": "ana@exemplo.test" },
        "tags": [{ "slug": "a", "hits": 1 }, { "slug": "b", "hits": 2 }],
        "reviewer": null,
    })))
}

#[tokio::test]
async fn nested_paths_choose_the_fields_of_nested_objects_and_lists() {
    let app = TestApp::new(hello::app());
    let body: Value = app
        .get("/sparse/post?fields=id,author.name,tags.slug,reviewer.name")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(
        body,
        json!({ "id": 1, "author": { "name": "Ana" }, "tags": [{ "slug": "a" }, { "slug": "b" }], "reviewer": null })
    );

    // O e-mail do autor não sai a menos que seja pedido; o objeto inteiro, com `author`.
    let whole: Value = app.get("/sparse/post?fields=author").await.json();
    assert_eq!(whole["author"]["email"], "ana@exemplo.test");

    // Um campo que o aninhado não tem: 400 com o caminho e os nomes daquele nível.
    let res = app.get("/sparse/post?fields=author.senha").await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));
    let detail = res.json::<Value>()["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("`author.senha`") && detail.contains("email, id, name"), "{detail}");

    // Mais de 4 níveis ou um caminho malformado: 400 antes da action.
    app.get("/sparse/post?fields=a.b.c.d.e").await.assert_status(StatusCode::BAD_REQUEST);
    app.get("/sparse/post?fields=author.").await.assert_status(StatusCode::BAD_REQUEST);
}
