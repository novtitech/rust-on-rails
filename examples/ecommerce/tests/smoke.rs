use rors::axum::http::StatusCode;
use rors::testing::TestApp;

#[tokio::test]
async fn health_check_responds() {
    let app = TestApp::new(ecommerce::app());
    app.get("/up").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn home_page_renders() {
    let app = TestApp::new(ecommerce::app());
    let res = app.get("/").await.assert_status(StatusCode::OK);
    let html = res.text();
    assert!(html.contains("\"component\":\"Home\""), "{html}");
    assert!(html.contains("Ecommerce"));
}
