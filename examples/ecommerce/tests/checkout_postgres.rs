//! Checkouts simultâneos no PostgreSQL, onde as transações correm de verdade em paralelo.
//!
//! Rodam só com `RORS_TEST_POSTGRES_URL` definida (um schema descartável por teste); sem ela,
//! passam sem fazer nada. No SQLite as escritas são serializadas e a corrida não acontece.

#![expect(clippy::expect_used, clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use ecommerce::features::catalog::{Product, ProductId};
use rors::axum::http::StatusCode;
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::{TestApp, TestClient};
use serde_json::{Value, json};

mod support;

/// A aplicação num schema novo do PostgreSQL, ou `None` sem `RORS_TEST_POSTGRES_URL`.
async fn postgres_app() -> Option<PgApp> {
    let base = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty())?;
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let schema = format!("shop_checkout_{}_{n}_{nanos}", std::process::id());
    let section = rors::config::DatabaseSection { url: base.clone(), ..Default::default() };
    let admin = rors::record::Db::connect_lazy(&section, std::path::Path::new(".")).unwrap();
    rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\"")))
        .execute(admin.as_postgres().unwrap())
        .await
        .unwrap();
    admin.close().await;
    let separator = if base.contains('?') { '&' } else { '?' };
    let builder = ecommerce::app().set("database.url", format!("{base}{separator}options=-c%20search_path%3D{schema}"));
    let app = TestApp::new(builder);
    let migrations = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    migrations.migrate().await.expect("as migrations aplicam");
    Some(PgApp { app, _schema: Some(DropSchema { base, schema }) })
}

/// Apaga o schema de teste ao sair, também quando o teste entra em pânico. Roda numa thread com
/// runtime próprio (o `Drop` não pode esperar), e sem isso cada execução deixava um schema no
/// banco de testes até esgotar a memória compartilhada do PostgreSQL.
struct DropSchema {
    base: String,
    schema: String,
}

impl Drop for DropSchema {
    fn drop(&mut self) {
        let (base, schema) = (self.base.clone(), self.schema.clone());
        let dropped = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let section = rors::config::DatabaseSection { url: base, ..Default::default() };
                let admin = rors::record::Db::connect_lazy(&section, std::path::Path::new(".")).ok()?;
                // Um lock preso (conexão do app ainda aberta) não pode travar a saída.
                let sql = format!("SET lock_timeout = '5s'; DROP SCHEMA IF EXISTS \"{schema}\" CASCADE");
                let done = rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(sql))
                    .execute(admin.as_postgres()?)
                    .await
                    .ok();
                admin.close().await;
                done
            })
        })
        .join();
        // Falhar ao apagar não pode derrubar o teste (nem um pânico em andamento): só avisa.
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("aviso: o schema de teste `{}` não foi apagado", self.schema);
        }
    }
}

/// O app de teste e, no PostgreSQL, o schema que ele usa (apagado depois do app).
struct PgApp {
    app: TestApp,
    _schema: Option<DropSchema>,
}

impl std::ops::Deref for PgApp {
    type Target = TestApp;

    fn deref(&self) -> &TestApp {
        &self.app
    }
}

async fn product(admin: &TestClient<'_>, slug: &str, stock: i32) -> i64 {
    let category: Value = admin
        .post_json("/categories", &json!({ "name": format!("Categoria {slug}"), "slug": format!("cat-{slug}") }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let form = json!({
        "category_id": category["id"], "name": format!("Produto {slug}"), "slug": slug,
        "description": "Produto fictício", "price_cents": 1000, "stock": stock, "active": true
    });
    let created: Value = admin.post_json("/products", &form).await.assert_status(StatusCode::CREATED).json();
    created["id"].as_i64().expect("id numérico")
}

async fn add(client: &TestClient<'_>, product_id: i64) {
    client
        .post_json("/cart/items", &json!({ "product_id": product_id, "quantity": 1 }))
        .await
        .assert_status(StatusCode::CREATED);
}

async fn stock(app: &TestApp, id: i64) -> i32 {
    Product::find(ProductId::new(id), &app.ctx().db()).await.expect("o produto existe").stock
}

const ROUNDS: usize = 10;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_double_click_on_checkout_places_one_order() {
    let Some(app) = postgres_app().await else { return };
    let admin = support::admin(&app).await;
    let book = product(&admin, "livro", 1000).await;
    let ana = support::signed_in(&app, "ana@example.com").await;

    let empty = json!({});
    for round in 0..ROUNDS {
        add(&ana, book).await;
        let (first, second) = tokio::join!(ana.post_json("/orders", &empty), ana.post_json("/orders", &empty));
        let (placed, refused) = if first.status == StatusCode::CREATED { (first, second) } else { (second, first) };
        placed.assert_status(StatusCode::CREATED);
        // O segundo perde a corrida pelo carrinho (409) ou já o encontra vazio (422).
        assert!(
            matches!(refused.problem_code().as_deref(), Some("SHOP-ORDERS-004" | "SHOP-ORDERS-001")),
            "rodada {round}: {} {}",
            refused.status,
            refused.text()
        );
    }
    let orders: Value = ana.get("/orders").await.json();
    assert_eq!(orders["total"], ROUNDS, "um pedido por carrinho");
    assert_eq!(stock(&app, book).await, 1000 - i32::try_from(ROUNDS).unwrap(), "o estoque baixa uma vez por pedido");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crossed_carts_check_out_without_deadlock() {
    let Some(app) = postgres_app().await else { return };
    let admin = support::admin(&app).await;
    let (p1, p2) = (product(&admin, "um", 1000).await, product(&admin, "dois", 1000).await);
    let ana = support::signed_in(&app, "ana@example.com").await;
    let bia = support::signed_in(&app, "bia@example.com").await;

    let empty = json!({});
    for round in 0..ROUNDS {
        // Itens incluídos em ordens opostas: sem a baixa ordenada, cada um trava um produto e
        // espera o outro.
        add(&ana, p1).await;
        add(&ana, p2).await;
        add(&bia, p2).await;
        add(&bia, p1).await;
        let (a, b) = tokio::join!(ana.post_json("/orders", &empty), bia.post_json("/orders", &empty));
        assert_eq!(
            (a.status, b.status),
            (StatusCode::CREATED, StatusCode::CREATED),
            "rodada {round}: {} / {}",
            a.text(),
            b.text()
        );
    }
    let sold = 2 * i32::try_from(ROUNDS).unwrap();
    assert_eq!((stock(&app, p1).await, stock(&app, p2).await), (1000 - sold, 1000 - sold));
}
