use rors::prelude::*;
use serde::{Deserialize, Serialize};

use crate::features::accounts::{User, UserId};
use crate::features::catalog::{Product, ProductId};

/// `Order` gravado na tabela `orders` (gerado por `rors generate model`).
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "orders", timestamps, belongs_to(User))]
pub struct Order {
    pub id: OrderId,
    pub user_id: UserId,
    pub status: String,
    pub total_cents: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `Order`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = Order)]
#[serde(deny_unknown_fields)]
pub struct OrderForm {
    pub user_id: UserId,
    #[validate(not_blank, length(max = 255))]
    pub status: String,
    pub total_cents: i32,
}

/// `OrderItem` gravado na tabela `order_items` (gerado por `rors generate model`).
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "order_items", timestamps, belongs_to(Order), belongs_to(Product))]
pub struct OrderItem {
    pub id: OrderItemId,
    pub order_id: OrderId,
    pub product_id: ProductId,
    pub quantity: i32,
    pub unit_price_cents: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `OrderItem`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = OrderItem)]
#[serde(deny_unknown_fields)]
pub struct OrderItemForm {
    pub order_id: OrderId,
    pub product_id: ProductId,
    pub quantity: i32,
    pub unit_price_cents: i32,
}
