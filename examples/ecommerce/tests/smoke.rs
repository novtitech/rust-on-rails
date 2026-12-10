use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::TestApp;

#[tokio::test]
async fn health_check_responds() {
    let app = TestApp::new(ecommerce::app());
    app.get("/up").await.assert_status(StatusCode::OK);
}

/// A versão do app (ADR 0307), de `.version(env!("CARGO_PKG_VERSION"))`, como no projeto gerado.
#[tokio::test]
async fn the_build_info_carries_the_version_of_the_package() {
    const TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";
    let app = TestApp::new(ecommerce::app().set("metrics.token", TOKEN));
    let req = Request::builder().uri("/metrics").header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    let text = app.request(req.body(Body::empty()).unwrap()).await.assert_status(StatusCode::OK).text();
    let version = env!("CARGO_PKG_VERSION");
    let info = text.lines().find(|l| l.starts_with("rors_build_info{")).unwrap_or_else(|| panic!("{text}"));
    assert!(info.contains(&format!(r#"service_version="{version}""#)), "{info}");
}

#[tokio::test]
async fn home_page_renders() {
    let app = TestApp::new(ecommerce::app());
    let res = app.get("/").await.assert_status(StatusCode::OK);
    let html = res.text();
    assert!(html.contains("\"component\":\"Home\""), "{html}");
    assert!(html.contains("Ecommerce"));
}
