//! Cadastro, login, logout, troca e redefinição de senha (gerado por `rors generate auth`).

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};

/// Senha de exemplo (fictícia) com o tamanho mínimo.
const PASSWORD: &str = "cavalo correto bateria grampo";

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(ecommerce::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Cria a conta `email` com o cliente, que fica logado nela.
async fn sign_up(client: &TestClient<'_>, email: &str) -> TestResponse {
    client.post_json("/registration", &json!({ "email": email, "password": PASSWORD })).await
}

#[tokio::test]
async fn sign_up_signs_in_and_never_returns_the_password_hash() {
    let app = app().await;
    let browser = app.client();
    let res = sign_up(&browser, " Ana@Example.COM ").await.assert_status(StatusCode::CREATED);
    let user: Value = res.json();
    assert_eq!(user["email"], "ana@example.com", "o e-mail é normalizado");
    assert!(user.get("password_hash").is_none(), "{user}");
    let me: Value = browser.get("/me").await.assert_status(StatusCode::OK).json();
    assert_eq!(me["id"], user["id"]);
}

#[tokio::test]
async fn sign_up_rejects_weak_passwords_bad_emails_and_duplicates() {
    let app = app().await;
    let res = app
        .client()
        .post_json("/registration", &json!({ "email": "ana", "password": "curta" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert!(body["errors"]["email"].is_array() && body["errors"]["password"].is_array(), "{body}");

    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    let res = sign_up(&app.client(), "ANA@example.com").await;
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "e-mail repetido: {}",
        res.text()
    );
}

#[tokio::test]
async fn sign_in_answers_the_same_for_unknown_emails_and_wrong_passwords() {
    let app = app().await;
    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    let browser = app.client();
    let wrong = browser
        .post_json("/session", &json!({ "email": "ana@example.com", "password": "errada" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let unknown = browser
        .post_json("/session", &json!({ "email": "bia@example.com", "password": "errada" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.text(), unknown.text(), "a resposta não revela quais e-mails têm conta");
    browser.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);

    browser
        .post_json("/session", &json!({ "email": "ana@example.com", "password": PASSWORD }))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let me: Value = browser.get("/me").await.assert_status(StatusCode::OK).json();
    assert_eq!(me["email"], "ana@example.com");
}

#[tokio::test]
async fn sign_out_ends_the_session() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    browser.delete("/session").await.assert_status(StatusCode::NO_CONTENT);
    browser.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changing_the_password_ends_every_other_session() {
    let app = app().await;
    let phone = app.client();
    sign_up(&phone, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let laptop = app.client();
    laptop
        .post_json("/session", &json!({ "email": "ana@example.com", "password": PASSWORD }))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let wrong = json!({ "current_password": "errada", "password": "outra senha bem comprida" });
    let res = laptop.put_json("/password", &wrong).await;
    let body: Value = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY).json();
    assert!(body["errors"]["current_password"].is_array(), "{body}");

    let change = json!({ "current_password": PASSWORD, "password": "outra senha bem comprida" });
    laptop.put_json("/password", &change).await.assert_status(StatusCode::NO_CONTENT);
    laptop.get("/me").await.assert_status(StatusCode::OK);
    phone.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);

    let old = json!({ "email": "ana@example.com", "password": PASSWORD });
    app.client().post_json("/session", &old).await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_session_from_before_a_password_change_is_refused() {
    use rors::record::CtxDbExt as _;
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    // Como uma troca de senha concorrente com o login, que escapou do `revoke_subject`.
    rors::sql!(unchecked: "UPDATE users SET password_version = password_version + 1")
        .execute(&app.ctx().db())
        .await
        .expect("muda a versão");
    browser.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changing_the_password_is_rate_limited() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let wrong = json!({ "current_password": "errada", "password": "outra senha bem comprida" });
    let mut statuses = Vec::new();
    for _ in 0..11 {
        statuses.push(browser.put_json("/password", &wrong.clone()).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}

/// O token do link no último e-mail entregue para `to`.
fn reset_token(app: &TestApp, to: &str) -> String {
    use rors::mailer::CtxMailerExt as _;
    let sent = app.ctx().mailer().deliveries();
    let mail = sent.iter().rev().find(|m| m.to() == [to]).expect("um e-mail para a conta");
    let (_, token) = mail.text().split_once("#token=").expect("o link com o token");
    let token = token.split_whitespace().next().expect("token").to_owned();
    // A versão em HTML (`templates/password_reset.html`) leva o mesmo link.
    let html = mail.html().expect("o e-mail tem HTML");
    assert!(html.contains(&format!("#token={token}\"")), "{html}");
    token
}

#[tokio::test]
async fn a_password_reset_link_changes_the_password_once_and_ends_every_session() {
    let app = app().await;
    let phone = app.client();
    sign_up(&phone, "ana@example.com").await.assert_status(StatusCode::CREATED);

    let request = json!({ "email": "Ana@Example.com" });
    app.client().post_json("/password/reset", &request).await.assert_status(StatusCode::ACCEPTED);
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0));
    let token = reset_token(&app, "ana@example.com");

    let reset = json!({ "token": token, "password": "outra senha bem comprida" });
    app.client().put_json("/password/reset", &reset.clone()).await.assert_status(StatusCode::NO_CONTENT);
    phone.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);
    let new = json!({ "email": "ana@example.com", "password": "outra senha bem comprida" });
    app.client().post_json("/session", &new).await.assert_status(StatusCode::NO_CONTENT);

    // O token vale uma vez só.
    let again = app.client().put_json("/password/reset", &reset).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = again.json();
    assert!(body["errors"]["token"].is_array(), "{body}");
}

#[tokio::test]
async fn a_reset_request_answers_the_same_for_unknown_emails_and_sends_nothing() {
    use rors::mailer::CtxMailerExt as _;
    let app = app().await;
    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    let known = app
        .client()
        .post_json("/password/reset", &json!({ "email": "ana@example.com" }))
        .await
        .assert_status(StatusCode::ACCEPTED);
    let unknown = app
        .client()
        .post_json("/password/reset", &json!({ "email": "bia@example.com" }))
        .await
        .assert_status(StatusCode::ACCEPTED);
    assert_eq!(known.text(), unknown.text(), "a resposta não revela quais e-mails têm conta");
    assert_eq!(app.perform_jobs().await.performed, 2);
    let sent = app.ctx().mailer().deliveries();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to(), ["ana@example.com"]);
}

/// Pede o link de redefinição para `email` e executa o job.
async fn request_reset(app: &TestApp, email: &str) {
    app.client().post_json("/password/reset", &json!({ "email": email })).await.assert_status(StatusCode::ACCEPTED);
    app.perform_jobs().await;
}

#[tokio::test]
async fn a_new_reset_request_keeps_earlier_links_until_one_is_used() {
    let app = app().await;
    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_reset(&app, "ana@example.com").await;
    let first = reset_token(&app, "ana@example.com");
    request_reset(&app, "ana@example.com").await;
    let second = reset_token(&app, "ana@example.com");
    assert_ne!(first, second);

    // Um pedido de outra pessoa não derruba o link que a dona da conta está usando.
    let reset = json!({ "token": first, "password": "outra senha bem comprida" });
    app.client().put_json("/password/reset", &reset).await.assert_status(StatusCode::NO_CONTENT);
    // Trocada a senha, os outros links deixam de valer.
    let reset = json!({ "token": second, "password": "mais uma senha comprida" });
    app.client().put_json("/password/reset", &reset).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn repeated_reset_requests_send_at_most_three_links() {
    use rors::mailer::CtxMailerExt as _;
    let app = app().await;
    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    for _ in 0..5 {
        request_reset(&app, "ana@example.com").await;
    }
    assert_eq!(app.ctx().mailer().deliveries().len(), 3);
}

#[tokio::test]
async fn the_app_does_not_boot_without_app_url() {
    let err = ecommerce::app().env("test").set("app.url", "").build().expect_err("sem `app.url`, o boot falha");
    assert!(err.to_string().contains("RORS-CFG-002"), "{err}");
}

#[tokio::test]
async fn expired_and_malformed_reset_tokens_are_refused() {
    use rors::record::CtxDbExt as _;
    let app = app().await;
    sign_up(&app.client(), "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_reset(&app, "ana@example.com").await;
    let token = reset_token(&app, "ana@example.com");
    rors::sql!(unchecked: "UPDATE password_resets SET expires_at = 0")
        .execute(&app.ctx().db())
        .await
        .expect("vence o link");
    for token in [token.as_str(), "", "abc", &"z".repeat(64)] {
        let body = json!({ "token": token, "password": "outra senha bem comprida" });
        let res = app.client().put_json("/password/reset", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        let body: Value = res.json();
        assert!(body["errors"]["token"].is_array(), "{body}");
    }
}

#[tokio::test]
async fn reset_requests_are_rate_limited() {
    let app = app().await;
    let mut statuses = Vec::new();
    for _ in 0..6 {
        let body = json!({ "email": "ana@example.com" });
        statuses.push(app.client().post_json("/password/reset", &body).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}

#[tokio::test]
async fn the_account_pages_render_through_the_bridge() {
    let app = app().await;
    for (uri, component) in [
        ("/session/new", "accounts/SignIn"),
        ("/registration/new", "accounts/SignUp"),
        ("/password/reset/new", "accounts/ForgotPassword"),
        ("/password/reset/edit", "accounts/ResetPassword"),
    ] {
        let req = rors::axum::http::Request::builder()
            .uri(uri)
            .header("X-Inertia", "true")
            .body(rors::axum::body::Body::empty())
            .expect("requisição");
        let page: Value = app.request(req).await.assert_status(StatusCode::OK).json();
        assert_eq!(page["component"], component);
        assert_eq!(page["props"]["redirect_to"], "/");
    }
}
