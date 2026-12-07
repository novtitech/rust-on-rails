use rors::prelude::*;
use rors::record::OnDelete;

/// Tabela `password_resets` dos links de redefinição de senha (gerada por `rors generate auth`).
#[migration("20261207215000_create_password_resets")]
fn create_password_resets(m: &mut Migration) {
    m.create_table("password_resets", |t| {
        // Apagar a conta apaga os pedidos de redefinição dela.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        // Só o hash (SHA-256) do token: quem lê o banco não consegue usar o link.
        t.string("token_hash").unique();
        // Segundos desde 1970-01-01 (UTC).
        t.big_integer("expires_at");
        t.timestamps();
    });
    m.add_index("password_resets", &["user_id"]);
}
