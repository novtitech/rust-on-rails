//! Fatia `categories` (nível 1: Record + changeset, sem domínio nem porta): as actions acessam
//! o banco direto com `#[derive(Record)]`.

mod actions;
mod records;

pub use records::{Category, CategoryForm, CategoryId, categories};
