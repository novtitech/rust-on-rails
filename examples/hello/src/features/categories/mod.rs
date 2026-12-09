//! Fatia `categories` (nível 1: Record + changeset, sem domínio nem porta): as actions acessam
//! o banco direto com `#[derive(Record)]`.

mod actions;
mod records;

pub use actions::{CATEGORIES_CREATED, CATEGORY_NAME_BYTES};
pub use records::{Category, CategoryForm, CategoryId, categories};
