//! Senhas com Argon2id (ADR 0014): `rors::auth` com os parâmetros da configuração.

use rors::auth::{CtxPasswordsExt, Password, Verification};
use rors::testing::TestApp;

#[tokio::test]
async fn passwords_use_the_configured_argon2id_parameters() {
    let app = TestApp::new(hello::app());
    // O serviço registrado por `.passwords()` no boot.
    let passwords = app.ctx().passwords();
    let hash = passwords.hash_async(Password::new("senha-ficticia")).await.unwrap();
    assert!(hash.as_str().starts_with("$argon2id$v=19$m=64,t=1,p=1$"), "config/test.toml: {}", hash.as_str());
    assert_eq!(passwords.verify_async(Password::new("senha-ficticia"), hash.clone()).await, Verification::Valid);
    assert!(!passwords.verify_async(Password::new("outra"), hash).await.is_valid());
    assert!(!passwords.verify_unknown_user_async(Password::new("senha-ficticia")).await.is_valid());
}

#[test]
fn weak_parameters_do_not_boot_outside_local_envs() {
    let err = hello::app()
        .env("production")
        .set("security.password.memory_kib", 64)
        .set("security.password.iterations", 1)
        .build()
        .unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-006"), "{err}");
}

#[tokio::test]
async fn an_oversized_password_becomes_a_422_in_actions() {
    let app = TestApp::new(hello::app());
    let passwords = app.ctx().passwords();
    let err = passwords.hash_async(Password::new("a".repeat(rors::auth::MAX_PASSWORD_BYTES + 1))).await.unwrap_err();
    // O que o `?` de uma action faz com o erro.
    let app_err = rors::AppError::from(err);
    assert_eq!(app_err.status(), rors::axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(app_err.code(), "RORS-AUTH-002");
}

#[test]
fn passwords_never_show_in_debug_output() {
    let shown = format!("{:?}", Password::new("senha-ficticia"));
    assert!(!shown.contains("senha-ficticia"), "{shown}");
}

#[test]
fn out_of_range_parameters_do_not_boot_in_any_env() {
    let err = hello::app().set("security.password.max_concurrent", 5000).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004"), "{err}");
}
