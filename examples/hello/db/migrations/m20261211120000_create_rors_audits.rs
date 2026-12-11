use rors::prelude::*;

/// Trilha de auditoria de Records `audited` (ADR 0348); a `Category` é auditada (ADR 0352).
#[migration("20261211120000_create_rors_audits")]
fn create_rors_audits(m: &mut Migration) {
    rors::record::create_audits_table(m);
}
