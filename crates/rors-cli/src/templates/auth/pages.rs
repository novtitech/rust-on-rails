//! Páginas de login e cadastro pelo Bridge (geradas por `rors generate auth`). Os formulários
//! chamam as actions JSON de `actions.rs` com o `useForm` do `@rors/react`.

use rors::prelude::*;
use serde::Serialize;

/// Props das páginas `accounts/SignIn` e `accounts/SignUp`.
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
