//! `Idempotency-Key` compartilhada entre instâncias (`web.idempotency.store = "database"`,
//! ADR 0202): a repetição que cai em outra instância recebe a resposta guardada pela primeira.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::time::Duration;

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::idempotency::{Claim, DbIdempotencyStore, IdempotencyStore, StoredResponse};
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::TestApp;
use serde_json::{Value, json};

const KEY: &str = "9a7e3c1d-2b4f-4d8a-8e6c-0f1b2a3c4d5e";

/// Uma instância do app no banco SQLite `url`, com as migrations aplicadas.
async fn instance(url: &str) -> TestApp {
    let app = TestApp::new(hello::app().set("database.url", url).set("web.idempotency.store", "database"));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

fn create(name: &str) -> Request<Body> {
    Request::post("/categories")
        .header("content-type", "application/json")
        .header("idempotency-key", KEY)
        .body(Body::from(json!({ "name": name }).to_string()))
        .expect("requisição")
}

#[tokio::test]
async fn a_retry_on_another_instance_gets_the_stored_response() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("app.sqlite3").display());
    let (first, second) = (instance(&url).await, instance(&url).await);

    let created = first.request(create("Mochilas")).await.assert_status(StatusCode::CREATED);
    assert_eq!(created.header("idempotent-replayed"), None);
    let body: Value = created.json();

    // O balanceador mandou a repetição para a outra instância: a mesma resposta, nada criado.
    let again = second.request(create("Mochilas")).await.assert_status(StatusCode::CREATED);
    assert_eq!(again.header("idempotent-replayed"), Some("true"));
    assert_eq!(again.json::<Value>(), body);
    let all: Value = second.get("/categories").await.assert_status(StatusCode::OK).json();
    assert_eq!(all.to_string().matches("Mochilas").count(), 1, "{all}");

    // A mesma chave com outro corpo, em qualquer instância, é um erro do cliente.
    let other = second.request(create("Malas")).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(other.problem_code().as_deref(), Some("RORS-WEB-007"));

    // O banco guarda só hashes: nem a chave nem o corpo aparecem na tabela.
    let rows = rors::sql!("SELECT COUNT(*) FROM rors_idempotency WHERE scope = {KEY} OR request_hash = {KEY}")
        .fetch_scalar::<i64>(&first.ctx().db())
        .await
        .expect("consulta");
    assert_eq!(rows, 0);
}

/// O armazenamento direto, sobre o banco em memória de um app de teste.
async fn store() -> (TestApp, DbIdempotencyStore) {
    let app = instance("sqlite::memory:").await;
    let store = DbIdempotencyStore::new((*app.ctx().db()).clone());
    (app, store)
}

fn response() -> StoredResponse {
    StoredResponse {
        status: 201,
        headers: vec![("content-type".into(), b"application/json".to_vec())],
        body: br#"{"id":1}"#.to_vec(),
    }
}

#[tokio::test]
async fn only_one_claim_wins_and_the_response_is_replayed() {
    let (_app, store) = store().await;
    let lease = Duration::from_secs(60);
    assert_eq!(store.claim("escopo", "corpo", lease).await.expect("reserva"), Claim::Claimed);
    assert_eq!(store.claim("escopo", "corpo", lease).await.expect("reserva"), Claim::Running);
    assert_eq!(store.claim("escopo", "outro", lease).await.expect("reserva"), Claim::Mismatch);

    store.complete("escopo", &response(), Duration::from_secs(60)).await.expect("guarda");
    assert_eq!(store.claim("escopo", "corpo", lease).await.expect("reserva"), Claim::Done(response()));
    // Liberar só desfaz reservas em execução: a resposta guardada fica.
    store.release("escopo").await.expect("libera");
    assert_eq!(store.claim("escopo", "corpo", lease).await.expect("reserva"), Claim::Done(response()));
}

#[tokio::test]
async fn a_released_or_expired_claim_can_run_again() {
    let (app, store) = store().await;
    assert_eq!(store.claim("a", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);
    store.release("a").await.expect("libera");
    assert_eq!(store.claim("a", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);

    // Uma instância que caiu no meio não trava a chave: a reserva vence no fim do `lease`.
    assert_eq!(store.claim("b", "corpo", Duration::ZERO).await.expect("reserva"), Claim::Claimed);
    assert_eq!(store.claim("b", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);

    // Uma resposta vencida também sai, e a vencida é apagada pela limpeza. O primeiro `claim`
    // também dispara uma limpeza em segundo plano, que pode chegar antes: o que se confere é que a
    // linha some, não quem a apagou.
    assert_eq!(store.claim("c", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);
    store.complete("c", &response(), Duration::ZERO).await.expect("guarda");
    assert!(store.purge_expired().await.expect("apaga") <= 1);
    let left = rors::sql!("SELECT COUNT(*) FROM rors_idempotency WHERE scope = 'c'")
        .fetch_scalar::<i64>(&app.ctx().db())
        .await
        .expect("conta");
    assert_eq!(left, 0, "a resposta vencida foi apagada");
    assert_eq!(store.claim("c", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);
}

#[tokio::test]
async fn an_unreadable_stored_response_is_never_executed_again() {
    let (app, store) = store().await;
    assert_eq!(store.claim("escopo", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Claimed);
    store.complete("escopo", &response(), Duration::from_secs(60)).await.expect("guarda");
    rors::sql!("UPDATE rors_idempotency SET headers = 'x'").execute(&app.ctx().db()).await.expect("corrompe");
    assert_eq!(store.claim("escopo", "corpo", Duration::from_secs(60)).await.expect("reserva"), Claim::Running);
}

#[tokio::test]
async fn the_database_store_requires_the_database() {
    let err = rors::App::builder()
        .root(env!("CARGO_MANIFEST_DIR"))
        .env("test")
        .set("web.idempotency.store", "database")
        .build()
        .expect_err("sem `.database()` não sobe");
    let err = err.to_string();
    assert!(err.contains("web.idempotency.store") && err.contains(".database()"), "{err}");
}

#[tokio::test]
async fn a_missing_table_answers_503_without_running_the_action() {
    // Sem migrations: a tabela não existe.
    let app = TestApp::new(hello::app().set("web.idempotency.store", "database"));
    let res = app.request(create("Cintos")).await;
    let body = res.assert_status(StatusCode::SERVICE_UNAVAILABLE).json::<Value>();
    assert_eq!(body["code"], "RORS-WEB-009");
    assert!(!body.to_string().contains("rors_idempotency"), "sem detalhes internos: {body}");
    // Sem idempotência garantida, a action não executou: repetir não cria duplicata.
    let all = app.get("/categories").await;
    assert!(!all.text().contains("Cintos"), "{}", all.text());
}
