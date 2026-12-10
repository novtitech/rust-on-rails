//! Limite de requisições simultâneas (ADR 0142): acima de `web.max_concurrent_requests`, `503`
//! na hora, com `Retry-After`; o health check não conta.

use std::sync::Arc;

use rors::axum::http::StatusCode;
use rors::testing::TestApp;
use tokio::sync::Notify;

#[tokio::test]
async fn requests_above_the_concurrency_limit_get_503_right_away() {
    let release = Arc::new(Notify::new());
    let started = Arc::new(Notify::new());
    let (r, s) = (Arc::clone(&release), Arc::clone(&started));
    let app = TestApp::new(hello::app().set("web.max_concurrent_requests", 1).routes(move |router| {
        router.route(
            "/ocupada",
            rors::axum::routing::get(move || {
                let (r, s) = (Arc::clone(&r), Arc::clone(&s));
                async move {
                    s.notify_one();
                    r.notified().await;
                    "pronta"
                }
            }),
        )
    }));

    let busy = app.get("/ocupada");
    let others = async {
        started.notified().await;
        let refused = app.get("/").await.assert_status(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.problem_code().as_deref(), Some("RORS-WEB-503"));
        assert_eq!(refused.header("retry-after"), Some("1"));
        assert!(refused.text().contains("máximo de 1 requisições"), "{}", refused.text());
        // O health check não conta: o orquestrador vê o processo vivo.
        app.get("/up").await.assert_status(StatusCode::OK);
        release.notify_one();
    };
    let (busy, ()) = tokio::join!(busy, others);
    busy.assert_status(StatusCode::OK);
    // A vaga volta quando a resposta termina.
    app.get("/").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn zero_turns_the_concurrency_limit_off() {
    let app = TestApp::new(hello::app().set("web.max_concurrent_requests", 0));
    let (a, b) = tokio::join!(app.get("/"), app.get("/"));
    a.assert_status(StatusCode::OK);
    b.assert_status(StatusCode::OK);
}
