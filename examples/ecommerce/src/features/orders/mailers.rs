//! E-mails da fatia (gerados por `rors generate mailer`). Cada struct é um e-mail: os campos
//! são as variáveis dos templates em `templates/`, conferidos na compilação (ADR 0048).

use rors::mailer::MailError;
use rors::prelude::*;

/// E-mail `order_confirmation`: texto em `templates/order_confirmation.txt` e HTML em `templates/order_confirmation.html`.
///
/// ```ignore
/// OrderConfirmationMail { order_id, lines, total }.to_mail(&user.email)?.deliver_later(&mut tx).await?;
/// ```
#[derive(Debug, MailTemplate)]
#[mail(text = "templates/order_confirmation.txt", html = "templates/order_confirmation.html")]
pub struct OrderConfirmationMail {
    /// Número do pedido.
    pub order_id: i64,
    /// Produtos comprados.
    pub lines: Vec<MailLine>,
    /// Total já formatado (`R$ 89,90`).
    pub total: String,
}

/// Uma linha do pedido no e-mail.
#[derive(Debug)]
pub struct MailLine {
    pub name: String,
    pub quantity: i32,
    /// Subtotal já formatado.
    pub subtotal: String,
}

impl OrderConfirmationMail {
    /// Assunto do e-mail.
    pub const SUBJECT: &str = "Pedido confirmado";

    /// O e-mail para `to`, com o texto e o HTML renderizados.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-005` se um template não renderizar.
    pub fn to_mail(&self, to: impl Into<String>) -> Result<Mail, MailError> {
        Mail::new(to, Self::SUBJECT).with_template(self)
    }
}

#[cfg(test)]
mod order_confirmation_tests {
    use super::*;

    #[test]
    fn order_confirmation_renders_text_and_escaped_html() {
        let line = MailLine { name: "Caneca <b>".to_owned(), quantity: 2, subtotal: "R$ 50,00".to_owned() };
        let mail = OrderConfirmationMail { order_id: 7, lines: vec![line], total: "R$ 50,00".to_owned() }
            .to_mail("ana@exemplo.com")
            .expect("renderiza");
        assert_eq!(mail.subject(), OrderConfirmationMail::SUBJECT);
        assert!(mail.text().contains("2 x Caneca <b>: R$ 50,00"), "{}", mail.text());
        assert!(mail.text().contains("Pedido #7"), "{}", mail.text());
        let html = mail.html().expect("o template de HTML");
        assert!(html.contains("Caneca &#60;b&#62;"), "o HTML escapa os valores: {html}");
        mail.validate().expect("e-mail válido");
    }
}
