//! Proteções HTTP padrão (docs/09, ADR 0012): CSRF e cabeçalhos de segurança, ponta a ponta.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::TestApp;
use serde_json::json;

fn app() -> TestApp {
    TestApp::new(hello::app())
}

fn post_product(extra: &[(&str, &str)]) -> Request<Body> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut req = Request::builder().method("POST").uri("/products").header("content-type", "application/json");
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    req.body(Body::from(json!({ "name": format!("Meia {n}"), "price_cents": 1990 }).to_string()))
        .expect("requisição válida")
}

#[tokio::test]
async fn cross_site_state_change_is_refused_with_problem_json() {
    let res = app().request(post_product(&[("sec-fetch-site", "cross-site")])).await;
    let res = res.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-002"));
    assert_eq!(res.header("x-content-type-options"), Some("nosniff"), "a recusa também leva os cabeçalhos");
    assert!(res.header("x-request-id").is_some());
}

#[tokio::test]
async fn same_origin_and_non_browser_clients_pass() {
    let app = app();
    app.request(post_product(&[("sec-fetch-site", "same-origin")])).await.assert_status(StatusCode::CREATED);
    app.request(post_product(&[("host", "loja.test"), ("origin", "http://loja.test")]))
        .await
        .assert_status(StatusCode::CREATED);
    app.request(post_product(&[])).await.assert_status(StatusCode::CREATED);
    let res = app.request(post_product(&[("host", "loja.test"), ("origin", "https://mal.test")])).await;
    assert_eq!(res.assert_status(StatusCode::FORBIDDEN).problem_code().as_deref(), Some("RORS-SEC-002"));
}

#[tokio::test]
async fn trusted_origins_and_exemptions_are_configurable() {
    let app = TestApp::new(hello::app().set("security.csrf.trusted_origins", vec!["https://admin.loja.test"]));
    app.request(post_product(&[("sec-fetch-site", "same-site"), ("origin", "https://admin.loja.test")]))
        .await
        .assert_status(StatusCode::CREATED);

    let off = TestApp::new(hello::app().set("security.csrf.enabled", false));
    off.request(post_product(&[("sec-fetch-site", "cross-site")])).await.assert_status(StatusCode::CREATED);
}

#[tokio::test]
async fn every_response_carries_a_strict_csp_with_a_fresh_nonce() {
    let app = app();
    let first = app.get("/").await.assert_status(StatusCode::OK);
    let second = app.get("/").await;
    let csp = first.header("content-security-policy").expect("CSP").to_owned();
    assert!(csp.contains("'strict-dynamic'") && !csp.contains("unsafe-inline"), "{csp}");
    assert_ne!(Some(csp.as_str()), second.header("content-security-policy"), "um nonce por requisição");
    // A página usa o nonce da própria requisição no script inline.
    let nonce = csp.split("'nonce-").nth(1).and_then(|s| s.split('\'').next()).expect("nonce na CSP");
    assert!(first.text().contains(&format!("nonce=\"{nonce}\"")), "{}", first.text());
    assert_eq!(first.header("referrer-policy"), Some("strict-origin-when-cross-origin"));
    assert!(first.header("strict-transport-security").is_none(), "HSTS só em produção");
    let not_found = app.get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    assert!(not_found.header("content-security-policy").is_some());
}

#[test]
fn production_refuses_to_boot_with_protections_off_and_no_reason() {
    let err = hello::app().env("production").set("security.csrf.enabled", false).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-003"), "{err}");
    let err = hello::app().set("security.csrf.trusted_origins", vec!["admin.loja.test"]).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004"), "{err}");
}

#[tokio::test]
async fn panics_and_timeouts_also_carry_the_security_headers() {
    use rors::axum::routing::get;
    let app = TestApp::new(hello::app().set("web.timeout", "50ms").routes(|r| {
        r.route("/boom", get(|| async { panic!("falha de teste") }))
            .route("/slow", get(|| async { tokio::time::sleep(std::time::Duration::from_secs(5)).await }))
    }));
    for (path, status) in [("/boom", StatusCode::INTERNAL_SERVER_ERROR), ("/slow", StatusCode::SERVICE_UNAVAILABLE)] {
        let res = app.get(path).await.assert_status(status);
        assert!(res.header("content-security-policy").is_some(), "{path}");
        assert_eq!(res.header("x-content-type-options"), Some("nosniff"), "{path}");
    }
}

/// HTTPS embutido (ADR 0027): certificado inválido impede o boot, sem mostrar conteúdo de chave.
#[test]
fn boot_fails_when_the_tls_certificate_cannot_be_read() {
    let err = hello::app()
        .env("test")
        .set("server.tls.cert", "config/nao-existe.pem")
        .set("server.tls.key", "config/nao-existe.key")
        .build()
        .expect_err("boot");
    let text = err.to_string();
    assert!(text.contains("RORS-TLS-001") && text.contains("server.tls.cert"), "{text}");
}

/// `[[security.csrf.skip]]` com um path e um motivo.
fn skip(path: &str) -> toml::Value {
    let mut entry = toml::Table::new();
    entry.insert("path".into(), path.into());
    entry.insert("reason".into(), "assinado por HMAC".into());
    toml::Value::Array(vec![toml::Value::Table(entry)])
}

#[tokio::test]
async fn an_exemption_over_an_action_that_reads_the_session_cookie_refuses_to_boot() {
    // `POST /conta/tema` recebe `Session`: isentá-la de CSRF a deixaria aberta a outro site.
    let err = hello::app().set("security.csrf.skip", skip("/conta")).build().unwrap_err().to_string();
    assert!(err.contains("RORS-SEC-001"), "{err}");
    assert!(err.contains("account.theme") && err.contains("POST /conta/tema"), "{err}");
    assert!(err.contains("assinado por HMAC"), "o motivo da isenção aparece: {err}");
    assert!(err.contains("está em `[[security.csrf.skip]]` (\"assinado por HMAC\")"), "{err}");
    // Um parâmetro da rota também cai sob a isenção: `DELETE /products/{id}` recebe `Session`.
    let err = hello::app().set("security.csrf.skip", skip("/products/7")).build().unwrap_err().to_string();
    assert!(err.contains("RORS-SEC-001") && err.contains("products.delete"), "{err}");

    // Sem a proteção ligada, quem decide é o `RORS-SEC-003`; isenção sem sessão sobe.
    hello::app().set("security.csrf.skip", skip("/conta")).set("security.csrf.enabled", false).build().expect("sobe");
    hello::app().set("security.csrf.skip", skip("/webhooks")).build().expect("sobe");
}

#[tokio::test]
async fn permissions_policy_denies_powerful_features_by_default_and_is_configurable() {
    let page = app().get("/").await.assert_status(StatusCode::OK);
    let policy = page.header("permissions-policy").expect("cabeçalho padrão").to_owned();
    assert!(
        policy.contains("camera=()") && policy.contains("geolocation=()") && policy.contains("payment=()"),
        "{policy}"
    );
    let not_found = app().get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(not_found.header("permissions-policy"), Some(policy.as_str()), "também nas respostas de erro");

    let custom = TestApp::new(hello::app().set("security.headers.permissions_policy", "geolocation=(self)"));
    assert_eq!(custom.get("/").await.header("permissions-policy"), Some("geolocation=(self)"));
    let off = TestApp::new(hello::app().set("security.headers.permissions_policy", ""));
    assert!(off.get("/").await.header("permissions-policy").is_none(), "vazio desliga");

    let err = hello::app().set("security.headers.permissions_policy", "camera=()\nx").build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains("permissions_policy"), "{err}");
}

#[tokio::test]
async fn coep_is_opt_in_and_only_accepts_known_values() {
    assert!(app().get("/").await.header("cross-origin-embedder-policy").is_none(), "desligado por padrão");
    for value in ["require-corp", "credentialless"] {
        let on = TestApp::new(hello::app().set("security.headers.coep", value));
        assert_eq!(on.get("/").await.header("cross-origin-embedder-policy"), Some(value));
        let not_found = on.get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
        assert_eq!(not_found.header("cross-origin-embedder-policy"), Some(value), "também nas respostas de erro");
    }
    let err = hello::app().set("security.headers.coep", "unsafe-none").build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains("security.headers.coep"), "{err}");
}

#[tokio::test]
async fn trusted_types_are_opt_in_and_need_the_csp() {
    let csp =
        |app: TestApp| async move { app.get("/").await.header("content-security-policy").unwrap_or("").to_owned() };
    assert!(!csp(app()).await.contains("trusted-types"), "desligado por padrão");
    let on = csp(TestApp::new(hello::app().set("security.headers.trusted_types", true))).await;
    assert!(on.ends_with("; require-trusted-types-for 'script'"), "{on}");
    assert!(on.contains("'strict-dynamic'"), "o resto da CSP continua: {on}");

    let err = hello::app()
        .set("security.headers.trusted_types", true)
        .set("security.headers.csp", "")
        .set("security.allow_insecure.csp", "teste")
        .build()
        .unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains("trusted_types"), "{err}");
}

#[tokio::test]
async fn the_browser_reports_csp_violations_to_a_csrf_exempt_endpoint() {
    let app = TestApp::new(hello::app().set("metrics.token", "token-de-teste-com-mais-de-32-caracteres"));
    let csp = app.get("/").await.header("content-security-policy").expect("CSP").to_owned();
    assert!(csp.ends_with("; report-uri /_rors/csp-report"), "{csp}");

    // Como o navegador envia: mesma origem, com o cookie da sessão e sem token.
    let page = app.get("/").await;
    let cookie = page.header("set-cookie").map(|c| c.split(';').next().unwrap_or("").to_owned()).unwrap_or_default();
    let report = r#"{"csp-report": {"document-uri": "https://loja.test/conta?token=segredo",
        "effective-directive": "frame-src", "blocked-uri": "https://mal.test/x"}}"#;
    let req = Request::builder()
        .method("POST")
        .uri("/_rors/csp-report")
        .header("content-type", "application/csp-report")
        .header("sec-fetch-site", "same-origin")
        .header("cookie", cookie)
        .body(Body::from(report))
        .expect("requisição");
    app.request(req).await.assert_status(StatusCode::NO_CONTENT);

    let req = Request::builder()
        .uri("/metrics")
        .header("authorization", "Bearer token-de-teste-com-mais-de-32-caracteres")
        .body(Body::empty())
        .expect("requisição");
    let metrics = app.request(req).await.assert_status(StatusCode::OK).text();
    assert!(metrics.contains(r#"rors_csp_violations_total{directive="frame-src"} "#), "{metrics}");

    let off = TestApp::new(hello::app().set("security.headers.csp_report_path", ""));
    assert!(!off.get("/").await.header("content-security-policy").unwrap_or("").contains("report-uri"));
    let err = hello::app().set("security.headers.csp_report_path", "/../x").build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains("csp_report_path"), "{err}");
}

fn with_origin(method: &str, uri: &str, origin: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::builder().method(method).uri(uri).header("origin", origin);
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    req.body(Body::empty()).expect("requisição válida")
}

#[tokio::test]
async fn cors_is_off_until_origins_are_listed() {
    let res = app().request(with_origin("GET", "/products", "https://app.exemplo.com", &[])).await;
    assert!(res.header("access-control-allow-origin").is_none(), "sem `origins`, nenhum cabeçalho CORS");
    let pre = app()
        .request(with_origin(
            "OPTIONS",
            "/products",
            "https://app.exemplo.com",
            &[("access-control-request-method", "POST")],
        ))
        .await;
    assert!(pre.header("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn cors_allows_only_listed_origins_methods_and_headers_on_covered_paths() {
    let app = TestApp::new(
        hello::app()
            .set("security.cors.origins", vec!["https://app.exemplo.com"])
            .set("security.cors.paths", vec!["/products"]),
    );
    let ok = app.request(with_origin("GET", "/products", "https://app.exemplo.com", &[])).await;
    assert_eq!(ok.header("access-control-allow-origin"), Some("https://app.exemplo.com"));
    assert!(ok.header("vary").is_some_and(|v| v.contains("Origin")), "{:?}", ok.header("vary"));
    assert!(ok.header("access-control-allow-credentials").is_none(), "sem credenciais por padrão");

    let other = app.request(with_origin("GET", "/products", "https://mal.exemplo.net", &[])).await;
    assert!(other.header("access-control-allow-origin").is_none());
    let uncovered = app.request(with_origin("GET", "/", "https://app.exemplo.com", &[])).await;
    assert!(uncovered.header("access-control-allow-origin").is_none(), "fora de `paths`");

    let preflight = |headers: &'static [(&'static str, &'static str)]| {
        app.request(with_origin("OPTIONS", "/products", "https://app.exemplo.com", headers))
    };
    let pre =
        preflight(&[("access-control-request-method", "POST"), ("access-control-request-headers", "Content-Type")])
            .await
            .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(pre.header("access-control-allow-origin"), Some("https://app.exemplo.com"));
    assert_eq!(pre.header("access-control-allow-methods"), Some("GET, POST, PUT, PATCH, DELETE"));
    assert_eq!(pre.header("access-control-allow-headers"), Some("authorization, content-type"));
    assert_eq!(pre.header("access-control-max-age"), Some("600"));
    assert_eq!(pre.header("x-content-type-options"), Some("nosniff"), "o preflight também leva os cabeçalhos");
    for denied in [
        &[("access-control-request-method", "POST"), ("access-control-request-headers", "x-segredo")][..],
        &[("access-control-request-method", "CONNECT")][..],
    ] {
        let res = app.request(with_origin("OPTIONS", "/products", "https://app.exemplo.com", denied)).await;
        assert!(res.header("access-control-allow-origin").is_none(), "{denied:?}");
    }

    let any = TestApp::new(hello::app().set("security.cors.origins", vec!["*"]));
    let res = any.request(with_origin("GET", "/products", "https://qualquer.exemplo.org", &[])).await;
    assert_eq!(res.header("access-control-allow-origin"), Some("*"));
}

#[tokio::test]
async fn cors_exposes_only_the_listed_response_headers_to_accepted_origins() {
    let plain = TestApp::new(hello::app().set("security.cors.origins", vec!["https://app.exemplo.com"]));
    let res = plain.request(with_origin("GET", "/products", "https://app.exemplo.com", &[])).await;
    assert!(res.header("access-control-expose-headers").is_none(), "nada exposto por padrão");

    let app = TestApp::new(
        hello::app()
            .set("security.cors.origins", vec!["https://app.exemplo.com"])
            .set("security.cors.expose_headers", vec!["X-Total-Count", "etag", "x-total-count"]),
    );
    let res = app.request(with_origin("GET", "/products", "https://app.exemplo.com", &[])).await;
    assert_eq!(res.header("access-control-expose-headers"), Some("x-total-count, etag"));
    let other = app.request(with_origin("GET", "/products", "https://mal.exemplo.net", &[])).await;
    assert!(other.header("access-control-expose-headers").is_none(), "origem recusada não recebe a lista");
    let pre = app
        .request(with_origin(
            "OPTIONS",
            "/products",
            "https://app.exemplo.com",
            &[("access-control-request-method", "GET")],
        ))
        .await;
    assert!(pre.header("access-control-expose-headers").is_none(), "o preflight não expõe nada");

    for (value, hint) in [("*", "liste os cabeçalhos"), ("set-cookie", "set-cookie"), ("x total", "inválido")] {
        let err = hello::app()
            .set("security.cors.origins", vec!["https://app.exemplo.com"])
            .set("security.cors.expose_headers", vec![value])
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("RORS-SEC-004") && err.contains("expose_headers") && err.contains(hint), "{err}");
    }
}

#[tokio::test]
async fn cors_credentials_need_listed_and_csrf_trusted_origins() {
    let err = hello::app()
        .set("security.cors.origins", vec!["*"])
        .set("security.cors.credentials", true)
        .build()
        .unwrap_err()
        .to_string();
    assert!(err.contains("RORS-SEC-004") && err.contains("credentials"), "{err}");
    let err = hello::app()
        .set("security.cors.origins", vec!["https://app.exemplo.com"])
        .set("security.cors.credentials", true)
        .build()
        .unwrap_err()
        .to_string();
    assert!(err.contains("RORS-SEC-004") && err.contains("trusted_origins"), "{err}");
    let err = hello::app().set("security.cors.origins", vec!["app.exemplo.com/x"]).build().unwrap_err().to_string();
    assert!(err.contains("RORS-SEC-004") && err.contains("security.cors.origins"), "{err}");

    let app = TestApp::new(
        hello::app()
            .set("security.cors.origins", vec!["https://app.exemplo.com"])
            .set("security.csrf.trusted_origins", vec!["https://app.exemplo.com"])
            .set("security.cors.credentials", true),
    );
    let res = app.request(with_origin("GET", "/products", "https://app.exemplo.com", &[])).await;
    assert_eq!(res.header("access-control-allow-credentials"), Some("true"));
}
