use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::records::{Category, CategoryForm, CategoryId, categories};
use crate::Settings;

/// Maior termo de busca aceito em `?q=`.
const MAX_SEARCH: usize = 100;

#[derive(Debug, Deserialize)]
pub struct ListParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    /// Busca no nome, sem diferenciar maiúsculas.
    pub q: Option<String>,
    /// Só as filhas da categoria com este slug (filtro pela associação `parent`).
    pub parent: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PageParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

/// Uma categoria com a mãe: o formato da resposta é montado aqui, a partir do que o `with`
/// carregou.
#[derive(Debug, Serialize)]
pub struct CategoryWithParent {
    #[serde(flatten)]
    pub category: Category,
    pub parent: Option<Category>,
}

/// Tamanho de página configurado para o app.
fn page_size(ctx: &Ctx) -> u32 {
    u32::try_from(ctx.get::<Settings>().page_size).unwrap_or(rors::record::MAX_PAGE_SIZE)
}

/// Categorias paginadas, cada uma com a mãe: duas consultas e a contagem, qualquer que seja
/// o tamanho da página.
#[action(GET "/categories", name = "categories.index")]
pub async fn list_categories(
    ctx: Ctx,
    Query(params): Query<ListParams>,
) -> Result<Json<Paginated<CategoryWithParent>>> {
    let mut query = Category::query().order(categories::name.asc());
    if let Some(term) = params.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Validation::new()
            .check("q", term.chars().count() <= MAX_SEARCH, &format!("deve ter no máximo {MAX_SEARCH} caracteres"))
            .finish()?;
        query = query.filter(categories::name.icontains(term));
    }
    if let Some(slug) = params.parent.as_deref() {
        query = query.filter(categories::parent.has(categories::slug.eq(slug)));
    }
    let per_page = params.per_page.unwrap_or_else(|| page_size(&ctx));
    let page = query.with(categories::parent).paginate(params.page.unwrap_or(1), per_page, &ctx.db()).await?;
    Ok(Json(page.map(|row| {
        let (category, parent) = row.into_parts();
        CategoryWithParent { category, parent }
    })))
}

#[action(GET "/categories/slug/{slug}", name = "categories.by_slug")]
pub async fn show_category_by_slug(ctx: Ctx, Path(slug): Path<String>) -> Result<Json<Category>> {
    Ok(Json(Category::find_by(categories::slug.eq(&slug), &ctx.db()).await?))
}

/// Filhas diretas da categoria, paginadas: a navegação `has_many` é uma consulta como outra
/// qualquer, e uma categoria com muitas filhas não vira uma resposta sem limite.
#[action(GET "/categories/{id}/children", name = "categories.children")]
pub async fn list_children(
    ctx: Ctx,
    Path(id): Path<CategoryId>,
    Query(params): Query<PageParams>,
) -> Result<Json<Paginated<Category>>> {
    let db = ctx.db();
    let category = Category::find(id, &db).await?;
    let per_page = params.per_page.unwrap_or_else(|| page_size(&ctx));
    let page =
        category.children().order(categories::name.asc()).paginate(params.page.unwrap_or(1), per_page, &db).await?;
    Ok(Json(page))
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
