//! `rors generate mailer <fatia> <email>...` (ADR 0049): um struct `#[derive(MailTemplate)]` por
//! e-mail em `<fatia>/mailers.rs`, com os templates de texto e HTML em `<fatia>/templates/` e um
//! teste que renderiza os dois.

use std::path::Path;

use anyhow::{Result, bail};
use heck::{ToTitleCase as _, ToUpperCamelCase as _};

use super::fields::check_snake;
use super::{Plan, add_imports, append_line, is_keyword};
use crate::generate::validate_ident;

/// O plano e os avisos (`.mailer()` ausente).
#[derive(Debug)]
pub struct MailerPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// Mais e-mails por chamada: o gerador é para começar um mailer, não para gerar em massa.
const MAX_EMAILS: usize = 20;

const HEADER: &str = r"//! E-mails da fatia (gerados por `rors generate mailer`). Cada struct é um e-mail: os campos
//! são as variáveis dos templates em `templates/`, conferidos na compilação (ADR 0048).

use rors::mailer::MailError;
use rors::prelude::*;
";

/// Os `use` do código gerado, acrescentados a um `mailers.rs` que já existia sem eles.
const IMPORTS: [&str; 2] = ["use rors::mailer::MailError;", "use rors::prelude::*;"];

/// Planeja os e-mails `emails` na fatia existente `slice`.
///
/// # Errors
///
/// Fatia inexistente, nomes inválidos ou repetidos, e-mail ou template que já existe.
pub fn mailer(root: &Path, slice: &str, emails: &[String]) -> Result<MailerPlan> {
    validate_ident("nome de fatia", slice)?;
    let dir = format!("src/features/{slice}");
    if !root.join(&dir).join("mod.rs").is_file() {
        bail!("a fatia `{slice}` não existe ({dir}/mod.rs); crie com `rors generate slice {slice}`");
    }
    if emails.is_empty() {
        bail!("diga o nome de ao menos um e-mail: rors generate mailer {slice} boas_vindas");
    }
    if emails.len() > MAX_EMAILS {
        bail!("no máximo {MAX_EMAILS} e-mails por chamada");
    }
    let mut plan = Plan::default();
    let mailers = format!("{dir}/mailers.rs");
    let locales = i18n_locales(root, &plan)?;
    let mut code = match plan.current(root, &mailers)? {
        Some(current) => add_imports(&current, &IMPORTS.map(str::to_owned)),
        None => HEADER.to_owned(),
    };
    for (i, email) in emails.iter().enumerate() {
        check_snake("nome de e-mail", email)?;
        if is_keyword(email) {
            bail!("nome de e-mail `{email}` é reservado; escolha outro nome");
        }
        if emails.get(..i).is_some_and(|before| before.contains(email)) {
            bail!("o e-mail `{email}` aparece duas vezes");
        }
        let ty = format!("{}Mail", email.to_upper_camel_case());
        if code.contains(&format!("pub struct {ty} ")) || code.contains(&format!("pub struct {ty}<")) {
            bail!("`{ty}` já existe em {mailers}; nada foi alterado");
        }
        let subject = subject(email);
        let generated = match &locales {
            Some(locales) => {
                let key = subject_key(slice, email);
                add_subject(root, &mut plan, locales, &key, &subject)?;
                i18n_email_code(email, &ty, &key, &subject, &locales.default)
            }
            None => email_code(email, &ty, &subject),
        };
        code = format!("{}\n{}", code.trim_end(), generated) + "\n";
        plan.create(root, &format!("{dir}/templates/{email}.txt"), text_template(email, &ty))?;
        plan.create(root, &format!("{dir}/templates/{email}.html"), html_template(email))?;
    }
    plan.put(root, &mailers, code);

    let slice_mod = format!("{dir}/mod.rs");
    let current = plan.current(root, &slice_mod)?.unwrap_or_default();
    if !current.lines().any(|l| l.trim() == "pub mod mailers;") {
        plan.put(root, &slice_mod, append_line(&current, "pub mod mailers;", "pub mod "));
    }

    let mut warnings = Vec::new();
    let lib = plan.current(root, "src/lib.rs")?.unwrap_or_default();
    if !lib.contains(".mailer()") {
        warnings.push(
            "para enviar, chame `.mailer()` em `App::builder()` (src/lib.rs) e defina `mailer.from`; \
             `deliver_later` também precisa de `.jobs()` e da tabela `rors_jobs`"
                .to_owned(),
        );
    }
    Ok(MailerPlan { plan, warnings })
}

/// O assunto inicial: o nome do e-mail como frase (`boas_vindas` vira `Boas vindas`).
fn subject(email: &str) -> String {
    let subject = email.to_title_case();
    subject.get(..1).unwrap_or_default().to_owned() + &subject.get(1..).unwrap_or_default().to_lowercase()
}

/// Os idiomas de `config/locales/`, se o projeto usa I18n (`.i18n(` no `src/lib.rs`), e qual
/// deles é o padrão: `pt-BR` se existir (o padrão de `i18n.default_locale`), senão o primeiro.
#[derive(Debug)]
struct Locales {
    all: Vec<String>,
    default: String,
}

fn i18n_locales(root: &Path, plan: &Plan) -> Result<Option<Locales>> {
    let lib = plan.current(root, "src/lib.rs")?.unwrap_or_default();
    if !lib.contains(".i18n(") {
        return Ok(None);
    }
    let Ok(entries) = std::fs::read_dir(root.join("config/locales")) else { return Ok(None) };
    let mut all: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .collect();
    all.sort();
    let Some(first) = all.first().cloned() else { return Ok(None) };
    let default = if all.iter().any(|l| l == "pt-BR") { "pt-BR".to_owned() } else { first };
    Ok(Some(Locales { all, default }))
}

/// A chave do assunto no Fluent: `<fatia>-mail-<email>-subject`, com `-` no lugar de `_`.
fn subject_key(slice: &str, email: &str) -> String {
    format!("{}-mail-{}-subject", slice.replace('_', "-"), email.replace('_', "-"))
}

/// Acrescenta `key = subject` em `config/locales/<idioma>/mailers.ftl` de cada idioma; nos que
/// não são o padrão, com um comentário pedindo a tradução. Uma chave que já existe recusa tudo.
fn add_subject(root: &Path, plan: &mut Plan, locales: &Locales, key: &str, subject: &str) -> Result<()> {
    for locale in &locales.all {
        let path = format!("config/locales/{locale}/mailers.ftl");
        let current = plan
            .current(root, &path)?
            .unwrap_or_else(|| "# Assuntos dos e-mails (gerados por `rors generate mailer`).\n".to_owned());
        if current.lines().any(|l| l.split('=').next().is_some_and(|k| k.trim() == key)) {
            bail!("a chave `{key}` já existe em {path}; nada foi alterado");
        }
        let note = if *locale == locales.default {
            String::new()
        } else {
            "# Traduza: copiado do idioma padrão.\n".to_owned()
        };
        plan.put(root, &path, format!("{}\n{note}{key} = {subject}\n", current.trim_end()));
    }
    Ok(())
}

/// O e-mail com o assunto pelo I18n: `to_mail` recebe o `Locale` (ADR 0146).
fn i18n_email_code(email: &str, ty: &str, key: &str, subject: &str, default: &str) -> String {
    format!(
        r#"
/// E-mail `{email}`: texto em `templates/{email}.txt` e HTML em `templates/{email}.html`; o assunto
/// é `{key}`, em `config/locales/<idioma>/mailers.ftl`.
///
/// ```ignore
/// let locale = ctx.i18n().locale(&user.locale);
/// {ty} {{ name: user.name.clone() }}.to_mail(&locale, &user.email)?.deliver_later(&mut tx).await?;
/// ```
#[derive(Debug, MailTemplate)]
#[mail(text = "templates/{email}.txt", html = "templates/{email}.html")]
pub struct {ty} {{
    /// Troque pelos dados do e-mail: cada campo vira uma variável dos templates.
    pub name: String,
}}

impl {ty} {{
    /// O e-mail para `to`, com o assunto no idioma `locale` e o texto e o HTML renderizados.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se um template não renderizar.
    pub fn to_mail(&self, locale: &Locale, to: impl Into<String>) -> Result<Mail, MailError> {{
        Mail::new(to, t!(locale, "{key}")).with_template(self)
    }}
}}

/// Preview de `{email}` no painel (`/_rors/mail`), com dados fictícios e o idioma `{default}`: nada é
/// enviado.
///
/// # Errors
///
/// `RORS-MAIL-005` se um template não renderizar ou os idiomas não carregarem.
#[rors::mailer::mail_preview]
pub fn preview_{email}() -> Result<Mail, MailError> {{
    let i18n = rors::i18n::I18n::new(rors::locales!(), "{default}").map_err(|e| MailError::Render(e.to_string()))?;
    {ty} {{ name: "Ana".to_owned() }}.to_mail(&std::sync::Arc::new(i18n).locale("{default}"), "ana@example.com")
}}

#[cfg(test)]
mod {email}_tests {{
    use super::*;

    #[test]
    fn {email}_renders_the_translated_subject_text_and_escaped_html() {{
        let i18n = std::sync::Arc::new(rors::i18n::I18n::new(rors::locales!(), "{default}").expect("idiomas"));
        let mail = {ty} {{ name: "Ana <b>".to_owned() }}
            .to_mail(&i18n.locale("{default}"), "ana@exemplo.com")
            .expect("renderiza");
        assert_eq!(mail.subject(), "{subject}");
        assert!(mail.text().contains("Ana <b>"), "{{}}", mail.text());
        let html = mail.html().expect("o template de HTML");
        assert!(html.contains("Ana &#60;b&#62;"), "o HTML escapa os valores: {{html}}");
        mail.validate().expect("e-mail válido");
    }}
}}
"#
    )
}

fn email_code(email: &str, ty: &str, subject: &str) -> String {
    format!(
        r#"
/// E-mail `{email}`: texto em `templates/{email}.txt` e HTML em `templates/{email}.html`.
///
/// ```ignore
/// {ty} {{ name: user.name.clone() }}.to_mail(&user.email)?.deliver_later(&mut tx).await?;
/// ```
#[derive(Debug, MailTemplate)]
#[mail(text = "templates/{email}.txt", html = "templates/{email}.html")]
pub struct {ty} {{
    /// Troque pelos dados do e-mail: cada campo vira uma variável dos templates.
    pub name: String,
}}

impl {ty} {{
    /// Assunto do e-mail.
    pub const SUBJECT: &str = "{subject}";

    /// O e-mail para `to`, com o texto e o HTML renderizados.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se um template não renderizar.
    pub fn to_mail(&self, to: impl Into<String>) -> Result<Mail, MailError> {{
        Mail::new(to, Self::SUBJECT).with_template(self)
    }}
}}

/// Preview de `{email}` no painel (`/_rors/mail`), com dados fictícios: nada é enviado.
///
/// # Errors
///
/// `RORS-MAIL-005` se um template não renderizar.
#[rors::mailer::mail_preview]
pub fn preview_{email}() -> Result<Mail, MailError> {{
    {ty} {{ name: "Ana".to_owned() }}.to_mail("ana@example.com")
}}

#[cfg(test)]
mod {email}_tests {{
    use super::*;

    #[test]
    fn {email}_renders_text_and_escaped_html() {{
        let mail = {ty} {{ name: "Ana <b>".to_owned() }}.to_mail("ana@exemplo.com").expect("renderiza");
        assert_eq!(mail.subject(), {ty}::SUBJECT);
        assert!(mail.text().contains("Ana <b>"), "{{}}", mail.text());
        let html = mail.html().expect("o template de HTML");
        assert!(html.contains("Ana &#60;b&#62;"), "o HTML escapa os valores: {{html}}");
        mail.validate().expect("e-mail válido");
    }}
}}
"#
    )
}

fn text_template(email: &str, ty: &str) -> String {
    format!(
        "Olá, {{{{ name }}}}!\n\nEscreva aqui o texto do e-mail `{email}`. As variáveis são os campos de `{ty}`, \
         em mailers.rs.\n"
    )
}

fn html_template(email: &str) -> String {
    format!(
        "<p>Olá, {{{{ name }}}}!</p>\n<p>Escreva aqui o HTML do e-mail <code>{email}</code>. Os valores são \
         escapados; o texto em <code>{email}.txt</code> é obrigatório.</p>\n"
    )
}
