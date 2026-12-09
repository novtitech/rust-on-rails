//! `Idempotency-Key` em `POST` e `PATCH` (ADR 0167): a repetição de uma criação, com a mesma
//! chave e o mesmo corpo, recebe a resposta guardada e não cria outro registro.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

const KEY: &str = "5d0c2a8e-1f4b-4e7a-9b3c-6a2f8e1d4c70";

async fn app(builder: rors::AppBuilder) -> TestApp {
    let app = TestApp::new(builder);
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

fn create(key: &str, name: &str) -> Request<Body> {
    Request::post("/categories")
        .header("content-type", "application/json")
        .header("idempotency-key", key)
        .body(Body::from(json!({ "name": name }).to_string()))
        .expect("requisição")
}

#[tokio::test]
async fn a_repeated_create_with_the_same_key_returns_the_first_response() {
    let app = app(hello::app()).await;
    let first = app.request(create(KEY, "Bonés")).await.assert_status(StatusCode::CREATED);
    assert_eq!(first.header("idempotent-replayed"), None);
    let created: Value = first.json();

    // A rede caiu antes da resposta e o cliente repete: mesmo registro, nada criado de novo.
    let again = app.request(create(KEY, "Bonés")).await.assert_status(StatusCode::CREATED);
    assert_eq!(again.header("idempotent-replayed"), Some("true"));
    assert_eq!(again.json::<Value>(), created);
    let all: Value = app.get("/categories").await.assert_status(StatusCode::OK).json();
    assert_eq!(all.to_string().matches("Bonés").count(), 1, "{all}");

    // A mesma chave com outro corpo é um erro do cliente.
    let other = app.request(create(KEY, "Chapéus")).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(other.problem_code().as_deref(), Some("RORS-WEB-007"));

    // Chave curta demais: 400, e nada é criado.
    let short = app.request(create("curta", "Viseiras")).await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(short.problem_code().as_deref(), Some("RORS-WEB-400"));
}

#[tokio::test]
async fn with_idempotency_disabled_the_key_is_ignored() {
    let app = app(hello::app().set("web.idempotency.enabled", false)).await;
    app.request(create(KEY, "Luvas")).await.assert_status(StatusCode::CREATED);
    // Sem a idempotência, a repetição executa de novo e esbarra no slug já usado.
    let again = app.request(create(KEY, "Luvas")).await;
    assert_ne!(again.status, StatusCode::CREATED);
    assert_eq!(again.header("idempotent-replayed"), None);
}
