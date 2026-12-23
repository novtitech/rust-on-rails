//! Limite de requisições (docs/09 §9.6, ADR 0013), ponta a ponta.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use std::net::SocketAddr;

use rors::axum::body::Body;
use rors::axum::extract::ConnectInfo;
use rors::axum::http::{Request, StatusCode};
use rors::testing::TestApp;
use toml::Value;

/// Uma action com o próprio limite (ADR 0141).
#[rors::action(GET "/limitada", name = "test.limited", rate_limit = "2/min")]
pub async fn limited() -> rors::Json<&'static str> {
    rors::Json("ok")
}

fn rule(name: &str, path: &str, limit: &str) -> Value {
    let mut t = toml::Table::new();
    t.insert("name".into(), name.into());
    t.insert("path".into(), path.into());
    t.insert("limit".into(), limit.into());
    Value::Table(t)
}

fn get_from(path: &str, peer: &str, xff: Option<&str>) -> Request<Body> {
    request("GET", path, peer, xff)
}

fn request(method: &str, path: &str, peer: &str, xff: Option<&str>) -> Request<Body> {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(v) = xff {
        req = req.header("x-forwarded-for", v);
    }
    let mut req = req.body(Body::empty()).expect("requisição válida");
    let addr: SocketAddr = match peer.parse::<std::net::IpAddr>().expect("IP") {
        std::net::IpAddr::V4(v4) => SocketAddr::from((v4, 4000)),
        std::net::IpAddr::V6(v6) => SocketAddr::from((v6, 4000)),
    };
    req.extensions_mut().insert(ConnectInfo(addr));
    req
}

#[tokio::test]
async fn requests_above_the_limit_get_429_per_client_ip() {
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![rule("produtos", "/products", "2/min")]));
    for _ in 0..2 {
        app.request(get_from("/products", "203.0.113.1", None)).await.assert_status(StatusCode::OK);
    }
    let res = app.request(get_from("/products", "203.0.113.1", None)).await;
    let res = res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    assert_eq!(res.header("retry-after"), Some("30"));
    assert_eq!(res.header("ratelimit-policy"), Some("\"produtos\";q=2;w=60"));
    assert!(res.header("content-security-policy").is_some(), "a recusa leva os cabeçalhos de segurança");
    // Outro cliente e outro path não são afetados.
    app.request(get_from("/products", "203.0.113.2", None)).await.assert_status(StatusCode::OK);
    app.request(get_from("/", "203.0.113.1", None)).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn forwarded_for_counts_only_behind_trusted_proxies() {
    let rules = vec![rule("tudo", "/", "1/min")];
    let direct = TestApp::new(hello::app().set("security.rate_limit.rules", rules.clone()));
    direct.request(get_from("/", "203.0.113.9", Some("198.51.100.1"))).await.assert_status(StatusCode::OK);
    // Sem proxy confiável o XFF é ignorado: trocar o cabeçalho não escapa do limite.
    let res = direct.request(get_from("/", "203.0.113.9", Some("198.51.100.2"))).await;
    res.assert_status(StatusCode::TOO_MANY_REQUESTS);

    let proxied = TestApp::new(
        hello::app()
            .set("security.rate_limit.rules", rules)
            .set("security.rate_limit.trusted_proxies", vec!["10.0.0.0/8"]),
    );
    proxied.request(get_from("/", "10.0.0.2", Some("198.51.100.1"))).await.assert_status(StatusCode::OK);
    proxied.request(get_from("/", "10.0.0.2", Some("198.51.100.2"))).await.assert_status(StatusCode::OK);
    let res = proxied.request(get_from("/", "10.0.0.2", Some("198.51.100.1"))).await;
    res.assert_status(StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn disabling_the_limit_outside_local_envs_needs_a_reason_and_bad_rules_fail_boot() {
    let err = hello::app().env("production").set("security.rate_limit.enabled", false).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-003"), "{err}");
    let err = hello::app().set("security.rate_limit.rules", vec![rule("x", "/", "10/semana")]).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004"), "{err}");
}

#[tokio::test]
async fn head_is_limited_with_get_and_ipv6_counts_by_64_prefix() {
    let mut get_only = rule("leitura", "/products", "1/min");
    if let Value::Table(t) = &mut get_only {
        t.insert("methods".into(), vec!["GET"].into());
    }
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![get_only, rule("tudo", "/", "1/min")]));
    app.request(get_from("/products", "203.0.113.1", None)).await.assert_status(StatusCode::OK);
    let res = app.request(request("HEAD", "/products", "203.0.113.1", None)).await;
    res.assert_status(StatusCode::TOO_MANY_REQUESTS);

    app.request(get_from("/", "2001:db8:1:2::1", None)).await.assert_status(StatusCode::OK);
    // Outro endereço do mesmo /64: mesmo cliente.
    let res = app.request(get_from("/", "2001:db8:1:2::99", None)).await;
    res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    app.request(get_from("/", "2001:db8:1:3::1", None)).await.assert_status(StatusCode::OK);
    // O health check não entra no limite.
    for _ in 0..3 {
        app.request(get_from("/up", "2001:db8:1:2::1", None)).await.assert_status(StatusCode::OK);
    }
}

/// A ordem da pilha (ADR 0056): as métricas e o request id ficam por fora do limite, então a
/// recusa `429` é medida e identificada como qualquer outra resposta.
#[tokio::test]
async fn refusals_are_measured_and_carry_the_request_id() {
    const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";
    let app = TestApp::new(
        hello::app()
            .set("metrics.token", TOKEN)
            .set("security.rate_limit.rules", vec![rule("produtos", "/products", "1/min")]),
    );
    app.request(get_from("/products", "203.0.113.9", None)).await.assert_status(StatusCode::OK);
    let res = app.request(get_from("/products", "203.0.113.9", None)).await;
    let res = res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert!(res.header("x-request-id").is_some(), "a recusa leva o request id");

    let scrape = Request::builder()
        .uri("/metrics")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("requisição válida");
    let text = app.request(scrape).await.assert_status(StatusCode::OK).text();
    let labels = r#"http_request_method="GET",http_route="/products",http_response_status_code="429",rors_action="products.index",rors_slice="catalog""#;
    assert!(text.contains(&format!("http_server_request_duration_seconds_count{{{labels}}} 1")), "{text}");
}

#[tokio::test]
async fn an_exponential_penalty_blocks_the_client_for_a_whole_window() {
    let mut login = rule("login", "/products", "2/min");
    if let Value::Table(t) = &mut login {
        t.insert("penalty".into(), "exponential".into());
    }
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![login]));
    for _ in 0..2 {
        app.request(get_from("/products", "203.0.113.9", None)).await.assert_status(StatusCode::OK);
    }
    let res = app.request(get_from("/products", "203.0.113.9", None)).await;
    let res = res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    // Sem penalidade seriam 30 s (a próxima célula); com ela, a janela inteira.
    assert_eq!(res.header("retry-after"), Some("60"));
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    app.request(get_from("/products", "203.0.113.10", None)).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn a_rule_can_target_one_action_by_name() {
    let mut show = toml::Table::new();
    show.insert("name".into(), "categoria".into());
    show.insert("action".into(), "categories.show".into());
    show.insert("limit".into(), "1/min".into());
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![Value::Table(show)]));
    let status = |res: rors::testing::TestResponse| res.status;
    assert_ne!(
        status(app.request(get_from("/categories/1", "203.0.113.20", None)).await),
        StatusCode::TOO_MANY_REQUESTS
    );
    let res = app.request(get_from("/categories/2", "203.0.113.20", None)).await;
    let res = res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.header("ratelimit-policy"), Some("\"categoria\";q=1;w=60"));
    // `/categories/stats` também casaria com `{id}`, mas o roteador escolhe a rota literal.
    for _ in 0..3 {
        let res = app.request(get_from("/categories/stats", "203.0.113.20", None)).await;
        assert_ne!(res.status, StatusCode::TOO_MANY_REQUESTS);
    }
    assert_ne!(status(app.request(get_from("/categories", "203.0.113.20", None)).await), StatusCode::TOO_MANY_REQUESTS);

    let mut unknown = toml::Table::new();
    unknown.insert("name".into(), "x".into());
    unknown.insert("action".into(), "nao.existe".into());
    unknown.insert("limit".into(), "1/min".into());
    let err = hello::app().set("security.rate_limit.rules", vec![Value::Table(unknown.clone())]).build().unwrap_err();
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains("nao.existe"), "{err}");
    unknown.insert("action".into(), "categories.show".into());
    unknown.insert("path".into(), "/categories".into());
    let err = hello::app().set("security.rate_limit.rules", vec![Value::Table(unknown)]).build().unwrap_err();
    assert!(err.to_string().contains("tire `path` e `methods`"), "{err}");
}

#[tokio::test]
async fn an_action_rate_limit_applies_per_ip_only_to_its_route() {
    let app = TestApp::new(hello::app());
    for _ in 0..2 {
        app.request(get_from("/limitada", "203.0.113.30", None)).await.assert_status(StatusCode::OK);
    }
    let res = app.request(get_from("/limitada", "203.0.113.30", None)).await;
    let res = res.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.header("ratelimit-policy"), Some("\"action.test.limited\";q=2;w=60"));
    assert!(res.text().contains("RORS-SEC-005"), "{}", res.text());
    // Outro IP tem a própria cota; outra rota segue só a regra global.
    app.request(get_from("/limitada", "203.0.113.31", None)).await.assert_status(StatusCode::OK);
    for _ in 0..3 {
        let res = app.request(get_from("/products", "203.0.113.30", None)).await;
        assert_ne!(res.status, StatusCode::TOO_MANY_REQUESTS);
    }
    let route = app.app().routes().find("test.limited").map(rors::RouteInfo::from).expect("rota");
    assert_eq!(route.rate_limit, Some("2/min"));

    // `security.rate_limit.enabled = false` desliga todos os limites, também os das actions.
    let off = TestApp::new(hello::app().set("security.rate_limit.enabled", false));
    for _ in 0..3 {
        off.request(get_from("/limitada", "203.0.113.32", None)).await.assert_status(StatusCode::OK);
    }
}

#[tokio::test]
async fn token_key_limits_each_bearer_token_on_its_own_across_ips() {
    let mut api = rule("api", "/products", "1/min");
    if let Value::Table(t) = &mut api {
        t.insert("key".into(), Value::Array(vec!["token".into()]));
    }
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![api]));
    let with_token = |peer: &str, token: &str| {
        let mut req = get_from("/products", peer, None);
        let value = format!("Bearer {token}").parse().expect("cabeçalho válido");
        req.headers_mut().insert("authorization", value);
        req
    };
    app.request(with_token("203.0.113.1", "token-a")).await.assert_status(StatusCode::OK);
    // O mesmo token, de outro IP, já gastou a cota; outro token tem a própria.
    let res = app.request(with_token("203.0.113.2", "token-a")).await.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    app.request(with_token("203.0.113.1", "token-b")).await.assert_status(StatusCode::OK);
    // Sem token, todos dividem a chave `-`: omitir o token não escapa da regra.
    app.request(get_from("/products", "203.0.113.3", None)).await.assert_status(StatusCode::OK);
    app.request(get_from("/products", "203.0.113.4", None)).await.assert_status(StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn query_key_limits_each_parameter_value_whatever_the_encoding() {
    let mut reset = rule("reset", "/", "1/min");
    if let Value::Table(t) = &mut reset {
        t.insert("key".into(), Value::Array(vec!["query:email".into()]));
    }
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![reset]));
    app.request(get_from("/?email=ana@exemplo.com", "203.0.113.1", None)).await.assert_status(StatusCode::OK);
    // O mesmo valor, codificado de outro jeito e de outro IP, já gastou a cota.
    let res = app
        .request(get_from("/?email=ana%40exemplo.com&x=1", "203.0.113.2", None))
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    app.request(get_from("/?email=bia@exemplo.com", "203.0.113.1", None)).await.assert_status(StatusCode::OK);
    // Sem o parâmetro, todos dividem a chave `-`.
    app.request(get_from("/", "203.0.113.3", None)).await.assert_status(StatusCode::OK);
    app.request(get_from("/?outro=1", "203.0.113.4", None)).await.assert_status(StatusCode::TOO_MANY_REQUESTS);

    let mut bad = rule("reset", "/", "1/min");
    if let Value::Table(t) = &mut bad {
        t.insert("key".into(), Value::Array(vec!["query:e mail".into()]));
    }
    let err = hello::app().set("security.rate_limit.rules", vec![bad]).build().expect_err("nome inválido").to_string();
    assert!(err.contains("RORS-SEC-004") && err.contains("parâmetro `e mail` inválido"), "{err}");
}

#[tokio::test]
async fn unknown_rate_limit_key_lists_token_among_the_options() {
    let mut bad = rule("api", "/products", "1/min");
    if let Value::Table(t) = &mut bad {
        t.insert("key".into(), Value::Array(vec!["usuario".into()]));
    }
    let err = hello::app().set("security.rate_limit.rules", vec![bad]).build().expect_err("chave desconhecida");
    let err = err.to_string();
    assert!(
        err.contains("RORS-SEC-004")
            && err.contains("`ip`, `path`, `token`, `user`, `tenant`, `header:<nome>` ou `query:<nome>`"),
        "{err}"
    );
}

/// O cookie de sessão de quem fez login como `user` (o login fictício do `hello`).
async fn session_of(app: &TestApp, user: &str) -> String {
    let req = Request::post("/conta/login")
        .header("content-type", "application/json")
        .body(Body::from(serde_json::json!({ "user": user }).to_string()))
        .expect("requisição válida");
    let res = app.request(req).await.assert_status(StatusCode::NO_CONTENT);
    format!("__Host-rors_session={}", res.cookie("__Host-rors_session").expect("sessão"))
}

fn get_as(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut req = Request::get(path);
    if let Some(cookie) = cookie {
        req = req.header("cookie", cookie);
    }
    req.body(Body::empty()).expect("requisição válida")
}

#[tokio::test]
async fn a_rule_can_key_on_the_logged_in_user() {
    let mut by_user = rule("por_usuario", "/products", "2/min");
    if let Value::Table(t) = &mut by_user {
        t.insert("key".into(), Value::Array(vec!["user".into()]));
    }
    let app = TestApp::new(hello::app().set("security.rate_limit.rules", vec![by_user]));
    let ana = session_of(&app, "ana").await;
    for _ in 0..2 {
        app.request(get_as("/products", Some(&ana))).await.assert_status(StatusCode::OK);
    }
    let res = app.request(get_as("/products", Some(&ana))).await.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-005"));
    assert_eq!(res.header("ratelimit-policy"), Some("\"por_usuario\";q=2;w=60"));
    // Outro usuário tem a própria cota, e quem não fez login fica fora da regra.
    let bia = session_of(&app, "bia").await;
    app.request(get_as("/products", Some(&bia))).await.assert_status(StatusCode::OK);
    for _ in 0..3 {
        app.request(get_as("/products", None)).await.assert_status(StatusCode::OK);
    }
}
