//! Tokens de API pessoais (gerado por `rors generate api-tokens`).

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(__CRATE__::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Um cliente logado numa conta nova (fictícia).
async fn signed_in<'a>(app: &'a TestApp, email: &str) -> TestClient<'a> {
    let client = app.client();
    let account = json!({ "email": email, "password": PASSWORD });
    client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED);
    client
}

const PASSWORD: &str = "cavalo correto bateria grampo";

/// Uma requisição só com o token, sem cookies; com corpo JSON em `POST`.
async fn with_token(app: &TestApp, method: &str, uri: &str, token: &str) -> TestResponse {
    let mut req = Request::builder().method(method).uri(uri).header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = if method == "POST" {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(json!({ "name": "via token" }).to_string())
    } else {
        Body::empty()
    };
    app.request(req.body(body).expect("requisição válida")).await
}

async fn create_token(client: &TestClient<'_>, name: &str) -> Value {
    let res = client.post_json("/api_tokens", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    let cache = res.headers.get(header::CACHE_CONTROL).map(|v| v.as_bytes());
    assert_eq!(cache, Some(&b"no-store"[..]), "a resposta com o token não vai para cache");
    res.json()
}

#[tokio::test]
async fn a_token_is_shown_once_and_identifies_its_account() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    let created = create_token(&ana, "CI").await;
    let token = created["token"].as_str().expect("o token aparece na criação");
    assert!(token.starts_with("rors_pat_") && token.len() == 73, "{token}");
    assert!(created.get("token_hash").is_none(), "{created}");

    let current: Value =
        with_token(&app, "GET", "/api_tokens/current", token).await.assert_status(StatusCode::OK).json();
    assert_eq!((current["name"].clone(), current["id"].clone()), (json!("CI"), created["id"].clone()));
    assert!(current.get("token").is_none(), "o token não aparece de novo: {current}");

    let list: Value = ana.get("/api_tokens").await.assert_status(StatusCode::OK).json();
    assert_eq!(list.as_array().map(Vec::len), Some(1));
    assert!(!list.to_string().contains(token), "a lista não traz o segredo");
}

#[tokio::test]
async fn tokens_are_managed_only_through_the_session() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    let token = create_token(&ana, "CI").await["token"].as_str().expect("token").to_owned();
    app.post_json("/api_tokens", &json!({ "name": "x" })).await.assert_status(StatusCode::UNAUTHORIZED);
    with_token(&app, "GET", "/api_tokens", &token).await.assert_status(StatusCode::UNAUTHORIZED);
    with_token(&app, "POST", "/api_tokens", &token).await.assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_unknown_deleted_or_stale_token_is_a_401_that_asks_for_a_token() {
    let app = app().await;
    let tokens = ["rors_pat_abc".to_owned(), "rors_pat_".to_owned(), format!("rors_pat_{}", "0".repeat(64)), "a".repeat(64)];
    for token in &tokens {
        let res = with_token(&app, "GET", "/api_tokens/current", token).await.assert_status(StatusCode::UNAUTHORIZED);
        assert_eq!(res.headers.get(header::WWW_AUTHENTICATE).map(|v| v.as_bytes()), Some(&b"Bearer"[..]));
    }

    let ana = signed_in(&app, "ana@example.com").await;
    let created = create_token(&ana, "CI").await;
    let (id, token) = (created["id"].clone(), created["token"].as_str().expect("token").to_owned());
    let bia = signed_in(&app, "bia@example.com").await;
    bia.delete(&format!("/api_tokens/{id}")).await.assert_status(StatusCode::NOT_FOUND);
    with_token(&app, "GET", "/api_tokens/current", &token).await.assert_status(StatusCode::OK);
    ana.delete(&format!("/api_tokens/{id}")).await.assert_status(StatusCode::NO_CONTENT);
    with_token(&app, "GET", "/api_tokens/current", &token).await.assert_status(StatusCode::UNAUTHORIZED);

    // Trocar a senha invalida os tokens criados antes.
    let token = create_token(&ana, "deploy").await["token"].as_str().expect("token").to_owned();
    let change = json!({ "current_password": PASSWORD, "password": "outra senha bem comprida" });
    ana.put_json("/password", &change).await.assert_status(StatusCode::NO_CONTENT);
    with_token(&app, "GET", "/api_tokens/current", &token).await.assert_status(StatusCode::UNAUTHORIZED);
    // Criar um token novo apaga os que não valem mais: só o novo fica na lista.
    create_token(&ana, "novo").await;
    let list: Value = ana.get("/api_tokens").await.assert_status(StatusCode::OK).json();
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
}

#[tokio::test]
async fn token_requests_are_validated() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    for body in [
        json!({ "name": " " }),
        json!({ "name": "CI", "expires_in_days": 0 }),
        json!({ "name": "CI", "expires_in_days": 366 }),
    ] {
        let res = ana.post_json("/api_tokens", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"), "{body}");
    }
    let res = ana.post_json("/api_tokens", &json!({ "name": "CI", "user_id": 1 })).await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "campo desconhecido");
    let res = ana.post_json("/api_tokens", &json!({ "name": "CI", "scope": "admin" })).await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "escopo desconhecido");
}

#[tokio::test]
async fn a_token_is_read_only_unless_created_with_the_write_scope() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    assert_eq!(create_token(&ana, "leitura").await["scope"], "read", "o padrão é o menor privilégio");
    let created: Value = ana
        .post_json("/api_tokens", &json!({ "name": "deploy", "scope": "write" }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    assert_eq!(created["scope"], "write");
    let token = created["token"].as_str().expect("token");
    let current: Value =
        with_token(&app, "GET", "/api_tokens/current", token).await.assert_status(StatusCode::OK).json();
    assert_eq!(current["scope"], "write");
}

#[tokio::test]
async fn a_token_can_be_limited_to_some_resources() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    let body = json!({ "name": "relatórios", "resources": ["products", "orders", "products"] });
    let created: Value = ana.post_json("/api_tokens", &body).await.assert_status(StatusCode::CREATED).json();
    assert_eq!(created["resources"], json!(["orders", "products"]), "sem repetição, em ordem");
    // O próprio token se vê, mesmo restrito.
    let token = created["token"].as_str().expect("token");
    let current: Value =
        with_token(&app, "GET", "/api_tokens/current", token).await.assert_status(StatusCode::OK).json();
    assert_eq!(current["resources"], json!(["orders", "products"]));
    assert_eq!(create_token(&ana, "todos").await["resources"], Value::Null, "sem o campo, todos os recursos");

    for resources in [json!([]), json!(["Products"]), json!(["a b"]), json!((0..21).map(|i| format!("r{i}")).collect::<Vec<_>>())] {
        let body = json!({ "name": "x", "resources": resources });
        let res = ana.post_json("/api_tokens", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"), "{body}");
    }
}

#[tokio::test]
async fn a_token_can_be_limited_to_some_actions() {
    let app = app().await;
    let ana = signed_in(&app, "ana@example.com").await;
    let body = json!({ "name": "consulta", "actions": ["api.v1.orders.show", "api.v1.orders.index", "api.v1.orders.show"] });
    let created: Value = ana.post_json("/api_tokens", &body).await.assert_status(StatusCode::CREATED).json();
    assert_eq!(created["actions"], json!(["api.v1.orders.index", "api.v1.orders.show"]), "sem repetição, em ordem");
    assert_eq!(create_token(&ana, "todas").await["actions"], Value::Null, "sem o campo, todas as actions");
    // O próprio token se vê, mesmo restrito.
    let token = created["token"].as_str().expect("token");
    let current: Value =
        with_token(&app, "GET", "/api_tokens/current", token).await.assert_status(StatusCode::OK).json();
    assert_eq!(current["actions"], json!(["api.v1.orders.index", "api.v1.orders.show"]));

    for actions in [json!([]), json!(["orders"]), json!(["Api.v1"]), json!(["a.b,c.d"]), json!((0..51).map(|i| format!("a.r{i}")).collect::<Vec<_>>())] {
        let body = json!({ "name": "x", "actions": actions });
        let res = ana.post_json("/api_tokens", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"), "{body}");
    }
}
