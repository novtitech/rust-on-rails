//! Fatia `accounts` (gerada por `rors generate auth`): cadastro, login, logout, troca de
//! senha e redefinição por e-mail, com sessões no banco.
//!
//! O código é da aplicação: mude as regras (tamanho da senha, campos do usuário, rotas) aqui.
//! Para exigir login numa action, use [`current_user`].

mod actions;
mod pages;
mod password_reset;
mod records;

pub use actions::current_user;
pub use password_reset::require_app_url;
pub use records::{User, UserId};
