//! Policies da fatia `catalog` (ADR 0025): funções que recebem quem pede (e o recurso, quando
//! houver) e devolvem `Decision`. A action aplica a decisão com `authorize!`.

use rors::prelude::*;

/// Só a conta `admin` apaga produtos. No exemplo, o login (`POST /conta/login`) não confere
/// senha; numa aplicação, quem está logado vem do `current_user` do `rors g auth`.
pub fn delete(subject: &str) -> Decision {
    Decision::from(subject == "admin").with_reason("only_admin_deletes_products")
}

/// Só a conta `admin` muda o estoque.
pub fn restock(subject: &str) -> Decision {
    Decision::from(subject == "admin").with_reason("only_admin_restocks")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_admin_deletes_products() {
        assert!(delete("admin").is_allowed());
        assert!(!delete("ana").is_allowed());
        assert_eq!(delete("ana").reason(), Some("only_admin_deletes_products"));
    }
}
