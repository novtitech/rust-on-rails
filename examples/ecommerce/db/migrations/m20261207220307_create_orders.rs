use rors::prelude::*;

/// Tabela `orders` do Record `Order` (gerada por `rors generate model`).
#[migration("20261207220307_create_orders")]
fn create_orders(m: &mut Migration) {
    m.create_table("orders", |t| {
        t.references("user_id", "users");
        t.string("status");
        t.integer("total_cents");
        t.timestamps();
    });
    m.add_index("orders", &["user_id"]);
}
