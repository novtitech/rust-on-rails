//! Ajudas compartilhadas pelos testes de integração: usuários logados e administradores.

#![allow(dead_code, reason = "cada arquivo de teste usa uma parte")]

use rors::axum::http::StatusCode;
use rors::prelude::*;
use rors::testing::{TestApp, TestClient};
use serde_json::json;

/// Senha de exemplo (fictícia) com o tamanho mínimo.
pub const PASSWORD: &str = "cavalo correto bateria grampo";

/// Um cliente com a conta `email` recém-criada e logada.
pub async fn signed_in<'a>(app: &'a TestApp, email: &str) -> TestClient<'a> {
    let client = app.client();
    client
        .post_json("/registration", &json!({ "email": email, "password": PASSWORD }))
        .await
        .assert_status(StatusCode::CREATED);
    client
}

/// Um cliente logado como administrador (`users.admin = true`).
pub async fn admin(app: &TestApp) -> TestClient<'_> {
    let email = "admin@example.com";
    let client = signed_in(app, email).await;
    let changed = sql!("UPDATE users SET admin = {true} WHERE email = {email}")
        .execute(&app.ctx().db())
        .await
        .expect("o administrador é marcado");
    assert_eq!(changed, 1);
    client
}
