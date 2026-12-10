use rors::prelude::*;

/// Tabela `rors_sessions` das sessões de navegador (gerada por `rors generate auth`).
#[migration("20261207214959_create_rors_sessions")]
fn create_rors_sessions(m: &mut Migration) {
    rors::auth::create_sessions_table(m);
}
