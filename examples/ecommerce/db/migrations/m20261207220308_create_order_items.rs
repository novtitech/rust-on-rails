use rors::prelude::*;

/// Tabela `order_items` do Record `OrderItem` (gerada por `rors generate model`).
#[migration("20261207220308_create_order_items")]
fn create_order_items(m: &mut Migration) {
    m.create_table("order_items", |t| {
        t.references("order_id", "orders");
        t.references("product_id", "products");
        t.integer("quantity");
        t.integer("unit_price_cents");
        t.timestamps();
    });
    m.add_index("order_items", &["order_id"]);
    m.add_index("order_items", &["product_id"]);
}
