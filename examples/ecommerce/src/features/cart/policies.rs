//! Quem pode fazer o quê no carrinho (ADR 0025).

use rors::prelude::*;

use super::records::CartItem;
use crate::features::accounts::User;

/// Só o dono do carrinho altera ou remove um item dele.
pub fn manage_item(user: &User, item: &CartItem) -> Decision {
    Decision::from(item.user_id == user.id).with_reason("owner_only")
}
