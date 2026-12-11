use rors::prelude::*;
use serde::{Deserialize, Serialize};

use crate::features::accounts::{User, UserId};
use crate::features::catalog::{Product, ProductId};

/// `CartItem` gravado na tabela `cart_items` (gerado por `rors generate model`).
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "cart_items", timestamps, belongs_to(User), belongs_to(Product))]
pub struct CartItem {
    pub id: CartItemId,
    pub user_id: UserId,
    pub product_id: ProductId,
    pub quantity: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `CartItem`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = CartItem)]
#[serde(deny_unknown_fields)]
pub struct CartItemForm {
    pub user_id: UserId,
    pub product_id: ProductId,
    /// De 1 a 99 unidades por produto.
    #[validate(range(min = 1, max = 99))]
    pub quantity: i32,
}
