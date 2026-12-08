//! Consultas por requisição e detector de N+1 (ADR 0036): `raise` em `test` por padrão, aviso
//! com `warn`, e as consultas no painel sem os valores.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use std::net::SocketAddr;

use hello::features::categories::{Category, CategoryId};
use rors::Ctx;
use rors::axum::body::Body;
use rors::axum::extract::{ConnectInfo, State};
use rors::axum::http::{Request, StatusCode};
use rors::axum::routing::get;
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::TestApp;
use serde_json::{Value, json};

/// O app com uma rota que busca `n` categorias uma a uma (o N+1 clássico).
async fn app_with_loop(builder: rors::AppBuilder) -> TestApp {
    let app = TestApp::new(builder.routes(|r| {
        r.route(
            "/demo/uma-a-uma/{n}",
            get(|State(ctx): State<Ctx>, rors::axum::extract::Path(n): rors::axum::extract::Path<i64>| async move {
                for id in 1..=n {
                    // Pode não existir: o que importa é a consulta.
                    let _ = Category::find(CategoryId::new(id), &ctx.db()).await;
                }
                "ok"
            }),
        )
    }));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

async fn requests(app: &TestApp) -> Vec<Value> {
    let mut req = Request::builder().uri("/_rors/api/requests").body(Body::empty()).expect("requisição");
    req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().expect("endereço")));
    let body: Value = app.request(req).await.assert_status(StatusCode::OK).json();
    body.get("requests").and_then(Value::as_array).cloned().expect("lista")
}

#[tokio::test]
async fn the_same_select_repeated_fails_the_request_in_test() {
    let app = app_with_loop(hello::app()).await;
    let res = app.get("/demo/uma-a-uma/6").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-020"));
    let detail = res.json::<Value>()["detail"].as_str().expect("detail").to_owned();
    assert!(detail.contains("rodou 6 vezes"), "{detail}");
    assert!(detail.contains("FROM \"categories\""), "{detail}");
    assert!(detail.contains("GET /demo/uma-a-uma/{n}"), "a rota pelo modelo: {detail}");
    assert!(detail.contains(".with("), "diz como corrigir: {detail}");
}

#[tokio::test]
async fn below_the_threshold_nothing_happens() {
    let app = app_with_loop(hello::app()).await;
    app.get("/demo/uma-a-uma/4").await.assert_status(StatusCode::OK);
    let app = app_with_loop(hello::app().set("database.n_plus_one_threshold", 10)).await;
    app.get("/demo/uma-a-uma/9").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn warn_mode_answers_and_marks_the_query_in_the_panel() {
    let app = app_with_loop(hello::app().set("database.n_plus_one", "warn")).await;
    app.get("/demo/uma-a-uma/6").await.assert_status(StatusCode::OK);

    let requests = requests(&app).await;
    let queries = &requests[0]["queries"];
    assert_eq!(queries["count"], 6, "{queries}");
    let templates = queries["templates"].as_array().expect("lista");
    assert_eq!(templates.len(), 1, "{queries}");
    assert_eq!(templates[0]["count"], 6);
    assert_eq!(templates[0]["n_plus_one"], true);
    assert!(templates[0]["sql"].as_str().is_some_and(|s| s.starts_with("SELECT")), "{queries}");
}

#[tokio::test]
async fn off_mode_still_lists_the_queries_in_the_panel() {
    let app = app_with_loop(hello::app().set("database.n_plus_one", "off")).await;
    app.get("/demo/uma-a-uma/6").await.assert_status(StatusCode::OK);
    let requests = requests(&app).await;
    assert_eq!(requests[0]["queries"]["count"], 6);
    assert_eq!(requests[0]["queries"]["templates"][0]["n_plus_one"], true, "a marca continua no painel");
}

#[tokio::test]
async fn the_panel_shows_the_sql_but_never_the_values() {
    let app = app_with_loop(hello::app()).await;
    app.post_json("/categories", &json!({ "name": "Segredo Unico" })).await.assert_status(StatusCode::CREATED);

    let requests = requests(&app).await;
    let created = requests.iter().find(|r| r["path"] == "/categories").expect("a criação");
    let queries = &created["queries"];
    assert!(queries["count"].as_u64().is_some_and(|n| n >= 1), "{queries}");
    let text = queries.to_string();
    assert!(text.contains("INSERT INTO \\\"categories\\\""), "{text}");
    assert!(!text.contains("Segredo"), "sem os valores: {text}");
    assert!(!text.contains("segredo-unico"), "nem o slug derivado: {text}");
    assert!(queries["total_ms"].as_f64().is_some(), "{queries}");
}

#[tokio::test]
async fn requests_without_queries_show_zero() {
    let app = app_with_loop(hello::app()).await;
    app.get("/up").await.assert_status(StatusCode::OK);
    let requests = requests(&app).await;
    assert_eq!(requests[0]["queries"]["count"], 0);
    assert_eq!(requests[0]["queries"]["templates"], json!([]));
}

#[tokio::test]
async fn each_detected_n_plus_one_is_counted_in_the_metrics() {
    const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";
    let app = app_with_loop(hello::app().set("database.n_plus_one", "warn").set("metrics.token", TOKEN)).await;
    app.get("/demo/uma-a-uma/6").await.assert_status(StatusCode::OK);
    app.get("/demo/uma-a-uma/7").await.assert_status(StatusCode::OK);
    app.get("/demo/uma-a-uma/2").await.assert_status(StatusCode::OK);

    let req = Request::builder()
        .uri("/metrics")
        .header(rors::axum::http::header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("requisição");
    let text = app.request(req).await.assert_status(StatusCode::OK).text();
    assert!(text.contains("# TYPE rors_db_n_plus_one_total counter"), "{text}");
    let line = r#"rors_db_n_plus_one_total{http_request_method="GET",http_route="/demo/uma-a-uma/{n}"} 2"#;
    assert!(text.contains(line), "abaixo do limite não conta, e a rota vai pelo modelo: {text}");
    assert!(!text.contains("uma-a-uma/6"), "nunca o caminho real");
}

#[tokio::test]
async fn with_the_detector_off_nothing_is_counted() {
    const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";
    let app = app_with_loop(hello::app().set("database.n_plus_one", "off").set("metrics.token", TOKEN)).await;
    app.get("/demo/uma-a-uma/6").await.assert_status(StatusCode::OK);
    let req = Request::builder()
        .uri("/metrics")
        .header(rors::axum::http::header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("requisição");
    let text = app.request(req).await.assert_status(StatusCode::OK).text();
    assert!(!text.contains("rors_db_n_plus_one_total{"), "{text}");
}
