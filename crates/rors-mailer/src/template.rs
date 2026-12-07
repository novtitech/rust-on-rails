//! Corpos de e-mail vindos de templates Askama (ADR 0048).

use crate::{Mail, MailError};

/// Os corpos de um e-mail renderizados de templates, conferidos na compilação.
///
/// Implementado por `#[derive(MailTemplate)]` (`rors::mailer::MailTemplate`): o template de texto
/// é obrigatório (`.txt`) e o de HTML é opcional (`.html`, com os valores escapados).
///
/// ```ignore
/// #[derive(MailTemplate)]
/// #[mail(text = "templates/welcome.txt", html = "templates/welcome.html")]
/// struct Welcome<'a> {
///     name: &'a str,
/// }
///
/// let mail = Mail::new("ana@exemplo.com", "Bem-vinda").with_template(&Welcome { name: "Ana" })?;
/// ```
pub trait MailTemplate {
    /// O corpo em texto puro.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se o template não renderizar.
    fn render_text(&self) -> Result<String, MailError>;

    /// O corpo em HTML, quando o template declara um.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se o template não renderizar.
    fn render_html(&self) -> Result<Option<String>, MailError>;
}

impl Mail {
    /// Os corpos renderizados de `template`: o texto e, se houver, o HTML. Substitui os corpos
    /// já definidos.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se um dos templates não renderizar.
    pub fn with_template(self, template: &impl MailTemplate) -> Result<Self, MailError> {
        let text = template.render_text()?;
        let html = template.render_html()?;
        let mail = self.with_text(text);
        Ok(match html {
            Some(html) => mail.with_html(html),
            None => mail.without_html(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Option<&'static str>);

    impl MailTemplate for Fixed {
        fn render_text(&self) -> Result<String, MailError> {
            Ok("texto".to_owned())
        }

        fn render_html(&self) -> Result<Option<String>, MailError> {
            Ok(self.0.map(str::to_owned))
        }
    }

    struct Broken;

    impl MailTemplate for Broken {
        fn render_text(&self) -> Result<String, MailError> {
            Err(MailError::Render("falhou".to_owned()))
        }

        fn render_html(&self) -> Result<Option<String>, MailError> {
            Ok(None)
        }
    }

    #[test]
    fn the_template_sets_both_bodies() {
        let mail = Mail::new("ana@exemplo.com", "Oi").with_template(&Fixed(Some("<p>html</p>"))).unwrap();
        assert_eq!(mail.text(), "texto");
        assert_eq!(mail.html(), Some("<p>html</p>"));
    }

    #[test]
    fn a_template_without_html_clears_an_earlier_html_body() {
        let mail = Mail::new("ana@exemplo.com", "Oi").with_html("<p>antigo</p>").with_template(&Fixed(None)).unwrap();
        assert_eq!(mail.text(), "texto");
        assert_eq!(mail.html(), None);
    }

    #[test]
    fn a_render_failure_has_its_own_code() {
        let err = Mail::new("ana@exemplo.com", "Oi").with_template(&Broken).unwrap_err();
        assert_eq!(err.to_string(), "[RORS-MAIL-005] o template do e-mail não renderizou: falhou");
    }
}
