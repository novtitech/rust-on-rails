use rors::prelude::*;

use rors::CspNonce;

use crate::Settings;
use crate::features::catalog::ProductRepo;

#[action(GET "/", name = "home.index")]
pub async fn index(ctx: Ctx, nonce: CspNonce) -> Html<String> {
    let settings = ctx.get::<Settings>();
    // A CSP padrão só executa scripts com o nonce desta requisição.
    Html(format!(
        "<h1>{}</h1><p>Rust on Rails está funcionando no ambiente <code>{}</code>.</p>\n<script nonce=\"{}\">document.documentElement.dataset.rors = \"ok\";</script>",
        rors::html::escape(&settings.store_name),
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

/// Saudação no idioma do `Accept-Language` (I18n, ADR 0026).
#[action(GET "/ola/{name}", name = "home.greeting")]
pub async fn greeting(ctx: Ctx, locale: Locale, Path(name): Path<String>) -> Result<Json<rors::serde_json::Value>> {
    if name.chars().count() > 50 {
        return Err(AppError::bad_request("o nome pode ter até 50 caracteres"));
    }
    let products = ctx.get::<dyn ProductRepo>().list(None, 1000).len();
    Ok(Json(rors::serde_json::json!({
        "locale": locale.as_str(),
        "greeting": t!(locale, "home-greeting", name = name),
        "products": t!(locale, "home-products", count = products),
    })))
}

/// O IP do cliente como o servidor o vê (ADR 0169): o da conexão ou, atrás de um proxy de
/// `security.rate_limit.trusted_proxies`, o do `X-Forwarded-For`.
#[action(GET "/meu-ip", name = "home.client_ip")]
pub async fn client_ip(ClientIp(ip): ClientIp) -> Json<rors::serde_json::Value> {
    Json(rors::serde_json::json!({ "ip": ip.to_string() }))
}
