//! I18n (ADR 0026): `Locale` pelo `Accept-Language`, `t!` com argumentos e plural, boot.
#![expect(clippy::expect_used, reason = "requisições montadas no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::i18n::CtxI18nExt as _;
use rors::testing::TestApp;
use serde_json::Value;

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
