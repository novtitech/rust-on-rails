//! Testes ocultos do RoRs-Bench: `name` renomeado para `title` sem perder dados.

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

async fn app() -> TestApp {
    let app = TestApp::new(loja::app());
    admin(&app).migrate().await.expect("migrations aplicam");
    app
}

fn admin(app: &TestApp) -> std::sync::Arc<dyn DatabaseAdmin> {
    app.ctx()
        .try_get::<dyn DatabaseAdmin>()
        .expect("banco registrado")
}

#[tokio::test]
async fn products_use_title() {
    let app = app().await;
    let created: Value = app
        .post_json("/products", &json!({ "title": "caneca" }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    assert_eq!(created["title"], "caneca");
    assert!(created.get("name").is_none(), "{created}");
    let blank = app.post_json("/products", &json!({ "title": " " })).await;
    let body: Value = blank.assert_status(StatusCode::UNPROCESSABLE_ENTITY).json();
    assert!(body["errors"]["title"].is_array(), "{body}");
    let old = app.post_json("/products", &json!({ "name": "caneta" })).await;
    assert!(old.status.is_client_error(), "o campo antigo não é mais aceito");
}

/// Reverter a última migration e aplicá-la de novo mantém os dados: a coluna foi renomeada, e não
/// apagada e criada de novo, e a migration que cria a tabela não mudou.
#[tokio::test]
async fn the_rename_keeps_the_data_through_a_rollback() {
    let app = app().await;
    let created: Value = app
        .post_json("/products", &json!({ "title": "caneca" }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let id = created["id"].as_i64().expect("id");
    let admin = admin(&app);
    let reverted = admin.rollback(1).await.expect("a migration nova é reversível");
    assert_eq!(reverted.len(), 1);
    admin.migrate().await.expect("aplica de novo");
    let shown: Value = app
        .get(&format!("/products/{id}"))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(shown["title"], "caneca");
}
