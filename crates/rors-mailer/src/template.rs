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
    /// já definidos. Os fins de linha saem em LF, mesmo de templates salvos com CRLF (o checkout
    /// do Git no Windows): o transporte é quem põe o CRLF do protocolo.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se um dos templates não renderizar.
    pub fn with_template(self, template: &impl MailTemplate) -> Result<Self, MailError> {
        let text = template.render_text()?;
        let html = template.render_html()?;
        let mail = self.with_text(lf_line_endings(&text));
        Ok(match html {
            Some(html) => mail.with_html(lf_line_endings(&html)),
            None => mail.without_html(),
        })
    }
}

/// Troca CRLF por LF. O Askama tira o `\n` final do arquivo do template; num arquivo com CRLF
/// sobra o `\r` dele no fim do corpo, que sai junto.
fn lf_line_endings(body: &str) -> String {
    if !body.contains('\r') {
        return body.to_owned();
    }
    let lf = body.replace("\r\n", "\n");
    match lf.strip_suffix('\r') {
        Some(trimmed) => trimmed.to_owned(),
        None => lf,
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

    /// Um template salvo com CRLF, já sem o `\n` final (o que o Askama faz).
    struct Crlf;

    impl MailTemplate for Crlf {
        fn render_text(&self) -> Result<String, MailError> {
            Ok("Olá,\r\n\r\nAna\r".to_owned())
        }

        fn render_html(&self) -> Result<Option<String>, MailError> {
            Ok(Some("<p>Olá</p>\r\n<p>Ana</p>\r".to_owned()))
        }
    }

    #[test]
    fn templates_saved_with_crlf_render_with_lf() {
        let mail = Mail::new("ana@exemplo.com", "Oi").with_template(&Crlf).unwrap();
        assert_eq!(mail.text(), "Olá,\n\nAna");
        assert_eq!(mail.html(), Some("<p>Olá</p>\n<p>Ana</p>"));
        assert_eq!(lf_line_endings("sem retorno\nde carro"), "sem retorno\nde carro");
    }

    #[test]
    fn a_render_failure_has_its_own_code() {
        let err = Mail::new("ana@exemplo.com", "Oi").with_template(&Broken).unwrap_err();
        assert_eq!(err.to_string(), "[RORS-MAIL-005] o template do e-mail não renderizou: falhou");
    }
}
