use rors::prelude::*;

/// `Idempotency-Key` compartilhada entre instâncias (`web.idempotency.store = "database"`, ADR 0202).
#[migration("20261209120000_create_rors_idempotency")]
fn create_rors_idempotency(m: &mut Migration) {
    rors::idempotency::create_idempotency_table(m);
}
