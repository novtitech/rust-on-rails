use rors::prelude::*;
use serde::Deserialize;

use super::records::{Category, CategoryForm, CategoryId};
use crate::Settings;

#[derive(Debug, Deserialize)]
pub struct PageParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

#[action(GET "/categories", name = "categories.index")]
pub async fn list_categories(ctx: Ctx, Query(params): Query<PageParams>) -> Result<Json<Vec<Category>>> {
    let default = u32::try_from(ctx.get::<Settings>().page_size).unwrap_or(rors::record::MAX_PAGE_SIZE);
    let per_page = params.per_page.unwrap_or(default);
    Ok(Json(Category::page(params.page.unwrap_or(1), per_page, &ctx.db()).await?))
}

#[action(GET "/categories/{id}", name = "categories.show")]
pub async fn show_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<Json<Category>> {
    Ok(Json(Category::find(id, &ctx.db()).await?))
}

#[action(POST "/categories", name = "categories.create")]
pub async fn create_category(ctx: Ctx, Json(form): Json<CategoryForm>) -> Result<(StatusCode, Json<Category>)> {
    let category = Category::create(form, &ctx.db()).await?;
    Ok((StatusCode::CREATED, Json(category)))
}

#[action(PUT "/categories/{id}", name = "categories.update")]
pub async fn update_category(
    ctx: Ctx,
    Path(id): Path<CategoryId>,
    Json(form): Json<CategoryForm>,
) -> Result<Json<Category>> {
    let db = ctx.db();
    let mut category = Category::find(id, &db).await?;
    category.update(form, &db).await?;
    Ok(Json(category))
}

#[action(DELETE "/categories/{id}", name = "categories.delete")]
pub async fn delete_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<StatusCode> {
    let db = ctx.db();
    Category::find(id, &db).await?.delete(&db).await?;
    Ok(StatusCode::NO_CONTENT)
}
