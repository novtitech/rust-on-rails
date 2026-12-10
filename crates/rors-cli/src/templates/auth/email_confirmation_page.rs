//! Página da confirmação de e-mail pelo Bridge (gerada por `rors generate email-confirmation`).
//! O formulário chama `PUT /email/confirmation` com o `useForm` do `@rors/react`.

use rors::prelude::*;

use super::pages::AuthPageProps;

/// Confirmação com o token do link enviado por e-mail (`web/src/pages/accounts/ConfirmEmail.tsx`).
/// O token vem no fragmento da URL, lido pela página.
#[action(GET "/email/confirmation/edit", name = "accounts.confirm_email_page")]
pub async fn confirm_email_page() -> Page {
    Page::new("accounts/ConfirmEmail", AuthPageProps { redirect_to: "/".to_owned() })
}
