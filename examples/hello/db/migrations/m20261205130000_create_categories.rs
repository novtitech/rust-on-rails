use rors::prelude::*;

/// Categorias do catálogo, gravadas com `#[derive(Record)]` (fatia `categories`).
#[migration("20261205130000_create_categories")]
fn create_categories(m: &mut Migration) {
    m.create_table("categories", |t| {
        t.string("name").unique();
        t.string("slug").unique();
        t.text("description").nullable();
        t.timestamps();
    });
}
