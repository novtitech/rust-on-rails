//! Regras puras do catálogo: sem I/O, testáveis sem servidor nem banco.

use rors::{Result, Validation};

use super::records::NewProduct;

pub const MAX_NAME: usize = 120;

pub fn validate(input: &NewProduct) -> Result<()> {
    let name = input.name.trim();
    Validation::new()
        .check("name", !name.is_empty(), "é obrigatório")
        .check("name", name.chars().count() <= MAX_NAME, "deve ter no máximo 120 caracteres")
        .check("price_cents", input.price_cents >= 0, "não pode ser negativo")
        .check("stock", input.stock >= 0, "não pode ser negativo")
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_collects_all_errors() {
        let err = validate(&NewProduct { name: " ".into(), price_cents: -1, stock: -2 }).unwrap_err();
        assert_eq!(err.fields().len(), 3);
    }
}
