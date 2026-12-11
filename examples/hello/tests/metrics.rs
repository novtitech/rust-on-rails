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
    // A action e a fatia vêm da tabela de rotas (ADR 0252): o SLO pode casar por elas.
    let labels = r#"http_request_method="GET",http_route="/products/{id}",http_response_status_code="200",rors_action="products.show",rors_slice="catalog""#;
    assert!(text.contains(&format!("http_server_request_duration_seconds_count{{{labels}}} 2")), "{text}");
    assert!(!text.contains("/products/1"), "nunca o caminho real");
    assert!(!text.contains("nao-existe"), "rota inexistente sem o caminho");
    assert!(
        text.contains(r#"{http_request_method="GET",http_response_status_code="404",le="+Inf"}"#),
        "sem rota, sem action: {text}"
    );
    assert!(text.contains(r#"app="hello",env="test","#), "{text}");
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

    // A versão do app (ADR 0246), de `.version(env!("CARGO_PKG_VERSION"))`.
    let version = env!("CARGO_PKG_VERSION");
    assert!(text.contains(&format!(r#"app="hello",env="test",service_version="{version}"}} 1"#)), "{text}");

    // Início do processo (ADR 0245), marcado no boot com o `/metrics`.
    assert!(text.contains("# TYPE process_start_time_seconds gauge"), "{text}");

    // Espera por conexão do pool (ADR 0240): cada consulta fora de transação pede uma.
    assert!(text.contains("# TYPE db_client_connection_wait_time_seconds histogram"), "{text}");
    let waits: u64 = text
        .lines()
        .find_map(|l| l.strip_prefix("db_client_connection_wait_time_seconds_count "))
        .and_then(|n| n.parse().ok())
        .expect("contagem das esperas");
    assert!(waits >= 2, "{text}");
    assert!(text.contains(r#"db_client_connection_wait_time_seconds_bucket{le="+Inf"} "#), "{text}");
}

#[tokio::test]
async fn a_failing_jobs_collection_is_reported_without_details() {
    // Sem migrations, a tabela `rors_jobs` não existe: a coleta falha e o motivo não aparece.
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let text = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK).text();
    assert!(text.contains(r#"rors_metrics_collector_success{collector="jobs"} 0"#), "{text}");
    assert!(!text.contains("rors_jobs_queue_depth"), "{text}");
    assert!(!text.contains("table") && !text.contains("tabela"), "nem o motivo: {text}");
    assert!(text.contains("http_server_active_requests"), "o resto continua: {text}");
}

/// O valor de uma série no texto do `/metrics` (`0` se ainda não existe).
fn value(text: &str, series: &str) -> f64 {
    text.lines().find_map(|l| l.strip_prefix(series)?.strip_prefix(' ')?.parse().ok()).unwrap_or(0.0)
}

#[tokio::test]
async fn enqueued_failed_and_performed_jobs_are_counted_by_queue_and_job() {
    use hello::features::audit::RecordAudit;
    use rors::jobs::{Job as _, JobsAdmin};
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let auth = format!("Bearer {TOKEN}");
    let labels = format!(r#"{{queue="audit",job="{}"}}"#, RecordAudit::NAME);
    let series = |metric: &str| format!("{metric}{labels}");
    // Os contadores são do processo, que outros testes deste arquivo também usam: compara o
    // antes e o depois.
    let before = scrape(&app, Some(&auth)).await.assert_status(StatusCode::OK).text();

    for message in ["um", "falhar"] {
        RecordAudit { message: message.into() }.enqueue(&app.ctx().db()).await.expect("enfileira");
    }
    let jobs = app.ctx().try_get::<dyn JobsAdmin>().expect("hello tem jobs");
    jobs.run_due(app.ctx().clone(), 10).await.expect("executa os jobs prontos");

    let after = scrape(&app, Some(&auth)).await.assert_status(StatusCode::OK).text();
    let delta = |metric: &str| value(&after, &series(metric)) - value(&before, &series(metric));
    assert!(after.contains("# TYPE rors_jobs_enqueued_total counter"), "{after}");
    assert!(after.contains("# TYPE rors_jobs_duration_seconds histogram"), "{after}");
    assert!(delta("rors_jobs_enqueued_total") >= 2.0, "{after}");
    assert!(delta("rors_jobs_failed_total") >= 1.0, "{after}");
    assert!(delta("rors_jobs_duration_seconds_count") >= 2.0, "{after}");
    assert!(
        after.contains(&format!(
            r#"rors_jobs_duration_seconds_bucket{{queue="audit",job="{}",le="+Inf"}} "#,
            RecordAudit::NAME
        )),
        "{after}"
    );
}

#[tokio::test]
async fn runtime_and_process_series_are_published() {
    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let text = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK).text();
    // O `#[tokio::test]` roda num runtime de uma thread: o Tokio informa 1 worker.
    assert!(text.contains("rors_runtime_workers 1\n"), "{text}");
    for series in ["rors_runtime_alive_tasks ", "rors_runtime_global_queue_depth "] {
        assert!(text.contains(series), "{series}: {text}");
    }
    if cfg!(target_os = "linux") {
        let rss: u64 = text
            .lines()
            .find_map(|l| l.strip_prefix("process_resident_memory_bytes "))
            .and_then(|v| v.parse().ok())
            .expect("memória residente no Linux");
        assert!(rss > 1024 * 1024, "um processo de teste usa mais de 1 MiB: {rss}");
        assert!(text.contains("# TYPE process_cpu_seconds_total counter"), "{text}");
    }
}

#[tokio::test]
async fn application_metrics_are_published_with_the_framework_metrics() {
    use rors::record::DatabaseAdmin;

    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let before = hello::features::categories::CATEGORIES_CREATED.get([]);
    let create = Request::post("/categories")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"name":"Mochilas"}"#))
        .expect("requisição");
    app.request(create).await.assert_status(StatusCode::CREATED);
    assert!(hello::features::categories::CATEGORIES_CREATED.get([]) > before, "a action conta");

    let text = scrape(&app, Some(&format!("Bearer {TOKEN}"))).await.assert_status(StatusCode::OK).text();
    assert!(
        text.contains(
            "# HELP hello_categories_created_total Categorias criadas.\n# TYPE hello_categories_created_total counter\n"
        ),
        "{text}"
    );
    assert!(value(&text, "hello_categories_created_total") >= 1.0, "{text}");
    // "Mochilas" tem 8 bytes: cai no primeiro balde do histograma.
    assert!(hello::features::categories::CATEGORY_NAME_BYTES.count([]) >= 1);
    assert!(text.contains("# TYPE hello_category_name_bytes histogram\n"), "{text}");
    assert!(value(&text, "hello_category_name_bytes_bucket{le=\"8\"}") >= 1.0, "{text}");
    assert!(value(&text, "hello_category_name_bytes_count") >= 1.0, "{text}");
    // Sem acesso, nada sai, nem as métricas da aplicação.
    let hidden = scrape(&app, None).await.assert_status(StatusCode::NOT_FOUND).text();
    assert!(!hidden.contains("hello_categories_created_total"), "{hidden}");
    assert!(!hidden.contains("hello_category_name_bytes"), "{hidden}");
}

/// Eventos de domínio (ADR 0356): publicações por evento e entregas por assinante, sem os dados.
#[tokio::test]
async fn emitted_events_and_their_deliveries_are_counted_by_event_and_subscriber() {
    use hello::features::audit::AuditRequested;
    use rors::jobs::{Event as _, JobsAdmin};
    use rors::record::{CtxDbExt as _, DatabaseAdmin};

    let app = TestApp::new(hello::app().set("metrics.token", TOKEN));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("hello tem banco");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let auth = format!("Bearer {TOKEN}");
    let event = AuditRequested::NAME;
    let emitted = format!(r#"rors_events_emitted_total{{event="{event}"}}"#);
    let of = |metric: &str, subscriber: &str| format!(r#"{metric}{{event="{event}",subscriber="{subscriber}"}}"#);
    let notify = "audit.notify_requested";
    let record = "hello::features::audit::record_requested";
    let before = scrape(&app, Some(&auth)).await.assert_status(StatusCode::OK).text();

    for message in ["dado-sigiloso-1234", "falhar"] {
        rors::jobs::emit(&AuditRequested { message: message.into() }, &app.ctx().db()).await.expect("publica");
    }
    let jobs = app.ctx().try_get::<dyn JobsAdmin>().expect("hello tem jobs");
    jobs.run_due(app.ctx().clone(), 10).await.expect("executa as entregas prontas");

    let after = scrape(&app, Some(&auth)).await.assert_status(StatusCode::OK).text();
    let delta = |series: &str| value(&after, series) - value(&before, series);
    assert!(after.contains("# TYPE rors_events_emitted_total counter"), "{after}");
    assert!(delta(&emitted) >= 2.0, "{after}");
    assert!(delta(&of("rors_events_delivered_total", record)) >= 2.0, "{after}");
    assert!(delta(&of("rors_events_delivered_total", notify)) >= 1.0, "{after}");
    assert!(delta(&of("rors_events_failed_total", notify)) >= 1.0, "o aviso de `falhar` falha: {after}");
    assert!(!after.contains("dado-sigiloso-1234"), "os dados do evento não viram rótulo: {after}");
}
