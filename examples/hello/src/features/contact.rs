//! E-mail (ADR 0023): o formulário de contato enfileira um e-mail para a loja, que um job
//! entrega depois. O destinatário é fixo; o endereço do visitante vai só em `Reply-To`, para
//! que a rota não sirva para mandar e-mail a terceiros. Formulário público que manda e-mail
//! precisa de limite próprio de requisições (`contact` em `rors.toml`).
//!
//! Os corpos vêm de templates Askama (ADR 0048) em `templates/contact_message.{txt,html}`: o HTML
//! escapa a mensagem do visitante.

use rors::prelude::*;
use rors::serde::Deserialize;

/// Para onde vão as mensagens do formulário.
pub const STORE_INBOX: &str = "Atendimento <contato@loja.exemplo>";

#[derive(Debug, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct ContactForm {
    pub email: String,
    pub message: String,
}

/// O e-mail que a equipe recebe.
#[derive(Debug, MailTemplate)]
#[mail(text = "templates/contact_message.txt", html = "templates/contact_message.html")]
pub struct ContactMessage<'a> {
    pub email: &'a str,
    pub message: &'a str,
}

/// Recebe a mensagem e enfileira o e-mail na mesma transação.
#[action(POST "/contato", name = "contact.create", skip_authz = "formulário de contato", body_limit = "16KiB")]
pub async fn create(ctx: Ctx, Json(form): Json<ContactForm>) -> Result<StatusCode> {
    let email = form.email.trim();
    let mail = Mail::new(STORE_INBOX, "Contato pelo site")
        .with_reply_to(email)
        .with_template(&ContactMessage { email, message: &form.message })
        .map_err(|e| AppError::internal(e.to_string()))?;
    Validation::new()
        .check(
            "message",
            !form.message.trim().is_empty() && form.message.len() <= 2000,
            "precisa ter de 1 a 2000 bytes",
        )
        // Só o endereço: um nome de exibição (`"Atendimento" <x@y>`) apareceria para a equipe.
        .check(
            "email",
            mail.validate().is_ok() && !form.email.contains(['<', '>', '"']),
            "não é um endereço de e-mail válido",
        )
        .finish()?;
    let mut tx = ctx.db().begin().await?;
    mail.deliver_later(&mut tx).await.map_err(|e| AppError::internal(e.to_string()))?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}

/// Preview do e-mail de contato no painel (`/_rors/mail`), com dados fictícios (ADR 0145).
///
/// # Errors
///
/// `RORS-MAIL-005` se um template não renderizar.
#[rors::mailer::mail_preview]
pub fn preview_contact_message() -> Result<Mail, rors::mailer::MailError> {
    let message = "Vocês entregam no sábado? <b>Obrigada!</b>";
    Mail::new(STORE_INBOX, "Contato pelo site")
        .with_reply_to("ana@example.com")
        .with_template(&ContactMessage { email: "ana@example.com", message })
}
