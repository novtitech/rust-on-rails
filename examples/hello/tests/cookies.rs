//! `Cookies` e `Cookie` (ADR 0173): o cookie da aplicação sai com `__Host-`, `Secure`,
//! `HttpOnly` e `SameSite=Lax`, e só o cookie com o prefixo é lido.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

fn theme(res: &TestResponse) -> String {
    res.json::<Value>().get("tema").and_then(Value::as_str).expect("tema").to_owned()
}

#[tokio::test]
async fn the_theme_cookie_is_written_with_secure_defaults_read_back_and_removed() {
    let app = TestApp::new(hello::app());
    let browser = app.client();
    assert_eq!(theme(&browser.get("/tema").await), "claro");

    let res = browser.put_json("/tema", &json!({ "tema": "escuro" })).await;
    assert_eq!(res.status, StatusCode::NO_CONTENT, "{}", res.text());
    assert_eq!(
        res.header("set-cookie"),
        Some("__Host-tema=escuro; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=31536000")
    );
    assert_eq!(theme(&browser.get("/tema").await), "escuro");

    let res = browser.delete("/tema").await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    assert_eq!(res.cookie("__Host-tema").as_deref(), Some(""));
    assert_eq!(theme(&browser.get("/tema").await), "claro");
}

#[tokio::test]
async fn a_cookie_without_the_host_prefix_is_not_read_as_the_app_cookie() {
    let app = TestApp::new(hello::app());
    // Um subdomínio ou uma página sem HTTPS consegue gravar `tema`, mas não `__Host-tema`.
    let req = Request::get("/tema").header("cookie", "tema=escuro").body(Body::empty()).expect("requisição");
    assert_eq!(theme(&app.request(req).await), "claro");
    let req = Request::get("/tema")
        .header("cookie", "tema=claro; __Host-tema=escuro")
        .body(Body::empty())
        .expect("requisição");
    assert_eq!(theme(&app.request(req).await), "escuro");
}
