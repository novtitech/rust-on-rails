//! Quem pode ver um pedido (ADR 0025).

use rors::prelude::*;

use super::records::Order;
use crate::features::accounts::User;

/// Só o dono vê o pedido.
pub fn view_order(user: &User, order: &Order) -> Decision {
    Decision::from(order.user_id == user.id).with_reason("owner_only")
}
