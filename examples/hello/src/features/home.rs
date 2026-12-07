use rors::prelude::*;

use rors::CspNonce;

use crate::Settings;

#[action(GET "/", name = "home.index")]
pub async fn index(ctx: Ctx, nonce: CspNonce) -> Html<String> {
    let settings = ctx.get::<Settings>();
    // A CSP padrão só executa scripts com o nonce desta requisição.
    Html(format!(
        "<h1>{}</h1><p>Rust on Rails está funcionando no ambiente <code>{}</code>.</p>\n<script nonce=\"{}\">document.documentElement.dataset.rors = \"ok\";</script>",
        settings.store_name,
        ctx.env(),
        nonce.as_str()
    ))
}

/// Verifica a conexão com o banco (`ctx.db()`), sem expor a URL.
#[action(GET "/health/db", name = "health.db")]
pub async fn db_health(ctx: Ctx) -> Result<Json<rors::serde_json::Value>> {
    let db = ctx.db();
    db.ping().await?;
    Ok(Json(rors::serde_json::json!({ "database": db.dialect().as_str(), "status": "ok" })))
}
