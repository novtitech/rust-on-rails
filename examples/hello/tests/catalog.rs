//! Testes de integração ponta a ponta (sem abrir portas).

use std::time::Duration;

use hello::features::catalog::{Product, ProductRepo};
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::TestApp;
use serde_json::{Value, json};

fn app() -> TestApp {
    TestApp::new(hello::app())
}

#[tokio::test]
async fn health_check() {
    let res = app().get("/up").await.assert_status(StatusCode::OK);
    assert_eq!(res.text(), "ok");
}

#[tokio::test]
async fn home_uses_typed_settings_and_env() {
    let res = app().get("/").await.assert_status(StatusCode::OK);
    let html = res.text();
    assert!(html.contains("Loja Exemplo"), "{html}");
    assert!(html.contains("<code>test</code>"), "{html}");
}

#[tokio::test]
async fn lists_and_filters_products() {
    let app = app();
    let all: Vec<Product> = app.get("/products").await.assert_status(StatusCode::OK).json();
    assert_eq!(all.len(), 3);

    let filtered: Vec<Product> = app.get("/products?q=t%C3%AAnis").await.json();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].slug, "tenis-de-corrida");
}

#[tokio::test]
async fn page_size_comes_from_layered_config() {
    let app = TestApp::new(hello::app().set("settings.page_size", 2));
    let all: Vec<Product> = app.get("/products").await.json();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn show_product_and_not_found_cases() {
    let app = app();
    let p: Product = app.get("/products/2").await.assert_status(StatusCode::OK).json();
    assert_eq!(p.name, "Tênis de Corrida");

    let missing = app.get("/products/999").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(missing.header("content-type"), Some("application/problem+json"));
    assert_eq!(missing.problem_code().as_deref(), Some("RORS-WEB-404"));

    // id que não converte para o tipo → 404, e não 400/500
    app.get("/products/abc").await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn create_then_fetch_and_anonymous_delete_is_refused() {
    let app = app();
    let created: Product = app
        .post_json("/products", &json!({"name": "Café Especial", "price_cents": 3_500, "stock": 10}))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    assert_eq!(created.slug, "cafe-especial");

    let fetched: Product = app.get(&format!("/products/{}", created.id)).await.json();
    assert_eq!(fetched, created);

    // Apagar exige login e a policy (tests/policy.rs): sem sessão, `401`, e o produto fica.
    app.delete(&format!("/products/{}", created.id)).await.assert_status(StatusCode::UNAUTHORIZED);
    app.get(&format!("/products/{}", created.id)).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn validation_errors_are_reported_per_field() {
    let res = app()
        .post_json("/products", &json!({"name": "", "price_cents": -10}))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert_eq!(body["code"], "RORS-VAL-001");
    assert_eq!(body["errors"]["name"][0], "é obrigatório");
    assert_eq!(body["errors"]["price_cents"][0], "não pode ser negativo");
}

#[tokio::test]
async fn duplicate_name_is_a_validation_error() {
    let res = app()
        .post_json("/products", &json!({"name": "Boné", "price_cents": 100}))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert_eq!(body["errors"]["name"][0], "já existe um produto com este nome");
}

#[tokio::test]
async fn malformed_and_unexpected_bodies_become_problems() {
    let app = app();

    // campo desconhecido (mass assignment é impossível)
    let res = app
        .post_json("/products", &json!({"name": "X", "price_cents": 1, "admin": true}))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-422"));

    // JSON quebrado
    let req = Request::post("/products").header("content-type", "application/json").body(Body::from("{")).unwrap();
    let res = app.request(req).await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));

    // sem content-type
    let req = Request::post("/products").body(Body::from("{}")).unwrap();
    let res = app.request(req).await.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-415"));
}

#[tokio::test]
async fn unknown_route_is_problem_json() {
    let res = app().get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-404"));
}

#[tokio::test]
async fn request_id_is_generated_or_propagated() {
    let app = app();
    let generated = app.get("/up").await;
    let id = generated.header("x-request-id").expect("request id gerado");
    assert_eq!(id.len(), 36, "UUID: {id}");

    let req = Request::get("/up").header("x-request-id", "abc-123").body(Body::empty()).unwrap();
    assert_eq!(app.request(req).await.header("x-request-id"), Some("abc-123"));
}

#[tokio::test]
async fn route_table_is_discovered_and_classified() {
    let app = app();
    let infos = app.app().routes().infos();
    let names: Vec<_> = infos.iter().map(|i| i.name).collect();
    for expected in ["home.index", "products.index", "products.show", "products.create", "products.delete"] {
        assert!(names.contains(&expected), "faltou {expected} em {names:?}");
    }
    let create = app.app().routes().find("products.create").unwrap();
    assert_eq!(create.kind(), rors::ActionKind::Command);
}

#[tokio::test]
async fn panics_become_500_without_killing_the_server() {
    let app = TestApp::new(hello::app().routes(|r| {
        r.route(
            "/boom",
            rors::axum::routing::get(|| async {
                let explode = true;
                if explode {
                    panic!("explodiu");
                }
                "nunca"
            }),
        )
    }));
    let res = app.get("/boom").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-PANIC"));
    app.get("/up").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn slow_requests_hit_the_configured_timeout() {
    let app = TestApp::new(hello::app().set("web.timeout", "50ms").routes(|r| {
        r.route(
            "/slow",
            rors::axum::routing::get(|| async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                "tarde demais"
            }),
        )
    }));
    let res = app.get("/slow").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-503"));
}

#[test]
fn boot_fails_when_a_required_service_is_missing() {
    let err =
        rors::App::builder().root(rors::project_root!()).env("test").require::<dyn ProductRepo>().build().unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("RORS-CORE-002") && msg.contains("ProductRepo"), "{msg}");
}

#[test]
fn boot_fails_on_an_invalid_app_version() {
    for bad in ["", "1.0 beta", "1.0\"}", &"9".repeat(65)] {
        let err = rors::App::builder().root(rors::project_root!()).env("test").version(bad).build().unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("RORS-CORE-003") && msg.contains("CARGO_PKG_VERSION"), "{bad:?}: {msg}");
    }
    let long = "9".repeat(500);
    let msg =
        rors::App::builder().root(rors::project_root!()).env("test").version(long).build().unwrap_err().to_string();
    assert!(msg.len() < 400, "a versão aparece recortada: {msg}");
    for good in ["0.4.0", "1.2.3-rc.1+build_7"] {
        assert!(rors::App::builder().root(rors::project_root!()).env("test").version(good).build().is_ok(), "{good}");
    }
}

#[test]
fn boot_fails_on_invalid_settings() {
    let err = hello::app().env("test").set("settings.unknown", 1).build().unwrap_err();
    assert!(err.to_string().contains("RORS-CFG-003"), "{err}");
}

#[test]
fn boot_fails_on_typo_in_framework_config() {
    let err = hello::app().env("test").set("web.timout", "1s").build().unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("web.timeout"), "{msg}");
}
