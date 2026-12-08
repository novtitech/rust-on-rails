//! I18n (ADR 0026 e 0077): `Locale` por `?locale`, sessão e `Accept-Language`, `t!` com
//! argumentos e plural, boot.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::i18n::CtxI18nExt as _;
use rors::prelude::*;
use rors::testing::TestApp;
use serde::Deserialize;
use serde_json::{Value, json};

const SESSION: &str = "__Host-rors_session";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocaleForm {
    pub locale: String,
}

/// Guarda o idioma escolhido como preferência da sessão.
#[action(POST "/idioma", name = "test.locale", skip_authz = "preferência da própria sessão")]
pub async fn choose_locale(ctx: Ctx, session: Session, Json(form): Json<LocaleForm>) -> Result<StatusCode> {
    ctx.i18n().locale(&form.locale).remember(&session)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn greeting_at(app: &TestApp, uri: &str, cookie: Option<&str>, accept_language: Option<&str>) -> Value {
    let mut req = Request::builder().uri(uri);
    if let Some(token) = cookie {
        req = req.header(header::COOKIE, format!("{SESSION}={token}"));
    }
    if let Some(value) = accept_language {
        req = req.header(header::ACCEPT_LANGUAGE, value);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await.assert_status(StatusCode::OK).json()
}

async fn remember(app: &TestApp, locale: &str) -> rors::testing::TestResponse {
    let req = Request::builder()
        .method("POST")
        .uri("/idioma")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "locale": locale }).to_string()))
        .expect("requisição");
    app.request(req).await
}

async fn greeting(app: &TestApp, accept_language: Option<&str>) -> Value {
    let mut req = Request::builder().uri("/ola/Ana");
    if let Some(value) = accept_language {
        req = req.header(header::ACCEPT_LANGUAGE, value);
    }
    app.request(req.body(Body::empty()).expect("requisição")).await.assert_status(StatusCode::OK).json()
}

#[tokio::test]
async fn messages_follow_the_accept_language_header() {
    let app = TestApp::new(hello::app());
    let pt = greeting(&app, None).await;
    assert_eq!(pt["locale"], "pt-BR", "sem cabeçalho: i18n.default_locale");
    assert_eq!(pt["greeting"], "Olá, Ana!");
    assert_eq!(pt["products"], "3 produtos no catálogo");

    let en = greeting(&app, Some("en-US,en;q=0.9,pt;q=0.5")).await;
    assert_eq!(en["locale"], "en");
    assert_eq!(en["greeting"], "Hello, Ana!");
    assert_eq!(en["products"], "3 products in the catalog");

    let fallback = greeting(&app, Some("de-DE, fr;q=0.8")).await;
    assert_eq!(fallback["locale"], "pt-BR", "sem idioma disponível: o padrão");
}

#[tokio::test]
async fn plural_forms_follow_the_count() {
    let app = TestApp::new(hello::app());
    let i18n = app.ctx().i18n();
    let en = i18n.locale("en");
    assert_eq!(rors::t!(en, "home-products", count = 0), "No products in the catalog");
    assert_eq!(rors::t!(en, "home-products", count = 1), "1 product in the catalog");
    let pt = i18n.locale("pt");
    assert_eq!(pt.as_str(), "pt-BR", "mesmo idioma sem região");
    assert_eq!(rors::t!(pt, "home-products", count = 1_u64), "1 produto no catálogo");
}

#[tokio::test]
async fn the_default_locale_comes_from_the_configuration() {
    let app = TestApp::new(hello::app().set("i18n.default_locale", "en"));
    assert_eq!(app.ctx().i18n().default_locale().as_str(), "en");
}

#[tokio::test]
async fn boot_fails_when_the_default_locale_has_no_messages() {
    let err = hello::app().env("test").set("i18n.default_locale", "es").build().expect_err("boot");
    let text = err.to_string();
    assert!(text.contains("RORS-I18N-001") && text.contains("config/locales/es/"), "{text}");
}

#[tokio::test]
async fn the_query_parameter_wins_over_the_accept_language_header() {
    let app = TestApp::new(hello::app());
    let en = greeting_at(&app, "/ola/Ana?locale=en", None, Some("pt-BR")).await;
    assert_eq!((en["locale"].as_str(), en["greeting"].as_str()), (Some("en"), Some("Hello, Ana!")));
    let unknown = greeting_at(&app, "/ola/Ana?locale=xx-YY", None, Some("en")).await;
    assert_eq!(unknown["locale"], "en", "idioma não carregado: vale o cabeçalho");
}

#[tokio::test]
async fn the_query_parameter_can_be_renamed_or_turned_off() {
    let app = TestApp::new(hello::app().set("i18n.query_param", "lang"));
    assert_eq!(greeting_at(&app, "/ola/Ana?lang=en", None, None).await["locale"], "en");
    assert_eq!(greeting_at(&app, "/ola/Ana?locale=en", None, None).await["locale"], "pt-BR");
    let off = TestApp::new(hello::app().set("i18n.query_param", ""));
    assert_eq!(greeting_at(&off, "/ola/Ana?locale=en", None, None).await["locale"], "pt-BR");
}

#[tokio::test]
async fn the_session_preference_comes_after_the_query_and_before_the_header() {
    let app = TestApp::new(hello::app());
    let res = remember(&app, "en").await.assert_status(StatusCode::NO_CONTENT);
    let token = res.cookie(SESSION).expect("cookie da sessão");
    let pref = greeting_at(&app, "/ola/Ana", Some(&token), Some("pt-BR")).await;
    assert_eq!(pref["locale"], "en", "a sessão vence o cabeçalho");
    let query = greeting_at(&app, "/ola/Ana?locale=pt-BR", Some(&token), None).await;
    assert_eq!(query["locale"], "pt-BR", "a query vence a sessão");

    // Um idioma não carregado vira o padrão (`I18n::locale`), e é ele que fica guardado.
    let res = remember(&app, "de").await.assert_status(StatusCode::NO_CONTENT);
    let token = res.cookie(SESSION).expect("cookie da sessão");
    assert_eq!(greeting_at(&app, "/ola/Ana", Some(&token), Some("en")).await["locale"], "pt-BR");
}

#[tokio::test]
async fn remembering_fails_with_a_code_when_the_session_preference_is_off() {
    let app = TestApp::new(hello::app().set("i18n.session_key", ""));
    let res = remember(&app, "en").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.json::<Value>()["code"], "RORS-I18N-005");
}

#[tokio::test]
async fn boot_rejects_a_query_parameter_that_needs_escaping() {
    let err = hello::app().env("test").set("i18n.query_param", "a b").build().expect_err("boot");
    let text = err.to_string();
    assert!(text.contains("RORS-I18N-001") && text.contains("i18n.query_param"), "{text}");
}

#[tokio::test]
async fn responses_that_use_the_locale_vary_on_accept_language() {
    let app = TestApp::new(hello::app());
    let res = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    let vary: Vec<&str> = res.headers.get_all(header::VARY).iter().filter_map(|v| v.to_str().ok()).collect();
    assert!(vary.iter().any(|v| v.eq_ignore_ascii_case("accept-language")), "{vary:?}");
    let up = app.get("/up").await;
    assert!(up.headers.get(header::VARY).is_none(), "sem `Locale`, sem `Vary`");
}
