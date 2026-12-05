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

/// `"Tênis de Corrida"` → `"tenis-de-corrida"`.
pub fn slugify(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        let mapped = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if mapped == '-' && (slug.is_empty() || slug.ends_with('-')) {
            continue;
        }
        slug.push(mapped);
    }
    slug.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Tênis de Corrida"), "tenis-de-corrida");
        assert_eq!(slugify("  Café & Pão!! "), "cafe-pao");
    }

    #[test]
    fn validation_collects_all_errors() {
        let err = validate(&NewProduct { name: " ".into(), price_cents: -1, stock: -2 }).unwrap_err();
        assert_eq!(err.fields().len(), 3);
    }
}
