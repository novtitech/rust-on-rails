//! Previews de e-mail (ADR 0145): funções `#[mail_preview]` que montam um [`Mail`] com dados
//! fictícios, para ver o texto e o HTML no painel `/_rors/mail` sem enviar nada.

use rors_core::{CapturedMail, MailPreview};

use crate::{Mail, MailError};

/// Um preview registrado por `#[mail_preview]`.
#[derive(Debug)]
pub struct MailPreviewDef {
    /// Caminho da função (`module_path!()` e o nome): o nome do preview, único por construção.
    pub name: &'static str,
    /// Arquivo da função.
    pub file: &'static str,
    /// Linha da função.
    pub line: u32,
    /// A função do preview.
    pub build: fn() -> Result<Mail, MailError>,
}

/// Todos os previews do binário, preenchido por `#[mail_preview]`.
#[linkme::distributed_slice]
pub static MAIL_PREVIEWS: [MailPreviewDef];

/// Os previews de `defs`, em ordem de nome.
pub(crate) fn list(defs: &[MailPreviewDef]) -> Vec<MailPreview> {
    let mut out: Vec<MailPreview> =
        defs.iter().map(|d| MailPreview::new(d.name, d.file.replace('\\', "/"), d.line)).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Renderiza o preview `name` de `defs`; o remetente padrão é `from`.
pub(crate) fn render(defs: &[MailPreviewDef], name: &str, from: &str) -> Option<Result<CapturedMail, String>> {
    let def = defs.iter().find(|d| d.name == name)?;
    let mail = match (def.build)() {
        Ok(mail) => mail,
        Err(e) => return Some(Err(e.to_string())),
    };
    Some(mail.validate().map_err(|e| e.to_string()).map(|()| {
        CapturedMail::new(
            "preview",
            0,
            mail.from().unwrap_or(from),
            mail.to().to_vec(),
            mail.reply_to().map(str::to_owned),
            mail.subject(),
            mail.text(),
            mail.html().map(str::to_owned),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Result<Mail, MailError> {
        Ok(Mail::new("ana@example.test", "Bem-vinda").with_text("Olá, Ana!").with_html("<p>Olá</p>"))
    }

    fn broken() -> Result<Mail, MailError> {
        Err(MailError::Render("valor ausente".into()))
    }

    fn invalid() -> Result<Mail, MailError> {
        Ok(Mail::new("sem-arroba", "Oi").with_text("x"))
    }

    const DEFS: [MailPreviewDef; 3] = [
        MailPreviewDef { name: "app::mailers::z_ok", file: "src\\mailers.rs", line: 3, build: ok },
        MailPreviewDef { name: "app::mailers::broken", file: "src/mailers.rs", line: 9, build: broken },
        MailPreviewDef { name: "app::mailers::invalid", file: "src/mailers.rs", line: 12, build: invalid },
    ];

    #[test]
    fn list_is_sorted_by_name_with_forward_slashes() {
        let names: Vec<_> = list(&DEFS).into_iter().map(|p| (p.name, p.file)).collect();
        assert_eq!(names[0].0, "app::mailers::broken");
        assert_eq!(names[2], ("app::mailers::z_ok".to_owned(), "src/mailers.rs".to_owned()));
    }

    #[test]
    fn render_builds_the_mail_without_sending_and_reports_failures() {
        let mail = render(&DEFS, "app::mailers::z_ok", "Loja <nao-responda@example.test>").unwrap().unwrap();
        assert_eq!(mail.subject, "Bem-vinda");
        assert_eq!(mail.from, "Loja <nao-responda@example.test>");
        assert_eq!(mail.html.as_deref(), Some("<p>Olá</p>"));
        assert!(
            render(&DEFS, "app::mailers::broken", "x@example.test").unwrap().unwrap_err().contains("RORS-MAIL-005")
        );
        assert!(
            render(&DEFS, "app::mailers::invalid", "x@example.test").unwrap().unwrap_err().contains("RORS-MAIL-002")
        );
        assert!(render(&DEFS, "app::mailers::nada", "x@example.test").is_none());
    }
}
