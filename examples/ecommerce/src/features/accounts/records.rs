use std::fmt;

use rors::prelude::*;
use serde::Serialize;

/// Conta de usuário (gerada por `rors generate auth`). O hash da senha nunca sai nas respostas
/// nem no `Debug`.
#[derive(Record, Clone, PartialEq, Serialize)]
#[record(table = "users", timestamps)]
pub struct User {
    pub id: UserId,
    pub email: String,
    #[serde(skip)]
    pub password_hash: String,
    /// Muda a cada troca de senha; a sessão guarda a versão do login (veja `current_user`).
    #[serde(skip)]
    pub password_version: i64,
    /// Administra o catálogo (migration `add_admin_to_users`).
    pub admin: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl fmt::Debug for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("User").field("id", &self.id).field("email", &self.email).finish_non_exhaustive()
    }
}

/// Conta nova: o e-mail já normalizado e o hash calculado pela action.
#[derive(Changeset)]
#[changeset(for = User)]
pub struct NewUser {
    #[validate(not_blank, length(max = 254))]
    pub email: String,
    pub password_hash: String,
}

/// Troca de senha: o hash novo e a versão seguinte.
#[derive(Changeset)]
#[changeset(for = User)]
pub struct NewPassword {
    pub password_hash: String,
    pub password_version: i64,
}

/// Pedido de redefinição de senha: só o hash do token, que vale uma vez e até `expires_at`.
#[derive(Record, Clone, PartialEq)]
#[record(table = "password_resets", timestamps)]
pub struct PasswordReset {
    pub id: PasswordResetId,
    pub user_id: UserId,
    pub token_hash: String,
    /// Segundos desde 1970-01-01 (UTC).
    pub expires_at: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl fmt::Debug for PasswordReset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordReset")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Pedido novo, gravado pelo job `accounts.SendPasswordReset`.
#[derive(Changeset)]
#[changeset(for = PasswordReset)]
pub struct NewPasswordReset {
    pub user_id: UserId,
    pub token_hash: String,
    pub expires_at: i64,
}
