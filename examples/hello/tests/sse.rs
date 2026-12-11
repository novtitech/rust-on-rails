//! O apoio ao SSE (ADR 0293): o extrator `LastEventId` lê o cabeçalho com que o navegador
//! retoma o fluxo, e a resposta `text/event-stream` sai com `X-Accel-Buffering: no`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::LastEventId;
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::{TestApp, TestResponse};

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
async fn a_last_event_id_too_long_is_refused() {
    let app = app();
    let long = "a".repeat(rors::MAX_LAST_EVENT_ID_BYTES + 1);
    let res = get(&app, "/eventos", Some(&long)).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text());
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));
}
