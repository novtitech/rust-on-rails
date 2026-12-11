use rors::prelude::*;
use serde::{Deserialize, Serialize};

/// `Product` gravado na tabela `products` (gerado por `rors generate resource`).
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "products", timestamps)]
pub struct Product {
    pub id: ProductId,
    pub name: String,
    pub stock: Option<i32>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `Product`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = Product)]
#[serde(deny_unknown_fields)]
pub struct ProductForm {
    #[validate(not_blank, length(max = 255))]
    pub name: String,
    #[serde(default)]
    #[validate(range(min = 0))]
    pub stock: Option<i32>,
}
