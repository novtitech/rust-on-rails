//! `GET /products/cheapest`: o produto de menor preço.

use rors::prelude::*;

use super::records::{Product, products};

#[action(GET "/products/cheapest", name = "products.cheapest")]
pub async fn cheapest_product(ctx: Ctx) -> Result<Json<Product>> {
    let product = Product::query()
        .order(products::price_cents.asc())
        .first(&ctx.db())
        .await?;
    product
        .map(Json)
        .ok_or_else(|| AppError::not_found("Nenhum produto cadastrado."))
}
