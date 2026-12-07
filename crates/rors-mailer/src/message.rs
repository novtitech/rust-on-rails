//! A mensagem: dados serializáveis (vão no payload do job) e validação.

use std::str::FromStr as _;

use lettre::message::header::ContentType;
use lettre::message::{Mailbox, MultiPart, SinglePart};
use serde::{Deserialize, Serialize};

use crate::MailError;

/// Mais destinatários por mensagem. Envio em massa não é e-mail transacional.
pub const MAX_RECIPIENTS: usize = 50;

/// Maior soma dos corpos (texto e HTML), em bytes: cabe no payload de um job.
pub const MAX_BODY_BYTES: usize = 48 * 1024;

/// Maior assunto, em caracteres.
const MAX_SUBJECT_CHARS: usize = 255;

/// Maior endereço, em bytes (com o nome).
const MAX_ADDRESS_BYTES: usize = 320;

/// Um e-mail. A validação acontece ao entregar ou enfileirar, num lugar só.
///
/// Não receba um `Mail` pronto do cliente (`Json<Mail>`): ele escolheria destinatários e
/// remetente. Monte a mensagem na action a partir de campos validados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mail {
    to: Vec<String>,
    subject: String,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<String>,
    /// Parte local do `Message-ID`, fixada por `deliver_later`: as novas tentativas de um job
    /// repetem o mesmo id, e quem recebe consegue descartar cópias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message_id: Option<String>,
}

impl Mail {
    /// E-mail para `to` (`"ana@exemplo.com"` ou `"Ana <ana@exemplo.com>"`) com o assunto dado.
    /// Falta o corpo em texto: [`Mail::with_text`].
    pub fn new(to: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            to: vec![to.into()],
            subject: subject.into(),
            text: String::new(),
            html: None,
            from: None,
            reply_to: None,
            message_id: None,
        }
    }

    /// Mais um destinatário.
    #[must_use]
    pub fn with_to(mut self, to: impl Into<String>) -> Self {
        self.to.push(to.into());
        self
    }

    /// O corpo em texto puro (obrigatório: é o que leitores de tela e filtros leem).
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// Uma versão em HTML, enviada junto com o texto (`multipart/alternative`). Escape os
    /// valores vindos do usuário antes de montar o HTML.
    #[must_use]
    pub fn with_html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }

    /// Sem a versão em HTML.
    #[must_use]
    pub(crate) fn without_html(mut self) -> Self {
        self.html = None;
        self
    }

    /// Outro remetente, em vez de `mailer.from`.
    #[must_use]
    pub fn with_from(mut self, from: impl Into<String>) -> Self {
        self.from = Some(from.into());
        self
    }

    /// Endereço para as respostas.
    #[must_use]
    pub fn with_reply_to(mut self, reply_to: impl Into<String>) -> Self {
        self.reply_to = Some(reply_to.into());
        self
    }

    pub fn to(&self) -> &[String] {
        &self.to
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn html(&self) -> Option<&str> {
        self.html.as_deref()
    }

    /// O remetente: o desta mensagem ou, depois da entrega, o `mailer.from` usado.
    pub fn from(&self) -> Option<&str> {
        self.from.as_deref()
    }

    pub fn reply_to(&self) -> Option<&str> {
        self.reply_to.as_deref()
    }

    /// Só o `deliver_later` (features `sqlite`/`postgres`) fixa o `Message-ID` antes do envio.
    #[cfg_attr(
        not(any(test, feature = "sqlite", feature = "postgres")),
        expect(dead_code, reason = "usado só pelo job de entrega, que exige um banco")
    )]
    pub(crate) fn with_message_id(mut self) -> Self {
        if self.message_id.is_none() {
            self.message_id = Some(uuid::Uuid::now_v7().simple().to_string());
        }
        self
    }

    pub(crate) fn with_default_from(mut self, from: &str) -> Self {
        if self.from.is_none() {
            self.from = Some(from.to_owned());
        }
        self
    }

    /// Confere endereços, assunto e corpo.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-002`, dizendo o que está errado (sem repetir os endereços).
    pub fn validate(&self) -> Result<(), MailError> {
        let invalid = |msg: String| Err(MailError::Invalid(msg));
        if self.to.is_empty() || self.to.len() > MAX_RECIPIENTS {
            return invalid(format!("use de 1 a {MAX_RECIPIENTS} destinatários (há {})", self.to.len()));
        }
        for (i, to) in self.to.iter().enumerate() {
            mailbox(to).map_err(|e| MailError::Invalid(format!("destinatário {}: {e}", i + 1)))?;
        }
        if let Some(from) = &self.from {
            mailbox(from).map_err(|e| MailError::Invalid(format!("remetente: {e}")))?;
        }
        if let Some(reply_to) = &self.reply_to {
            mailbox(reply_to).map_err(|e| MailError::Invalid(format!("reply-to: {e}")))?;
        }
        let subject_chars = self.subject.chars().count();
        if subject_chars == 0 || subject_chars > MAX_SUBJECT_CHARS {
            return invalid(format!("o assunto precisa ter de 1 a {MAX_SUBJECT_CHARS} caracteres"));
        }
        if self.subject.chars().any(char::is_control) {
            return invalid("o assunto não pode ter quebras de linha nem caracteres de controle".into());
        }
        if let Some(id) = &self.message_id
            && (id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return invalid("`message_id` adulterado".into());
        }
        if self.text.trim().is_empty() {
            return invalid("falta o corpo em texto (`with_text`)".into());
        }
        let body = self.text.len().saturating_add(self.html.as_ref().map_or(0, String::len));
        if body > MAX_BODY_BYTES {
            return invalid(format!("corpo com {body} bytes, acima do limite de {MAX_BODY_BYTES}"));
        }
        Ok(())
    }

    /// A mensagem MIME, com o remetente padrão `default_from`.
    pub(crate) fn to_message(&self, default_from: &Mailbox) -> Result<lettre::Message, MailError> {
        self.validate()?;
        let from = match &self.from {
            Some(from) => mailbox(from).map_err(MailError::Invalid)?,
            None => default_from.clone(),
        };
        let message_id = self.message_id.as_ref().map(|id| format!("<{id}@{}>", from.email.domain()));
        let mut builder = lettre::Message::builder().message_id(message_id).from(from).subject(&self.subject);
        for to in &self.to {
            builder = builder.to(mailbox(to).map_err(MailError::Invalid)?);
        }
        if let Some(reply_to) = &self.reply_to {
            builder = builder.reply_to(mailbox(reply_to).map_err(MailError::Invalid)?);
        }
        let built = match &self.html {
            Some(html) => builder.multipart(MultiPart::alternative_plain_html(self.text.clone(), html.clone())),
            None => builder.singlepart(SinglePart::builder().header(ContentType::TEXT_PLAIN).body(self.text.clone())),
        };
        built.map_err(|e| MailError::Invalid(e.to_string()))
    }
}

/// Um endereço (`a@b` ou `Nome <a@b>`), sem quebras de linha.
pub(crate) fn mailbox(raw: &str) -> Result<Mailbox, String> {
    if raw.len() > MAX_ADDRESS_BYTES {
        return Err(format!("endereço com mais de {MAX_ADDRESS_BYTES} bytes"));
    }
    if raw.chars().any(char::is_control) {
        return Err("endereço com quebra de linha ou caractere de controle".into());
    }
    Mailbox::from_str(raw.trim()).map_err(|_| "endereço de e-mail malformado".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> Mail {
        Mail::new("Ana <ana@exemplo.com>", "Bem-vinda").with_text("Olá")
    }

    fn err(mail: &Mail) -> String {
        mail.validate().unwrap_err().to_string()
    }

    #[test]
    fn a_complete_mail_is_valid_and_builds_a_mime_message() {
        let mail = valid().with_to("bia@exemplo.com").with_html("<p>Olá</p>").with_reply_to("suporte@exemplo.com");
        mail.validate().unwrap();
        let from = mailbox("Loja <loja@exemplo.com>").unwrap();
        let raw = String::from_utf8(mail.to_message(&from).unwrap().formatted()).unwrap();
        assert!(raw.contains("From: Loja <loja@exemplo.com>"), "{raw}");
        assert!(raw.contains("To: Ana <ana@exemplo.com>, bia@exemplo.com"), "{raw}");
        assert!(raw.contains("Reply-To: suporte@exemplo.com"), "{raw}");
        assert!(raw.contains("multipart/alternative"), "{raw}");
    }

    #[test]
    fn header_injection_is_refused() {
        assert!(err(&Mail::new("ana@exemplo.com\r\nBcc: x@y.com", "Oi").with_text("x")).contains("RORS-MAIL-002"));
        assert!(err(&valid().with_reply_to("a@b.com\nBcc: x@y.com")).contains("reply-to"));
        assert!(err(&Mail::new("ana@exemplo.com", "Oi\r\nBcc: x@y.com").with_text("x")).contains("assunto"));
    }

    #[test]
    fn addresses_subject_and_body_are_validated() {
        assert!(
            err(&Mail::new("sem-arroba", "Oi").with_text("x"))
                .contains("destinatário 1: endereço de e-mail malformado")
        );
        assert!(err(&valid().with_from("@")).contains("remetente"));
        assert!(err(&Mail::new("ana@exemplo.com", "").with_text("x")).contains("assunto"));
        assert!(err(&Mail::new("ana@exemplo.com", "x".repeat(256)).with_text("x")).contains("assunto"));
        assert!(err(&Mail::new("ana@exemplo.com", "Oi")).contains("with_text"));
        assert!(err(&valid().with_html("x".repeat(MAX_BODY_BYTES))).contains("limite"));
        let mut many = valid();
        for i in 0..MAX_RECIPIENTS {
            many = many.with_to(format!("p{i}@exemplo.com"));
        }
        assert!(err(&many).contains("destinatários"));
    }

    #[test]
    fn mails_survive_the_job_payload_round_trip() {
        let mail = valid().with_html("<b>x</b>").with_reply_to("r@exemplo.com");
        let json = serde_json::to_string(&mail).unwrap();
        assert_eq!(serde_json::from_str::<Mail>(&json).unwrap(), mail);
        assert!(
            serde_json::from_str::<Mail>(r#"{"to":["a@b.com"],"subject":"x","text":"y","bcc":["z@b.com"]}"#).is_err()
        );
    }

    #[test]
    fn a_fixed_message_id_repeats_across_attempts() {
        let from = mailbox("loja@exemplo.com").unwrap();
        let mail = valid().with_message_id();
        let id = |m: &Mail| {
            let raw = String::from_utf8(m.to_message(&from).unwrap().formatted()).unwrap();
            raw.lines().find(|l| l.starts_with("Message-ID:")).unwrap().to_owned()
        };
        let first = id(&mail);
        assert_eq!(first, id(&mail), "mesma mensagem, mesmo id");
        assert!(first.ends_with("@exemplo.com>"), "{first}");
        assert_ne!(first, id(&valid().with_message_id()), "mensagens diferentes, ids diferentes");
        let mut forged = mail.clone();
        forged.message_id = Some("x>\r\nBcc: a@b.com".into());
        assert!(forged.validate().unwrap_err().to_string().contains("message_id"));
    }
}
