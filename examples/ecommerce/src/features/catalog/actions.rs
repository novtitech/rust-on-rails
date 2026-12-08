//! Páginas e actions geradas por `rors generate scaffold`.
//!
//! Atenção: as leituras (`GET`) são públicas. As que alteram dados chamam `authorize!` com a
//! policy de `policies.rs`, que só libera em `development` e `test` até você escrever a regra.

use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::policies::manage_category;
use super::policies::manage_product;
use super::records::{Category, CategoryForm, CategoryId, categories};
use super::records::{Product, ProductForm, ProductId, products};
use crate::features::accounts::current_user;

/// `?page=` (a partir de 1) e `?per_page=` (padrão 20) da lista.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoriesPage {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

/// Props da página `categories/Index`.
#[derive(Debug, Serialize, Contract)]
pub struct CategoriesIndexProps {
    pub page: Paginated<Category>,
}

/// Props das páginas `categories/Show` e `categories/Edit`.
#[derive(Debug, Serialize, Contract)]
pub struct CategoryProps {
    pub category: Category,
}

/// Props da página `categories/New`.
#[derive(Debug, Serialize, Contract)]
pub struct NewCategoryProps {}

/// Lista paginada (`web/src/pages/categories/Index.tsx`).
#[action(GET "/categories", name = "categories.index")]
pub async fn list_categories(ctx: Ctx, Query(params): Query<CategoriesPage>) -> Result<Page> {
    let page = Category::query()
        .order(categories::id.asc())
        .paginate(params.page.unwrap_or(1), params.per_page.unwrap_or(20), &ctx.db())
        .await?;
    Ok(Page::new("categories/Index", CategoriesIndexProps { page }))
}

/// Formulário de cadastro (`web/src/pages/categories/New.tsx`).
#[action(GET "/categories/new", name = "categories.new")]
pub async fn new_category() -> Page {
    Page::new("categories/New", NewCategoryProps {})
}

#[action(POST "/categories", name = "categories.create")]
pub async fn create_category(
    ctx: Ctx,
    session: Session,
    body: Body<CategoryForm>,
) -> Result<(StatusCode, Json<Category>)> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_category(&user))?;
    let form = body.parse()?;
    let category = Category::create(form, &ctx.db()).await?;
    Ok((StatusCode::CREATED, Json(category)))
}

/// Detalhe (`web/src/pages/categories/Show.tsx`).
#[action(GET "/categories/{id}", name = "categories.show")]
pub async fn show_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<Page> {
    let category = Category::find(id, &ctx.db()).await?;
    Ok(Page::new("categories/Show", CategoryProps { category }))
}

/// Formulário de alteração (`web/src/pages/categories/Edit.tsx`).
#[action(GET "/categories/{id}/edit", name = "categories.edit")]
pub async fn edit_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<Page> {
    let category = Category::find(id, &ctx.db()).await?;
    Ok(Page::new("categories/Edit", CategoryProps { category }))
}

#[action(PATCH "/categories/{id}", name = "categories.update")]
pub async fn update_category(
    ctx: Ctx,
    session: Session,
    Path(id): Path<CategoryId>,
    body: Body<CategoryForm>,
) -> Result<Json<Category>> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_category(&user))?;
    let form = body.parse()?;
    let db = ctx.db();
    let mut category = Category::find(id, &db).await?;
    category.update(form, &db).await?;
    Ok(Json(category))
}

#[action(DELETE "/categories/{id}", name = "categories.delete")]
pub async fn delete_category(ctx: Ctx, session: Session, Path(id): Path<CategoryId>) -> Result<StatusCode> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_category(&user))?;
    let db = ctx.db();
    Category::find(id, &db).await?.delete(&db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?page=` (a partir de 1) e `?per_page=` (padrão 20) da lista.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductsPage {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

/// Props da página `products/Index`.
#[derive(Debug, Serialize, Contract)]
pub struct ProductsIndexProps {
    pub page: Paginated<Product>,
}

/// Props das páginas `products/Show` e `products/Edit`.
#[derive(Debug, Serialize, Contract)]
pub struct ProductProps {
    pub product: Product,
}

/// Props da página `products/New`.
#[derive(Debug, Serialize, Contract)]
pub struct NewProductProps {}

/// Lista paginada (`web/src/pages/products/Index.tsx`).
#[action(GET "/products", name = "products.index")]
pub async fn list_products(ctx: Ctx, Query(params): Query<ProductsPage>) -> Result<Page> {
    let page = Product::query()
        .order(products::id.asc())
        .paginate(params.page.unwrap_or(1), params.per_page.unwrap_or(20), &ctx.db())
        .await?;
    Ok(Page::new("products/Index", ProductsIndexProps { page }))
}

/// Formulário de cadastro (`web/src/pages/products/New.tsx`).
#[action(GET "/products/new", name = "products.new")]
pub async fn new_product() -> Page {
    Page::new("products/New", NewProductProps {})
}

#[action(POST "/products", name = "products.create")]
pub async fn create_product(
    ctx: Ctx,
    session: Session,
    body: Body<ProductForm>,
) -> Result<(StatusCode, Json<Product>)> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_product(&user))?;
    let form = body.parse()?;
    let product = Product::create(form, &ctx.db()).await?;
    Ok((StatusCode::CREATED, Json(product)))
}

/// Detalhe (`web/src/pages/products/Show.tsx`).
#[action(GET "/products/{id}", name = "products.show")]
pub async fn show_product(ctx: Ctx, Path(id): Path<ProductId>) -> Result<Page> {
    let product = Product::find(id, &ctx.db()).await?;
    Ok(Page::new("products/Show", ProductProps { product }))
}

/// Formulário de alteração (`web/src/pages/products/Edit.tsx`).
#[action(GET "/products/{id}/edit", name = "products.edit")]
pub async fn edit_product(ctx: Ctx, Path(id): Path<ProductId>) -> Result<Page> {
    let product = Product::find(id, &ctx.db()).await?;
    Ok(Page::new("products/Edit", ProductProps { product }))
}

#[action(PATCH "/products/{id}", name = "products.update")]
pub async fn update_product(
    ctx: Ctx,
    session: Session,
    Path(id): Path<ProductId>,
    body: Body<ProductForm>,
) -> Result<Json<Product>> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_product(&user))?;
    let form = body.parse()?;
    let db = ctx.db();
    let mut product = Product::find(id, &db).await?;
    product.update(form, &db).await?;
    Ok(Json(product))
}

#[action(DELETE "/products/{id}", name = "products.delete")]
pub async fn delete_product(ctx: Ctx, session: Session, Path(id): Path<ProductId>) -> Result<StatusCode> {
    let user = current_user(&ctx, &session).await?;
    authorize!(manage_product(&user))?;
    let db = ctx.db();
    Product::find(id, &db).await?.delete(&db).await?;
    Ok(StatusCode::NO_CONTENT)
}
