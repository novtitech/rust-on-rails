//! Painel de desenvolvimento (ADR 0035): só em ambientes locais, só do loopback, sem guardar o
//! próprio tráfego e com tudo escapado no HTML.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use std::net::SocketAddr;

use rors::axum::body::Body;
use rors::axum::extract::ConnectInfo;
use rors::axum::http::{Method, Request, StatusCode};
use rors::testing::{TestApp, TestResponse};
use serde_json::Value;

const LOOPBACK: &str = "127.0.0.1:50000";

async fn panel(app: &TestApp, uri: &str, from: Option<&str>, extra: Option<(&str, &str)>) -> TestResponse {
    let mut req = Request::builder().uri(uri);
    if let Some((name, value)) = extra {
        req = req.header(name, value);
    }
    let mut req = req.body(Body::empty()).expect("requisição");
    if let Some(addr) = from {
        let addr: SocketAddr = addr.parse().expect("endereço");
        req.extensions_mut().insert(ConnectInfo(addr));
    }
    app.request(req).await
}

#[tokio::test]
async fn recent_requests_are_listed_newest_first_without_the_panel_itself() {
    let app = TestApp::new(hello::app());
    app.get("/products/1?token=segredo").await.assert_status(StatusCode::OK);
    app.get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    panel(&app, "/_rors", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);

    let res = panel(&app, "/_rors/api/requests", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    assert_eq!(res.header("cache-control"), Some("no-store"));
    let body: Value = res.json();
    assert_eq!(body["max"], 200);
    let requests = body["requests"].as_array().expect("lista");
    assert_eq!(requests.len(), 2, "o painel não entra: {body}");
    let (newest, oldest) = (&requests[0], &requests[1]);
    assert_eq!(newest["path"], "/nao-existe");
    assert_eq!(newest["status"], 404);
    assert!(newest["route"].is_null());
    assert_eq!(oldest["path"], "/products/1", "sem a query string");
    assert_eq!(oldest["route"], "/products/{id}");
    assert_eq!(oldest["method"], "GET");
    assert_eq!(oldest["status"], 200);
    assert!(oldest["request_id"].as_str().is_some_and(|id| !id.is_empty()), "{oldest}");
    assert!(oldest["duration_ms"].as_f64().is_some(), "{oldest}");
    assert!(!body.to_string().contains("segredo"));
}

#[tokio::test]
async fn the_limit_keeps_only_the_newest_requests() {
    let app = TestApp::new(hello::app().set("panel.max_requests", 2));
    for id in 1..=3 {
        app.get(&format!("/products/{id}")).await;
    }
    let body: Value = panel(&app, "/_rors/api/requests", Some(LOOPBACK), None).await.json();
    let paths: Vec<_> = body["requests"].as_array().expect("lista").iter().map(|r| r["path"].clone()).collect();
    assert_eq!(paths, vec!["/products/3", "/products/2"]);
}

#[tokio::test]
async fn the_panel_is_hidden_outside_direct_loopback_connections() {
    let app = TestApp::new(hello::app());
    for (from, extra) in [
        (None, None),
        (Some("10.0.0.7:4000"), None),
        (Some(LOOPBACK), Some(("x-forwarded-for", "203.0.113.9"))),
        (Some(LOOPBACK), Some(("forwarded", "for=203.0.113.9"))),
    ] {
        for uri in ["/_rors", "/_rors/api/requests", "/_rors/api/jobs"] {
            let res = panel(&app, uri, from, extra).await;
            assert_eq!(res.status, StatusCode::NOT_FOUND, "{uri} de {from:?} com {extra:?}");
            assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-404"));
        }
    }
    // Só leitura: os outros métodos também recebem `404`.
    let mut req = Request::builder().method(Method::DELETE).uri("/_rors").body(Body::empty()).expect("requisição");
    req.extensions_mut().insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().expect("endereço")));
    assert_eq!(app.request(req).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_page_escapes_what_it_shows_and_uses_the_csp_nonce() {
    let app = TestApp::new(hello::app());
    let res = panel(&app, "/products/1", None, Some(("x-request-id", "<script>alert(1)</script>"))).await;
    assert_eq!(res.status, StatusCode::OK);

    let res = panel(&app, "/_rors", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    assert!(res.header("content-type").is_some_and(|c| c.starts_with("text/html")));
    let html = res.text();
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{html}");
    assert!(!html.contains("<script>"), "nenhum script na página");
    assert!(html.contains("/products/{id}"), "a tabela de rotas");
    let csp = res.header("content-security-policy").expect("CSP");
    let nonce = csp.split("'nonce-").nth(1).and_then(|r| r.split('\'').next()).expect("nonce na CSP");
    assert!(html.contains(&format!("<style nonce=\"{nonce}\">")), "estilo liberado pelo nonce da CSP");
}

#[tokio::test]
async fn jobs_and_migrations_are_shown_from_the_database() {
    use hello::features::audit::RecordAudit;
    use rors::jobs::Job as _;
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app());
    let body: Value = panel(&app, "/_rors/api/jobs", Some(LOOPBACK), None).await.json();
    assert_eq!(body["enabled"], true);
    assert!(body["error"].as_str().is_some_and(|e| !e.is_empty()), "sem a tabela, a falha aparece: {body}");

    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    RecordAudit { message: "um".into() }.enqueue(&app.ctx().db()).await.expect("enfileira");

    let body: Value = panel(&app, "/_rors/api/jobs", Some(LOOPBACK), None).await.json();
    assert!(body.get("error").is_none(), "{body}");
    assert_eq!(body["queues"][0]["queue"], "audit");
    assert_eq!(body["queues"][0]["ready"], 1);
    assert_eq!(body["failed"], serde_json::json!([]));

    let body: Value = panel(&app, "/_rors/api/migrations", Some(LOOPBACK), None).await.json();
    assert_eq!(body["enabled"], true);
    let migrations = body["migrations"].as_array().expect("lista");
    assert!(!migrations.is_empty(), "{body}");
    assert!(migrations.iter().all(|m| m["state"] == "applied"), "{body}");

    let routes: Value = panel(&app, "/_rors/api/routes", Some(LOOPBACK), None).await.json();
    let routes = routes["routes"].as_array().expect("lista");
    assert!(routes.iter().any(|r| r["path"] == "/products/{id}"), "{routes:?}");
    assert!(!routes.iter().any(|r| r["path"].as_str().is_some_and(|p| p.starts_with("/_rors"))));

    let html = panel(&app, "/_rors", Some(LOOPBACK), None).await.text();
    assert!(html.contains("<code>audit</code>"), "{html}");
}

#[tokio::test]
async fn the_panel_can_be_turned_off_and_does_not_record() {
    let app = TestApp::new(hello::app().set("panel.enabled", false));
    app.get("/products/1").await.assert_status(StatusCode::OK);
    for uri in ["/_rors", "/_rors/api/requests"] {
        let res = panel(&app, uri, Some(LOOPBACK), None).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn the_path_is_configurable() {
    let app = TestApp::new(hello::app().set("panel.path", "/_dev"));
    panel(&app, "/_dev", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    panel(&app, "/_dev/api/routes", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    assert_eq!(panel(&app, "/_rors", Some(LOOPBACK), None).await.status, StatusCode::NOT_FOUND);
}
