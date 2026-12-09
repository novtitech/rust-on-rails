//! `Current<T>` e `MaybeCurrent<T>` de ponta a ponta (ADR 0201): a identidade resolvida pelo
//! `Authenticated` da aplicação, uma vez por requisição.

use std::sync::atomic::{AtomicUsize, Ordering};

use rors::axum::http::request::Parts;
use rors::prelude::*;
use rors::testing::TestApp;
use serde_json::{Value, json};

/// Quantas vezes a identidade foi resolvida.
static LOOKUPS: AtomicUsize = AtomicUsize::new(0);

/// Um usuário fictício identificado pelo cabeçalho `X-Demo-User` (só para o teste).
#[derive(Debug, Clone, serde::Serialize)]
pub struct DemoUser {
    name: String,
}

impl Authenticated for DemoUser {
    async fn authenticate(_ctx: &Ctx, parts: &mut Parts) -> Result<Option<Self>> {
        LOOKUPS.fetch_add(1, Ordering::SeqCst);
        match parts.headers.get("x-demo-user").map(|v| v.to_str()) {
            None => Ok(None),
            Some(Ok("bloqueado")) => Err(AppError::forbidden("Conta bloqueada.")),
            Some(Ok(name)) => Ok(Some(Self { name: name.to_owned() })),
            Some(Err(_)) => Err(AppError::bad_request("`X-Demo-User` inválido.")),
        }
    }
}

#[action(GET "/current/me", name = "current.me", skip_authz = "exemplo sem dados")]
pub async fn me(Current(user): Current<DemoUser>, MaybeCurrent(again): MaybeCurrent<DemoUser>) -> Json<Value> {
    Json(json!({ "name": user.name, "again": again.map(|u| u.name) }))
}

#[action(GET "/current/hello", name = "current.hello", skip_authz = "exemplo sem dados")]
pub async fn hello(MaybeCurrent(user): MaybeCurrent<DemoUser>) -> Json<Value> {
    Json(json!({ "name": user.map_or_else(|| "visitante".to_owned(), |u| u.name) }))
}

#[tokio::test]
async fn current_requires_the_identity_and_maybe_current_accepts_none() {
    let app = TestApp::new(hello::app());
    let get = |uri: &str, user: Option<&str>| {
        let mut req = rors::axum::http::Request::builder().uri(uri);
        if let Some(user) = user {
            req = req.header("X-Demo-User", user);
        }
        req.body(rors::axum::body::Body::empty()).expect("requisição")
    };

    let res = app.request(get("/current/me", None)).await.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-401"));

    let before = LOOKUPS.load(Ordering::SeqCst);
    let me: Value = app.request(get("/current/me", Some("ana"))).await.assert_status(StatusCode::OK).json();
    assert_eq!(me, json!({ "name": "ana", "again": "ana" }));
    assert_eq!(LOOKUPS.load(Ordering::SeqCst) - before, 1, "resolvida uma vez, para os dois extratores");

    let visitor: Value = app.request(get("/current/hello", None)).await.assert_status(StatusCode::OK).json();
    assert_eq!(visitor["name"], "visitante");
    let ana: Value = app.request(get("/current/hello", Some("ana"))).await.json();
    assert_eq!(ana["name"], "ana");

    // O erro da resolução vira a resposta, nos dois extratores.
    app.request(get("/current/me", Some("bloqueado"))).await.assert_status(StatusCode::FORBIDDEN);
    app.request(get("/current/hello", Some("bloqueado"))).await.assert_status(StatusCode::FORBIDDEN);
}
