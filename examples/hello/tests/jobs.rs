//! Contrato dos jobs em segundo plano (ADR 0022): `#[derive(Job)]`, `.jobs()`, a fila em
//! `rors_jobs`, tentativas, o worker e a administração.
//!
//! Rodam no SQLite e, com `RORS_TEST_POSTGRES_URL` definida, no PostgreSQL (um schema
//! descartável por teste), onde a reserva usa `FOR UPDATE SKIP LOCKED`.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "auxiliares de teste: falhar cedo é a asserção"
)]

use std::time::Duration;

use hello::features::audit::{AuditRequested, RecordAudit, RecordAuditOnce, RecordAuditUrgent, RecordTenant};
use rors::axum::http::StatusCode;
use rors::jobs::{Job as _, JobsAdmin};
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::TestApp;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

async fn app() -> PgApp {
    let (builder, schema) = on_postgres(hello::app()).await.unzip();
    PgApp { app: migrated(TestApp::new(builder.unwrap_or_else(hello::app))).await, _schema: schema }
}

/// Apaga o schema de teste ao sair, também quando o teste entra em pânico. Roda numa thread com
/// runtime próprio (o `Drop` não pode esperar), e sem isso cada execução deixava um schema no
/// banco de testes até esgotar a memória compartilhada do PostgreSQL.
struct DropSchema {
    base: String,
    schema: String,
}

impl Drop for DropSchema {
    fn drop(&mut self) {
        let (base, schema) = (self.base.clone(), self.schema.clone());
        let dropped = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let section = rors::config::DatabaseSection { url: base, ..Default::default() };
                let admin = rors::record::Db::connect_lazy(&section, std::path::Path::new(".")).ok()?;
                // Um lock preso (conexão do app ainda aberta) não pode travar a saída.
                let sql = format!("SET lock_timeout = '5s'; DROP SCHEMA IF EXISTS \"{schema}\" CASCADE");
                let done = rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(sql))
                    .execute(admin.as_postgres()?)
                    .await
                    .ok();
                admin.close().await;
                done
            })
        })
        .join();
        // Falhar ao apagar não pode derrubar o teste (nem um pânico em andamento): só avisa.
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("aviso: o schema de teste `{}` não foi apagado", self.schema);
        }
    }
}

/// O app de teste e, no PostgreSQL, o schema que ele usa (apagado depois do app).
struct PgApp {
    app: TestApp,
    _schema: Option<DropSchema>,
}

impl std::ops::Deref for PgApp {
    type Target = TestApp;

    fn deref(&self) -> &TestApp {
        &self.app
    }
}

/// Com `RORS_TEST_POSTGRES_URL`, aponta a aplicação para um schema novo no PostgreSQL.
async fn on_postgres(builder: rors::AppBuilder) -> Option<(rors::AppBuilder, DropSchema)> {
    let base = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty())?;
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let schema = format!("rors_jobs_{}_{n}_{nanos}", std::process::id());
    let section = rors::config::DatabaseSection { url: base.clone(), ..Default::default() };
    let admin = rors::record::Db::connect_lazy(&section, std::path::Path::new(".")).unwrap();
    rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\"")))
        .execute(admin.as_postgres().unwrap())
        .await
        .unwrap();
    admin.close().await;
    let separator = if base.contains('?') { '&' } else { '?' };
    let builder = builder.set("database.url", format!("{base}{separator}options=-c%20search_path%3D{schema}"));
    Some((builder, DropSchema { base, schema }))
}

/// O app com `jobs.timeout` curto, para os testes de prazo estourado.
/// Prazo curto para os jobs que demoram de propósito, mas com folga para um job comum terminar
/// mesmo com a suíte inteira rodando em paralelo (300ms já falhou sob carga).
async fn app_with_short_timeout() -> PgApp {
    let builder = || hello::app().set("jobs.timeout", "1s");
    let (pg, schema) = on_postgres(builder()).await.unzip();
    PgApp { app: migrated(TestApp::new(pg.unwrap_or_else(builder))).await, _schema: schema }
}

async fn migrated(app: TestApp) -> TestApp {
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

fn jobs(app: &TestApp) -> std::sync::Arc<dyn JobsAdmin> {
    app.ctx().try_get::<dyn JobsAdmin>().expect("`.jobs()` registra a administração")
}

async fn audit_messages(app: &TestApp) -> Vec<String> {
    #[derive(rors::record::Row)]
    struct Entry {
        message: String,
    }
    rors::sql!("SELECT message FROM audit_entries ORDER BY id")
        .fetch_all::<Entry>(&app.ctx().db())
        .await
        .expect("consulta")
        .into_iter()
        .map(|e| e.message)
        .collect()
}

/// Antecipa os jobs agendados (a espera entre tentativas), como se o tempo tivesse passado.
async fn time_passes(app: &TestApp) {
    rors::sql!("UPDATE rors_jobs SET run_at = 0 WHERE failed_at IS NULL")
        .execute(&app.ctx().db())
        .await
        .expect("update");
}

async fn queue(app: &TestApp, name: &str) -> rors::jobs::QueueStatus {
    jobs(app)
        .status()
        .await
        .expect("status")
        .into_iter()
        .find(|q| q.queue == name)
        .unwrap_or_else(|| panic!("fila `{name}` sem jobs"))
}

async fn enqueue(app: &TestApp, message: &str) -> i64 {
    RecordAudit { message: message.into() }.enqueue(&app.ctx().db()).await.expect("enfileira")
}

#[tokio::test]
async fn an_action_enqueues_a_job_that_runs_later() {
    let app = app().await;
    let res = app.post_json("/auditoria", &json!({ "message": "pedido 42 pago" })).await;
    let id = res.assert_status(StatusCode::ACCEPTED).json::<Value>()["job_id"].as_i64().expect("id do job");
    assert!(id > 0);
    assert!(audit_messages(&app).await.is_empty(), "a action só enfileira");
    let audit = queue(&app, "audit").await;
    assert_eq!((audit.ready, audit.scheduled, audit.running, audit.failed), (1, 0, 0, 0));

    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0));
    assert_eq!(audit_messages(&app).await, ["pedido 42 pago"]);
    assert!(jobs(&app).status().await.unwrap().is_empty(), "o job concluído sai da tabela");
}

#[tokio::test]
async fn invalid_input_is_rejected_before_enqueueing() {
    let app = app().await;
    let res = app.post_json("/auditoria", &json!({ "message": "  " })).await;
    assert_eq!(res.assert_status(StatusCode::UNPROCESSABLE_ENTITY).problem_code().as_deref(), Some("RORS-VAL-001"));
    assert!(jobs(&app).status().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_job_enqueued_in_a_transaction_exists_only_after_commit() {
    let app = app().await;
    let db = app.ctx().db();
    {
        let mut tx = db.begin().await.unwrap();
        RecordAudit { message: "desfeito".into() }.enqueue(&mut tx).await.unwrap();
        tx.rollback().await.unwrap();
    }
    assert!(jobs(&app).status().await.unwrap().is_empty(), "rollback descarta o job");

    let mut tx = db.begin().await.unwrap();
    RecordAudit { message: "confirmado".into() }.enqueue(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(app.perform_jobs().await.performed, 1);
    assert_eq!(audit_messages(&app).await, ["confirmado"]);
}

#[tokio::test]
async fn an_event_emitted_in_a_transaction_reaches_each_subscriber_only_after_commit() {
    let app = app().await;
    let db = app.ctx().db();
    {
        let mut tx = db.begin().await.unwrap();
        let sent = rors::jobs::emit(&AuditRequested { message: "desfeito".into() }, &mut tx).await.unwrap();
        assert_eq!(sent, 2, "uma entrega por assinante");
        tx.rollback().await.unwrap();
    }
    assert!(jobs(&app).status().await.unwrap().is_empty(), "rollback descarta as entregas");
    assert_eq!(app.perform_jobs().await.performed, 0);

    let mut tx = db.begin().await.unwrap();
    rors::jobs::emit(&AuditRequested { message: "pago".into() }, &mut tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(queue(&app, "default").await.ready, 1, "a entrega do assinante sem `queue` vai para `default`");
    assert_eq!(queue(&app, "audit").await.ready, 1, "a do `#[subscriber(queue = \"audit\")]`, para `audit`");
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (2, 0));
    let mut messages = audit_messages(&app).await;
    messages.sort();
    assert_eq!(messages, ["avisado: pago", "registrado: pago"]);
}

#[tokio::test]
async fn a_failing_subscriber_is_retried_alone() {
    let app = app().await;
    rors::jobs::emit(&AuditRequested { message: "falhar".into() }, &app.ctx().db()).await.unwrap();
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 1));
    assert_eq!(audit_messages(&app).await, ["registrado: falhar"], "o outro assinante recebeu o evento");
    let audit = queue(&app, "audit").await;
    assert_eq!(audit.ready + audit.scheduled, 1, "só a entrega que falhou volta à fila, a do assinante");
    #[derive(rors::record::Row)]
    struct Pending {
        queue: String,
        name: String,
        payload: String,
    }
    let pending = rors::sql!("SELECT queue, name, payload FROM rors_jobs")
        .fetch_all::<Pending>(&app.ctx().db())
        .await
        .expect("consulta");
    let [left] = pending.as_slice() else { panic!("uma entrega pendente: {}", pending.len()) };
    assert_eq!((left.queue.as_str(), left.name.as_str()), ("audit", "rors.DeliverEvent"));
    let payload: Value = serde_json::from_str(&left.payload).expect("JSON");
    assert_eq!(
        payload,
        json!({ "subscriber": "audit.notify_requested", "event": "audit.Requested", "data": { "message": "falhar" } })
    );
}

#[tokio::test]
async fn enqueue_in_waits_until_the_time_comes() {
    let app = app().await;
    RecordAudit { message: "depois".into() }.enqueue_in(Duration::from_secs(3600), &app.ctx().db()).await.unwrap();
    assert_eq!(queue(&app, "audit").await.scheduled, 1);
    assert_eq!(app.perform_jobs().await.performed, 0, "ainda não venceu");
    time_passes(&app).await;
    assert_eq!(app.perform_jobs().await.performed, 1);
}

#[tokio::test]
async fn a_failing_job_is_retried_until_max_attempts_then_kept_as_failed() {
    let app = app().await;
    let id = enqueue(&app, "falhar").await;

    for attempt in 1..=3 {
        let run = app.perform_jobs().await;
        assert_eq!((run.performed, run.failed), (0, 1), "tentativa {attempt}");
        let audit = queue(&app, "audit").await;
        if attempt < 3 {
            assert_eq!((audit.scheduled, audit.failed), (1, 0), "volta à fila com espera");
            assert_eq!(app.perform_jobs().await.failed, 0, "a espera não venceu na mesma chamada");
            time_passes(&app).await;
        } else {
            assert_eq!((audit.ready, audit.scheduled, audit.failed), (0, 0, 1), "esgotou as tentativas");
        }
    }

    let failed = jobs(&app).failed(10).await.unwrap();
    let job = failed.iter().find(|j| j.id == id).expect("aparece em `failed`");
    assert_eq!((job.name.as_str(), job.queue.as_str(), job.attempts), ("RecordAudit", "audit", 3));
    assert_eq!(job.error, "falha simulada");
    time_passes(&app).await;
    assert_eq!(app.perform_jobs().await.failed, 0, "um job falho não roda sozinho");

    assert!(jobs(&app).retry(id).await.unwrap());
    assert_eq!(queue(&app, "audit").await.ready, 1, "`retry` devolve à fila");
    assert!(!jobs(&app).retry(id).await.unwrap(), "só jobs falhos voltam");
    app.perform_jobs().await;
    app.perform_jobs().await;
    time_passes(&app).await;
    app.perform_jobs().await;
    time_passes(&app).await;
    app.perform_jobs().await;
    assert_eq!(queue(&app, "audit").await.failed, 1, "o retry zera as tentativas");

    assert!(jobs(&app).discard(id).await.unwrap());
    assert!(jobs(&app).status().await.unwrap().is_empty());
    assert!(!jobs(&app).discard(id).await.unwrap());
}

#[tokio::test]
async fn a_panic_or_a_timeout_fails_the_attempt_without_stopping_the_worker() {
    let app = app_with_short_timeout().await;
    // O job lento vai primeiro: a nova tentativa do pânico vence em 1 s (backoff), e, se ele
    // falhasse antes do lento, voltaria a vencer dentro da mesma execução.
    enqueue(&app, "demorar").await;
    enqueue(&app, "entrar em pânico").await;
    enqueue(&app, "segue normal").await;

    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 2));
    assert_eq!(audit_messages(&app).await, ["segue normal"]);

    rors::sql!("UPDATE rors_jobs SET max_attempts = 1, failed_at = 1 WHERE failed_at IS NULL")
        .execute(&app.ctx().db())
        .await
        .unwrap();
    let errors: Vec<String> = jobs(&app).failed(10).await.unwrap().into_iter().map(|j| j.error).collect();
    assert!(errors.iter().any(|e| e.contains("pânico")), "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("prazo de 1s (`jobs.timeout`)")), "{errors:?}");
}

#[tokio::test]
async fn a_job_without_a_registered_type_fails_with_a_clear_error() {
    let app = app().await;
    let id = enqueue(&app, "x").await;
    rors::sql!("UPDATE rors_jobs SET name = 'Renomeado', max_attempts = 1 WHERE id = {id}")
        .execute(&app.ctx().db())
        .await
        .unwrap();
    assert_eq!(app.perform_jobs().await.failed, 1);
    let failed = jobs(&app).failed(10).await.unwrap();
    assert!(failed.first().expect("falho").error.contains("nenhum job registrado com o nome `Renomeado`"));
}

#[tokio::test]
async fn unreadable_payload_fails_the_attempt() {
    let app = app().await;
    let id = enqueue(&app, "x").await;
    rors::sql!("UPDATE rors_jobs SET payload = '{\"message\": 987654321}', max_attempts = 1 WHERE id = {id}")
        .execute(&app.ctx().db())
        .await
        .unwrap();
    assert_eq!(app.perform_jobs().await.failed, 1);
    let error = jobs(&app).failed(10).await.unwrap().remove(0).error;
    assert!(error.contains("dados do job `RecordAudit` ilegíveis (Data na linha 1, coluna"), "{error}");
    assert!(!error.contains("987654321"), "o erro não repete o conteúdo do payload: {error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_blocking_job_keeps_its_lock_until_it_really_stops() {
    let app = app_with_short_timeout().await;
    let id = enqueue(&app, "bloquear").await;
    let started = std::time::Instant::now();
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (0, 1));
    // O prazo (1s) estourou, mas a execução só terminou quando o job parou de fato: liberar
    // a reserva antes deixaria uma segunda cópia rodar ao mesmo tempo.
    assert!(started.elapsed() >= Duration::from_millis(2900), "{:?}", started.elapsed());
    rors::sql!("UPDATE rors_jobs SET failed_at = 1 WHERE id = {id}").execute(&app.ctx().db()).await.unwrap();
    let error = jobs(&app).failed(10).await.unwrap().remove(0).error;
    assert!(error.contains("não parou ao ser cancelado"), "{error}");
}

/// Um desligamento que chega com a reserva de um job já enviada ao banco não deixa o job preso
/// como em execução (até `jobs.lock_timeout`): a reserva gravada chega ao worker, que o
/// interrompe e devolve à fila. A tabela travada segura a reserva no meio; só no PostgreSQL.
#[tokio::test]
async fn a_shutdown_during_a_claim_does_not_strand_the_claimed_job() {
    use rors::record::sqlx;

    let Some((builder, _schema)) = on_postgres(hello::app()).await else { return };
    let app = migrated(TestApp::new(builder.set("jobs.timeout", "50s").set("jobs.shutdown_timeout", "100ms"))).await;
    enqueue(&app, "demorar").await;
    let db = app.ctx().db();
    let pool = db.as_postgres().expect("PostgreSQL");
    let mut lock = pool.begin().await.expect("transação da trava");
    // `SHARE` deixa as leituras passarem e segura o `UPDATE` da reserva.
    sqlx::raw_sql("LOCK TABLE rors_jobs IN SHARE MODE").execute(&mut *lock).await.expect("trava a fila");

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let (admin, ctx) = (jobs(&app), app.ctx().clone());
        tokio::spawn(async move {
            admin
                .work(
                    ctx,
                    Box::pin(async move {
                        let _ = stopped.await;
                    }),
                )
                .await
        })
    };
    // A reserva espera a trava: o `UPDATE` já está no banco.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock' AND query LIKE 'UPDATE rors_jobs SET locked_at%'",
        )
        .fetch_one(pool)
        .await
        .expect("pg_stat_activity");
        if waiting > 0 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "a reserva não chegou ao banco");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop.send(()).expect("sinal de parada");
    tokio::time::sleep(Duration::from_millis(100)).await;
    lock.rollback().await.expect("solta a trava");
    tokio::time::timeout(Duration::from_secs(5), worker).await.expect("o worker para").unwrap().unwrap();

    let audit = queue(&app, "audit").await;
    assert_eq!((audit.ready, audit.running), (1, 0), "o job reservado no desligamento volta à fila, pronto");
}

#[tokio::test]
async fn shutdown_interrupts_long_jobs_and_returns_them_to_the_queue() {
    let (builder, _schema) = on_postgres(hello::app()).await.unzip();
    let app = migrated(TestApp::new(
        builder.unwrap_or_else(hello::app).set("jobs.timeout", "50s").set("jobs.shutdown_timeout", "100ms"),
    ))
    .await;
    let id = enqueue(&app, "demorar").await;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let (admin, ctx) = (jobs(&app), app.ctx().clone());
        tokio::spawn(async move {
            admin
                .work(
                    ctx,
                    Box::pin(async move {
                        let _ = stopped.await;
                    }),
                )
                .await
        })
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while queue(&app, "audit").await.running == 0 {
        assert!(tokio::time::Instant::now() < deadline, "o worker não reservou o job");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .expect("o worker para sem esperar os 30s do job")
        .unwrap()
        .unwrap();
    let audit = queue(&app, "audit").await;
    assert_eq!((audit.ready, audit.running, audit.failed), (1, 0, 0), "o job volta à fila, pronto");
    let attempts = rors::sql!("SELECT attempts FROM rors_jobs WHERE id = {id}")
        .fetch_scalar::<i64>(&app.ctx().db())
        .await
        .unwrap();
    assert_eq!(attempts, 0, "a tentativa interrompida não conta");
}

#[tokio::test]
async fn competing_workers_run_each_job_once_until_shutdown() {
    // Banco em arquivo, como em produção: no SQLite em memória (cache compartilhado), escritas
    // concorrentes falham na hora com "database table is locked" em vez de esperar a vez.
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("worker.sqlite3").display());
    let (builder, _schema) = on_postgres(hello::app()).await.unzip();
    let builder = builder.unwrap_or_else(|| hello::app().set("database.url", url));
    // Prazo bem acima do tempo de abrir as conexões: um job que estoura o prazo depois de
    // gravar roda de novo (entrega "pelo menos uma vez") e duplicaria a contagem.
    let builder = builder.set("jobs.timeout", "30s");
    let app = migrated(TestApp::new(builder)).await;
    // Os jobs entram antes: os dois workers disputam a mesma fila desde a primeira consulta.
    const JOBS: usize = 20;
    for n in 0..JOBS {
        enqueue(&app, &format!("mensagem {n:02}")).await;
    }
    let (stop, _) = tokio::sync::broadcast::channel::<()>(1);
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let (admin, ctx, mut stopped) = (jobs(&app), app.ctx().clone(), stop.subscribe());
            tokio::spawn(async move {
                admin
                    .work(
                        ctx,
                        Box::pin(async move {
                            let _ = stopped.recv().await;
                        }),
                    )
                    .await
            })
        })
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while audit_messages(&app).await.len() < JOBS {
        assert!(tokio::time::Instant::now() < deadline, "os workers não processaram a fila");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop.send(()).unwrap();
    for worker in workers {
        tokio::time::timeout(Duration::from_secs(5), worker).await.expect("o worker para").unwrap().unwrap();
    }
    let messages = audit_messages(&app).await;
    let mut unique = messages.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(messages.len(), JOBS, "nenhum job rodou duas vezes: {messages:?}");
    assert_eq!(unique.len(), JOBS);
    assert!(jobs(&app).status().await.unwrap().is_empty(), "todos concluídos e apagados");
}

#[tokio::test]
async fn invalid_jobs_config_stops_the_boot() {
    for (key, value, needle) in [
        ("jobs.concurrency", toml::Value::from(0), "jobs.concurrency"),
        ("jobs.queues", toml::Value::from(vec!["Maiúscula"]), "jobs.queues"),
        ("jobs.lock_timeout", toml::Value::from("100ms"), "jobs.lock_timeout"),
        ("jobs.shutdown_timeout", toml::Value::from("2h"), "jobs.shutdown_timeout"),
    ] {
        let err = hello::app().env("test").set(key, value).build().expect_err("boot falha").to_string();
        assert!(err.contains("RORS-JOB-001") && err.contains(needle), "{key}: {err}");
    }
}

#[tokio::test]
async fn jobs_without_a_database_stop_the_boot() {
    use rors::jobs::JobsExt as _;
    let err = rors::App::builder().root(rors::project_root!()).env("test").jobs().build().expect_err("boot falha");
    assert!(err.to_string().contains("RORS-JOB-003"), "{err}");
}

#[tokio::test]
async fn worker_in_server_without_jobs_refuses_to_serve() {
    let app = rors::App::builder()
        .root(rors::project_root!())
        .env("test")
        .set("jobs.worker_in_server", true)
        .build()
        .expect("boot");
    let err = app.serve().await.expect_err("sem `.jobs()` não sobe");
    assert!(err.to_string().contains("RORS-JOB-003"), "{err}");
}

async fn enqueue_once(app: &TestApp, message: &str) -> i64 {
    RecordAuditOnce { message: message.into() }.enqueue(&app.ctx().db()).await.expect("enfileira")
}

async fn rows(app: &TestApp) -> i64 {
    rors::sql!("SELECT COUNT(*) FROM rors_jobs").fetch_scalar::<i64>(&app.ctx().db()).await.unwrap()
}

#[tokio::test]
async fn a_unique_job_already_in_the_queue_gets_no_copy() {
    let app = app().await;
    let first = enqueue_once(&app, "relatório de março").await;
    assert_eq!(enqueue_once(&app, "relatório de março").await, first, "devolve o id do que já está na fila");
    let other = enqueue_once(&app, "relatório de abril").await;
    assert_ne!(other, first, "outros dados são outro job");
    // sem `unique_for`, cada chamada cria um job
    let plain = enqueue(&app, "relatório de março").await;
    assert_ne!(enqueue(&app, "relatório de março").await, plain);
    assert_eq!(rows(&app).await, 4);

    assert_eq!(app.perform_jobs().await.performed, 4);
    let again = enqueue_once(&app, "relatório de março").await;
    assert_ne!(again, first, "depois de concluído, o job pode voltar à fila");
}

#[tokio::test]
async fn a_unique_job_is_unique_only_for_its_window_and_while_not_failed() {
    let app = app().await;
    let first = enqueue_once(&app, "janela").await;
    rors::sql!("UPDATE rors_jobs SET unique_until = 0").execute(&app.ctx().db()).await.unwrap();
    let second = enqueue_once(&app, "janela").await;
    assert_ne!(second, first, "depois de `unique_for`, uma cópia nova entra na fila");
    assert_eq!(enqueue_once(&app, "janela").await, second, "e a cópia nova bloqueia as seguintes");

    let failing = enqueue_once(&app, "falhar").await;
    assert_eq!(app.perform_jobs().await.failed, 1, "max_attempts = 1");
    assert_eq!(queue(&app, "audit").await.failed, 1);
    let retried = enqueue_once(&app, "falhar").await;
    assert_ne!(retried, failing, "um job falho não bloqueia uma cópia nova");
    assert!(jobs(&app).failed(10).await.unwrap().iter().any(|j| j.id == failing), "e continua para inspeção");
}

#[tokio::test]
async fn a_unique_job_in_a_rolled_back_transaction_does_not_block_the_next() {
    let app = app().await;
    let db = app.ctx().db();
    let mut tx = db.begin().await.unwrap();
    let inside = RecordAuditOnce { message: "transação".into() }.enqueue(&mut tx).await.unwrap();
    assert_eq!(RecordAuditOnce { message: "transação".into() }.enqueue(&mut tx).await.unwrap(), inside);
    tx.rollback().await.unwrap();
    assert_eq!(rows(&app).await, 0);
    enqueue_once(&app, "transação").await;
    assert_eq!(rows(&app).await, 1);
}

#[tokio::test]
async fn a_unique_job_without_the_uniqueness_columns_says_which_migration_is_missing() {
    let app = app().await;
    // a tabela como numa aplicação que ainda não rodou a migration da unicidade
    let rename = rors::record::sqlx::AssertSqlSafe("ALTER TABLE rors_jobs RENAME COLUMN unique_key TO old_key");
    let db = app.ctx().db();
    match db.as_postgres() {
        Some(pool) => rors::record::sqlx::raw_sql(rename).execute(pool).await.map(|_| ()),
        None => rors::record::sqlx::raw_sql(rename).execute(db.as_sqlite().unwrap()).await.map(|_| ()),
    }
    .unwrap();
    let err = RecordAuditOnce { message: "sem coluna".into() }.enqueue(&app.ctx().db()).await.unwrap_err().to_string();
    assert!(err.contains("RORS-JOB-005") && err.contains("rors::jobs::add_job_uniqueness(m)"), "{err}");
    enqueue(&app, "jobs sem unicidade seguem funcionando").await;
}

#[tokio::test]
async fn higher_priority_jobs_run_first_within_their_queue() {
    let app = app().await;
    enqueue(&app, "comum 1").await;
    enqueue(&app, "comum 2").await;
    RecordAuditUrgent { message: "urgente".into() }.enqueue(&app.ctx().db()).await.expect("enfileira");
    assert_eq!(app.perform_jobs().await.performed, 3);
    assert_eq!(audit_messages(&app).await, ["urgente", "comum 1", "comum 2"], "maior prioridade, depois a chegada");
}

#[tokio::test]
async fn priorities_without_the_column_say_which_migration_is_missing() {
    let app = app().await;
    // a tabela como numa aplicação que ainda não rodou a migration da prioridade
    let rename = rors::record::sqlx::AssertSqlSafe("ALTER TABLE rors_jobs RENAME COLUMN priority TO old_priority");
    let db = app.ctx().db();
    match db.as_postgres() {
        Some(pool) => rors::record::sqlx::raw_sql(rename).execute(pool).await.map(|_| ()),
        None => rors::record::sqlx::raw_sql(rename).execute(db.as_sqlite().unwrap()).await.map(|_| ()),
    }
    .unwrap();
    let err = RecordAuditUrgent { message: "sem coluna".into() }.enqueue(&db).await.unwrap_err().to_string();
    assert!(err.contains("RORS-JOB-005") && err.contains("rors::jobs::add_job_priority(m)"), "{err}");
    enqueue(&app, "jobs sem prioridade seguem enfileirando").await;
    // O worker não começa: o job com prioridade rodaria fora de ordem sem a coluna.
    let err = jobs(&app).run_due(app.ctx().clone(), 10).await.unwrap_err().to_string();
    assert!(err.contains("RORS-JOB-008") && err.contains("RecordAuditUrgent"), "{err}");
    assert_eq!(rows(&app).await, 1, "nada foi reservado");
}

#[tokio::test]
async fn concurrent_enqueues_of_a_unique_job_create_one_row() {
    // Num arquivo, e não no `sqlite::memory:` dos outros testes: o banco em memória
    // compartilhado entre conexões recusa escritas simultâneas (`database table is locked`)
    // em vez de esperar, com ou sem unicidade.
    let dir = tempfile::tempdir().unwrap();
    let file = format!("sqlite://{}", dir.path().join("jobs.sqlite3").display());
    let (builder, _schema) = on_postgres(hello::app()).await.unzip();
    let builder = match builder {
        Some(builder) => builder,
        None => hello::app().set("database.url", file),
    };
    let app = migrated(TestApp::new(builder)).await;
    let db = app.ctx().db();
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let db = db.clone();
            tokio::spawn(async move { RecordAuditOnce { message: "concorrente".into() }.enqueue(&db).await })
        })
        .collect();
    let mut ids = Vec::new();
    for task in tasks {
        ids.push(task.await.unwrap().expect("nenhuma cópia falha"));
    }
    ids.dedup();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert_eq!(rows(&app).await, 1);
}

/// 2026-12-08T00:00:00Z.
const DEC_8: u64 = 1_796_688_000;

fn utc(hours: u64, minutes: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(DEC_8 + hours * 3600 + minutes * 60)
}

#[tokio::test]
async fn a_cron_job_is_enqueued_once_per_slot() {
    let app = app().await;
    // primeira passada: registra o horário de hoje às 03:00 sem rodar (o job acabou de surgir)
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(10, 0)).await, 0);
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(26, 59)).await, 0, "antes das 03:00 do dia seguinte");
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(27, 0)).await, 1, "03:00 do dia 9");
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(27, 30)).await, 0, "o mesmo horário não se repete");
    assert_eq!(app.perform_jobs().await.performed, 1);
    assert_eq!(audit_messages(&app).await, ["fechamento diário"]);

    // agendador parado por dois dias: volta com um job só, o do último horário
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(27 + 48, 10)).await, 1);
    assert_eq!(app.enqueue_scheduled_jobs_at(utc(27 + 48, 20)).await, 0);

    let schedules = jobs(&app).schedules().await.unwrap();
    let nightly = schedules.iter().find(|s| s.name == "NightlyAudit").expect("listado");
    assert_eq!((nightly.queue.as_str(), nightly.cron.as_str()), ("audit", "0 3 * * *"));
    let last = i64::try_from((DEC_8 + (27 + 48) * 3600) * 1000).unwrap();
    assert_eq!(nightly.last_run_at_ms, Some(last));
    let next = nightly.next_run_at_ms.expect("próximo horário");
    assert_eq!(next.rem_euclid(86_400_000), 3 * 3_600_000, "às 03:00 UTC");
    assert!(next > i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap());
}

#[tokio::test]
async fn competing_schedulers_enqueue_each_slot_once() {
    // num arquivo, pelo mesmo motivo de `concurrent_enqueues_of_a_unique_job_create_one_row`
    let dir = tempfile::tempdir().unwrap();
    let file = format!("sqlite://{}", dir.path().join("jobs.sqlite3").display());
    let (builder, _schema) = on_postgres(hello::app()).await.unzip();
    let builder = match builder {
        Some(builder) => builder,
        None => hello::app().set("database.url", file),
    };
    let app = migrated(TestApp::new(builder)).await;
    app.enqueue_scheduled_jobs_at(utc(10, 0)).await;
    let admin = jobs(&app);
    let at = i64::try_from((DEC_8 + 27 * 3600) * 1000).unwrap();
    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let admin = std::sync::Arc::clone(&admin);
            tokio::spawn(async move { admin.enqueue_scheduled_at(at).await.map_err(|e| e.to_string()) })
        })
        .collect();
    let mut total = 0;
    for task in tasks {
        total += task.await.unwrap().expect("nenhum agendador falha");
    }
    assert_eq!(total, 1);
    assert_eq!(queue(&app, "audit").await.ready, 1);
}

#[tokio::test]
async fn the_scheduler_without_its_table_says_which_migration_is_missing() {
    let app = app().await;
    let drop = rors::record::sqlx::AssertSqlSafe("DROP TABLE rors_job_schedules");
    let db = app.ctx().db();
    match db.as_postgres() {
        Some(pool) => rors::record::sqlx::raw_sql(drop).execute(pool).await.map(|_| ()),
        None => rors::record::sqlx::raw_sql(drop).execute(db.as_sqlite().unwrap()).await.map(|_| ()),
    }
    .unwrap();
    let err = jobs(&app).enqueue_scheduled_at(0).await.map(|_| ()).unwrap_err().to_string();
    assert!(err.contains("RORS-JOB-007") && err.contains("NightlyAudit"), "{err}");
    let err = jobs(&app).schedules().await.map(|_| ()).unwrap_err().to_string();
    assert!(err.contains("RORS-JOB-007") && err.contains("create_job_schedules_table"), "{err}");
}

async fn enqueue_tenant_probe(app: &TestApp, label: &str) -> Result<i64, rors::jobs::EnqueueError> {
    RecordTenant { label: label.into() }.enqueue(&app.ctx().db()).await
}

#[tokio::test]
async fn a_job_runs_in_the_tenant_it_was_enqueued_in() {
    use rors::record::tenant::{across_tenants, with_tenant};

    let app = app().await;
    // O futuro do `enqueue` nasce fora do escopo: o tenant é o de quando ele roda.
    let db = app.ctx().db();
    with_tenant(7_i64, RecordTenant { label: "a".into() }.enqueue(&db)).await.expect("enfileira no tenant 7");
    enqueue_tenant_probe(&app, "b").await.expect("enfileira sem tenant");
    across_tenants(enqueue_tenant_probe(&app, "c")).await.expect("enfileira atravessando tenants");
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (3, 0));
    let mut messages = audit_messages(&app).await;
    messages.sort();
    assert_eq!(messages, ["a: One(7)", "b: Missing", "c: Missing"]);

    // O evento publicado num tenant leva o tenant a cada entrega.
    let sent = with_tenant(9_i64, rors::jobs::emit(&AuditRequested { message: "x".into() }, &app.ctx().db()))
        .await
        .expect("publica");
    let tagged = rors::sql!("SELECT COUNT(*) FROM rors_jobs WHERE tenant_id = 9")
        .fetch_scalar::<i64>(&app.ctx().db())
        .await
        .unwrap();
    assert_eq!(tagged, i64::try_from(sent).unwrap());
}

#[tokio::test]
async fn a_unique_job_is_unique_per_tenant() {
    use rors::record::tenant::with_tenant;

    let app = app().await;
    let first = with_tenant(1_i64, enqueue_once(&app, "fechamento")).await;
    assert_eq!(with_tenant(1_i64, enqueue_once(&app, "fechamento")).await, first, "o mesmo tenant: sem cópia");
    let other = with_tenant(2_i64, enqueue_once(&app, "fechamento")).await;
    assert_ne!(other, first, "o job igual de outro tenant não é cópia");
    let plain = enqueue_once(&app, "fechamento").await;
    assert!(plain != first && plain != other, "sem tenant, outra chave");
    assert_eq!(rows(&app).await, 3);
}

#[tokio::test]
async fn without_the_tenant_column_a_job_in_a_tenant_is_refused() {
    let app = app().await;
    // Como uma aplicação que ainda não rodou a migration de `add_job_tenant`.
    let db = app.ctx().db();
    let drop = || rors::record::sqlx::raw_sql("ALTER TABLE rors_jobs DROP COLUMN tenant_id");
    match (db.as_sqlite(), db.as_postgres()) {
        (Some(pool), _) => drop().execute(pool).await.map(|_| ()),
        (_, Some(pool)) => drop().execute(pool).await.map(|_| ()),
        (None, None) => panic!("banco sem dialeto"),
    }
    .expect("apaga a coluna");
    let refused = rors::record::tenant::with_tenant(7_i64, enqueue_tenant_probe(&app, "a")).await.unwrap_err();
    let message = refused.to_string();
    assert!(message.starts_with("[RORS-JOB-010]"), "{message}");
    assert!(message.contains("rors::jobs::add_job_tenant(m)"), "a mensagem diz como corrigir: {message}");
    // Fora de um tenant, a fila segue como antes.
    enqueue_tenant_probe(&app, "b").await.expect("enfileira sem tenant");
    assert_eq!(app.perform_jobs().await.performed, 1);
    assert_eq!(audit_messages(&app).await, ["b: Missing"]);
}

#[tokio::test]
async fn a_failed_job_shows_the_tenant_it_ran_in() {
    let app = app().await;
    let in_tenant = rors::record::tenant::with_tenant(4_i64, enqueue(&app, "falhar")).await;
    let plain = enqueue(&app, "falhar").await;
    for _ in 0..3 {
        app.perform_jobs().await;
        time_passes(&app).await;
    }

    let failed = jobs(&app).failed(10).await.unwrap();
    let tenant_of = |id: i64| failed.iter().find(|j| j.id == id).expect("aparece em `failed`").tenant;
    assert_eq!(tenant_of(in_tenant), Some(4), "o tenant gravado com o job");
    assert_eq!(tenant_of(plain), None, "sem tenant, nenhum");
    let json = serde_json::to_value(&failed).unwrap();
    let rows = json.as_array().unwrap();
    let row = |id: i64| rows.iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row(in_tenant)["tenant"], 4);
    assert!(row(plain).get("tenant").is_none(), "fora do JSON quando não há: {json}");
}

async fn jobs_of_tenant(app: &TestApp) -> Vec<(Option<i64>, i64)> {
    #[derive(rors::record::Row)]
    struct Count {
        tenant_id: Option<i64>,
        n: i64,
    }
    // Ordenado aqui: cada banco põe o `NULL` num lado do `ORDER BY`.
    let mut counts: Vec<(Option<i64>, i64)> =
        rors::sql!("SELECT tenant_id, COUNT(*) AS n FROM rors_jobs GROUP BY tenant_id")
            .fetch_all::<Count>(&app.ctx().db())
            .await
            .expect("conta por tenant")
            .into_iter()
            .map(|c| (c.tenant_id, c.n))
            .collect();
    counts.sort();
    counts
}

#[tokio::test]
async fn the_jobs_of_a_removed_tenant_are_discarded_with_the_transaction() {
    use rors::record::tenant::with_tenant;
    let app = app().await;
    let db = app.ctx().db();
    // Do tenant 4: um pendente, um agendado e um falho; do 5 e sem tenant, um de cada.
    with_tenant(4_i64, enqueue_tenant_probe(&app, "a")).await.unwrap();
    with_tenant(4_i64, RecordTenant { label: "b".into() }.enqueue_in(Duration::from_secs(3600), &db)).await.unwrap();
    let failed = with_tenant(4_i64, enqueue(&app, "falhar")).await;
    rors::sql!("UPDATE rors_jobs SET failed_at = 1 WHERE id = {failed}").execute(&db).await.unwrap();
    with_tenant(5_i64, enqueue_tenant_probe(&app, "c")).await.unwrap();
    enqueue_tenant_probe(&app, "d").await.unwrap();
    let before = jobs_of_tenant(&app).await;
    assert_eq!(before, [(None, 1), (Some(4), 3), (Some(5), 1)], "{before:?}");

    // Na transação desfeita, nada some.
    let mut tx = db.begin().await.unwrap();
    assert_eq!(rors::jobs::discard_tenant_jobs(4, &mut tx).await.unwrap(), 3);
    tx.rollback().await.unwrap();
    assert_eq!(jobs_of_tenant(&app).await, before, "o rollback mantém os jobs");

    let mut tx = db.begin().await.unwrap();
    assert_eq!(rors::jobs::discard_tenant_jobs(4, &mut tx).await.unwrap(), 3, "pendente, agendado e falho");
    tx.commit().await.unwrap();
    assert_eq!(jobs_of_tenant(&app).await, [(None, 1), (Some(5), 1)], "os outros ficam");
    assert_eq!(rors::jobs::discard_tenant_jobs(4, &db).await.unwrap(), 0, "nada mais do tenant 4");
}

#[tokio::test]
async fn a_running_job_of_a_removed_tenant_finishes_and_does_not_come_back() {
    use rors::record::tenant::with_tenant;
    let app = app().await;
    let db = app.ctx().db();
    let id = with_tenant(4_i64, enqueue(&app, "falhar")).await;
    // Reservado por um worker, como se estivesse rodando.
    rors::sql!("UPDATE rors_jobs SET locked_at = 1, locked_by = 'w1' WHERE id = {id}").execute(&db).await.unwrap();
    assert_eq!(rors::jobs::discard_tenant_jobs(4, &db).await.unwrap(), 1, "o que está rodando também sai");
    // A reserva expirada não o traz de volta, e não há falho para listar.
    time_passes(&app).await;
    assert_eq!(app.perform_jobs().await.failed, 0);
    assert!(jobs(&app).failed(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn discarding_the_jobs_of_a_tenant_without_the_column_says_which_migration_is_missing() {
    let app = app().await;
    let db = app.ctx().db();
    let drop = || rors::record::sqlx::raw_sql("ALTER TABLE rors_jobs DROP COLUMN tenant_id");
    match (db.as_sqlite(), db.as_postgres()) {
        (Some(pool), _) => drop().execute(pool).await.map(|_| ()),
        (_, Some(pool)) => drop().execute(pool).await.map(|_| ()),
        (None, None) => panic!("banco sem dialeto"),
    }
    .expect("apaga a coluna");
    let message = rors::jobs::discard_tenant_jobs(4, &db).await.unwrap_err().to_string();
    assert!(message.starts_with("[RORS-JOB-011]"), "{message}");
    assert!(message.contains("rors::jobs::add_job_tenant(m)"), "a mensagem diz como corrigir: {message}");
}

#[tokio::test]
async fn the_failed_jobs_of_one_tenant_are_listed_alone() {
    use rors::record::tenant::with_tenant;
    let app = app().await;
    let mine = [with_tenant(4_i64, enqueue(&app, "falhar")).await, with_tenant(4_i64, enqueue(&app, "falhar")).await];
    with_tenant(5_i64, enqueue(&app, "falhar")).await;
    enqueue(&app, "falhar").await;
    for _ in 0..3 {
        app.perform_jobs().await;
        time_passes(&app).await;
    }
    assert_eq!(jobs(&app).failed(10).await.unwrap().len(), 4);

    let listed = jobs(&app).failed_for_tenant(4, 10).await.unwrap();
    let mut ids: Vec<i64> = listed.iter().map(|j| j.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, mine, "só os do tenant 4");
    assert!(listed.iter().all(|j| j.tenant == Some(4)));
    assert_eq!(jobs(&app).failed_for_tenant(4, 1).await.unwrap().len(), 1, "o limite vale");
    assert!(jobs(&app).failed_for_tenant(6, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn without_the_tenant_column_no_failed_job_belongs_to_a_tenant() {
    let app = app().await;
    enqueue(&app, "falhar").await;
    let db = app.ctx().db();
    let drop = || rors::record::sqlx::raw_sql("ALTER TABLE rors_jobs DROP COLUMN tenant_id");
    match (db.as_sqlite(), db.as_postgres()) {
        (Some(pool), _) => drop().execute(pool).await.map(|_| ()),
        (_, Some(pool)) => drop().execute(pool).await.map(|_| ()),
        (None, None) => panic!("banco sem dialeto"),
    }
    .expect("apaga a coluna");
    for _ in 0..3 {
        app.perform_jobs().await;
        time_passes(&app).await;
    }
    assert_eq!(jobs(&app).failed(10).await.unwrap().len(), 1);
    assert!(jobs(&app).failed_for_tenant(4, 10).await.unwrap().is_empty(), "sem a coluna, nenhum job tem tenant");
}

#[tokio::test]
async fn the_failed_jobs_of_one_tenant_go_back_to_the_queue_together() {
    use rors::record::tenant::with_tenant;
    let app = app().await;
    with_tenant(4_i64, enqueue(&app, "falhar")).await;
    with_tenant(4_i64, enqueue(&app, "falhar")).await;
    with_tenant(5_i64, enqueue(&app, "falhar")).await;
    for _ in 0..3 {
        app.perform_jobs().await;
        time_passes(&app).await;
    }
    assert_eq!(queue(&app, "audit").await.failed, 3);

    assert_eq!(jobs(&app).retry_tenant(4).await.unwrap(), 2, "os dois do tenant 4");
    let audit = queue(&app, "audit").await;
    assert_eq!((audit.ready, audit.failed), (2, 1), "o do tenant 5 continua falho");
    assert!(jobs(&app).failed_for_tenant(4, 10).await.unwrap().is_empty());
    assert_eq!(jobs(&app).retry_tenant(4).await.unwrap(), 0, "nada mais a devolver");

    // As tentativas foram zeradas: o job volta a ter todas.
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (0, 2));
    assert_eq!(queue(&app, "audit").await.failed, 1, "voltaram para a espera, não para os falhos");
}

#[tokio::test]
async fn the_status_of_one_tenant_counts_only_its_jobs() {
    use rors::record::tenant::with_tenant;
    let app = app().await;
    let db = app.ctx().db();
    with_tenant(4_i64, enqueue(&app, "agora")).await;
    with_tenant(4_i64, RecordAudit { message: "depois".into() }.enqueue_in(Duration::from_secs(3600), &db))
        .await
        .unwrap();
    with_tenant(5_i64, enqueue(&app, "outro")).await;
    enqueue(&app, "sem tenant").await;
    assert_eq!(queue(&app, "audit").await.ready, 3, "a fila inteira");

    let mine = jobs(&app).status_for_tenant(4).await.unwrap();
    assert_eq!(mine.len(), 1, "{mine:?}");
    let audit = mine.first().unwrap();
    assert_eq!((audit.queue.as_str(), audit.ready, audit.scheduled, audit.failed), ("audit", 1, 1, 0));
    assert!(jobs(&app).status_for_tenant(6).await.unwrap().is_empty(), "um tenant sem jobs não tem fila");
}
