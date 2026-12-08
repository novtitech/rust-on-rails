//! `Authorization: Bearer` pelo extrator `rors::BearerToken` (RFC 6750, ADR 0073).
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

const SESSION: &str = "__Host-rors_session";

async fn get(app: &TestApp, uri: &str, authorization: Option<&str>, session: Option<&str>) -> TestResponse {
    let mut req = Request::builder().method("GET").uri(uri);
    if let Some(value) = authorization {
        req = req.header(header::AUTHORIZATION, value);
    }
    if let Some(token) = session {
        req = req.header(header::COOKIE, format!("{SESSION}={token}"));
    }
    app.request(req.body(Body::empty()).expect("requisição válida")).await
}

#[tokio::test]
async fn an_optional_bearer_token_lets_the_action_choose_between_token_and_session() {
    let app = TestApp::new(hello::app());
    let via = |res: TestResponse| res.assert_status(StatusCode::OK).json::<Value>()["via"].clone();
    assert_eq!(via(get(&app, "/conta/acesso", None, None).await), Value::Null);
    assert_eq!(via(get(&app, "/conta/acesso", Some("Bearer abc123"), None).await), json!("token"));
    assert_eq!(via(get(&app, "/conta/acesso", Some("Basic dXNlcjpzZW5oYQ=="), None).await), Value::Null);

    let login = app.post_json("/conta/login", &json!({ "user": "ana" })).await.assert_status(StatusCode::NO_CONTENT);
    let session = login.cookie(SESSION).expect("cookie da sessão");
    assert_eq!(via(get(&app, "/conta/acesso", None, Some(&session)).await), json!("session"));
}

#[tokio::test]
async fn a_malformed_or_missing_bearer_token_is_a_401_that_asks_for_one() {
    let app = TestApp::new(hello::app());
    for (uri, authorization) in [
        ("/conta/acesso", Some("Bearer ")),
        ("/conta/acesso", Some("Bearer a b")),
        ("/conta/token", None),
        ("/conta/token", Some("Basic dXNlcjpzZW5oYQ==")),
    ] {
        let res = get(&app, uri, authorization, None).await.assert_status(StatusCode::UNAUTHORIZED);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-401"), "{uri} {authorization:?}");
        assert_eq!(res.headers.get(header::WWW_AUTHENTICATE).map(|v| v.to_str().expect("ASCII")), Some("Bearer"));
    }
    let long = format!("Bearer {}", "a".repeat(rors::MAX_BEARER_TOKEN_BYTES + 1));
    get(&app, "/conta/token", Some(&long), None).await.assert_status(StatusCode::UNAUTHORIZED);
    let res = get(&app, "/conta/token", Some("Bearer segredo-123"), None).await.assert_status(StatusCode::OK);
    assert_eq!(res.json::<Value>(), json!({ "bytes": 11 }));
    assert!(!res.text().contains("segredo"), "o token não volta na resposta");
}
