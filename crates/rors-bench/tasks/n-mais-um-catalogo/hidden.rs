//! Testes ocultos do RoRs-Bench: `GET /catalog` sem N+1.

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

async fn app() -> TestApp {
    let app = TestApp::new(loja::app());
    let admin = app
        .ctx()
        .try_get::<dyn DatabaseAdmin>()
        .expect("banco registrado");
    admin.migrate().await.expect("migrations aplicam");
    app
}

async fn category(app: &TestApp, name: &str) -> i64 {
    let created: Value = app
        .post_json("/categories", &json!({ "name": name }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    created["id"].as_i64().expect("id")
}

#[tokio::test]
async fn the_catalog_lists_many_products_with_their_categories() {
    let app = app().await;
    let (papelaria, cozinha) = (
        category(&app, "papelaria").await,
        category(&app, "cozinha").await,
    );
    let mut expected = Vec::new();
    for i in 0..8 {
        let (category_id, category_name) = if i % 2 == 0 {
            (papelaria, "papelaria")
        } else {
            (cozinha, "cozinha")
        };
        let name = format!("produto {i}");
        app.post_json(
            "/products",
            &json!({ "name": name, "category_id": category_id }),
        )
        .await
        .assert_status(StatusCode::CREATED);
        expected.push(json!({ "name": name, "category": category_name }));
    }
    // O detector de N+1 responde `500 RORS-DB-020` em `test` quando a mesma consulta se repete.
    let items: Value = app
        .get("/catalog")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(items, Value::Array(expected));
}

#[tokio::test]
async fn an_empty_catalog_is_an_empty_list() {
    let items: Value = app()
        .await
        .get("/catalog")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(items, json!([]));
}
