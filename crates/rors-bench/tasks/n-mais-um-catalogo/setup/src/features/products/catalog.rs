//! `GET /catalog`: os produtos com o nome da categoria.

use rors::prelude::*;
use serde::Serialize;

use super::records::{Product, products};
use crate::features::categories::Category;

/// Um item do catálogo.
#[derive(Debug, Serialize)]
pub struct CatalogItem {
    pub name: String,
    pub category: String,
}

#[action(GET "/catalog", name = "products.catalog")]
pub async fn catalog(ctx: Ctx) -> Result<Json<Vec<CatalogItem>>> {
    let db = ctx.db();
    let mut items = Vec::new();
    for product in Product::query().order(products::id.asc()).all(&db).await? {
        let category = Category::find(product.category_id, &db).await?;
        items.push(CatalogItem {
            name: product.name,
            category: category.name,
        });
    }
    Ok(Json(items))
}
