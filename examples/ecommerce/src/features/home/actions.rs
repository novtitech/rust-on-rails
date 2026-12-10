use rors::prelude::*;
use serde::Serialize;

use crate::Settings;

/// Props da página `Home` (`web/src/pages/Home.tsx`).
#[derive(Debug, Serialize, Contract)]
pub struct HomeProps {
    pub title: String,
    pub env: String,
}

/// Página React pelo Bridge: o tipo das props vai para `web/src/generated/contracts.ts`.
#[action(GET "/", name = "home.index")]
pub async fn index(ctx: Ctx) -> Page {
    let settings = ctx.get::<Settings>();
    Page::new("Home", HomeProps { title: settings.title.clone(), env: ctx.env().to_owned() })
}
