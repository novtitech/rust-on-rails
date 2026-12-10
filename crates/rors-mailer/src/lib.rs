//! E-mail do Rust on Rails (ADR 0023): mensagens validadas, entrega por SMTP com TLS
//! obrigatório, arquivos `.eml` em desenvolvimento, memória nos testes e envio por job.
//!
//! ```ignore
//! let mail = Mail::new("ana@exemplo.com", "Bem-vinda")
//!     .with_text("Olá, Ana!")
//!     .with_html("<p>Olá, Ana!</p>");
//! let mail = Mail::new("ana@exemplo.com", "Bem-vinda").with_template(&Welcome { name })?; // ADR 0048
//! mail.deliver_later(&mut tx).await?; // um job envia depois do commit
//! ctx.mailer().deliver(&mail).await?; // ou agora, dentro de um job
//! ```

mod message;
mod preview;
mod template;
mod transport;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod job;

use std::sync::Arc;

use rors_core::{Config, Ctx, Services};

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub use job::DeliverMail;
pub use message::{MAX_BODY_BYTES, MAX_RECIPIENTS, Mail};
pub use preview::{MAIL_PREVIEWS, MailPreviewDef};
pub use template::MailTemplate;
pub use transport::Mailer;

/// Erro do mailer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MailError {
    /// `[mailer]` inválida (`RORS-MAIL-001`); a aplicação não sobe.
    #[error("[RORS-MAIL-001] {0}")]
    Config(String),
    /// Mensagem inválida: endereço, assunto ou corpo (`RORS-MAIL-002`).
    #[error("[RORS-MAIL-002] e-mail inválido: {0}")]
    Invalid(String),
    /// O transporte não entregou (`RORS-MAIL-003`).
    #[error("[RORS-MAIL-003] não foi possível entregar o e-mail: {0}")]
    Delivery(String),
    /// O template do e-mail não renderizou (`RORS-MAIL-005`): um valor cujo `Display` falhou ou um
    /// filtro que recusou o valor.
    #[error("[RORS-MAIL-005] o template do e-mail não renderizou: {0}")]
    Render(String),
    /// Não foi possível enfileirar o envio (`RORS-JOB-005`).
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    #[error(transparent)]
    Enqueue(#[from] rors_jobs::EnqueueError),
}

/// Gancho de boot de `.mailer()`: valida `[mailer]` e registra o [`Mailer`].
///
/// # Errors
///
/// `RORS-MAIL-001`; o boot falha.
pub fn install(config: &Config, services: &mut Services) -> Result<(), MailError> {
    let mailer = Arc::new(Mailer::from_config(config)?);
    // O painel `/_rors/mail` lê os capturados por esta porta (ADR 0037).
    services.insert::<dyn rors_core::MailOutbox>(Arc::clone(&mailer) as Arc<dyn rors_core::MailOutbox>);
    services.insert(mailer);
    Ok(())
}

/// Acesso ao mailer a partir do contexto: `ctx.mailer()`.
pub trait CtxMailerExt {
    /// O [`Mailer`] registrado por `.mailer()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.mailer()` em `App::builder()` (`RORS-MAIL-004`).
    fn mailer(&self) -> Arc<Mailer>;
}

impl CtxMailerExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn mailer(&self) -> Arc<Mailer> {
        self.try_get::<Mailer>().unwrap_or_else(|| panic!("{MISSING}"))
    }
}

pub(crate) const MISSING: &str =
    "[RORS-MAIL-004] `ctx.mailer()` sem o serviço: chame `.mailer()` em `App::builder()` e defina `mailer.from`";
