//! Senhas com Argon2id (ADR 0014): `rors::auth` com os parâmetros da configuração.

use rors::auth::{CtxPasswordsExt, OneTimeToken, Password, Verification};
use rors::testing::TestApp;

/// Senha fictícia gerada na execução pelo CSPRNG do framework: nenhum valor fixo chega ao hash.
#[expect(clippy::expect_used, reason = "auxiliar de teste: sem CSPRNG o teste não tem como rodar")]
fn secret() -> String {
    OneTimeToken::generate().expect("CSPRNG do sistema").as_str().to_owned()
}

#[tokio::test]
async fn passwords_use_the_configured_argon2id_parameters() {
    let app = TestApp::new(hello::app());
    // O serviço registrado por `.passwords()` no boot.
    let passwords = app.ctx().passwords();
    let pw = secret();
    let hash = passwords.hash_async(Password::new(pw.clone())).await.unwrap();
    assert!(hash.as_str().starts_with("$argon2id$v=19$m=64,t=1,p=1$"), "config/test.toml: {}", hash.as_str());
    assert_eq!(passwords.verify_async(Password::new(pw.clone()), hash.clone()).await, Verification::Valid);
    assert!(!passwords.verify_async(Password::new(secret()), hash).await.is_valid());
    assert!(!passwords.verify_unknown_user_async(Password::new(pw)).await.is_valid());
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
    let err = passwords
        .hash_async(Password::new(
            secret().chars().cycle().take(rors::auth::MAX_PASSWORD_BYTES + 1).collect::<String>(),
        ))
        .await
        .unwrap_err();
    // O que o `?` de uma action faz com o erro.
    let app_err = rors::AppError::from(err);
    assert_eq!(app_err.status(), rors::axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(app_err.code(), "RORS-AUTH-002");
}

#[test]
fn passwords_never_show_in_debug_output() {
    let pw = secret();
    let shown = format!("{:?}", Password::new(pw.clone()));
    assert!(!shown.contains(&pw), "o Debug de `Password` mostrou a senha");
}

#[test]
fn out_of_range_parameters_do_not_boot_in_any_env() {
    let err = hello::app().set("security.password.max_concurrent", 5000).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004"), "{err}");
}
