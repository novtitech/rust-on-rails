use rors::prelude::*;

/// Tabela de produtos do catálogo. O repositório do catálogo ainda é em memória: ele passa a
/// usar Records quando o query builder chegar (M2.3), para manter a busca por nome.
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
