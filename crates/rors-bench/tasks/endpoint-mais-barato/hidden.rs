//! Testes ocultos do RoRs-Bench: `GET /products/cheapest`.

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

async fn app() -> TestApp {
    let app = TestApp::new(loja::app());
    let admin = app
        .ctx()
        .try_get::<dyn DatabaseAdmin>()
        .expect("banco registrado");
    admin.migrate().await.expect("migrations aplicam");
    app
}

#[tokio::test]
async fn cheapest_is_the_product_with_the_lowest_price() {
    let app = app().await;
    for (name, price) in [("caneca", 3500), ("caneta", 450), ("camiseta", 5990)] {
        app.post_json("/products", &json!({ "name": name, "price_cents": price }))
            .await
            .assert_status(StatusCode::CREATED);
    }
    let cheapest: Value = app
        .get("/products/cheapest")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(cheapest["name"], "caneta");
    assert_eq!(cheapest["price_cents"], 450);
    // A rota nova não quebra a de um produto pelo id.
    app.get("/products/1").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn without_products_it_is_a_404_problem() {
    let res = app()
        .await
        .get("/products/cheapest")
        .await
        .assert_status(StatusCode::NOT_FOUND);
    let content_type = res.header("content-type").unwrap_or_default().to_owned();
    assert!(
        content_type.starts_with("application/problem+json"),
        "{content_type}"
    );
}
