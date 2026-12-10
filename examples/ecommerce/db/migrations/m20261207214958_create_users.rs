use rors::prelude::*;

/// Tabela `users` das contas (gerada por `rors generate auth`).
#[migration("20261207214958_create_users")]
fn create_users(m: &mut Migration) {
    m.create_table("users", |t| {
        t.string("email").unique();
        t.string("password_hash");
        // Muda a cada troca de senha: sessões abertas com a versão anterior deixam de valer.
        t.big_integer("password_version").default(0_i64);
        t.timestamps();
    });
}
