//! O tenant da requisição (ADR 0389): o `ResolveTenant` do app roda por dentro da sessão, e a
//! action roda no escopo de `rors::record::tenant::with_tenant`.
#![expect(clippy::expect_used, reason = "cookies e requisições montados no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::request::Parts;
use rors::axum::http::{Request, header};
use rors::prelude::*;
use rors::testing::TestApp;
use serde_json::json;

/// Tenant pelo cabeçalho fictício `X-Demo-Tenant` (um número) ou, sem ele, pelo usuário da
/// sessão: `ana` é do tenant 1 e `bia` do 2. Só para o teste; num app, vem do banco.
#[derive(Debug)]
pub struct DemoTenant;

impl ResolveTenant for DemoTenant {
    async fn resolve(_ctx: &Ctx, parts: &mut Parts) -> Result<Option<i64>> {
        if let Some(value) = parts.headers.get("x-demo-tenant") {
            let id = value.to_str().ok().and_then(|v| v.parse().ok());
            return id.map(Some).ok_or_else(|| AppError::not_found("Tenant desconhecido."));
        }
        let subject = parts.extensions.get::<Session>().and_then(Session::subject);
        Ok(match subject.as_deref() {
            Some("ana") => Some(1),
            Some("bia") => Some(2),
            _ => None,
        })
    }
}

/// O escopo de tenant em que a action roda.
#[action(GET "/tenant/current", name = "tenant.current")]
pub async fn current() -> String {
    format!("{:?}", rors::record::tenant::current())
}

fn get(tenant: Option<&str>, cookie: Option<&str>) -> Request<Body> {
    let mut req = Request::get("/tenant/current");
    if let Some(tenant) = tenant {
        req = req.header("x-demo-tenant", tenant);
    }
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    req.body(Body::empty()).expect("requisição válida")
}

/// O cookie de sessão de quem fez login como `user`.
async fn session_of(app: &TestApp, user: &str) -> String {
    let req = Request::post("/conta/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user": user }).to_string()))
        .expect("requisição válida");
    let res = app.request(req).await.assert_status(StatusCode::NO_CONTENT);
    format!("__Host-rors_session={}", res.cookie("__Host-rors_session").expect("sessão"))
}

#[tokio::test]
async fn the_action_runs_in_the_tenant_the_app_resolves() {
    let app = TestApp::new(hello::app().tenant::<DemoTenant>());
    assert_eq!(app.request(get(Some("7"), None)).await.assert_status(StatusCode::OK).text(), "One(7)");
    assert_eq!(app.request(get(None, None)).await.text(), "Missing", "sem tenant, sem escopo");

    // O resolvedor lê a sessão, já carregada.
    let ana = session_of(&app, "ana").await;
    assert_eq!(app.request(get(None, Some(&ana))).await.text(), "One(1)");
    let bia = session_of(&app, "bia").await;
    assert_eq!(app.request(get(None, Some(&bia))).await.text(), "One(2)");

    // O erro do resolvedor é a resposta, e a action não roda.
    let unknown = app.request(get(Some("acme"), None)).await.assert_status(StatusCode::NOT_FOUND);
    assert!(unknown.text().contains("Tenant desconhecido."), "{}", unknown.text());
    assert!(!unknown.text().contains("Missing"));
}

#[tokio::test]
async fn without_a_resolver_no_request_has_a_tenant() {
    let app = TestApp::new(hello::app());
    assert_eq!(app.request(get(Some("7"), None)).await.assert_status(StatusCode::OK).text(), "Missing");
}
