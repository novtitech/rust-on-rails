use rors::prelude::*;
use rors::record::OnDelete;

/// Subcategorias (fatia `categories`, associações do M2.4): `parent_id` aponta para a categoria
/// mãe. Apagar a mãe solta as filhas (`SET NULL`), sem apagá-las.
#[migration("20261205140000_add_parent_to_categories")]
fn add_parent_to_categories(m: &mut Migration) {
    m.alter_table("categories", |t| {
        t.references("parent_id", "categories").nullable().on_delete(OnDelete::SetNull);
    });
}
