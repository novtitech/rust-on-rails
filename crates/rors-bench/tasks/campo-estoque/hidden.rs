//! Testes ocultos do RoRs-Bench: o campo `stock` de `Product`.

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

#[tokio::test]
async fn stock_is_saved_shown_and_optional() {
    let app = app().await;
    let with: Value = app
        .post_json("/products", &json!({ "name": "caneca", "stock": 5 }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    assert_eq!(with["stock"], 5);
    let id = with["id"].as_i64().expect("id");
    let updated: Value = app
        .put_json(
            &format!("/products/{id}"),
            &json!({ "name": "caneca", "stock": 7 }),
        )
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(updated["stock"], 7);
    let without: Value = app
        .post_json("/products", &json!({ "name": "caneta" }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    assert!(without["stock"].is_null(), "{without}");
}

#[tokio::test]
async fn negative_stock_is_a_422_on_the_field() {
    let res = app()
        .await
        .post_json("/products", &json!({ "name": "caneca", "stock": -1 }))
        .await;
    let body: Value = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY).json();
    assert!(body["errors"]["stock"].is_array(), "{body}");
}

#[test]
fn the_create_table_migration_is_untouched() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("db/migrations");
    let mut creates = 0;
    for entry in std::fs::read_dir(&dir).expect("db/migrations") {
        let text = std::fs::read_to_string(entry.expect("entrada").path()).unwrap_or_default();
        if text.contains("create_table(\"products\"") {
            creates += 1;
            assert!(
                !text.contains("stock"),
                "a coluna entra por uma migration nova"
            );
        }
    }
    assert_eq!(creates, 1);
}
