//! Webhooks recebidos (ADR 0361): `Webhook<S>` confere a assinatura HMAC-SHA256 e o horário
//! antes da action, e o boot recusa a action de uma fonte sem `[webhooks.<nome>]`.
//! `first_delivery` separa a primeira entrega de um evento das novas tentativas (ADR 0362), e
//! `first_delivery_in` grava o id na transação do efeito (ADR 0366).

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::prelude::*;
use rors::testing::{TestApp, TestResponse};

/// Segredo destes testes, aleatório a cada execução: nenhum valor de chave fica escrito no código.
static SECRET: std::sync::LazyLock<String> = std::sync::LazyLock::new(random_secret);

/// 32 bytes aleatórios em hexadecimal.
fn random_secret() -> String {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).expect("gerador aleatório do sistema");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A fonte de pagamentos, ligada a `[webhooks.payments]`.
#[derive(Debug)]
pub struct Payments;

impl rors::WebhookSource for Payments {
    const NAME: &'static str = "payments";
}

#[derive(Debug, serde::Deserialize)]
pub struct PaymentEvent {
    pub id: String,
    pub amount: i64,
}

/// Responde com o evento lido, para o teste ver que a action recebeu o corpo assinado, ou com
/// `repetida` numa nova tentativa do mesmo evento.
#[action(POST "/webhooks/payments", name = "test.payment_webhook", skip_authz = "assinado por HMAC")]
pub async fn payment_webhook(hook: rors::Webhook<Payments>) -> Result<Json<String>> {
    let event: PaymentEvent = hook.json()?;
    if !hook.first_delivery(&event.id).await? {
        return Ok(Json("repetida".to_owned()));
    }
    Ok(Json(format!("{}:{}", event.id, event.amount)))
}

#[derive(Debug, serde::Deserialize)]
pub struct TxEvent {
    pub id: String,
    /// O efeito falha depois de o id ser gravado, antes do commit.
    pub fail: bool,
}

/// Grava o id na transação do efeito: com a falha antes do commit, nada fica gravado.
#[action(POST "/webhooks/payments/tx", name = "test.payment_webhook_tx", skip_authz = "assinado por HMAC")]
pub async fn payment_webhook_tx(ctx: Ctx, hook: rors::Webhook<Payments>) -> Result<Json<String>> {
    let event: TxEvent = hook.json()?;
    let mut tx = ctx.db().begin().await?;
    if !hook.first_delivery_in(&mut tx, &event.id).await? {
        return Ok(Json("repetida".to_owned()));
    }
    if event.fail {
        // A transação é descartada sem commit: o id não fica lembrado.
        return Err(AppError::internal("o efeito falhou"));
    }
    tx.commit().await?;
    Ok(Json("processada".to_owned()))
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("relógio depois de 1970");
    i64::try_from(since.as_secs()).expect("segundos cabem em i64")
}

fn app() -> TestApp {
    TestApp::new(hello::app().set("webhooks.payments.secret", SECRET.as_str()))
}

async fn deliver(app: &TestApp, header: Option<String>, body: &str) -> TestResponse {
    let mut req = Request::post("/webhooks/payments").header("content-type", "application/json");
    if let Some(header) = header {
        req = req.header("webhook-signature", header);
    }
    app.request(req.body(Body::from(body.to_owned())).expect("requisição")).await
}

#[tokio::test]
async fn a_delivery_signed_with_the_source_secret_reaches_the_action() {
    let app = app();
    let body = r#"{"id":"evt_1","amount":4990}"#;
    let res = deliver(&app, Some(rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes())), body).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.text(), r#""evt_1:4990""#);

    // O corpo assinado que não corresponde ao evento é `422`, depois da assinatura conferida.
    let other = r#"{"id":"evt_2"}"#;
    let res = deliver(&app, Some(rors::webhook::sign(SECRET.as_bytes(), now(), other.as_bytes())), other).await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", res.text());
}

#[tokio::test]
async fn a_retried_delivery_of_the_same_event_is_told_apart_from_the_first() {
    let first = app();
    let body = r#"{"id":"evt_9","amount":100}"#;
    let send = || deliver(&first, Some(rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes())), body);
    assert_eq!(send().await.text(), r#""evt_9:100""#);
    assert_eq!(send().await.text(), r#""repetida""#, "a nova tentativa não repete o efeito");

    // Outro app (outro processo) não compartilha a memória: para várias instâncias, use
    // `web.webhook_deliveries = "database"`.
    let other = app();
    let res = deliver(&other, Some(rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes())), body).await;
    assert_eq!(res.text(), r#""evt_9:100""#);

    // Um id inválido é `400`.
    let bad = format!(r#"{{"id":"{}","amount":1}}"#, "x".repeat(rors::webhook::MAX_EVENT_ID_BYTES + 1));
    let res = deliver(&first, Some(rors::webhook::sign(SECRET.as_bytes(), now(), bad.as_bytes())), &bad).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text());
}

#[tokio::test]
async fn database_deliveries_use_the_app_database_and_answer_503_when_it_fails() {
    // O `hello` tem `.database()`, mas não a tabela `rors_webhook_deliveries`: o registro em
    // banco é o usado, e a falha dele é `503`, para quem envia tentar de novo.
    let app = TestApp::new(
        hello::app().set("webhooks.payments.secret", SECRET.as_str()).set("web.webhook_deliveries", "database"),
    );
    let body = r#"{"id":"evt_db","amount":1}"#;
    let res = deliver(&app, Some(rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes())), body).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE, "{}", res.text());
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-012"));
    assert!(!res.text().contains("rors_webhook_deliveries"), "o detalhe do banco fica no log: {}", res.text());
}

#[tokio::test]
async fn an_event_id_recorded_in_a_transaction_is_remembered_only_if_it_commits() {
    let app = app();
    let send = |body: &'static str| {
        let header = rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes());
        let req = Request::post("/webhooks/payments/tx")
            .header("content-type", "application/json")
            .header("webhook-signature", header)
            .body(Body::from(body))
            .expect("requisição");
        app.request(req)
    };
    // Sem a tabela, `503`, e o detalhe do banco fica no log.
    let res = send(r#"{"id":"evt_tx","fail":false}"#).await;
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-012"), "{}", res.text());

    let db = app.ctx().db();
    let pool = db.as_sqlite().expect("o hello testa em SQLite");
    rors::record::sqlx::raw_sql(
        "CREATE TABLE rors_webhook_deliveries (source VARCHAR(64) NOT NULL, event_id VARCHAR(255) NOT NULL, \
         expires_at BIGINT NOT NULL); \
         CREATE UNIQUE INDEX rors_webhook_deliveries_uniq ON rors_webhook_deliveries (source, event_id)",
    )
    .execute(pool)
    .await
    .expect("tabela das entregas");

    let failed = send(r#"{"id":"evt_tx","fail":true}"#).await;
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", failed.text());
    // O sqlx desfaz a transação descartada numa task, ao devolver a conexão ao pool. No SQLite em
    // memória, outra conexão que acha a tabela travada recebe `SQLITE_LOCKED` na hora, sem o
    // `busy_timeout` de um arquivo; espere a conexão voltar livre antes da nova tentativa.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while db.pool_stats().used() > 0 {
        assert!(tokio::time::Instant::now() < deadline, "a conexão da transação descartada não voltou ao pool");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let retried = send(r#"{"id":"evt_tx","fail":false}"#).await;
    assert_eq!(retried.text(), r#""processada""#, "a falha antes do commit não deixa o id gravado");
    let again = send(r#"{"id":"evt_tx","fail":false}"#).await;
    assert_eq!(again.text(), r#""repetida""#, "depois do commit, o id fica lembrado");
}

#[tokio::test]
async fn database_deliveries_without_a_database_stop_the_boot() {
    let err = rors::App::builder()
        .root(rors::project_root!())
        .env("test")
        .set("webhooks.payments.secret", SECRET.as_str())
        .set("web.webhook_deliveries", "database")
        .build()
        .expect_err("sem `.database()`")
        .to_string();
    assert!(err.contains("web.webhook_deliveries") && err.contains("create_webhook_deliveries_table"), "{err}");
}

#[tokio::test]
async fn an_unsigned_forged_tampered_or_old_delivery_is_refused_before_the_action() {
    let app = app();
    let body = r#"{"id":"evt_1","amount":4990}"#;
    let refused = |res: TestResponse, case: &str| {
        assert_eq!(res.status, StatusCode::UNAUTHORIZED, "{case}: {}", res.text());
        assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-010"), "{case}");
        assert!(!res.text().contains(SECRET.as_str()), "{case}: o segredo não vaza");
    };
    refused(deliver(&app, None, body).await, "sem assinatura");
    let forged = rors::webhook::sign(random_secret().as_bytes(), now(), body.as_bytes());
    refused(deliver(&app, Some(forged), body).await, "outro segredo");
    let signed = rors::webhook::sign(SECRET.as_bytes(), now(), body.as_bytes());
    refused(deliver(&app, Some(signed), r#"{"id":"evt_1","amount":1}"#).await, "corpo alterado");
    let old = rors::webhook::sign(SECRET.as_bytes(), now() - 600, body.as_bytes());
    refused(deliver(&app, Some(old), body).await, "fora da tolerância de 5m");
    let future = rors::webhook::sign(SECRET.as_bytes(), now() + 600, body.as_bytes());
    refused(deliver(&app, Some(future), body).await, "no futuro");

    // A tolerância é da fonte: com 15m, a entrega de 10 minutos atrás passa.
    let lenient = TestApp::new(
        hello::app().set("webhooks.payments.secret", SECRET.as_str()).set("webhooks.payments.tolerance", "15m"),
    );
    let old = rors::webhook::sign(SECRET.as_bytes(), now() - 600, body.as_bytes());
    assert_eq!(deliver(&lenient, Some(old), body).await.status, StatusCode::OK);
}

#[tokio::test]
async fn the_boot_refuses_an_action_whose_webhook_source_is_not_configured() {
    let err = hello::app().build().expect_err("sem `[webhooks.payments]`").to_string();
    assert!(err.contains("RORS-WEB-011") && err.contains("test.payment_webhook"), "{err}");
    assert!(err.contains("RORS__WEBHOOKS__PAYMENTS__SECRET"), "a mensagem diz como corrigir: {err}");
}

/// Um receptor HTTP local, numa thread: aceita uma conexão (ou nenhuma, em até 3s), lê a
/// requisição, responde `204` e devolve o cabeçalho de assinatura e o corpo recebidos.
fn outgoing_receiver() -> (String, std::thread::JoinHandle<Option<(String, String)>>) {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("porta local");
    let url = format!("http://{}/entrada", listener.local_addr().expect("endereço"));
    listener.set_nonblocking(true).expect("aceite sem bloquear");
    let handle = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(_) => return None,
            }
        };
        socket.set_nonblocking(false).ok()?;
        socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).ok()?;
        let mut raw = Vec::new();
        let mut buf = [0_u8; 4096];
        let (head, body) = loop {
            let n = socket.read(&mut buf).ok()?;
            raw.extend_from_slice(buf.get(..n)?);
            let text = String::from_utf8_lossy(&raw).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok());
                if body.len() >= length.unwrap_or(0) {
                    break (head.to_owned(), body.to_owned());
                }
            }
            if n == 0 {
                return None;
            }
        };
        socket.write_all(b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n").ok()?;
        let signature = head.lines().find_map(|l| l.strip_prefix("webhook-signature: "))?.to_owned();
        Some((signature, body))
    });
    (url, handle)
}

const METRICS_TOKEN: &str = "token-de-metricas-com-mais-de-32-caracteres";

/// O valor de uma série no `/metrics` do app, ou 0 sem a série.
async fn metric(app: &TestApp, series: &str) -> f64 {
    let req = Request::get("/metrics").header("authorization", format!("Bearer {METRICS_TOKEN}"));
    let text = app.request(req.body(Body::empty()).expect("requisição")).await.text();
    text.lines().find_map(|l| l.strip_prefix(series)?.strip_prefix(' ')?.parse().ok()).unwrap_or(0.0)
}

/// O app com o destino `payments` e a fila `rors_jobs` criada pelas migrations.
async fn sender_app(url: &str, allow_private_networks: bool) -> TestApp {
    let app = TestApp::new(
        hello::app()
            .set("webhooks.payments.secret", SECRET.as_str())
            .set("outgoing_webhooks.payments.url", url)
            .set("outgoing_webhooks.payments.secret", SECRET.as_str())
            .set("outgoing_webhooks.payments.allow_private_networks", allow_private_networks)
            .set("metrics.token", METRICS_TOKEN),
    );
    let admin = app.ctx().try_get::<dyn rors::record::DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

/// Webhooks enviados (ADR 0426): o job entrega o `POST` assinado, e a assinatura de saída é a
/// que `Webhook<S>` confere na entrada.
#[tokio::test]
async fn an_outgoing_webhook_is_delivered_by_the_job_and_verifies_on_the_receiving_side() {
    let (url, receiver) = outgoing_receiver();
    let app = sender_app(&url, true).await;
    let payload = serde_json::json!({ "id": "evt_saida", "amount": 700 });
    let hook = rors::webhook::OutgoingWebhook::new("payments", "payment.paid", &payload).expect("válido");
    hook.deliver_later(app.ctx(), &app.ctx().db()).await.expect("enfileirado");

    let delivered = r#"rors_webhooks_delivered_total{destination="payments"}"#;
    let before = metric(&app, delivered).await;
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0));
    assert!(metric(&app, delivered).await - before >= 1.0, "a entrega conta no `/metrics` (ADR 0427)");
    let (signature, body) = receiver.join().expect("receptor").expect("requisição recebida");
    assert_eq!(body, r#"{"amount":700,"id":"evt_saida"}"#);
    let res = deliver(&app, Some(signature), &body).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.text(), r#""evt_saida:700""#);
}

#[tokio::test]
async fn an_outgoing_webhook_to_a_private_address_fails_the_job_without_connecting() {
    let (url, receiver) = outgoing_receiver();
    let app = sender_app(&url, false).await;
    let hook = rors::webhook::OutgoingWebhook::new("payments", "payment.paid", &1).expect("válido");
    hook.deliver_later(app.ctx(), &app.ctx().db()).await.expect("enfileirado");

    let refused = r#"rors_webhooks_failed_total{destination="payments",reason="private_address"}"#;
    let before = metric(&app, refused).await;
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (0, 1), "o loopback é recusado (RORS-HOOK-002)");
    assert!(metric(&app, refused).await - before >= 1.0, "a recusa conta pelo motivo (ADR 0427)");
    assert!(receiver.join().expect("receptor").is_none(), "nenhuma conexão chegou");

    // Sem `[outgoing_webhooks.payments]`, nada é enfileirado.
    let without = self::app();
    let err = rors::webhook::OutgoingWebhook::new("payments", "payment.paid", &1)
        .expect("válido")
        .deliver_later(without.ctx(), &app.ctx().db())
        .await
        .expect_err("destino desconhecido");
    assert!(err.to_string().contains("RORS-HOOK-001"), "{err}");
}

/// Escritor em memória para o log capturado.
#[derive(Clone, Default)]
struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log capturado").extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// ADR 0429: fora dos ambientes locais, o destino aberto a redes privadas vai ao log de auditoria
/// no boot, sem a URL.
#[tokio::test]
async fn a_destination_open_to_private_networks_is_audited_at_boot_outside_local_envs() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber =
        tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).with_target(true).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let vars = [
        ("RORS__DATABASE__URL", "sqlite::memory:"),
        ("RORS__MAILER__DELIVERY", "smtp"),
        ("RORS__MAILER__SMTP__HOST", "smtp.exemplo.invalid"),
    ];
    let builder = hello::app()
        .env_vars(vars)
        .set("webhooks.payments.secret", SECRET.as_str())
        .set("outgoing_webhooks.interno.url", "https://interno.exemplo.com/hooks/t0k3n")
        .set("outgoing_webhooks.interno.secret", SECRET.as_str())
        .set("outgoing_webhooks.interno.allow_private_networks", true);
    let app = TestApp::in_env(builder, "staging");
    assert_eq!(app.ctx().env(), "staging");

    let text = String::from_utf8(captured.0.lock().expect("log capturado").clone()).expect("UTF-8");
    let line = text.lines().find(|l| l.contains("RORS-HOOK-005")).unwrap_or_else(|| panic!("sem aviso: {text}"));
    for expected in ["rors.audit", "event=\"webhooks.private_networks\"", "destination=\"interno\"", "env=\"staging\""]
    {
        assert!(line.contains(expected), "falta {expected}: {line}");
    }
    assert!(!text.contains("t0k3n"), "a URL não vai ao log: {text}");
}
