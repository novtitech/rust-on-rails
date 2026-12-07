use rors::prelude::*;
use serde::{Deserialize, Serialize};

/// `Category` gravado na tabela `categories` (gerado por `rors generate scaffold`).
#[derive(Record, Debug, Clone, PartialEq, Serialize, Contract)]
#[record(table = "categories", timestamps)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub slug: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `Category`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize, Contract)]
#[changeset(for = Category)]
#[serde(deny_unknown_fields)]
pub struct CategoryForm {
    #[validate(not_blank, length(max = 255))]
    pub name: String,
    #[validate(not_blank, length(max = 255))]
    pub slug: String,
}

/// `Product` gravado na tabela `products` (gerado por `rors generate scaffold`).
#[derive(Record, Debug, Clone, PartialEq, Serialize, Contract)]
#[record(table = "products", timestamps, belongs_to(Category))]
pub struct Product {
    pub id: ProductId,
    pub category_id: CategoryId,
    pub name: String,
    pub slug: String,
    pub description: String,
    pub price_cents: i32,
    pub stock: i32,
    pub active: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar um `Product`: só estes campos são gravados.
#[derive(Changeset, Debug, Deserialize, Contract)]
#[changeset(for = Product)]
#[serde(deny_unknown_fields)]
pub struct ProductForm {
    pub category_id: CategoryId,
    #[validate(not_blank, length(max = 255))]
    pub name: String,
    #[validate(not_blank, length(max = 255))]
    pub slug: String,
    pub description: String,
    #[validate(range(min = 0))]
    pub price_cents: i32,
    #[validate(range(min = 0))]
    pub stock: i32,
    pub active: bool,
}
