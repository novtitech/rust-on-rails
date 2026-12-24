//! Contrato do cache (ADR 0462): `.cache()` no boot, `ctx.cache()` nas actions e as recusas de
//! configuração que impedem a aplicação de subir.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rors::prelude::*;
use rors::testing::TestApp;

/// Quantas vezes o cálculo "caro" rodou.
static COMPUTED: AtomicU64 = AtomicU64::new(0);

/// Um total calculado uma vez e servido do cache por um minuto.
#[action(GET "/cache-test/total", name = "cache_test.total")]
pub async fn total(ctx: Ctx) -> Result<String> {
    let total: u64 = ctx
        .cache()
        .fetch("cache-test:total", Duration::from_secs(60), || async {
            Ok::<_, AppError>(COMPUTED.fetch_add(1, Ordering::SeqCst) + 100)
        })
        .await?;
    Ok(total.to_string())
}

#[tokio::test]
async fn the_cache_serves_the_computed_value_to_the_next_requests() {
    let app = TestApp::new(hello::app().cache());
    let first = app.get("/cache-test/total").await.assert_status(rors::axum::http::StatusCode::OK).text();
    let second = app.get("/cache-test/total").await.text();
    assert_eq!(first, second, "o segundo vem do cache");
    assert_eq!(COMPUTED.load(Ordering::SeqCst), 1);

    let cache = app.ctx().cache();
    assert_eq!(cache.get::<u64>("cache-test:total").await.expect("lê"), Some(100));
    assert!(cache.delete("cache-test:total").await.expect("apaga"));
    assert_eq!(app.get("/cache-test/total").await.text(), "101", "sem o valor, calcula de novo");
}

#[tokio::test]
async fn an_invalid_cache_section_stops_the_boot() {
    let err = hello::app().cache().set("cache.store", "redis").env("test").build().expect_err("boot recusado");
    let text = err.to_string();
    assert!(text.contains("RORS-CACHE-001") && text.contains("use `memory` ou `null`"), "{text}");
    let err = hello::app().cache().set("cache.max_entries", 0).env("test").build().expect_err("boot recusado");
    assert!(err.to_string().contains("cache.max_entries"), "{err}");
}
