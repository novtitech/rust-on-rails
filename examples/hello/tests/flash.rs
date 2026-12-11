//! Flash (ADR 0261): a action grava na sessão, a página seguinte mostra pelas props
//! compartilhadas, e a mensagem some depois de lida.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::axum::response::Redirect;
use rors::axum::routing::{get, post};
use rors::testing::{TestApp, TestResponse};
use rors::{AppError, Contract, Flash, FlashMessages};
use serde_json::{Value, json};

const SESSION: &str = "__Host-rors_session";

/// Props compartilhadas com o flash, como o layout de um projeto as declararia.
#[derive(serde::Serialize, Contract)]
struct Compartilhadas {
    flash: FlashMessages,
}

impl rors::axum::extract::FromRequestParts<rors::Ctx> for Compartilhadas {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut rors::axum::http::request::Parts,
        ctx: &rors::Ctx,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self { flash: FlashMessages::from_request_parts(parts, ctx).await? })
    }
}

async fn salvar(flash: Flash) -> Result<Redirect, AppError> {
    flash.notice("Produto criado.")?;
    flash.alert("Estoque baixo.")?;
    Ok(Redirect::to("/painel"))
}

async fn longo(flash: Flash) -> Result<Redirect, AppError> {
    flash.notice("x".repeat(5000))?;
    Ok(Redirect::to("/painel"))
}

fn app() -> TestApp {
    TestApp::new(
        hello::app()
            .set("frontend.kind", "react")
            .set("frontend.dev_server", "http://localhost:5173")
            .shared_props::<Compartilhadas>()
            .routes(|r| {
                r.route("/salvar", post(salvar))
                    .route("/longo", post(longo))
                    .route("/so-le", get(|m: FlashMessages| async move { rors::Json(m) }))
            }),
    )
}

fn req(method: &str, uri: &str, session: Option<&str>) -> Request<Body> {
    let mut r =
        Request::builder().method(method).uri(uri).header("x-inertia", "true").header("x-inertia-version", "dev");
    if let Some(token) = session {
        r = r.header(header::COOKIE, format!("{SESSION}={token}"));
    }
    r.body(Body::empty()).expect("requisição válida")
}

fn flash_of(res: TestResponse) -> Value {
    let page: Value = res.assert_status(StatusCode::OK).json();
    page.pointer("/props/shared/flash").cloned().expect("props.shared.flash na página")
}

#[tokio::test]
async fn the_flash_shows_once_on_the_next_page() {
    let app = app();
    let res = app.request(req("POST", "/salvar", None)).await.assert_status(StatusCode::SEE_OTHER);
    let session = res.cookie(SESSION).expect("a mensagem cria a sessão");

    let flash = flash_of(app.request(req("GET", "/painel", Some(&session))).await);
    assert_eq!(flash, json!({ "notice": "Produto criado.", "alert": "Estoque baixo." }));
    // Lida uma vez, some.
    let flash = flash_of(app.request(req("GET", "/painel", Some(&session))).await);
    assert_eq!(flash, json!({}));
}

#[tokio::test]
async fn reading_an_empty_flash_does_not_create_a_session() {
    let app = app();
    let res = app.request(req("GET", "/painel", None)).await;
    assert!(res.cookie(SESSION).is_none(), "visitante sem flash não ganha sessão");
    assert_eq!(flash_of(res), json!({}));
    let res = app.request(req("GET", "/so-le", None)).await.assert_status(StatusCode::OK);
    assert!(res.cookie(SESSION).is_none());
}

#[tokio::test]
async fn a_flash_over_the_session_limit_is_a_coded_error() {
    let res = app().request(req("POST", "/longo", None)).await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-AUTH-007"));
}

#[test]
fn the_flash_has_its_typescript_type_in_the_contract() {
    let declaration = <Compartilhadas as rors::contract::Contract>::declaration();
    assert!(declaration.contains("flash: { notice?: string; alert?: string }"), "{declaration}");
}
