//! Página do login por link pelo Bridge (gerada por `rors generate magic-link`). O formulário
//! pede o link com `POST /magic_link` e entra com `PUT /magic_link`, pelo `useForm` do
//! `@rors/react`.

use rors::prelude::*;

use super::pages::AuthPageProps;

/// Pedido do link e login com o token do link (`web/src/pages/accounts/MagicLink.tsx`). O token
/// vem no fragmento da URL, lido pela página.
#[action(GET "/magic_link/edit", name = "accounts.magic_link_page")]
pub async fn magic_link_page() -> Page {
    Page::new("accounts/MagicLink", AuthPageProps { redirect_to: "/".to_owned() })
}
