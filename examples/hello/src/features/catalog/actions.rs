use rors::prelude::*;
use serde::Deserialize;

use super::domain;
use super::policy;
use super::ports::ProductRepo;
use super::records::{NewProduct, Product, ProductId};
use crate::Settings;

#[derive(Debug, Deserialize)]
pub struct ListParams {
    pub q: Option<String>,
}

#[action(GET "/products", name = "products.index")]
pub async fn list_products(ctx: Ctx, Query(params): Query<ListParams>) -> Json<Vec<Product>> {
    let limit = ctx.get::<Settings>().page_size;
    Json(ctx.get::<dyn ProductRepo>().list(params.q.as_deref(), limit))
}

#[action(GET "/products/{id}", name = "products.show")]
pub async fn show_product(ctx: Ctx, Path(id): Path<ProductId>) -> Result<Json<Product>> {
    ctx.get::<dyn ProductRepo>()
        .get(id)
        .map(Json)
        .ok_or_else(|| AppError::not_found(format!("Produto {id} não encontrado.")))
}

#[action(POST "/products", name = "products.create")]
pub async fn create_product(ctx: Ctx, Json(input): Json<NewProduct>) -> Result<(StatusCode, Json<Product>)> {
    domain::validate(&input)?;
    let repo = ctx.get::<dyn ProductRepo>();
    let slug = crate::shared::slugify(&input.name);
    if repo.slug_taken(&slug) {
        let mut v = Validation::new();
        v.add("name", "já existe um produto com este nome");
        v.finish()?;
    }
    let product = repo.insert(input, slug);
    Ok((StatusCode::CREATED, Json(product)))
}

/// Apaga um produto: exige login (`401`) e a policy `policy::delete` (`403`).
#[action(DELETE "/products/{id}", name = "products.delete")]
pub async fn delete_product(ctx: Ctx, session: Session, Path(id): Path<ProductId>) -> Result<StatusCode> {
    let subject = session.subject().ok_or_else(|| AppError::unauthorized("Faça login para apagar produtos."))?;
    authorize!(policy::delete(&subject))?;
    if ctx.get::<dyn ProductRepo>().delete(id) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::not_found(format!("Produto {id} não encontrado.")))
    }
}
