//! Confirmação de e-mail (gerado por `rors generate email-confirmation`).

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

/// Cria a conta `email` com o cliente, que fica logado nela.
async fn sign_up(client: &TestClient<'_>, email: &str) -> TestResponse {
    client.post_json("/registration", &json!({ "email": email, "password": PASSWORD })).await
}

/// Se o e-mail da conta logada no cliente está confirmado.
async fn confirmed(client: &TestClient<'_>) -> bool {
    let status: Value = client.get("/email/confirmation").await.assert_status(StatusCode::OK).json();
    status["confirmed"].as_bool().expect("`confirmed` é booleano")
}

/// Pede o link pelo cliente logado e executa o job.
async fn request_link(app: &TestApp, client: &TestClient<'_>) {
    client.post_json("/email/confirmation", &json!({})).await.assert_status(StatusCode::ACCEPTED);
    app.perform_jobs().await;
}

/// O token do link no último e-mail entregue para `to`.
fn link_token(app: &TestApp, to: &str) -> String {
    let sent = app.ctx().mailer().deliveries();
    let mail = sent.iter().rev().find(|m| m.to() == [to]).expect("um e-mail para a conta");
    let (_, token) = mail.text().split_once("#token=").expect("o link com o token");
    let token = token.split_whitespace().next().expect("token").to_owned();
    // A versão em HTML (`templates/email_confirmation.html`) leva o mesmo link.
    let html = mail.html().expect("o e-mail tem HTML");
    assert!(html.contains(&format!("/email/confirmation/edit#token={token}\"")), "{html}");
    token
}

/// Confirma com `token` e devolve a resposta.
async fn confirm(app: &TestApp, token: &str) -> TestResponse {
    app.client().put_json("/email/confirmation", &json!({ "token": token })).await
}

#[tokio::test]
async fn the_link_sent_to_the_email_confirms_it_once() {
    let app = app().await;
    let browser = app.client();
    app.client().post_json("/email/confirmation", &json!({})).await.assert_status(StatusCode::UNAUTHORIZED);
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    assert!(!confirmed(&browser).await, "uma conta nova não tem o e-mail confirmado");

    request_link(&app, &browser).await;
    let token = link_token(&app, "ana@example.com");
    // Sem login: o token basta.
    confirm(&app, &token).await.assert_status(StatusCode::NO_CONTENT);
    assert!(confirmed(&browser).await);

    let again = confirm(&app, &token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = again.json();
    assert!(body["errors"]["token"].is_array(), "o token vale uma vez só: {body}");

    // Já confirmado, um pedido novo não envia nada.
    let before = app.ctx().mailer().deliveries().len();
    request_link(&app, &browser).await;
    assert_eq!(app.ctx().mailer().deliveries().len(), before);
}

#[tokio::test]
async fn changing_the_email_drops_the_confirmation_and_the_old_links() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_link(&app, &browser).await;
    confirm(&app, &link_token(&app, "ana@example.com")).await.assert_status(StatusCode::NO_CONTENT);
    set_email(&app, "bia@example.com").await;
    assert!(!confirmed(&browser).await, "a confirmação é do endereço, não da conta");

    // Um link para `bia`, e a conta passa para outro endereço antes de usá-lo.
    request_link(&app, &browser).await;
    let pending = link_token(&app, "bia@example.com");
    set_email(&app, "carla@example.com").await;
    confirm(&app, &pending).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!confirmed(&browser).await, "o link do endereço antigo não confirma o novo");
}

/// Troca o e-mail da (única) conta direto no banco.
async fn set_email(app: &TestApp, email: &str) {
    rors::sql!(unchecked: "UPDATE users SET email = {email}")
        .execute(&app.ctx().db())
        .await
        .expect("troca o e-mail");
}

#[tokio::test]
async fn repeated_requests_send_at_most_three_links() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    for _ in 0..5 {
        request_link(&app, &browser).await;
    }
    assert_eq!(app.ctx().mailer().deliveries().len(), 3);
}

#[tokio::test]
async fn expired_and_malformed_tokens_are_refused() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_link(&app, &browser).await;
    let token = link_token(&app, "ana@example.com");
    rors::sql!(unchecked: "UPDATE email_confirmations SET expires_at = 0")
        .execute(&app.ctx().db())
        .await
        .expect("vence o link");
    for token in [token.as_str(), "", "abc", &"z".repeat(64)] {
        let res = confirm(&app, token).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        let body: Value = res.json();
        assert!(body["errors"]["token"].is_array(), "{body}");
    }
    assert!(!confirmed(&browser).await);
}

#[tokio::test]
async fn link_requests_are_rate_limited() {
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let mut statuses = Vec::new();
    for _ in 0..6 {
        statuses.push(browser.post_json("/email/confirmation", &json!({})).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}
