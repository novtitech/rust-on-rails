use rors::prelude::*;

use crate::Settings;

#[action(GET "/", name = "home.index")]
pub async fn index(ctx: Ctx) -> Html<String> {
    let settings = ctx.get::<Settings>();
    Html(format!(
        "<h1>{}</h1><p>Rust on Rails está funcionando no ambiente <code>{}</code>.</p>",
        settings.store_name,
        ctx.env()
    ))
}
