//! `GET /catalog`: os produtos com o nome da categoria.

use rors::prelude::*;
use serde::Serialize;

use super::records::{Product, products};

/// Um item do catálogo.
#[derive(Debug, Serialize)]
pub struct CatalogItem {
    pub name: String,
    pub category: String,
}

#[action(GET "/catalog", name = "products.catalog")]
pub async fn catalog(ctx: Ctx) -> Result<Json<Vec<CatalogItem>>> {
    // As categorias vêm numa consulta só, para todos os produtos.
    let rows = Product::query()
        .order(products::id.asc())
        .with(products::category)
        .all(&ctx.db())
        .await?;
    let items = rows
        .into_iter()
        .map(|row| {
            let (product, category) = row.into_parts();
            CatalogItem {
                name: product.name,
                category: category.name,
            }
        })
        .collect();
    Ok(Json(items))
}
