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
async fn a_failed_job_shows_its_tenant_in_the_panel() {
    use hello::features::audit::RecordAudit;
    use rors::jobs::Job as _;
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let (db, job) = (app.ctx().db(), RecordAudit { message: "um".into() });
    rors::record::tenant::with_tenant(4_i64, job.enqueue(&db)).await.expect("enfileira no tenant 4");
    rors::sql!("UPDATE rors_jobs SET failed_at = 1, last_error = 'falha simulada'")
        .execute(&app.ctx().db())
        .await
        .expect("marca como falho");

    let body: Value = panel(&app, "/_rors/api/jobs", Some(LOOPBACK), None).await.json();
    assert_eq!(body["failed"][0]["tenant"], 4, "{body}");
    let html = panel(&app, "/_rors", Some(LOOPBACK), None).await.text();
    assert!(html.contains("<th>Tenant</th>"), "a coluna aparece com um job de tenant: {html}");
    assert!(html.contains("<a href=\"/_rors?tenant=4#jobs\">4</a>"), "o tenant leva ao filtro: {html}");
}

#[tokio::test]
async fn the_jobs_section_can_show_a_single_tenant() {
    use hello::features::audit::RecordAudit;
    use rors::jobs::Job as _;
    use rors::record::tenant::with_tenant;
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let db = app.ctx().db();
    for (tenant, message) in [(4_i64, "a"), (4, "b"), (5, "c")] {
        with_tenant(tenant, RecordAudit { message: message.into() }.enqueue(&db)).await.expect("enfileira");
    }
    RecordAudit { message: "sem tenant".into() }.enqueue(&db).await.expect("enfileira sem tenant");
    rors::sql!("UPDATE rors_jobs SET failed_at = 1, last_error = 'falha simulada' WHERE tenant_id = 5")
        .execute(&db)
        .await
        .expect("marca o do tenant 5 como falho");

    let all: Value = panel(&app, "/_rors/api/jobs", Some(LOOPBACK), None).await.json();
    assert!(all.get("tenant").is_none(), "sem filtro, sem tenant: {all}");
    assert_eq!(all["queues"][0]["ready"], 3, "{all}");

    let four: Value = panel(&app, "/_rors/api/jobs?tenant=4", Some(LOOPBACK), None).await.json();
    assert_eq!(four["tenant"], 4, "{four}");
    assert_eq!(four["queues"][0]["ready"], 2, "só os do tenant 4: {four}");
    assert_eq!(four["failed"], serde_json::json!([]), "o falho é do tenant 5: {four}");

    let five: Value = panel(&app, "/_rors/api/jobs?tenant=5", Some(LOOPBACK), None).await.json();
    assert_eq!(five["queues"][0]["ready"], 0, "{five}");
    assert_eq!(five["queues"][0]["failed"], 1, "{five}");
    assert_eq!(five["failed"][0]["tenant"], 5, "{five}");

    let html = panel(&app, "/_rors?tenant=5", Some(LOOPBACK), None).await.text();
    assert!(html.contains("<h2>Jobs do tenant 5</h2>"), "{html}");
    assert!(html.contains("<code>jobs retry --tenant 5</code>"), "{html}");
    assert!(html.contains("<a href=\"/_rors#jobs\">"), "o link de volta a todos: {html}");

    let html = panel(&app, "/_rors?tenant=8", Some(LOOPBACK), None).await.text();
    assert!(html.contains("Nenhum job do tenant 8 nas filas."), "{html}");

    // Um valor que não é id de tenant vira erro na seção, sem cair na lista de todos.
    let bad: Value = panel(&app, "/_rors/api/jobs?tenant=abc", Some(LOOPBACK), None).await.json();
    assert!(bad["error"].as_str().is_some_and(|e| e.contains("?tenant=")), "{bad}");
    assert_eq!(bad["queues"], serde_json::json!([]), "{bad}");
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

#[tokio::test]
async fn captured_mails_are_listed_and_shown_with_the_html_isolated() {
    use rors::mailer::{CtxMailerExt as _, Mail};

    let app = TestApp::new(hello::app());
    let html = "<h1 style=\"color:red\">Oi</h1><script>alert(1)</script>";
    let mail = Mail::new("ana@exemplo.com", "Pedido <b>42</b>").with_text("Olá <Ana>").with_html(html);
    app.ctx().mailer().deliver(&mail).await.expect("entrega em memória");

    let body: Value = panel(&app, "/_rors/api/mail", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).json();
    assert_eq!(body["enabled"], true);
    assert_eq!(body["transport"], "memory");
    let captured = &body["mails"][0];
    assert_eq!(captured["subject"], "Pedido <b>42</b>");
    assert_eq!(captured["to"], serde_json::json!(["ana@exemplo.com"]));
    assert_eq!(captured["from"], "Loja Exemplo <nao-responda@loja.exemplo>");
    let id = captured["id"].as_str().expect("id").to_owned();

    let list = panel(&app, "/_rors/mail", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).text();
    assert!(list.contains(&format!("/_rors/mail?id={id}")), "{list}");
    assert!(list.contains("Pedido &lt;b&gt;42&lt;/b&gt;"), "{list}");

    let page = panel(&app, &format!("/_rors/mail?id={id}"), Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    let text = page.text();
    assert!(text.contains("Olá &lt;Ana&gt;"), "o texto escapado: {text}");
    assert!(!text.contains("<script>"), "o HTML do e-mail não entra na página: {text}");
    assert!(text.contains(&format!(
        "<iframe class=\"mail\" sandbox title=\"HTML do e-mail\" src=\"/_rors/mail/html?id={id}\">"
    )));

    let res =
        panel(&app, &format!("/_rors/mail/html?id={id}"), Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    assert_eq!(res.text(), html, "o HTML original, isolado pela CSP");
    let csp = res.header("content-security-policy").expect("CSP própria");
    assert!(csp.starts_with("default-src 'none'"), "{csp}");
    assert!(csp.contains("sandbox") && csp.contains("frame-ancestors 'self'"), "{csp}");
    assert!(!csp.contains("script-src"), "nenhum script executa: {csp}");
}

/// Preview que falha, registrado só neste binário de teste.
#[rors::mailer::mail_preview]
fn preview_quebrado() -> Result<rors::mailer::Mail, rors::mailer::MailError> {
    rors::mailer::Mail::new("ana@example.com", "Oi").with_template(&Quebrado)
}

struct Quebrado;

impl rors::mailer::MailTemplate for Quebrado {
    fn render_text(&self) -> Result<String, rors::mailer::MailError> {
        Err(rors::mailer::MailError::Render("valor <ausente>".into()))
    }

    fn render_html(&self) -> Result<Option<String>, rors::mailer::MailError> {
        Ok(None)
    }
}

#[tokio::test]
async fn mail_previews_render_without_sending() {
    let app = TestApp::new(hello::app());
    let name = "hello::features::contact::preview_contact_message";

    let body: Value = panel(&app, "/_rors/api/mail", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).json();
    let previews = body["previews"].as_array().expect("lista");
    let contact = previews.iter().find(|p| p["name"] == name).expect("o preview do hello");
    assert!(contact["file"].as_str().expect("arquivo").ends_with("src/features/contact.rs"), "{contact}");
    assert!(previews.iter().any(|p| p["name"] == "panel::preview_quebrado"), "{body}");

    let list = panel(&app, "/_rors/mail", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).text();
    assert!(list.contains(&format!("/_rors/mail?preview={name}")), "{list}");

    let page =
        panel(&app, &format!("/_rors/mail?preview={name}"), Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
    let text = page.text();
    assert!(text.contains("Contato pelo site") && text.contains("Atendimento &lt;contato@loja.exemplo&gt;"), "{text}");
    assert!(text.contains(&format!("src=\"/_rors/mail/html?preview={name}\"")), "{text}");

    let res = panel(&app, &format!("/_rors/mail/html?preview={name}"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::OK);
    assert!(res.text().contains("&#60;b&#62;Obrigada!&#60;/b&#62;"), "o template escapa: {}", res.text());
    assert!(res.header("content-security-policy").expect("CSP própria").contains("sandbox"));

    // Nada foi enviado nem capturado.
    let body: Value = panel(&app, "/_rors/api/mail", Some(LOOPBACK), None).await.json();
    assert_eq!(body["mails"], serde_json::json!([]));

    // Preview que falha: 500 com o erro escapado; inexistente ou malformado: 404.
    let res = panel(&app, "/_rors/mail?preview=panel::preview_quebrado", Some(LOOPBACK), None).await;
    assert_eq!(res.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(res.text().contains("RORS-MAIL-005") && res.text().contains("valor &lt;ausente&gt;"), "{}", res.text());
    for uri in [
        "/_rors/mail?preview=nada::aqui",
        "/_rors/mail?preview=../x",
        "/_rors/mail/html?preview=panel::preview_quebrado",
    ] {
        assert_eq!(panel(&app, uri, Some(LOOPBACK), None).await.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn unknown_or_malformed_mail_ids_are_404() {
    let app = TestApp::new(hello::app());
    for uri in [
        "/_rors/mail?id=../../etc/passwd",
        "/_rors/mail?id=0123456789abcdef0123456789abcdef",
        "/_rors/mail/html",
        "/_rors/mail/html?id=0123456789abcdef0123456789abcdef",
    ] {
        let res = panel(&app, uri, Some(LOOPBACK), None).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{uri}");
    }
    // Sem e-mails, a lista diz isso.
    let list = panel(&app, "/_rors/mail", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).text();
    assert!(list.contains("Nenhum e-mail capturado ainda."), "{list}");
    // E fora do loopback, nem a lista.
    assert_eq!(panel(&app, "/_rors/api/mail", None, None).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_app_in_another_env_boots_with_that_env_rules() {
    // `TestApp::in_env`: o mesmo app, no ambiente pedido; o painel só existe nos locais
    let vars = [
        ("RORS__DATABASE__URL", "sqlite::memory:"),
        ("RORS__MAILER__DELIVERY", "smtp"),
        ("RORS__MAILER__SMTP__HOST", "smtp.exemplo.invalid"),
    ];
    let app = TestApp::in_env(hello::app().env_vars(vars), "staging");
    assert_eq!(app.ctx().env(), "staging");
    panel(&app, "/_rors", Some(LOOPBACK), None).await.assert_status(StatusCode::NOT_FOUND);
    panel(&TestApp::new(hello::app()), "/_rors", Some(LOOPBACK), None).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn each_recorded_query_links_to_its_plan_without_running_it() {
    use rors::record::DatabaseAdmin;

    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app.get("/categories/slug/meias").await.assert_status(StatusCode::NOT_FOUND);

    let body: Value = panel(&app, "/_rors/api/requests", Some(LOOPBACK), None).await.json();
    let request = &body["requests"][0];
    let id = request["id"].as_u64().expect("id");
    assert!(request["queries"]["templates"][0]["sql"].as_str().is_some_and(|s| s.contains("slug")), "{request}");

    // O link de cada SQL no painel leva ao plano, pelo id da requisição e a posição da consulta.
    let html = panel(&app, "/_rors", Some(LOOPBACK), None).await.text();
    let link = format!("/_rors/plan?request={id}&amp;query=0");
    assert!(html.contains(&link), "{html}");

    let res = panel(&app, &format!("/_rors/plan?request={id}&query=0"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(res.header("cache-control"), Some("no-store"));
    let page = res.text();
    assert!(page.contains("Plano da consulta") && page.contains("categories"), "{page}");
    assert!(page.contains("<pre class=\"plan\">") && page.contains("SEARCH categories"), "{page}");

    // Só consultas gravadas: um par que não existe é 404, e sem os parâmetros é 400.
    panel(&app, &format!("/_rors/plan?request={id}&query=99"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::NOT_FOUND);
    panel(&app, "/_rors/plan?sql=DROP%20TABLE%20categories", Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    // O mesmo plano em JSON, para agentes (ADR 0172).
    let res = panel(&app, &format!("/_rors/api/plan?request={id}&query=0"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::OK);
    let json: Value = res.json();
    assert_eq!(json["request"], id);
    assert!(json["sql"].as_str().is_some_and(|s| s.contains("slug")), "{json}");
    assert!(json["plan"].as_str().is_some_and(|p| p.contains("SEARCH categories")), "{json}");
    assert!(json["error"].is_null(), "{json}");
    panel(&app, &format!("/_rors/api/plan?request={id}&query=99"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::NOT_FOUND);
    // Fora do loopback, o painel não existe.
    panel(&app, &format!("/_rors/api/plan?request={id}&query=0"), Some("203.0.113.9:4000"), None)
        .await
        .assert_status(StatusCode::NOT_FOUND);
    panel(&app, &format!("/_rors/plan?request={id}&query=0"), Some("203.0.113.9:4000"), None)
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

/// O trace de uma requisição (ADR 0204): ela, as consultas e as linhas de log, pelo `request_id`.
#[tokio::test]
async fn each_request_links_to_its_trace_by_request_id() {
    let app = TestApp::new(hello::app());
    let res = app.get("/products/1").await.assert_status(StatusCode::OK);
    let id = res.header("x-request-id").expect("x-request-id").to_owned();
    app.get("/products/2").await.assert_status(StatusCode::OK);

    let page = panel(&app, "/_rors", Some(LOOPBACK), None).await.assert_status(StatusCode::OK).text();
    assert!(page.contains(&format!("href=\"/_rors/trace?request_id={id}\"")), "{page}");

    let json: Value = panel(&app, &format!("/_rors/api/trace?request_id={id}"), Some(LOOPBACK), None)
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(json["request_id"], id.as_str());
    let requests = json["requests"].as_array().expect("lista");
    assert_eq!(requests.len(), 1, "só a requisição do id: {json}");
    assert_eq!(requests[0]["path"], "/products/1");
    assert!(json["logs"].is_array(), "{json}");

    let html = panel(&app, &format!("/_rors/trace?request_id={id}"), Some(LOOPBACK), None).await;
    assert_eq!(html.header("cache-control"), Some("no-store"));
    let html = html.assert_status(StatusCode::OK).text();
    assert!(html.contains("/products/1") && !html.contains("/products/2"), "{html}");

    // Um id que nada tem é 404; um fora do formato é 400; fora do loopback, o painel não existe.
    let gone = panel(&app, "/_rors/api/trace?request_id=nao-existe", Some(LOOPBACK), None).await;
    gone.assert_status(StatusCode::NOT_FOUND);
    for bad in [
        "/_rors/trace",
        "/_rors/trace?request_id=%3Cscript%3E",
        &format!("/_rors/trace?request_id={}", "a".repeat(129)),
    ] {
        panel(&app, bad, Some(LOOPBACK), None).await.assert_status(StatusCode::BAD_REQUEST);
    }
    let remote = panel(&app, &format!("/_rors/trace?request_id={id}"), Some("10.0.0.7:50000"), None).await;
    remote.assert_status(StatusCode::NOT_FOUND);
}

/// ADR 0329: as rotas de um prefixo de `[[web.deprecations]]` aparecem com as datas da regra,
/// no HTML e no JSON do painel.
#[tokio::test]
async fn the_panel_marks_the_deprecated_routes() {
    let mut rule = toml::Table::new();
    rule.insert("path".into(), "/ola".into());
    rule.insert("since".into(), "2026-12-01".into());
    rule.insert("sunset".into(), "2027-06-30".into());
    let app = TestApp::new(hello::app().set("web.deprecations", vec![toml::Value::Table(rule)]));

    let routes: Value = panel(&app, "/_rors/api/routes", Some(LOOPBACK), None).await.json();
    let routes = routes["routes"].as_array().expect("lista");
    let ola = routes.iter().find(|r| r["path"] == "/ola/{name}").expect("a rota de saudação");
    assert_eq!(ola["deprecated"], serde_json::json!({"since": "2026-12-01", "sunset": "2027-06-30"}));
    // ADR 0334: a `/oi/{name}` é depreciada no próprio `#[action]`, com as datas dela.
    let oi = routes.iter().find(|r| r["path"] == "/oi/{name}").expect("a saudação antiga");
    assert_eq!(oi["deprecated"], serde_json::json!({"since": "2026-11-01", "sunset": "2027-03-31"}));
    assert!(
        routes
            .iter()
            .filter(|r| r["path"] != "/ola/{name}" && r["path"] != "/oi/{name}")
            .all(|r| r.get("deprecated").is_none())
    );

    let html = panel(&app, "/_rors", Some(LOOPBACK), None).await.text();
    assert!(
        html.contains(
            "<code>/ola/{name}</code> <span class=\"warn\">depreciada desde 2026-12-01, sai em 2027-06-30</span>"
        ),
        "{html}"
    );
    assert!(
        html.contains(
            "<code>/oi/{name}</code> <span class=\"warn\">depreciada desde 2026-11-01, sai em 2027-03-31</span>"
        ),
        "{html}"
    );
    assert_eq!(html.matches("class=\"warn\"").count(), 2, "só as rotas cobertas");
}

/// Tenant pelo cabeçalho fictício `X-Demo-Tenant`; sem ele, a requisição roda sem tenant.
#[derive(Debug)]
pub struct HeaderTenant;

impl rors::ResolveTenant for HeaderTenant {
    async fn resolve(_ctx: &rors::Ctx, parts: &mut rors::axum::http::request::Parts) -> rors::Result<Option<i64>> {
        Ok(parts.headers.get("x-demo-tenant").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()))
    }
}

#[tokio::test]
async fn recent_requests_show_and_filter_the_tenant_they_ran_in() {
    let app = TestApp::new(hello::app().tenant::<HeaderTenant>());
    for (path, tenant) in [("/products/1", Some("4")), ("/products/2", Some("5")), ("/products/3", None)] {
        panel(&app, path, None, tenant.map(|t| ("x-demo-tenant", t))).await.assert_status(StatusCode::OK);
    }

    let all: Value = panel(&app, "/_rors/api/requests", Some(LOOPBACK), None).await.json();
    let tenants: Vec<_> = all["requests"].as_array().expect("lista").iter().map(|r| r.get("tenant").cloned()).collect();
    assert_eq!(tenants, [None, Some(5.into()), Some(4.into())], "sem tenant, o campo fica de fora: {all}");
    assert!(all.get("tenant").is_none(), "{all}");

    let four: Value = panel(&app, "/_rors/api/requests?tenant=4", Some(LOOPBACK), None).await.json();
    assert_eq!(four["tenant"], 4, "{four}");
    let paths: Vec<_> = four["requests"].as_array().expect("lista").iter().map(|r| r["path"].clone()).collect();
    assert_eq!(paths, ["/products/1"], "só a do tenant 4: {four}");

    let html = panel(&app, "/_rors", Some(LOOPBACK), None).await.text();
    assert!(html.contains("<th>Tenant</th>"), "a coluna aparece com uma requisição de tenant: {html}");
    assert!(html.contains("<a href=\"/_rors?tenant=5#requisicoes\">5</a>"), "o tenant leva ao filtro: {html}");

    let html = panel(&app, "/_rors?tenant=5", Some(LOOPBACK), None).await.text();
    assert!(html.contains("<h2>Requisições do tenant 5</h2>"), "{html}");
    assert!(html.contains("/products/2") && !html.contains("/products/1<"), "{html}");
    assert!(html.contains("<a href=\"/_rors#requisicoes\">"), "o link de volta a todas: {html}");
    let html = panel(&app, "/_rors?tenant=8", Some(LOOPBACK), None).await.text();
    assert!(html.contains("Nenhuma requisição recente do tenant 8."), "{html}");

    // Um valor que não é id de tenant vira erro, sem cair na lista de todas.
    let bad: Value = panel(&app, "/_rors/api/requests?tenant=abc", Some(LOOPBACK), None).await.json();
    assert!(bad["error"].as_str().is_some_and(|e| e.contains("?tenant=")), "{bad}");
    assert_eq!(bad["requests"], serde_json::json!([]), "{bad}");
}
