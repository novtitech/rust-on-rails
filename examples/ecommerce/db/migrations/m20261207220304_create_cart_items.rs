use rors::prelude::*;

/// Tabela `cart_items` do Record `CartItem` (gerada por `rors generate model`).
#[migration("20261207220304_create_cart_items")]
fn create_cart_items(m: &mut Migration) {
    m.create_table("cart_items", |t| {
        t.references("user_id", "users");
        t.references("product_id", "products");
        t.integer("quantity");
        t.timestamps();
    });
    // Um produto aparece uma vez no carrinho de cada usuário; serve também à busca por usuário.
    m.add_unique_index("cart_items", &["user_id", "product_id"]);
    m.add_index("cart_items", &["product_id"]);
}
