//! Fatia `catalog` (nível 3: domínio puro + porta para persistência).

mod actions;
pub mod domain;
pub mod policy;
mod ports;
mod records;

pub use ports::ProductRepo;
pub use records::{NewProduct, Product, ProductId};
