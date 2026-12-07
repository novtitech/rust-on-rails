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

/// Props da página `Dashboard` (Bridge): viram o JSON que o React recebe.
#[derive(Debug, rors::serde::Serialize, Contract)]
#[serde(crate = "rors::serde")]
pub struct DashboardProps {
    pub store_name: String,
    pub env: String,
}

/// Página React pelo Bridge (`[frontend] kind = "react"`).
#[action(GET "/painel", name = "home.dashboard")]
pub async fn dashboard(ctx: Ctx) -> Page {
    let settings = ctx.get::<Settings>();
    Page::new("Dashboard", DashboardProps { store_name: settings.store_name.clone(), env: ctx.env().to_owned() })
}

/// Verifica a conexão com o banco (`ctx.db()`), sem expor a URL.
#[action(GET "/health/db", name = "health.db")]
pub async fn db_health(ctx: Ctx) -> Result<Json<rors::serde_json::Value>> {
    let db = ctx.db();
    db.ping().await?;
    Ok(Json(rors::serde_json::json!({ "database": db.dialect().as_str(), "status": "ok" })))
}
