use rors::prelude::*;

/// Tabela `products` do Record `Product` (gerada por `rors generate scaffold`).
#[migration("20261207215006_create_products")]
fn create_products(m: &mut Migration) {
    m.create_table("products", |t| {
        t.references("category_id", "categories");
        t.string("name");
        t.string("slug").unique();
        t.text("description");
        t.integer("price_cents");
        t.integer("stock").default(0);
        t.boolean("active").default(true);
        t.timestamps();
    });
    m.add_index("products", &["category_id"]);
}
