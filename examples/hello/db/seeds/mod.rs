//! Seeds: dados iniciais de `hello db seed`, `db setup` e `db reset` (ADR 0053).
//!
//! Idempotentes: cada categoria só é criada se o slug ainda não existe, então rodar de novo
//! não duplica nada.

use rors::prelude::*;

use crate::features::categories::{Category, CategoryForm, categories};

/// Categorias iniciais do catálogo.
const CATEGORIES: [&str; 3] = ["Livros", "Música", "Jogos"];

/// Grava as categorias iniciais que ainda faltam.
///
/// # Errors
///
/// Os do banco ao consultar ou criar uma categoria.
pub async fn run(ctx: Ctx) -> Result<(), rors::SeedError> {
    let db = ctx.db();
    for name in CATEGORIES {
        let slug = crate::shared::slugify(name);
        if Category::query().filter(categories::slug.eq(&slug)).exists(&db).await? {
            continue;
        }
        let form = CategoryForm { name: name.to_owned(), description: None, parent_id: None, slug: String::new() };
        Category::create(form, &db).await?;
    }
    Ok(())
}
