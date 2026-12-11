use rors::prelude::*;

/// Colunas novas em `users`.
#[migration("20261207215023_add_admin_to_users")]
fn add_admin_to_users(m: &mut Migration) {
    m.alter_table("users", |t| {
        t.boolean("admin").default(false);
    });
}
