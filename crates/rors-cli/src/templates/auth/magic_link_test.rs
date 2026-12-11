//! Login por link enviado ao e-mail (gerado por `rors generate magic-link`).

use rors::axum::http::StatusCode;
use rors::mailer::CtxMailerExt as _;
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};

/// Senha de exemplo (fictícia) com o tamanho mínimo.
const PASSWORD: &str = "cavalo correto bateria grampo";

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(__CRATE__::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Cria a conta `email` num cliente à parte, que sai logado.
async fn sign_up(app: &TestApp, email: &str) {
    let other = app.client();
    other
        .post_json("/registration", &json!({ "email": email, "password": PASSWORD }))
        .await
        .assert_status(StatusCode::CREATED);
}

/// Pede o link para `email` e executa o job.
async fn request_link(app: &TestApp, email: &str) {
    app.client().post_json("/magic_link", &json!({ "email": email })).await.assert_status(StatusCode::ACCEPTED);
    app.perform_jobs().await;
}

/// O token do link no último e-mail entregue para `to`.
fn link_token(app: &TestApp, to: &str) -> String {
    let sent = app.ctx().mailer().deliveries();
    let mail = sent.iter().rev().find(|m| m.to() == [to]).expect("um e-mail para a conta");
    let (_, token) = mail.text().split_once("#token=").expect("o link com o token");
    let token = token.split_whitespace().next().expect("token").to_owned();
    // A versão em HTML (`templates/magic_link.html`) leva o mesmo link.
    let html = mail.html().expect("o e-mail tem HTML");
    assert!(html.contains(&format!("/magic_link/edit#token={token}\"")), "{html}");
    token
}

/// Entra com `token` pelo cliente e devolve a resposta.
async fn sign_in(client: &TestClient<'_>, token: &str) -> TestResponse {
    client.put_json("/magic_link", &json!({ "token": token })).await
}

#[tokio::test]
async fn the_link_sent_to_the_email_signs_in_once() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    let browser = app.client();
    browser.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);

    request_link(&app, "Ana@Example.com ").await;
    let token = link_token(&app, "ana@example.com");
    sign_in(&browser, &token).await.assert_status(StatusCode::NO_CONTENT);
    let me: Value = browser.get("/me").await.assert_status(StatusCode::OK).json();
    assert_eq!(me["email"], "ana@example.com");

    let again = sign_in(&app.client(), &token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = again.json();
    assert!(body["errors"]["token"].is_array(), "o token vale uma vez só: {body}");
}

#[tokio::test]
async fn an_unknown_email_gets_the_same_answer_and_no_mail() {
    let app = app().await;
    request_link(&app, "ninguem@example.com").await;
    assert!(app.ctx().mailer().deliveries().is_empty(), "sem conta, nada é enviado");
    let res = app.client().post_json("/magic_link", &json!({ "email": "sem-arroba" })).await;
    res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn using_a_link_drops_the_other_links_of_the_account() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    // O primeiro login por link troca a senha, o que já invalida os links; depois dele, só a
    // remoção dos outros links os invalida.
    request_link(&app, "ana@example.com").await;
    sign_in(&app.client(), &link_token(&app, "ana@example.com")).await.assert_status(StatusCode::NO_CONTENT);
    request_link(&app, "ana@example.com").await;
    let first = link_token(&app, "ana@example.com");
    request_link(&app, "ana@example.com").await;
    let second = link_token(&app, "ana@example.com");
    sign_in(&app.client(), &second).await.assert_status(StatusCode::NO_CONTENT);
    sign_in(&app.client(), &first).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_link_for_an_address_the_account_no_longer_has_does_not_sign_in() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    request_link(&app, "ana@example.com").await;
    let token = link_token(&app, "ana@example.com");
    rors::sql!(unchecked: "UPDATE users SET email = 'bia@example.com'")
        .execute(&app.ctx().db())
        .await
        .expect("troca o e-mail");
    sign_in(&app.client(), &token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    // A tentativa recusada apagou o link: voltar ao endereço antigo não o revive.
    rors::sql!(unchecked: "UPDATE users SET email = 'ana@example.com'")
        .execute(&app.ctx().db())
        .await
        .expect("volta o e-mail");
    sign_in(&app.client(), &token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_first_link_sign_in_locks_out_whoever_created_the_account_with_a_password() {
    let app = app().await;
    // Alguém cria a conta com o e-mail de Ana e uma senha dele, antes de Ana chegar.
    let intruder = app.client();
    intruder
        .post_json("/registration", &json!({ "email": "ana@example.com", "password": PASSWORD }))
        .await
        .assert_status(StatusCode::CREATED);
    request_link(&app, "ana@example.com").await;
    let ana = app.client();
    sign_in(&ana, &link_token(&app, "ana@example.com")).await.assert_status(StatusCode::NO_CONTENT);

    intruder.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);
    let login = json!({ "email": "ana@example.com", "password": PASSWORD });
    app.client().post_json("/session", &login).await.assert_status(StatusCode::UNAUTHORIZED);

    // O endereço já provado: o próximo login por link não derruba a sessão de Ana.
    request_link(&app, "ana@example.com").await;
    let phone = app.client();
    sign_in(&phone, &link_token(&app, "ana@example.com")).await.assert_status(StatusCode::NO_CONTENT);
    ana.get("/me").await.assert_status(StatusCode::OK);
    phone.get("/me").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn changing_the_password_drops_the_pending_links() {
    let app = app().await;
    let owner = app.client();
    owner
        .post_json("/registration", &json!({ "email": "ana@example.com", "password": PASSWORD }))
        .await
        .assert_status(StatusCode::CREATED);
    request_link(&app, "ana@example.com").await;
    let token = link_token(&app, "ana@example.com");
    let change = json!({ "current_password": PASSWORD, "password": "outra senha bem comprida aqui" });
    owner.put_json("/password", &change).await.assert_status(StatusCode::NO_CONTENT);
    sign_in(&app.client(), &token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_preview_shows_the_masked_account_without_using_the_link() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    request_link(&app, "ana@example.com").await;
    let token = link_token(&app, "ana@example.com");
    let preview: Value = app
        .client()
        .post_json("/magic_link/preview", &json!({ "token": token }))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(preview, json!({ "email": "a***@example.com" }));
    sign_in(&app.client(), &token).await.assert_status(StatusCode::NO_CONTENT);
    let used = app.client().post_json("/magic_link/preview", &json!({ "token": token })).await;
    used.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn repeated_requests_send_at_most_three_links() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    for _ in 0..5 {
        request_link(&app, "ana@example.com").await;
    }
    assert_eq!(app.ctx().mailer().deliveries().len(), 3);
}

#[tokio::test]
async fn expired_and_malformed_tokens_are_refused() {
    let app = app().await;
    sign_up(&app, "ana@example.com").await;
    request_link(&app, "ana@example.com").await;
    let token = link_token(&app, "ana@example.com");
    rors::sql!(unchecked: "UPDATE magic_links SET expires_at = 0")
        .execute(&app.ctx().db())
        .await
        .expect("vence o link");
    let browser = app.client();
    for token in [token.as_str(), "", "abc", &"z".repeat(64)] {
        let res = sign_in(&browser, token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        let body: Value = res.json();
        assert!(body["errors"]["token"].is_array(), "{body}");
    }
    browser.get("/me").await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn link_requests_are_rate_limited() {
    let app = app().await;
    let mut statuses = Vec::new();
    for _ in 0..6 {
        statuses.push(app.client().post_json("/magic_link", &json!({ "email": "ana@example.com" })).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}
