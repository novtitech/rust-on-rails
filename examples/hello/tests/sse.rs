//! O apoio ao SSE (ADR 0293): o extrator `LastEventId` lê o cabeçalho com que o navegador
//! retoma o fluxo, e a resposta `text/event-stream` sai com `X-Accel-Buffering: no`.
//! Os eventos tipados (ADR 0360): uma action devolve `EventStream` com `SseEvent<T>`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::LastEventId;
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::{TestApp, TestResponse};

#[derive(serde::Serialize, Debug)]
pub struct Step {
    pub n: u32,
}

/// Envia os passos depois do último que o cliente recebeu, com uma pausa entre eles maior que
/// o `web.timeout` do teste: o prazo vale até a resposta começar, não para o fluxo.
#[rors::action(GET "/passos", name = "test.steps")]
pub async fn steps(last: LastEventId) -> rors::Result<rors::EventStream<rors::EventReceiver<Step>>> {
    let from = match last.as_str() {
        Some(id) => id.parse::<u32>().map_err(|_| rors::AppError::bad_request("`Last-Event-ID` inválido"))? + 1,
        None => 1,
    };
    let (sender, stream) = rors::EventStream::channel(2);
    tokio::spawn(async move {
        for n in from..=3 {
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            let event = rors::SseEvent::new(Step { n }).with_id(n.to_string()).with_event("passo");
            // `Err`: o cliente desconectou; não há a quem enviar.
            if sender.send(event).await.is_err() {
                break;
            }
        }
    });
    Ok(stream)
}

fn app() -> TestApp {
    TestApp::new(hello::app().routes(|r| {
        r.route(
            "/eventos",
            rors::axum::routing::get(|last: LastEventId| async move {
                let since = last.as_str().unwrap_or("início").to_owned();
                ([(header::CONTENT_TYPE, "text/event-stream")], format!("id: 9\ndata: depois de {since}\n\n"))
            }),
        )
        .route("/json", rors::axum::routing::get(|| async { "{}" }))
    }))
}

async fn get(app: &TestApp, path: &str, last: Option<&str>) -> TestResponse {
    let mut req = Request::get(path);
    if let Some(last) = last {
        req = req.header("last-event-id", last);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn an_event_stream_is_marked_unbuffered_and_resumes_from_the_last_event_id() {
    let app = app();
    let first = get(&app, "/eventos", None).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.header("x-accel-buffering"), Some("no"));
    assert_eq!(first.text(), "id: 9\ndata: depois de início\n\n");

    let resumed = get(&app, "/eventos", Some("8")).await;
    assert_eq!(resumed.text(), "id: 9\ndata: depois de 8\n\n");

    // Outra resposta não ganha o cabeçalho.
    assert_eq!(get(&app, "/json", None).await.header("x-accel-buffering"), None);
}

#[tokio::test]
async fn an_action_streams_typed_events_past_the_request_timeout_and_resumes_after_the_last_id() {
    let app = TestApp::new(hello::app().set("web.timeout", "100ms"));
    let first = get(&app, "/passos", None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.header("content-type"), Some("text/event-stream"));
    assert_eq!(first.header("cache-control"), Some("no-cache"));
    assert_eq!(first.header("x-accel-buffering"), Some("no"));
    let event = |n: u32| format!("id: {n}\nevent: passo\ndata: {{\"n\":{n}}}\n\n");
    assert_eq!(first.text(), [event(1), event(2), event(3)].concat(), "três passos, 240 ms depois do prazo");

    let resumed = get(&app, "/passos", Some("2")).await;
    assert_eq!(resumed.text(), event(3), "retoma depois do último recebido");

    let bad = get(&app, "/passos", Some("x")).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_last_event_id_too_long_is_refused() {
    let app = app();
    let long = "a".repeat(rors::MAX_LAST_EVENT_ID_BYTES + 1);
    let res = get(&app, "/eventos", Some(&long)).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text());
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));
}
