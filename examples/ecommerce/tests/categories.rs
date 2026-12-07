//! Páginas e contrato HTTP de `/categories` (gerado por `rors generate scaffold Category`).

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
    json!({ "name": "Exemplo", "slug": "Exemplo" })
}

#[tokio::test]
async fn the_categories_pages_render_through_the_bridge() {
    let app = app().await;
    let (status, index) = page(&app, "/categories").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(index["component"], "categories/Index");
    assert_eq!(index["props"]["page"]["total"], 0);
    let (_, new) = page(&app, "/categories/new").await;
    assert_eq!(new["component"], "categories/New");
    let (status, _) = page(&app, "/categories/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn categories_are_created_shown_edited_and_deleted() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let created: Value = admin.post_json("/categories", &valid()).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");

    let (_, show) = page(&app, &format!("/categories/{id}")).await;
    assert_eq!(show["component"], "categories/Show");
    assert_eq!(show["props"]["category"], created);
    let (_, edit) = page(&app, &format!("/categories/{id}/edit")).await;
    assert_eq!(edit["component"], "categories/Edit");
    let (_, index) = page(&app, "/categories").await;
    assert_eq!(index["props"]["page"]["total"], 1);

    admin.patch_json(&format!("/categories/{id}"), &valid()).await.assert_status(StatusCode::OK);
    admin.delete(&format!("/categories/{id}")).await.assert_status(StatusCode::NO_CONTENT);
    let (status, _) = page(&app, &format!("/categories/{id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn blank_name_is_a_422_with_the_field_error() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let mut body = valid();
    body["name"] = json!(" ");
    let res = admin.post_json("/categories", &body).await;
    let res = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert!(body["errors"]["name"].is_array(), "{body}");
}
