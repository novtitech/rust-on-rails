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

/// Tenant pelo subdomínio (ADR 0403): `acme` é o tenant 3; outro subdomínio é `404`, e o
/// domínio de `app.url` sem subdomínio não tem tenant. Num app, o slug vem do banco.
#[derive(Debug)]
pub struct SubdomainTenant;

impl ResolveTenant for SubdomainTenant {
    async fn resolve(ctx: &Ctx, parts: &mut Parts) -> Result<Option<i64>> {
        match rors::tenant_subdomain(ctx, parts)?.as_deref() {
            None => Ok(None),
            Some("acme") => Ok(Some(3)),
            Some(_) => Err(AppError::not_found("Conta não encontrada.")),
        }
    }
}

fn on_host(host: &str) -> Request<Body> {
    Request::get("/tenant/current").header(header::HOST, host).body(Body::empty()).expect("requisição válida")
}

#[tokio::test]
async fn the_tenant_can_come_from_the_subdomain_of_app_url() {
    let app = TestApp::new(hello::app().set("app.url", "https://loja.test").tenant::<SubdomainTenant>());
    for host in ["acme.loja.test", "ACME.loja.test:8443"] {
        assert_eq!(app.request(on_host(host)).await.assert_status(StatusCode::OK).text(), "One(3)", "{host}");
    }
    for host in ["loja.test", "acme.outra.test", "loja.test.acme.test", "a.acme.loja.test"] {
        assert_eq!(app.request(on_host(host)).await.assert_status(StatusCode::OK).text(), "Missing", "{host}");
    }
    let other = app.request(on_host("globex.loja.test")).await.assert_status(StatusCode::NOT_FOUND);
    assert!(other.text().contains("Conta não encontrada."), "{}", other.text());
    // O cabeçalho do proxy não muda o host: o cliente o escolhe.
    let forwarded = Request::get("/tenant/current")
        .header(header::HOST, "loja.test")
        .header("x-forwarded-host", "acme.loja.test")
        .body(Body::empty())
        .expect("requisição válida");
    assert_eq!(app.request(forwarded).await.text(), "Missing");
}

#[tokio::test]
async fn the_subdomain_needs_the_domain_of_app_url() {
    let app = TestApp::new(hello::app().set("app.url", "").tenant::<SubdomainTenant>());
    let res = app.request(on_host("acme.loja.test")).await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-013"));
}

/// Regra de `security.rate_limit.rules` com `key = ["tenant"]` em `/tenant/current`.
fn tenant_rule(limit: &str) -> toml::Value {
    let mut t = toml::Table::new();
    t.insert("name".into(), "por_tenant".into());
    t.insert("path".into(), "/tenant/current".into());
    t.insert("limit".into(), limit.into());
    t.insert("key".into(), toml::Value::Array(vec!["tenant".into()]));
    toml::Value::Table(t)
}

#[tokio::test]
async fn a_rate_limit_rule_can_key_on_the_resolved_tenant() {
    let app =
        TestApp::new(hello::app().tenant::<DemoTenant>().set("security.rate_limit.rules", vec![tenant_rule("2/min")]));
    for _ in 0..2 {
        app.request(get(Some("7"), None)).await.assert_status(StatusCode::OK);
    }
    // O tenant 7 esgotou a cota, venha de onde vier: a sessão de `ana` (tenant 1) não conta.
    let res = app.request(get(Some("7"), None)).await.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    assert_eq!(res.header("ratelimit-policy"), Some("\"por_tenant\";q=2;w=60"));
    assert!(!res.text().contains("One(7)"), "a action não roda");
    // Cada tenant tem a própria cota; o tenant vem do resolvedor, até pela sessão.
    app.request(get(Some("8"), None)).await.assert_status(StatusCode::OK);
    let ana = session_of(&app, "ana").await;
    assert_eq!(app.request(get(None, Some(&ana))).await.assert_status(StatusCode::OK).text(), "One(1)");
    // Sem tenant, a regra não se aplica (a página pública fica com as regras por IP).
    for _ in 0..3 {
        assert_eq!(app.request(get(None, None)).await.assert_status(StatusCode::OK).text(), "Missing");
    }
}

#[tokio::test]
async fn a_tenant_rate_limit_rule_without_a_resolver_fails_the_boot() {
    let err = hello::app().set("security.rate_limit.rules", vec![tenant_rule("2/min")]).build().unwrap_err();
    let text = err.to_string();
    assert!(text.contains("RORS-SEC-004") && text.contains("por_tenant") && text.contains(".tenant::<T>()"), "{text}");
}
