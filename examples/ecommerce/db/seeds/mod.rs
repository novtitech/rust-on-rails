//! Seeds: dados iniciais gravados por `rors db seed`, `rors db setup` e `rors db reset`.
//!
//! Escreva seeds idempotentes: confira se o dado já existe antes de criar, porque `db setup`
//! e `db seed` podem rodar de novo no mesmo banco. Dados de exemplo são fictícios.

/// Grava os dados iniciais com `ctx.db()` e os Records das fatias.
///
/// # Errors
///
/// Um erro interrompe o `db seed` (`RORS-DB-024`); o que já foi gravado continua no banco.
pub async fn run(ctx: rors::Ctx) -> Result<(), rors::SeedError> {
    // Ex.: if !Category::query().filter(categories::slug.eq("livros")).exists(&ctx.db()).await? { ... }
    let _ = ctx;
    Ok(())
}
