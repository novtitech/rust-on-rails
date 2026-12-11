use rors::prelude::*;
use serde::{Deserialize, Serialize};

use crate::shared::slugify;

/// Categoria do catálogo. Uma categoria pode ter uma mãe (`parent`) e filhas (`children`):
/// autorreferência com nome e chave explícitos. Cada mudança deixa trilha em `rors_audits`,
/// com quem estava logado na sessão como ator (ADR 0352).
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(
    table = "categories",
    timestamps,
    audited,
    belongs_to(Category, name = "parent", fk = "parent_id"),
    has_many(Category, name = "children", fk = "parent_id")
)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub parent_id: Option<CategoryId>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Dados aceitos para criar ou alterar uma categoria. O `slug` não vem do cliente: é
/// derivado do nome em `prepare`, e um slug repetido é reportado no campo `name`.
#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = Category, prepare)]
#[serde(deny_unknown_fields)]
pub struct CategoryForm {
    #[validate(not_blank, length(max = 60), custom = has_letters_or_digits)]
    pub name: String,
    #[validate(length(max = 500))]
    #[serde(default)]
    pub description: Option<String>,
    /// Categoria mãe. Uma mãe inexistente é recusada pelo banco (chave estrangeira).
    #[serde(default)]
    pub parent_id: Option<CategoryId>,
    #[serde(skip)]
    #[changeset(errors_on = "name")]
    pub slug: String,
}

/// O slug vem do nome: um nome só com símbolos (`"!!!"`) daria um slug vazio. Nome em branco
/// já é reportado por `not_blank`.
fn has_letters_or_digits(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().any(char::is_alphanumeric) {
        Ok(())
    } else {
        Err("precisa ter letras ou números".into())
    }
}

impl CategoryForm {
    fn prepare(&mut self) {
        self.name = self.name.trim().to_owned();
        self.slug = slugify(&self.name);
    }
}
