//! Cadastro, login, logout, troca e redefinição de senha (gerado por `rors generate auth`).

use std::collections::BTreeMap;

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

/// Senha de exemplo (fictícia) com o tamanho mínimo.
const PASSWORD: &str = "cavalo correto bateria grampo";

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(__CRATE__::app());
    let admin = app
        .ctx()
        .try_get::<dyn DatabaseAdmin>()
        .expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Um navegador: guarda os cookies e devolve o token contra CSRF (`X-XSRF-TOKEN`), como o
/// cliente do Inertia.
#[derive(Default)]
struct Browser {
    cookies: BTreeMap<String, String>,
}

impl Browser {
    async fn send(
        &mut self,
        app: &TestApp,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> TestResponse {
        let mut req = Request::builder().method(method).uri(uri);
        if !self.cookies.is_empty() {
            let line: Vec<String> = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            req = req.header(header::COOKIE, line.join("; "));
        }
        if let Some(token) = self.cookies.get("XSRF-TOKEN") {
            req = req.header("x-xsrf-token", token);
        }
        let req = match body {
            Some(body) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => req.body(Body::empty()),
        };
        let res = app.request(req.expect("requisição válida")).await;
        for line in res
            .headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
        {
            let Some((name, value)) = line.split(';').next().and_then(|c| c.split_once('=')) else {
                continue;
            };
            if value.is_empty() || line.contains("Max-Age=0") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        res
    }

    async fn sign_up(&mut self, app: &TestApp, email: &str) -> TestResponse {
        self.send(
            app,
            "POST",
            "/registration",
            Some(json!({ "email": email, "password": PASSWORD })),
        )
        .await
    }
}

#[tokio::test]
async fn sign_up_signs_in_and_never_returns_the_password_hash() {
    let app = app().await;
    let mut browser = Browser::default();
    let res = browser
        .sign_up(&app, " Ana@Example.COM ")
        .await
        .assert_status(StatusCode::CREATED);
    let user: Value = res.json();
    assert_eq!(user["email"], "ana@example.com", "o e-mail é normalizado");
    assert!(user.get("password_hash").is_none(), "{user}");
    let me: Value = browser
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(me["id"], user["id"]);
}

#[tokio::test]
async fn sign_up_rejects_weak_passwords_bad_emails_and_duplicates() {
    let app = app().await;
    let res = Browser::default()
        .send(
            &app,
            "POST",
            "/registration",
            Some(json!({ "email": "ana", "password": "curta" })),
        )
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert!(
        body["errors"]["email"].is_array() && body["errors"]["password"].is_array(),
        "{body}"
    );

    Browser::default()
        .sign_up(&app, "ana@example.com")
        .await
        .assert_status(StatusCode::CREATED);
    let res = Browser::default().sign_up(&app, "ANA@example.com").await;
    assert!(
        matches!(
            res.status,
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY
        ),
        "e-mail repetido: {}",
        res.text()
    );
}

#[tokio::test]
async fn sign_in_answers_the_same_for_unknown_emails_and_wrong_passwords() {
    let app = app().await;
    Browser::default()
        .sign_up(&app, "ana@example.com")
        .await
        .assert_status(StatusCode::CREATED);
    let mut browser = Browser::default();
    let wrong = browser
        .send(
            &app,
            "POST",
            "/session",
            Some(json!({ "email": "ana@example.com", "password": "errada" })),
        )
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let unknown = browser
        .send(
            &app,
            "POST",
            "/session",
            Some(json!({ "email": "bia@example.com", "password": "errada" })),
        )
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(
        wrong.text(),
        unknown.text(),
        "a resposta não revela quais e-mails têm conta"
    );
    browser
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    browser
        .send(
            &app,
            "POST",
            "/session",
            Some(json!({ "email": "ana@example.com", "password": PASSWORD })),
        )
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let me: Value = browser
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(me["email"], "ana@example.com");
}

#[tokio::test]
async fn sign_out_ends_the_session() {
    let app = app().await;
    let mut browser = Browser::default();
    browser
        .sign_up(&app, "ana@example.com")
        .await
        .assert_status(StatusCode::CREATED);
    browser
        .send(&app, "DELETE", "/session", None)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    browser
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changing_the_password_ends_every_other_session() {
    let app = app().await;
    let mut phone = Browser::default();
    phone
        .sign_up(&app, "ana@example.com")
        .await
        .assert_status(StatusCode::CREATED);
    let mut laptop = Browser::default();
    laptop
        .send(
            &app,
            "POST",
            "/session",
            Some(json!({ "email": "ana@example.com", "password": PASSWORD })),
        )
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let wrong = json!({ "current_password": "errada", "password": "outra senha bem comprida" });
    let res = laptop.send(&app, "PUT", "/password", Some(wrong)).await;
    let body: Value = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY).json();
    assert!(body["errors"]["current_password"].is_array(), "{body}");

    let change = json!({ "current_password": PASSWORD, "password": "outra senha bem comprida" });
    laptop
        .send(&app, "PUT", "/password", Some(change))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    laptop
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::OK);
    phone
        .send(&app, "GET", "/me", None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    let old = json!({ "email": "ana@example.com", "password": PASSWORD });
    Browser::default()
        .send(&app, "POST", "/session", Some(old))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_session_from_before_a_password_change_is_refused() {
    use rors::record::CtxDbExt as _;
    let app = app().await;
    let mut browser = Browser::default();
    browser.sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    // Como uma troca de senha concorrente com o login, que escapou do `revoke_subject`.
    rors::sql!(unchecked: "UPDATE users SET password_version = password_version + 1")
        .execute(&app.ctx().db())
        .await
        .expect("muda a versão");
    browser.send(&app, "GET", "/me", None).await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changing_the_password_is_rate_limited() {
    let app = app().await;
    let mut browser = Browser::default();
    browser.sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let wrong = json!({ "current_password": "errada", "password": "outra senha bem comprida" });
    let mut statuses = Vec::new();
    for _ in 0..11 {
        statuses.push(browser.send(&app, "PUT", "/password", Some(wrong.clone())).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}

/// O token do link no último e-mail entregue para `to`.
fn reset_token(app: &TestApp, to: &str) -> String {
    use rors::mailer::CtxMailerExt as _;
    let sent = app.ctx().mailer().deliveries();
    let mail = sent
        .iter()
        .rev()
        .find(|m| m.to() == [to])
        .expect("um e-mail para a conta");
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
    let mut phone = Browser::default();
    phone.sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);

    let request = json!({ "email": "Ana@Example.com" });
    Browser::default()
        .send(&app, "POST", "/password/reset", Some(request))
        .await
        .assert_status(StatusCode::ACCEPTED);
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0));
    let token = reset_token(&app, "ana@example.com");

    let reset = json!({ "token": token, "password": "outra senha bem comprida" });
    Browser::default()
        .send(&app, "PUT", "/password/reset", Some(reset.clone()))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    phone.send(&app, "GET", "/me", None).await.assert_status(StatusCode::UNAUTHORIZED);
    let new = json!({ "email": "ana@example.com", "password": "outra senha bem comprida" });
    Browser::default()
        .send(&app, "POST", "/session", Some(new))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // O token vale uma vez só.
    let again = Browser::default()
        .send(&app, "PUT", "/password/reset", Some(reset))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = again.json();
    assert!(body["errors"]["token"].is_array(), "{body}");
}

#[tokio::test]
async fn a_reset_request_answers_the_same_for_unknown_emails_and_sends_nothing() {
    use rors::mailer::CtxMailerExt as _;
    let app = app().await;
    Browser::default().sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let known = Browser::default()
        .send(&app, "POST", "/password/reset", Some(json!({ "email": "ana@example.com" })))
        .await
        .assert_status(StatusCode::ACCEPTED);
    let unknown = Browser::default()
        .send(&app, "POST", "/password/reset", Some(json!({ "email": "bia@example.com" })))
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
    Browser::default()
        .send(app, "POST", "/password/reset", Some(json!({ "email": email })))
        .await
        .assert_status(StatusCode::ACCEPTED);
    app.perform_jobs().await;
}

#[tokio::test]
async fn a_new_reset_request_keeps_earlier_links_until_one_is_used() {
    let app = app().await;
    Browser::default().sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_reset(&app, "ana@example.com").await;
    let first = reset_token(&app, "ana@example.com");
    request_reset(&app, "ana@example.com").await;
    let second = reset_token(&app, "ana@example.com");
    assert_ne!(first, second);

    // Um pedido de outra pessoa não derruba o link que a dona da conta está usando.
    let reset = json!({ "token": first, "password": "outra senha bem comprida" });
    Browser::default()
        .send(&app, "PUT", "/password/reset", Some(reset))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Trocada a senha, os outros links deixam de valer.
    let reset = json!({ "token": second, "password": "mais uma senha comprida" });
    Browser::default()
        .send(&app, "PUT", "/password/reset", Some(reset))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn repeated_reset_requests_send_at_most_three_links() {
    use rors::mailer::CtxMailerExt as _;
    let app = app().await;
    Browser::default().sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    for _ in 0..5 {
        request_reset(&app, "ana@example.com").await;
    }
    assert_eq!(app.ctx().mailer().deliveries().len(), 3);
}

#[tokio::test]
async fn the_app_does_not_boot_without_app_url() {
    let err = __CRATE__::app()
        .env("test")
        .set("app.url", "")
        .build()
        .expect_err("sem `app.url`, o boot falha");
    assert!(err.to_string().contains("RORS-CFG-002"), "{err}");
}

#[tokio::test]
async fn expired_and_malformed_reset_tokens_are_refused() {
    use rors::record::CtxDbExt as _;
    let app = app().await;
    Browser::default().sign_up(&app, "ana@example.com").await.assert_status(StatusCode::CREATED);
    request_reset(&app, "ana@example.com").await;
    let token = reset_token(&app, "ana@example.com");
    rors::sql!(unchecked: "UPDATE password_resets SET expires_at = 0")
        .execute(&app.ctx().db())
        .await
        .expect("vence o link");
    for token in [token.as_str(), "", "abc", &"z".repeat(64)] {
        let body = json!({ "token": token, "password": "outra senha bem comprida" });
        let res = Browser::default()
            .send(&app, "PUT", "/password/reset", Some(body))
            .await
            .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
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
        statuses.push(Browser::default().send(&app, "POST", "/password/reset", Some(body)).await.status);
    }
    assert_eq!(statuses.last(), Some(&StatusCode::TOO_MANY_REQUESTS), "{statuses:?}");
}
