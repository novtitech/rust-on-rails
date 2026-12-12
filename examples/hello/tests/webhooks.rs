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
