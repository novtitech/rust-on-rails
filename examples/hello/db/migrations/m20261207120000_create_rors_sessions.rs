use rors::prelude::*;

/// Sessões de navegador no banco (`security.session.store = "database"`, ADR 0019).
#[migration("20261207120000_create_rors_sessions")]
fn create_rors_sessions(m: &mut Migration) {
    rors::auth::create_sessions_table(m);
}
