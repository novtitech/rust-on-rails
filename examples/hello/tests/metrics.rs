//! Métricas Prometheus (ADR 0028): rota pelo modelo, acesso por token, `404` para os demais.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::TestApp;

const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";

async fn scrape(app: &TestApp, auth: Option<&str>) -> rors::testing::TestResponse {
    let mut req = Request::builder().uri("/metrics");
    if let Some(value) = auth {
        req = req.header(header::AUTHORIZATION, value);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn requests_are_measured_by_route_template() {
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    app.get("/products/1").await.assert_status(StatusCode::OK);
    app.get("/products/2").await.assert_status(StatusCode::OK);
    app.get("/nao-existe").await.assert_status(StatusCode::NOT_FOUND);

    let res = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK);
    let text = res.text();
    let labels = r#"http_request_method="GET",http_route="/products/{id}",http_response_status_code="200""#;
    assert!(text.contains(&format!("http_server_request_duration_seconds_count{{{labels}}} 2")), "{text}");
    assert!(!text.contains("/products/1"), "nunca o caminho real");
    assert!(!text.contains("nao-existe"), "rota inexistente sem o caminho");
    assert!(text.contains(r#"http_request_method="GET",http_response_status_code="404""#), "{text}");
    assert!(text.contains(r#"app="hello",env="test"} 1"#), "{text}");
}

#[tokio::test]
async fn metrics_are_hidden_without_access() {
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    // O `TestApp` não tem IP de conexão: sem token, nenhuma rede libera.
    scrape(&app, None).await.assert_status(StatusCode::NOT_FOUND);
    scrape(&app, Some("Bearer token-errado")).await.assert_status(StatusCode::NOT_FOUND);
    // Outros métodos também recebem `404`, não `405`: nada revela que o endpoint existe.
    let post = Request::builder()
        .method("POST")
        .uri("/metrics")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("requisição");
    app.request(post).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn metrics_can_be_turned_off() {
    let app = TestApp::new(hello::app().set("metrics.enabled", false).set("metrics.token", TOKEN));
    scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_short_token_fails_at_boot() {
    let err = hello::app().env("test").set("metrics.token", "curto").build().expect_err("boot");
    assert!(err.to_string().contains("metrics.token"), "{err}");
}

#[tokio::test]
async fn jobs_queues_and_the_database_pool_are_collected_at_scrape_time() {
    use hello::features::audit::RecordAudit;
    use rors::jobs::Job as _;
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    for message in ["um", "dois"] {
        RecordAudit { message: message.into() }.enqueue(&app.ctx().db()).await.expect("enfileira");
    }

    let text = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK).text();
    assert!(text.contains(r#"rors_jobs_queue_depth{queue="audit",state="ready"} 2"#), "{text}");
    assert!(text.contains(r#"rors_jobs_queue_depth{queue="audit",state="failed"} 0"#), "{text}");
    assert!(text.contains(r#"rors_jobs_queue_latency_seconds{queue="audit"} "#), "{text}");
    assert!(text.contains(r#"rors_metrics_collector_success{collector="jobs"} 1"#), "{text}");
    assert!(text.contains("db_client_connection_max "), "{text}");
    assert!(text.contains(r#"db_client_connection_count{db_client_connection_state="used"} "#), "{text}");

    // Duração das operações no banco (ADR 0111): os dois `INSERT` dos jobs, ao menos. Os
    // valores são do processo, que outros testes deste arquivo também usam.
    assert!(text.contains("# TYPE db_client_operation_duration_seconds histogram"), "{text}");
    let inserts: u64 = text
        .lines()
        .find_map(|l| l.strip_prefix(r#"db_client_operation_duration_seconds_count{db_operation_name="INSERT"} "#))
        .and_then(|n| n.parse().ok())
        .expect("contagem dos INSERT");
    assert!(inserts >= 2, "{text}");
    assert!(text.contains(r#"db_client_operation_duration_seconds_bucket{db_operation_name="INSERT",le="+Inf"} "#));
    assert!(text.contains(r#"db_client_operation_duration_seconds_bucket{db_operation_name="SELECT",le="0.001"} "#));
}

#[tokio::test]
async fn a_failing_jobs_collection_is_reported_without_details() {
    // Sem migrations, a tabela `rors_jobs` não existe: a coleta falha e o motivo não aparece.
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let text = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK).text();
    assert!(text.contains(r#"rors_metrics_collector_success{collector="jobs"} 0"#), "{text}");
    assert!(!text.contains("rors_jobs"), "nem o nome da tabela: {text}");
    assert!(text.contains("http_server_active_requests"), "o resto continua: {text}");
}
