use rors::prelude::*;

/// Registro de auditoria gravado por um job (`features::audit`).
#[migration("20261207140000_create_audit_entries")]
fn create_audit_entries(m: &mut Migration) {
    m.create_table("audit_entries", |t| {
        t.string("message");
        t.timestamps();
    });
}
