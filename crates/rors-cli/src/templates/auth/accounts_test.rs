//! Cadastro, login, logout e troca de senha (gerado por `rors generate auth`).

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
