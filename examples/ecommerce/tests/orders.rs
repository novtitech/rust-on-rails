//! Persistência de `Order` (gerado por `rors generate model`).

use ecommerce::features::orders::{Order, OrderForm};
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
fn form() -> OrderForm {
    serde_json::from_value(json!({ "user_id": 999, "status": "Exemplo", "total_cents": 1 }))
        .expect("dados de exemplo válidos")
}

#[tokio::test]
async fn orders_need_an_existing_user() {
    let app = app().await;
    let db = app.ctx().db();
    assert!(Order::create(form(), &db).await.is_err(), "o `user_id` 999 não existe");
    assert_eq!(Order::count(&db).await.expect("conta"), 0);
}

#[test]
fn blank_status_is_rejected() {
    let mut form = form();
    form.status = " ".to_owned();
    assert!(form.validate().is_err());
}
