//! Fatia `catalog` (gerada por `rors generate scaffold`).

mod actions;
mod policies;
mod records;

pub use records::{Category, CategoryForm, CategoryId};
pub use records::{Product, ProductForm, ProductId, products};
