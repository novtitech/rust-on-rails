//! Quem pode fazer o quê nesta fatia (ADR 0025). Uma policy é uma função que devolve
//! `Decision`; as actions a aplicam com `authorize!(..)?;`.

use rors::prelude::*;

use crate::features::accounts::User;

/// Quem pode criar, alterar e apagar `Category`: só administradores.
pub fn manage_category(user: &User) -> Decision {
    Decision::from(user.admin).with_reason("admin_only")
}

/// Quem pode criar, alterar e apagar `Product`: só administradores.
pub fn manage_product(user: &User) -> Decision {
    Decision::from(user.admin).with_reason("admin_only")
}
