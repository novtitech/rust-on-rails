//! Autenticação do Rust on Rails (ADR 0014): senhas com Argon2id e tokens de uso único.
//!
//! ```
//! use rors_auth::{Password, Passwords, Verification};
//!
//! # fn main() -> Result<(), rors_auth::AuthError> {
//! // Numa aplicação: `App::builder().passwords()` no boot e `ctx.passwords()` na action.
//! let passwords = Passwords::new(rors_core::config::PasswordSection::default())?;
//! let hash = passwords.hash(&Password::new("correta cavalo bateria"))?;
//! assert!(hash.as_str().starts_with("$argon2id$v=19$"));
//! assert_eq!(passwords.verify(&Password::new("correta cavalo bateria"), &hash), Verification::Valid);
//! assert_eq!(passwords.verify(&Password::new("errada"), &hash), Verification::Invalid);
//! # Ok(())
//! # }
//! ```

#[cfg(feature = "database")]
mod idempotency_db;
mod password;
#[cfg(feature = "database")]
mod session_db;
mod token;
#[cfg(feature = "database")]
mod webhook_deliveries_db;

use std::sync::Arc;

use rors_core::{Config, Ctx, Services};

#[cfg(feature = "database")]
pub use idempotency_db::{DbIdempotencyStore, IDEMPOTENCY_TABLE, create_idempotency_table};
pub use password::{AuthError, MAX_PASSWORD_BYTES, Password, PasswordHash, Passwords, Verification};
#[cfg(feature = "database")]
pub use session_db::{DbSessionStore, SESSIONS_TABLE, create_sessions_table};
pub use token::OneTimeToken;
#[cfg(feature = "database")]
pub use webhook_deliveries_db::{
    DbWebhookDeliveries, WEBHOOK_DELIVERIES_TABLE, WebhookTxExt, create_webhook_deliveries_table,
};

/// Gancho de boot: monta o [`Passwords`] de `[security.password]` e o registra como serviço.
/// Na aplicação, use `.passwords()` em `App::builder()`.
///
/// # Errors
///
/// Os de [`Passwords::from_config`]; o boot falha.
pub fn install(config: &Config, services: &mut Services) -> Result<(), AuthError> {
    services.insert(Arc::new(Passwords::from_config(config)?));
    Ok(())
}

/// Acesso às senhas a partir do contexto: `ctx.passwords()`.
pub trait CtxPasswordsExt {
    /// O [`Passwords`] registrado por `.passwords()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.passwords()` em `App::builder()` (`RORS-AUTH-004`).
    fn passwords(&self) -> Arc<Passwords>;
}

impl CtxPasswordsExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn passwords(&self) -> Arc<Passwords> {
        self.try_get::<Passwords>().unwrap_or_else(|| {
            panic!("[RORS-AUTH-004] `ctx.passwords()` sem o serviço: chame `.passwords()` em `App::builder()`")
        })
    }
}
