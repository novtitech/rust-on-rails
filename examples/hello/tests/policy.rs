//! Autorização (ADR 0025): `authorize!` com a policy `catalog::policy::delete`.
#![expect(clippy::expect_used, reason = "cookies e requisições montados no próprio teste")]

use hello::features::catalog::Product;
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::TestApp;
use serde_json::json;

const SESSION: &str = "__Host-rors_session";
const SECRET: &str = "__Host-rors_csrf";
const XSRF: &str = "XSRF-TOKEN";

/// Cookies e token contra CSRF de uma sessão logada como `user`.
struct Login {
    session: String,
    secret: String,
    token: String,
}

async fn login(app: &TestApp, user: &str) -> Login {
    let req = Request::builder()
        .method("POST")
        .uri("/conta/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user": user }).to_string()))
        .expect("requisição");
    let res = app.request(req).await.assert_status(StatusCode::NO_CONTENT);
    Login {
        session: res.cookie(SESSION).expect("sessão"),
        secret: res.cookie(SECRET).expect("segredo do CSRF"),
        token: res.cookie(XSRF).expect("token contra CSRF"),
    }
}

async fn delete_as(app: &TestApp, login: &Login, id: u64) -> rors::testing::TestResponse {
    let req = Request::builder()
        .method("DELETE")
        .uri(format!("/products/{id}"))
        .header(header::COOKIE, format!("{SESSION}={}; {SECRET}={}", login.session, login.secret))
        .header("x-xsrf-token", &login.token)
        .body(Body::empty())
        .expect("requisição");
    app.request(req).await
}

async fn product(app: &TestApp) -> Product {
    app.post_json("/products", &json!({ "name": "Café", "price_cents": 1_000, "stock": 1 }))
        .await
        .assert_status(StatusCode::CREATED)
        .json()
}

#[tokio::test]
async fn deleting_a_product_requires_login() {
    let app = TestApp::new(hello::app());
    let p = product(&app).await;
    let res = app.delete(&format!("/products/{}", p.id)).await.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-401"));
}

#[tokio::test]
async fn the_policy_denies_other_users_with_a_generic_403() {
    let app = TestApp::new(hello::app());
    let p = product(&app).await;
    let ana = login(&app, "ana").await;
    let res = delete_as(&app, &ana, p.id).await.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-021"));
    assert!(!res.text().contains("only_admin"), "o motivo fica no log: {}", res.text());
    app.get(&format!("/products/{}", p.id)).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn the_policy_allows_admin() {
    let app = TestApp::new(hello::app());
    let p = product(&app).await;
    let admin = login(&app, "admin").await;
    delete_as(&app, &admin, p.id).await.assert_status(StatusCode::NO_CONTENT);
    app.get(&format!("/products/{}", p.id)).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn routes_record_how_each_action_is_authorized() {
    let app = TestApp::new(hello::app());
    let infos = app.app().routes().infos();
    let authz = |name: &str| {
        let info = infos.iter().find(|r| r.name == name).expect(name);
        serde_json::to_value(info.authz).expect("serializa")
    };
    assert_eq!(authz("products.delete"), "authorized");
    assert_eq!(authz("contact.create"), "skipped");
    let contact = infos.iter().find(|r| r.name == "contact.create").expect("rota");
    assert_eq!(contact.skip_authz, Some("formulário de contato"));
    assert_eq!(authz("products.create"), "unchecked");
}

/// Lacuna 4 do ADR 0066 (ADR 0070): com `Body`, a autorização vem antes da leitura do corpo.
#[tokio::test]
async fn with_body_the_policy_runs_before_the_body_is_read() {
    let app = TestApp::new(hello::app());
    let p = product(&app).await;
    let uri = format!("/products/{}/stock", p.id);

    let anonymous = app.client();
    let res = anonymous.patch_json(&uri, &json!({})).await.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-401"));

    let ana = app.client();
    ana.post_json("/conta/login", &json!({ "user": "ana" })).await.assert_status(StatusCode::NO_CONTENT);
    for body in [json!({}), json!({ "stock": "muitos" }), json!({ "outro": 1 })] {
        let res = ana.patch_json(&uri, &body).await.assert_status(StatusCode::FORBIDDEN);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-021"));
        assert!(!res.text().contains("stock"), "o 403 não revela o formato do corpo: {}", res.text());
    }

    let admin = app.client();
    admin.post_json("/conta/login", &json!({ "user": "admin" })).await.assert_status(StatusCode::NO_CONTENT);
    let res = admin.patch_json(&uri, &json!({})).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-422"));
    let res = admin.patch_json(&uri, &json!({ "stock": -1 })).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res.text().contains("não pode ser negativo"), "{}", res.text());
    let updated: Product = admin.patch_json(&uri, &json!({ "stock": 7 })).await.assert_status(StatusCode::OK).json();
    assert_eq!(updated.stock, 7);
}

#[tokio::test]
async fn body_rejects_a_non_json_content_type_before_the_action() {
    let app = TestApp::new(hello::app());
    let p = product(&app).await;
    let admin = app.client();
    admin.post_json("/conta/login", &json!({ "user": "admin" })).await.assert_status(StatusCode::NO_CONTENT);
    let req = Request::builder()
        .method("PATCH")
        .uri(format!("/products/{}/stock", p.id))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("stock=7"))
        .expect("requisição");
    let res = admin.request(req).await.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-415"));
}
