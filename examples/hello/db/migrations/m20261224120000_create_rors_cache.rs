use rors::prelude::*;

/// Valores do cache compartilhado entre as instâncias (`cache.store = "database"`, ADR 0463).
#[migration("20261224120000_create_rors_cache")]
fn create_rors_cache(m: &mut Migration) {
    rors::cache::create_cache_table(m);
}
