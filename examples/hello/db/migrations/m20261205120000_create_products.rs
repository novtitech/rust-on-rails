use rors::prelude::*;

/// Tabela de produtos do catálogo (o repositório ainda é em memória; `#[derive(Record)]`
/// chega no incremento M2.2).
#[migration("20261205120000_create_products")]
fn create_products(m: &mut Migration) {
    m.create_table("products", |t| {
        t.string("name");
        t.string("slug").unique();
        t.integer("price_cents").default(0);
        t.timestamps();
    });
    m.add_index("products", &["name"]);
}
