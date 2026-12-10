//! Páginas e contrato HTTP de `/products` (gerado por `rors generate scaffold Product`).

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

mod support;

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(ecommerce::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// A página como o Bridge a manda ao navegador numa visita do Inertia.
async fn page(app: &TestApp, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder().uri(uri).header("X-Inertia", "true").body(Body::empty()).expect("requisição");
    let res = app.request(req).await;
    let status = res.status;
    (status, if status == StatusCode::OK { res.json() } else { Value::Null })
}

/// Corpo válido de exemplo (fictício).
fn valid() -> Value {
    json!({ "category_id": 999, "name": "Exemplo", "slug": "Exemplo", "description": "Texto de exemplo", "price_cents": 1, "stock": 1, "active": true })
}

#[tokio::test]
async fn the_products_pages_render_through_the_bridge() {
    let app = app().await;
    let (status, index) = page(&app, "/products").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(index["component"], "products/Index");
    assert_eq!(index["props"]["page"]["total"], 0);
    let (_, new) = page(&app, "/products/new").await;
    assert_eq!(new["component"], "products/New");
    let (status, _) = page(&app, "/products/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn products_need_an_existing_category() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let res = admin.post_json("/products", &valid()).await;
    // 409 no SQLite; 422 no campo `category_id` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `category_id` 999 não existe: {}",
        res.text()
    );
}

#[tokio::test]
async fn blank_name_is_a_422_with_the_field_error() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let mut body = valid();
    body["name"] = json!(" ");
    let res = admin.post_json("/products", &body).await;
    let res = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert!(body["errors"]["name"].is_array(), "{body}");
}
