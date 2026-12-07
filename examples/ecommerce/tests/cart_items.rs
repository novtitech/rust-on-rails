//! Persistência de `CartItem` (gerado por `rors generate model`).

use ecommerce::features::cart::{CartItem, CartItemForm};
use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::json;

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(ecommerce::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Dados de exemplo (fictícios).
fn form() -> CartItemForm {
    serde_json::from_value(json!({ "user_id": 999, "product_id": 999, "quantity": 1 }))
        .expect("dados de exemplo válidos")
}

#[tokio::test]
async fn cart_items_need_an_existing_user() {
    let app = app().await;
    let db = app.ctx().db();
    assert!(CartItem::create(form(), &db).await.is_err(), "o `user_id` 999 não existe");
    assert_eq!(CartItem::count(&db).await.expect("conta"), 0);
}
