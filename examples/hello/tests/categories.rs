//! Contrato de ponta a ponta de `#[derive(Record)]` e `#[derive(Changeset)]` via HTTP: a fatia
//! `categories` grava no SQLite em memória do ambiente `test`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

/// Aplicação com o banco de teste já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

#[tokio::test]
async fn creates_and_shows_a_category() {
    let app = app().await;
    let res = app
        .post_json("/categories", &json!({ "name": "  Calçados Esportivos ", "description": "Tênis e chuteiras" }))
        .await
        .assert_status(StatusCode::CREATED);
    let created: Value = res.json();
    assert_eq!(created["name"], "Calçados Esportivos");
    assert_eq!(created["slug"], "calcados-esportivos");
    assert!(created["id"].is_i64(), "{created}");
    assert!(created["created_at"].is_string(), "{created}");

    let id = created["id"].as_i64().unwrap_or_default();
    let shown: Value = app.get(&format!("/categories/{id}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
}

#[tokio::test]
async fn missing_category_is_a_404_problem() {
    let res = app().await.get("/categories/999").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
    assert_eq!(res.header("content-type"), Some("application/problem+json"));
    let body: Value = res.json();
    assert!(!body.to_string().contains("categories"), "não expõe o nome da tabela: {body}");
}

#[tokio::test]
async fn invalid_input_is_a_422_with_field_errors() {
    let app = app().await;
    let res = app
        .post_json("/categories", &json!({ "name": " ", "description": "x".repeat(501) }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert_eq!(body["errors"]["name"], json!(["não pode ficar em branco"]));
    assert_eq!(body["errors"]["description"], json!(["deve ter no máximo 500 caracteres"]));

    // só símbolos: o slug ficaria vazio
    let res =
        app.post_json("/categories", &json!({ "name": "!!!" })).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.json::<Value>()["errors"]["name"], json!(["precisa ter letras ou números"]));

    // campos desconhecidos são recusados (sem mass assignment)
    app.post_json("/categories", &json!({ "name": "Bonés", "slug": "outro" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn duplicate_names_are_reported_on_the_field() {
    let app = app().await;
    app.post_json("/categories", &json!({ "name": "Bonés" })).await.assert_status(StatusCode::CREATED);
    let res =
        app.post_json("/categories", &json!({ "name": "Bonés" })).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert_eq!(body["errors"]["name"], json!(["já está em uso"]), "{body}");
}

#[tokio::test]
async fn lists_updates_and_deletes() {
    let app = app().await;
    for name in ["Camisetas", "Bonés", "Meias"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    // ordem alfabética: Bonés, Camisetas, Meias
    let page: Value = app.get("/categories?page=2&per_page=2").await.assert_status(StatusCode::OK).json();
    assert_eq!(
        (page["total"].as_u64(), page["total_pages"].as_u64(), page["page"].as_u64()),
        (Some(3), Some(2), Some(2))
    );
    let items = page["items"].as_array().expect("`items` é uma lista");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "Meias");

    let id = items[0]["id"].as_i64().unwrap_or_default();
    let updated: Value = app
        .put_json(&format!("/categories/{id}"), &json!({ "name": "Meias e Polainas" }))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(
        (updated["name"].as_str(), updated["slug"].as_str()),
        (Some("Meias e Polainas"), Some("meias-e-polainas"))
    );

    app.delete(&format!("/categories/{id}")).await.assert_status(StatusCode::NO_CONTENT);
    app.delete(&format!("/categories/{id}")).await.assert_status(StatusCode::NOT_FOUND);
    let all: Value = app.get("/categories").await.json();
    assert_eq!(all["total"], 2);
}

#[tokio::test]
async fn searches_by_name_and_finds_by_slug() {
    let app = app().await;
    for name in ["Calçados Esportivos", "Calças", "Bonés"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    let found: Value = app.get("/categories?q=CAL").await.assert_status(StatusCode::OK).json();
    let names: Vec<&str> =
        found["items"].as_array().expect("lista").iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names, ["Calçados Esportivos", "Calças"]);
    assert_eq!(found["total"], 2);

    // `%` não é curinga: nenhuma categoria tem esse texto
    let none: Value = app.get("/categories?q=%25").await.assert_status(StatusCode::OK).json();
    assert_eq!(none["total"], 0);
    let long = "a".repeat(101);
    let res = app.get(&format!("/categories?q={long}")).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));

    let shown: Value = app.get("/categories/slug/calcados-esportivos").await.assert_status(StatusCode::OK).json();
    assert_eq!(shown["name"], "Calçados Esportivos");
    let res = app.get("/categories/slug/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
}
