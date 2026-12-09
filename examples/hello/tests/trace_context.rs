//! `TraceContext` (ADR 0183): um `traceparent` válido (W3C Trace Context) chega à action, que
//! continua o mesmo trace nas chamadas de saída; sem ele, ou inválido, abre-se um trace novo.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::testing::TestApp;
use serde_json::Value;

const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const PARENT: &str = "00f067aa0ba902b7";

async fn trace(app: &TestApp, traceparent: Option<&str>) -> Value {
    let mut req = Request::get("/trace");
    if let Some(value) = traceparent {
        req = req.header("traceparent", value);
    }
    let res = app.request(req.body(Body::empty()).expect("requisição")).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    res.json()
}

/// `00-<trace>-<span>-<flags>` com o span novo: 16 hex minúsculos, diferente do pai.
fn child_of(json: &Value, trace_id: &str, flags: &str) -> String {
    let header = json["traceparent"].as_str().expect("traceparent");
    let parts: Vec<&str> = header.split('-').collect();
    let [version, trace, span, got_flags]: [&str; 4] = parts.try_into().expect("quatro partes");
    assert_eq!((version, trace, got_flags), ("00", trace_id, flags), "{header}");
    assert_eq!(span.len(), 16, "{header}");
    assert!(span.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{header}");
    assert_ne!(span, "0000000000000000", "{header}");
    span.to_owned()
}

#[tokio::test]
async fn a_valid_traceparent_is_continued_with_a_new_span() {
    let app = TestApp::new(hello::app());
    let json = trace(&app, Some(&format!("00-{TRACE}-{PARENT}-01"))).await;
    assert_eq!(json["trace_id"], TRACE);
    assert_eq!(json["parent_id"], PARENT);
    let span = child_of(&json, TRACE, "01");
    assert_ne!(span, PARENT, "a chamada de saída é filha, não a mesma");
}

#[tokio::test]
async fn without_a_valid_traceparent_a_new_trace_is_opened() {
    let app = TestApp::new(hello::app());
    for header in [
        None,
        Some(format!("00-{}-{PARENT}-01", "0".repeat(32))),
        Some(format!("00-{}-{PARENT}-01", TRACE.to_uppercase())),
        Some(format!("01-{TRACE}-{PARENT}-01")),
        Some("lixo".to_owned()),
    ] {
        let json = trace(&app, header.as_deref()).await;
        let trace_id = json["trace_id"].as_str().expect("trace_id").to_owned();
        assert_ne!(trace_id, TRACE, "{header:?}");
        assert_eq!(trace_id.len(), 32, "{header:?}");
        assert!(json["parent_id"].is_null(), "{header:?}");
        child_of(&json, &trace_id, "01");
    }
}

#[tokio::test]
async fn traceparent_can_be_turned_off() {
    let app = TestApp::new(hello::app().set("web.traceparent", false));
    let json = trace(&app, Some(&format!("00-{TRACE}-{PARENT}-01"))).await;
    assert_ne!(json["trace_id"], TRACE, "desligado, o cabeçalho é ignorado");
    assert!(json["parent_id"].is_null());
}

async fn trace_with_state(app: &TestApp, traceparent: &str, states: &[&str]) -> Value {
    let mut req = Request::get("/trace").header("traceparent", traceparent);
    for state in states {
        req = req.header("tracestate", *state);
    }
    let res = app.request(req.body(Body::empty()).expect("requisição")).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    res.json()
}

#[tokio::test]
async fn the_tracestate_follows_a_valid_traceparent_and_is_dropped_otherwise() {
    let app = TestApp::new(hello::app());
    let valid = format!("00-{TRACE}-{PARENT}-01");
    let json = trace_with_state(&app, &valid, &["rojo=00f067aa0ba902b7", " congo=t61rcWkgMzE "]).await;
    assert_eq!(json["tracestate"], "rojo=00f067aa0ba902b7,congo=t61rcWkgMzE", "normalizado, na ordem");

    // Inválido (chave em maiúsculas, repetida) ou sem `traceparent` válido: descartado inteiro.
    for states in [&["Rojo=1"][..], &["a=1", "a=2"][..]] {
        assert!(trace_with_state(&app, &valid, states).await["tracestate"].is_null(), "{states:?}");
    }
    assert!(trace_with_state(&app, "lixo", &["rojo=1"]).await["tracestate"].is_null());
    let off = TestApp::new(hello::app().set("web.traceparent", false));
    assert!(trace_with_state(&off, &valid, &["rojo=1"]).await["tracestate"].is_null(), "desligado");
}

#[tokio::test]
async fn the_baggage_is_normalized_and_independent_of_the_traceparent() {
    let app = TestApp::new(hello::app());
    let get = |baggage: &'static str| {
        Request::get("/trace").header("baggage", baggage).body(Body::empty()).expect("requisição")
    };
    let json: Value = app.request(get("userId = alice, tenant=acme;ttl=30")).await.json();
    assert_eq!(json["baggage"], "userId=alice,tenant=acme;ttl=30");
    assert!(json["parent_id"].is_null(), "sem traceparent, trace novo, e o baggage continua");

    let bad: Value = app.request(get("ok=1,a=x y")).await.json();
    assert!(bad["baggage"].is_null(), "inválido: descartado inteiro");
    let off = TestApp::new(hello::app().set("web.traceparent", false));
    assert!(off.request(get("a=1")).await.json::<Value>()["baggage"].is_null(), "desligado");
}
