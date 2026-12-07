//! Fatia `accounts` (gerada por `rors generate auth`): cadastro, login, logout e troca de
//! senha, com sessões no banco.
//!
//! O código é da aplicação: mude as regras (tamanho da senha, campos do usuário, rotas) aqui.
//! Para exigir login numa action, use [`current_user`].

mod actions;
mod records;

pub use actions::current_user;
pub use records::{User, UserId};
