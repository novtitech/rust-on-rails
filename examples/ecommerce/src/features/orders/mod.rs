//! Fatia `orders`: checkout e pedidos do usuário logado.

mod actions;
pub mod domain;
pub mod mailers;
mod policies;
mod records;

pub use records::{Order, OrderForm, OrderId};
pub use records::{OrderItem, OrderItemForm, OrderItemId};
