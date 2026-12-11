//! Só administradores mudam o catálogo; a vitrine é pública.

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

mod support;

async fn app() -> TestApp {
    let app = TestApp::new(ecommerce::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

#[tokio::test]
async fn only_admins_change_the_catalog() {
    let app = app().await;
    let category = json!({ "name": "Livros", "slug": "livros" });

    let res = app.post_json("/categories", &category).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED, "sem login: {}", res.text());

    let customer = support::signed_in(&app, "cliente@example.com").await;
    let res = customer.post_json("/categories", &category).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "cliente comum: {}", res.text());

    let admin = support::admin(&app).await;
    let created: Value = admin.post_json("/categories", &category).await.assert_status(StatusCode::CREATED).json();
    let mut form = json!({
        "category_id": created["id"], "name": "Rust na prática", "slug": "rust-na-pratica",
        "description": "Livro fictício", "price_cents": 8990, "stock": 3, "active": true
    });
    let product: Value = admin.post_json("/products", &form).await.assert_status(StatusCode::CREATED).json();
    let id = product["id"].as_i64().expect("id numérico");

    form["price_cents"] = json!(1);
    let res = customer.patch_json(&format!("/products/{id}"), &form).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text());
    customer.delete(&format!("/products/{id}")).await.assert_status(StatusCode::FORBIDDEN);

    // A vitrine é pública.
    let page = app.get(&format!("/products/{id}")).await.assert_status(StatusCode::OK).text();
    assert!(page.contains("Rust na prática"), "{page}");
}
