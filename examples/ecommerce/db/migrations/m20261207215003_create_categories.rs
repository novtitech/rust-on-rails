use rors::prelude::*;

/// Tabela `categories` do Record `Category` (gerada por `rors generate scaffold`).
#[migration("20261207215003_create_categories")]
fn create_categories(m: &mut Migration) {
    m.create_table("categories", |t| {
        t.string("name");
        t.string("slug").unique();
        t.timestamps();
    });
}
