use std::time::Duration;

use rors_core::config::{ConfigLoader, OutgoingWebhookSection};
use rors_core::{Ctx, HumanDuration, Services};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

const SECRET: &str = "segredo-de-teste-com-32-bytes-ou-mais";

/// Um receptor local que lê uma requisição, responde `answer` e devolve o que recebeu.
async fn receiver(answer: &'static str) -> (String, tokio::task::JoinHandle<Option<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("porta local");
    let url = format!("http://{}/hooks/entrada?origem=teste", listener.local_addr().expect("endereço"));
    let task = tokio::spawn(async move {
        let accepted = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;
        let (mut socket, _) = accepted.ok()?.ok()?;
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.ok()?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(buf.get(..n)?);
            let text = String::from_utf8_lossy(&raw);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if body.len() >= length {
                    break;
                }
            }
        }
        if !answer.is_empty() {
            socket.write_all(answer.as_bytes()).await.ok()?;
        } else {
            // Nunca responde: segura a conexão até o cliente desistir.
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        Some(String::from_utf8_lossy(&raw).into_owned())
    });
    (url, task)
}

fn destination(url: &str, allow_private_networks: bool) -> OutgoingWebhookSection {
    let mut dest = OutgoingWebhookSection::default();
    dest.url = url.to_owned();
    dest.secret = SECRET.into();
    dest.allow_private_networks = allow_private_networks;
    dest.timeout = HumanDuration::from_secs(5);
    dest
}

/// Uma tentativa, com o erro sem o motivo.
async fn try_deliver(dest: &OutgoingWebhookSection, attempt: &deliver::Attempt<'_>) -> Result<u16, WebhookError> {
    deliver::deliver(dest, attempt).await.map_err(|failed| failed.error)
}

fn attempt() -> deliver::Attempt<'static> {
    deliver::Attempt { id: "0193f0a4-0000-7000-8000-000000000001", event: "order.paid", body: r#"{"id":42}"# }
}

const NO_CONTENT: &str = "HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n";

#[tokio::test]
async fn a_webhook_reaches_the_receiver_signed_with_the_destination_secret() {
    let (url, task) = receiver(NO_CONTENT).await;
    let status = try_deliver(&destination(&url, true), &attempt()).await.expect("entregue");
    assert_eq!(status, 204);

    let request = task.await.expect("receptor").expect("requisição");
    assert!(request.starts_with("POST /hooks/entrada?origem=teste HTTP/1.1\r\n"), "{request}");
    for header in [
        "content-type: application/json",
        "webhook-id: 0193f0a4-0000-7000-8000-000000000001",
        "webhook-event: order.paid",
    ] {
        assert!(request.contains(header), "falta `{header}`: {request}");
    }
    assert!(request.ends_with("\r\n\r\n{\"id\":42}"), "{request}");
    let signature =
        request.lines().find_map(|l| l.strip_prefix("webhook-signature: ")).expect("cabeçalho de assinatura");
    let t: i64 = signature
        .strip_prefix("t=")
        .and_then(|rest| rest.split(',').next())
        .and_then(|t| t.parse().ok())
        .expect("instante da assinatura");
    assert_eq!(signature, rors_web::webhook::sign(SECRET.as_bytes(), t, br#"{"id":42}"#), "o formato da entrada");
}

#[tokio::test]
async fn a_loopback_destination_is_refused_without_connecting() {
    let (url, task) = receiver(NO_CONTENT).await;
    let err = try_deliver(&destination(&url, false), &attempt()).await.unwrap_err();
    assert!(matches!(err, WebhookError::PrivateAddress), "{err}");
    assert!(err.to_string().contains("RORS-HOOK-002"), "{err}");
    task.abort();
    assert!(task.await.is_err(), "o receptor não recebeu conexão");
}

#[tokio::test]
async fn an_answer_outside_2xx_is_a_delivery_error_and_redirects_are_not_followed() {
    for (answer, status) in [
        ("HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n", "500"),
        ("HTTP/1.1 302 Found\r\nlocation: http://169.254.169.254/\r\ncontent-length: 0\r\n\r\n", "302"),
    ] {
        let (url, _task) = receiver(answer).await;
        let err = try_deliver(&destination(&url, true), &attempt()).await.unwrap_err();
        let text = err.to_string();
        assert!(text.contains("RORS-HOOK-003") && text.contains(status), "{text}");
        assert!(!text.contains("127.0.0.1") && !text.contains("/hooks"), "a mensagem não repete a URL: {text}");
    }
}

#[tokio::test]
async fn a_receiver_that_never_answers_runs_into_the_timeout() {
    let (url, _task) = receiver("").await;
    let mut dest = destination(&url, true);
    dest.timeout = HumanDuration(Duration::from_millis(200));
    let err = try_deliver(&dest, &attempt()).await.unwrap_err();
    assert!(err.to_string().contains("RORS-HOOK-003") && err.to_string().contains("prazo"), "{err}");
}

#[tokio::test]
async fn a_url_with_credentials_or_another_scheme_is_refused_before_resolving() {
    for url in ["https://user:pass@exemplo.com/h", "ftp://exemplo.com/h", "não é url"] {
        let err = try_deliver(&destination(url, true), &attempt()).await.unwrap_err();
        assert!(matches!(err, WebhookError::Invalid(_)), "{url}: {err}");
        assert!(!err.to_string().contains("pass"), "{err}");
    }
}

#[test]
fn new_checks_the_destination_the_event_and_the_body_size() {
    let hook = OutgoingWebhook::new("parceiro", "order.paid", &serde_json::json!({ "id": 42 })).expect("válido");
    assert_eq!((hook.destination(), hook.event(), hook.body()), ("parceiro", "order.paid", r#"{"id":42}"#));

    for (destination, event) in [("Parceiro", "order.paid"), ("", "x"), ("parceiro", "Order Paid"), ("parceiro", "")] {
        let err = OutgoingWebhook::new(destination, event, &1).unwrap_err();
        assert!(err.to_string().contains("RORS-HOOK-004"), "{destination}/{event}: {err}");
    }
    let big = "x".repeat(MAX_BODY_BYTES);
    let err = OutgoingWebhook::new("parceiro", "order.paid", &big).unwrap_err();
    assert!(err.to_string().contains("RORS-HOOK-004") && err.to_string().contains("bytes"), "{err}");
}

fn ctx_with(vars: Vec<(&'static str, String)>) -> (tempfile::TempDir, Ctx) {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = ConfigLoader::new(dir.path()).env("test").env_vars(vars).load().expect("config");
    (dir, Ctx::new(config, Services::default()))
}

#[tokio::test]
async fn deliver_later_refuses_a_destination_that_is_not_configured() {
    let (_dir, ctx) = ctx_with(Vec::new());
    let section = rors_core::config::DatabaseSection { url: "sqlite::memory:".into(), ..Default::default() };
    let db = rors_record::Db::connect_lazy(&section, std::path::Path::new(".")).expect("db preguiçoso");
    let hook = OutgoingWebhook::new("parceiro", "order.paid", &1).expect("válido");
    let err = hook.deliver_later(&ctx, &db).await.unwrap_err();
    assert!(matches!(err, WebhookError::UnknownDestination(ref d) if d == "parceiro"), "{err}");
    assert!(err.to_string().contains("RORS-HOOK-001"), "{err}");
}

#[tokio::test]
async fn the_job_delivers_to_the_configured_destination_and_fails_for_an_unknown_one() {
    let (url, task) = receiver(NO_CONTENT).await;
    let (_dir, ctx) = ctx_with(vec![
        ("RORS__OUTGOING_WEBHOOKS__PARCEIRO__URL", url),
        ("RORS__OUTGOING_WEBHOOKS__PARCEIRO__SECRET", SECRET.into()),
        ("RORS__OUTGOING_WEBHOOKS__PARCEIRO__ALLOW_PRIVATE_NETWORKS", "true".into()),
    ]);
    let job = |destination: &str| DeliverWebhook {
        destination: destination.into(),
        id: "0193f0a4-0000-7000-8000-000000000002".into(),
        event: "order.paid".into(),
        body: "{}".into(),
    };
    job("parceiro").perform(ctx.clone()).await.expect("entregue pelo job");
    assert!(task.await.expect("receptor").expect("requisição").contains("webhook-event: order.paid"));

    let err = job("sumiu").perform(ctx).await.unwrap_err();
    assert!(err.message().contains("RORS-HOOK-001"), "{err:?}");
}

#[tokio::test]
async fn cloud_metadata_is_refused_even_with_private_networks_allowed() {
    for url in
        ["http://169.254.169.254/latest/meta-data/", "http://[::ffff:169.254.169.254]/", "http://[fe80::1]:8080/"]
    {
        let err = try_deliver(&destination(url, true), &attempt()).await.unwrap_err();
        assert!(matches!(err, WebhookError::PrivateAddress), "{url}: {err}");
    }
}

#[tokio::test]
async fn each_failure_carries_the_reason_used_as_the_metric_label() {
    use rors_core::webhook_metrics::Failure;

    let reason = |result: Result<u16, deliver::Failed>| result.map(|_| ()).unwrap_err().reason;
    let (url, _task) = receiver("HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n").await;
    assert_eq!(reason(deliver::deliver(&destination(&url, true), &attempt()).await), Failure::Status);
    let (url, _task) = receiver(NO_CONTENT).await;
    assert_eq!(reason(deliver::deliver(&destination(&url, false), &attempt()).await), Failure::PrivateAddress);
    let (url, _task) = receiver("").await;
    let mut slow = destination(&url, true);
    slow.timeout = HumanDuration(Duration::from_millis(200));
    assert_eq!(reason(deliver::deliver(&slow, &attempt()).await), Failure::Timeout);
    assert_eq!(reason(deliver::deliver(&destination("ftp://x", true), &attempt()).await), Failure::Invalid);
}

#[tokio::test]
async fn the_job_counts_each_attempt_by_destination_and_reason() {
    use rors_core::webhook_metrics::{Failure, snapshot};

    let (url, _task) = receiver(NO_CONTENT).await;
    let (_dir, ctx) = ctx_with(vec![
        ("RORS__OUTGOING_WEBHOOKS__METRICAS_OK__URL", url.clone()),
        ("RORS__OUTGOING_WEBHOOKS__METRICAS_OK__SECRET", SECRET.into()),
        ("RORS__OUTGOING_WEBHOOKS__METRICAS_OK__ALLOW_PRIVATE_NETWORKS", "true".into()),
        ("RORS__OUTGOING_WEBHOOKS__METRICAS_PRIVADO__URL", url),
        ("RORS__OUTGOING_WEBHOOKS__METRICAS_PRIVADO__SECRET", SECRET.into()),
    ]);
    let job = |destination: &str| DeliverWebhook {
        destination: destination.into(),
        id: "0193f0a4-0000-7000-8000-000000000003".into(),
        event: "order.paid".into(),
        body: "{}".into(),
    };
    job("metricas_ok").perform(ctx.clone()).await.expect("entregue");
    job("metricas_privado").perform(ctx.clone()).await.expect_err("loopback recusado");
    job("metricas_sumiu").perform(ctx).await.expect_err("destino desconhecido");

    let seen: Vec<_> = snapshot()
        .into_iter()
        .filter(|s| s.destination.starts_with("metricas_"))
        .map(|s| (s.destination, s.failure, s.count))
        .collect();
    let expected =
        [("metricas_ok".to_owned(), None, 1), ("metricas_privado".to_owned(), Some(Failure::PrivateAddress), 1)];
    assert_eq!(seen, expected, "o destino desconhecido não vira série");
}
