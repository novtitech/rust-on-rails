//! Páginas de login, cadastro, troca e redefinição de senha pelo Bridge (geradas por `rors generate auth`). Os
//! formulários chamam as actions JSON de `actions.rs` com o `useForm` do `@rors/react`.

use rors::axum::response::Response;
use rors::prelude::*;
use serde::Serialize;

use super::current_user;

/// Props das páginas de `accounts/`.
#[derive(Debug, Serialize, Contract)]
pub struct AuthPageProps {
    /// Para onde ir depois do login ou do cadastro.
    pub redirect_to: String,
}

fn props() -> AuthPageProps {
    AuthPageProps {
        redirect_to: "/".to_owned(),
    }
}

/// Página de login (`web/src/pages/accounts/SignIn.tsx`).
#[action(GET "/session/new", name = "accounts.sign_in_page")]
pub async fn sign_in_page() -> Page {
    Page::new("accounts/SignIn", props())
}

/// Página de cadastro (`web/src/pages/accounts/SignUp.tsx`).
#[action(GET "/registration/new", name = "accounts.sign_up_page")]
pub async fn sign_up_page() -> Page {
    Page::new("accounts/SignUp", props())
}

/// Pedido do link de redefinição (`web/src/pages/accounts/ForgotPassword.tsx`).
#[action(GET "/password/reset/new", name = "accounts.forgot_password_page")]
pub async fn forgot_password_page() -> Page {
    Page::new("accounts/ForgotPassword", props())
}

/// Senha nova com o token do link enviado por e-mail
/// (`web/src/pages/accounts/ResetPassword.tsx`). O token vem no fragmento da URL, lido pela
/// página.
#[action(GET "/password/reset/edit", name = "accounts.reset_password_page")]
pub async fn reset_password_page() -> Page {
    Page::new("accounts/ResetPassword", props())
}

/// Troca da senha da conta logada (`web/src/pages/accounts/ChangePassword.tsx`). Sem login,
/// leva à página de login.
#[action(GET "/password/edit", name = "accounts.change_password_page")]
pub async fn change_password_page(ctx: Ctx, session: Session) -> Result<Response> {
    match current_user(&ctx, &session).await {
        Ok(_) => Ok(Page::new("accounts/ChangePassword", props()).into_response()),
        Err(e) if e.status() == StatusCode::UNAUTHORIZED => Ok(Redirect::to("/session/new").into_response()),
        Err(e) => Err(e),
    }
}
