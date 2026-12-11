//! Dados comuns de layout: as props compartilhadas de toda página (ADR 0260).

use rors::axum::extract::FromRequestParts;
use rors::axum::http::request::Parts;
use rors::{AppError, Contract, Ctx, FlashMessages, MaybeCurrent};
use serde::Serialize;

use crate::features::accounts::{User, UserId};

/// Props compartilhadas de toda página (`web/src/layouts/AppLayout.tsx`).
#[derive(Debug, Serialize, Contract)]
pub struct SharedProps {
    pub flash: FlashMessages,
    pub user: Option<SignedInUser>,
}

/// O usuário logado como o navegador o vê: só o que ele pode ver de si mesmo.
#[derive(Debug, Serialize, Contract)]
pub struct SignedInUser {
    pub id: UserId,
    pub email: String,
}

/// Rodam depois da action, só quando ela devolve uma página, e chegam em `props.shared`
/// (`useShared<SharedProps>()` no React). Vão para o navegador: nunca ponha aqui o que o
/// usuário não pode ver (o `User` inteiro, por exemplo).
impl FromRequestParts<Ctx> for SharedProps {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, ctx: &Ctx) -> Result<Self, Self::Rejection> {
        // O flash some da sessão ao ser lido: aparece uma vez só.
        let flash = FlashMessages::from_request_parts(parts, ctx).await?;
        // `None` sem login, com a sessão expirada ou depois de uma troca de senha.
        let MaybeCurrent(user) = MaybeCurrent::<User>::from_request_parts(parts, ctx).await?;
        let user = user.map(|u| SignedInUser {
            id: u.id,
            email: u.email,
        });
        Ok(Self { flash, user })
    }
}
