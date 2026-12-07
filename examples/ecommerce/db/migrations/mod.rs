//! Migrations de schema, embutidas no binário (`rors db migrate`).
//!
//! Cada arquivo é `m<AAAAMMDDhhmmss>_<nome>.rs` (o `m` torna o nome um módulo Rust válido),
//! declarado abaixo, e registra uma função com `#[migration("AAAAMMDDhhmmss_nome")]`. Crie com
//! `rors generate migration <Nome>`: um arquivo não declarado aqui não entra no binário.

mod m20261207214958_create_users;
mod m20261207214959_create_rors_sessions;
mod m20261207215000_create_password_resets;
mod m20261207215001_create_rors_jobs;
mod m20261207215003_create_categories;
mod m20261207215006_create_products;
mod m20261207215023_add_admin_to_users;
mod m20261207220304_create_cart_items;
mod m20261207220307_create_orders;
mod m20261207220308_create_order_items;
