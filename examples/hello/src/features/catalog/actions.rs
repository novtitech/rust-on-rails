use rors::prelude::*;
use serde::Deserialize;

use super::domain;
use super::policy;
use super::ports::ProductRepo;
use super::records::{NewProduct, Product, ProductId};
use crate::Settings;

/// Corpo de `PATCH /products/{id}/stock`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StockChange {
    pub stock: i32,
}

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
// Sensível (ADR 0383): o `authorize!` registra também quem conseguiu apagar.
#[action(DELETE "/products/{id}", name = "products.delete", sensitive)]
pub async fn delete_product(ctx: Ctx, session: Session, Path(id): Path<ProductId>) -> Result<StatusCode> {
    let subject = session.subject().ok_or_else(|| AppError::unauthorized("Faça login para apagar produtos."))?;
    authorize!(policy::delete(&subject))?;
    if ctx.get::<dyn ProductRepo>().delete(id) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::not_found(format!("Produto {id} não encontrado.")))
    }
}

/// Muda o estoque: login (`401`), policy `policy::restock` (`403`) e só então o corpo (`422`).
/// Com `Body`, quem não pode alterar não descobre o formato do corpo pelos erros (ADR 0070).
#[action(PATCH "/products/{id}/stock", name = "products.restock")]
pub async fn restock_product(
    ctx: Ctx,
    session: Session,
    Path(id): Path<ProductId>,
    body: Body<StockChange>,
) -> Result<Json<Product>> {
    let subject = session.subject().ok_or_else(|| AppError::unauthorized("Faça login para mudar o estoque."))?;
    authorize!(policy::restock(&subject))?;
    let change = body.parse()?;
    Validation::new().check("stock", change.stock >= 0, "não pode ser negativo").finish()?;
    ctx.get::<dyn ProductRepo>()
        .set_stock(id, change.stock)
        .map(Json)
        .ok_or_else(|| AppError::not_found(format!("Produto {id} não encontrado.")))
}
