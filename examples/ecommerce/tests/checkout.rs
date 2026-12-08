//! Carrinho, checkout e pedidos, de ponta a ponta pelo HTTP.

use ecommerce::features::catalog::{Product, ProductId};
use rors::axum::http::StatusCode;
use rors::mailer::CtxMailerExt as _;
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::{TestApp, TestClient};
use serde_json::{Value, json};

mod support;

async fn app() -> TestApp {
    let app = TestApp::new(ecommerce::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

/// Cria um produto pelo administrador e devolve o id.
async fn product(admin: &TestClient<'_>, slug: &str, price_cents: i32, stock: i32, active: bool) -> i64 {
    let category: Value = admin
        .post_json("/categories", &json!({ "name": format!("Categoria {slug}"), "slug": format!("cat-{slug}") }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let form = json!({
        "category_id": category["id"], "name": format!("Produto {slug}"), "slug": slug,
        "description": "Produto fictício", "price_cents": price_cents, "stock": stock, "active": active
    });
    let created: Value = admin.post_json("/products", &form).await.assert_status(StatusCode::CREATED).json();
    created["id"].as_i64().expect("id numérico")
}

async fn stock(app: &TestApp, id: i64) -> i32 {
    Product::find(ProductId::new(id), &app.ctx().db()).await.expect("o produto existe").stock
}

async fn add(client: &TestClient<'_>, product_id: i64, quantity: i32) -> rors::testing::TestResponse {
    client.post_json("/cart/items", &json!({ "product_id": product_id, "quantity": quantity })).await
}

#[tokio::test]
async fn a_customer_fills_the_cart_checks_out_and_gets_the_confirmation() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 8990, 3, true).await;
    let mug = product(&admin, "caneca", 2500, 5, true).await;
    let ana = support::signed_in(&app, "ana@example.com").await;

    let first: Value = add(&ana, book, 2).await.assert_status(StatusCode::CREATED).json();
    add(&ana, book, 1).await.assert_status(StatusCode::OK);
    add(&ana, mug, 1).await.assert_status(StatusCode::CREATED);
    let cart: Value = ana.get("/cart").await.assert_status(StatusCode::OK).json();
    assert_eq!(cart["lines"][0]["quantity"], 3, "o mesmo produto soma a quantidade: {cart}");
    assert_eq!(cart["total_cents"], 3 * 8990 + 2500);

    let item = first["id"].as_i64().expect("id do item");
    ana.patch_json(&format!("/cart/items/{item}"), &json!({ "quantity": 2 })).await.assert_status(StatusCode::OK);

    let placed: Value = ana.post_json("/orders", &json!({})).await.assert_status(StatusCode::CREATED).json();
    assert_eq!(placed["order"]["total_cents"], 20_480, "{placed}");
    assert_eq!(placed["order"]["status"], "confirmed");
    assert_eq!(placed["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(placed["items"][0]["unit_price_cents"], 8990, "o preço do momento fica no pedido");
    assert_eq!((stock(&app, book).await, stock(&app, mug).await), (1, 4), "o estoque baixa");

    let cart: Value = ana.get("/cart").await.json();
    assert_eq!(cart["lines"], json!([]), "o carrinho esvazia");
    let orders: Value = ana.get("/orders").await.assert_status(StatusCode::OK).json();
    assert_eq!(orders["total"], 1, "{orders}");
    let id = placed["order"]["id"].as_i64().expect("id do pedido");
    let shown: Value = ana.get(&format!("/orders/{id}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, placed);

    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0), "o e-mail sai pelo job");
    let sent = app.ctx().mailer().deliveries();
    let mail = sent.iter().find(|m| m.to() == ["ana@example.com"]).expect("a confirmação para a cliente");
    assert!(mail.text().contains(&format!("Pedido #{id} confirmado")), "{}", mail.text());
    assert!(mail.text().contains("2 x Produto livro: R$ 179,80"), "{}", mail.text());
    assert!(mail.text().contains("Total: R$ 204,80"), "{}", mail.text());
}

#[tokio::test]
async fn a_checkout_without_enough_stock_changes_nothing() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 8990, 1, true).await;
    let mug = product(&admin, "caneca", 2500, 5, true).await;
    let ana = support::signed_in(&app, "ana@example.com").await;

    let res = ana.post_json("/orders", &json!({})).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-ORDERS-001"), "carrinho vazio");

    add(&ana, mug, 1).await.assert_status(StatusCode::CREATED);
    add(&ana, book, 2).await.assert_status(StatusCode::CREATED);
    let res = ana.post_json("/orders", &json!({})).await.assert_status(StatusCode::CONFLICT);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-ORDERS-003"));
    assert!(res.text().contains("Produto livro"), "o erro diz qual produto: {}", res.text());

    assert_eq!((stock(&app, book).await, stock(&app, mug).await), (1, 5), "nenhum estoque baixa");
    let cart: Value = ana.get("/cart").await.json();
    assert_eq!(cart["lines"].as_array().map(Vec::len), Some(2), "o carrinho fica como estava");
    let orders: Value = ana.get("/orders").await.json();
    assert_eq!(orders["total"], 0, "{orders}");
    assert_eq!(app.perform_jobs().await.performed, 0, "nenhum e-mail");
}

#[tokio::test]
async fn a_product_taken_off_sale_blocks_the_checkout() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 8990, 3, true).await;
    let ana = support::signed_in(&app, "ana@example.com").await;
    add(&ana, book, 1).await.assert_status(StatusCode::CREATED);

    let off = json!({
        "category_id": Product::find(ProductId::new(book), &app.ctx().db()).await.expect("existe").category_id,
        "name": "Produto livro", "slug": "livro", "description": "Produto fictício",
        "price_cents": 8990, "stock": 3, "active": false
    });
    admin.patch_json(&format!("/products/{book}"), &off).await.assert_status(StatusCode::OK);

    let res = ana.post_json("/orders", &json!({})).await.assert_status(StatusCode::CONFLICT);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-ORDERS-003"));
    let res = add(&ana, book, 1).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-CART-001"), "fora de venda não entra no carrinho");
}

#[tokio::test]
async fn the_cart_refuses_bad_quantities_and_foreign_owners() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 8990, 3, true).await;

    assert_eq!(app.get("/cart").await.status, StatusCode::UNAUTHORIZED, "sem login");
    let ana = support::signed_in(&app, "ana@example.com").await;
    for quantity in [0, -1, 100] {
        let res = add(&ana, book, quantity).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"), "quantidade {quantity}");
    }
    let res = add(&ana, 999_999, 1).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-CART-001"));

    let bia = support::signed_in(&app, "bia@example.com").await;
    let bia_id = bia.get("/me").await.json::<Value>()["id"].clone();
    let res = ana.post_json("/cart/items", &json!({ "product_id": book, "quantity": 1, "user_id": bia_id })).await;
    assert!(res.status.is_client_error(), "o dono não vem do corpo: {}", res.status);
    let cart: Value = bia.get("/cart").await.json();
    assert_eq!(cart["lines"], json!([]), "nada entrou no carrinho da Bia");

    let item: Value = add(&ana, book, 1).await.assert_status(StatusCode::CREATED).json();
    let item = item["id"].as_i64().expect("id do item");
    let res = add(&ana, book, -1).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"), "incluir não tira unidades");
    let res = bia.patch_json(&format!("/cart/items/{item}"), &json!({ "quantity": 3 })).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text());
    // Lacuna 4 do ADR 0066: com corpo inválido, quem não é dono recebe 403, não 422 com os campos.
    let res = bia.patch_json(&format!("/cart/items/{item}"), &json!({})).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text());
    assert!(!res.text().contains("quantity"), "{}", res.text());
    bia.delete(&format!("/cart/items/{item}")).await.assert_status(StatusCode::FORBIDDEN);
    ana.delete(&format!("/cart/items/{item}")).await.assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_order_is_visible_only_to_its_owner() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 8990, 3, true).await;
    let ana = support::signed_in(&app, "ana@example.com").await;
    add(&ana, book, 1).await.assert_status(StatusCode::CREATED);
    let placed: Value = ana.post_json("/orders", &json!({})).await.assert_status(StatusCode::CREATED).json();
    let id = placed["order"]["id"].as_i64().expect("id do pedido");

    let bia = support::signed_in(&app, "bia@example.com").await;
    bia.get(&format!("/orders/{id}")).await.assert_status(StatusCode::FORBIDDEN);
    let orders: Value = bia.get("/orders").await.json();
    assert_eq!(orders["total"], 0, "a lista só traz os pedidos de quem pede: {orders}");
    assert_eq!(app.get(&format!("/orders/{id}")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_cart_holds_at_most_fifty_distinct_products() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let ana = support::signed_in(&app, "ana@example.com").await;
    for n in 0..50 {
        let id = product(&admin, &format!("p{n}"), 100, 10, true).await;
        add(&ana, id, 1).await.assert_status(StatusCode::CREATED);
    }
    let extra = product(&admin, "p50", 100, 10, true).await;
    let res = add(&ana, extra, 1).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("SHOP-CART-002"));
}

#[tokio::test]
async fn products_refuse_negative_prices_and_stock() {
    let app = app().await;
    let admin = support::admin(&app).await;
    let category: Value = admin
        .post_json("/categories", &json!({ "name": "Livros", "slug": "livros" }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let form = json!({
        "category_id": category["id"], "name": "Livro", "slug": "livro",
        "description": "Produto fictício", "price_cents": -1, "stock": -1, "active": true
    });
    let res = admin.post_json("/products", &form).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert!(body["errors"]["price_cents"].is_array() && body["errors"]["stock"].is_array(), "{body}");
}
