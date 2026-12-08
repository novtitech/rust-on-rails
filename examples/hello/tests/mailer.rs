//! Contrato do e-mail (ADR 0023): `.mailer()`, `Mail`, `deliver_later` pelo job
//! `rors.DeliverMail` e a entrega em memória dos testes.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use hello::features::contact::STORE_INBOX;
use rors::axum::http::StatusCode;
use rors::mailer::{CtxMailerExt as _, Mail};
use rors::record::{CtxDbExt as _, DatabaseAdmin};
use rors::testing::TestApp;
use serde_json::json;

async fn app() -> TestApp {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

#[tokio::test]
async fn the_contact_form_mails_the_store_through_a_job() {
    let app = app().await;
    let res = app.post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": "O pedido 42 chegou?" })).await;
    res.assert_status(StatusCode::ACCEPTED);
    assert!(app.ctx().mailer().deliveries().is_empty(), "a action só enfileira");

    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0));
    let sent = app.ctx().mailer().deliveries();
    assert_eq!(sent.len(), 1);
    let mail = &sent[0];
    assert_eq!(mail.to(), [STORE_INBOX]);
    assert_eq!(mail.reply_to(), Some("ana@exemplo.com"));
    assert_eq!(mail.from(), Some("Loja Exemplo <nao-responda@loja.exemplo>"), "o `mailer.from` do rors.toml");
    assert_eq!(mail.subject(), "Contato pelo site");
    assert_eq!(mail.text(), "Mensagem de ana@exemplo.com:\n\nO pedido 42 chegou?");
    let html = mail.html().expect("o template de HTML");
    assert!(html.contains("<strong>ana@exemplo.com</strong>"), "{html}");
}

#[tokio::test]
async fn the_html_template_escapes_the_visitor_message_and_the_text_keeps_it_verbatim() {
    let app = app().await;
    let message = "<script>alert(1)</script> & \"aspas\"";
    let res = app.post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": message })).await;
    res.assert_status(StatusCode::ACCEPTED);
    app.perform_jobs().await;
    let sent = app.ctx().mailer().deliveries();
    let mail = &sent[0];
    let html = mail.html().expect("o template de HTML");
    assert!(!html.contains("<script>"), "{html}");
    assert!(html.contains("&#60;script&#62;alert(1)&#60;/script&#62; &#38; &#34;aspas&#34;"), "{html}");
    assert!(mail.text().ends_with(message), "o texto puro não escapa: {}", mail.text());
}

#[test]
fn templates_render_without_html_too() {
    use rors::mailer::MailTemplate;

    #[derive(MailTemplate)]
    #[mail(text = "templates/plain.txt")]
    struct Plain<T: std::fmt::Display> {
        value: T,
    }

    let mail = Mail::new("bia@exemplo.com", "Só texto").with_html("<p>antes</p>").with_template(&Plain { value: 42 });
    let mail = mail.expect("renderiza");
    assert_eq!(mail.text(), "Valor: 42");
    assert_eq!(mail.html(), None, "o template sem HTML tira o HTML anterior");
}

#[tokio::test]
async fn an_invalid_address_is_a_validation_error_and_nothing_is_enqueued() {
    let app = app().await;
    for email in ["sem-arroba", "ana@exemplo.com\r\nBcc: alvo@exemplo.com", "Atendimento Oficial <golpe@exemplo.com>"] {
        let res = app.post_json("/contato", &json!({ "email": email, "message": "oi" })).await;
        let res = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
        assert!(res.text().contains("email"), "{}", res.text());
    }
    assert_eq!(app.perform_jobs().await.performed, 0);
    assert!(app.ctx().mailer().deliveries().is_empty());
}

#[tokio::test]
async fn deliver_later_in_a_rolled_back_transaction_sends_nothing() {
    let app = app().await;
    let mail = Mail::new("bia@exemplo.com", "Pedido confirmado").with_text("Obrigado!");
    let mut tx = app.ctx().db().begin().await.unwrap();
    mail.deliver_later(&mut tx).await.unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(app.perform_jobs().await.performed, 0);

    let mut tx = app.ctx().db().begin().await.unwrap();
    mail.deliver_later(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(app.perform_jobs().await.performed, 1);
    assert_eq!(app.ctx().mailer().deliveries()[0].to(), ["bia@exemplo.com"]);
}

#[tokio::test]
async fn deliver_later_validates_before_enqueueing() {
    let app = app().await;
    let err = Mail::new("bia@exemplo.com", "Sem corpo").deliver_later(&app.ctx().db()).await.unwrap_err();
    assert!(err.to_string().contains("RORS-MAIL-002"), "{err}");
    assert_eq!(app.perform_jobs().await.performed, 0);
}

#[tokio::test]
async fn the_mailer_refuses_to_boot_without_a_sender() {
    let err = hello::app().env("test").set("mailer.from", "").build().expect_err("boot falha").to_string();
    assert!(err.contains("RORS-MAIL-001") && err.contains("mailer.from"), "{err}");
}

#[tokio::test]
async fn the_public_contact_form_has_its_own_rate_limit() {
    let app = app().await;
    for _ in 0..5 {
        let res = app.post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": "oi" })).await;
        res.assert_status(StatusCode::ACCEPTED);
    }
    let res = app.post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": "oi" })).await;
    assert_eq!(res.assert_status(StatusCode::TOO_MANY_REQUESTS).problem_code().as_deref(), Some("RORS-SEC-005"));
}

#[test]
fn an_html_template_extends_a_layout_next_to_it() {
    use rors::mailer::MailTemplate;

    #[derive(MailTemplate)]
    #[mail(text = "templates/with_layout.txt", html = "templates/with_layout.html")]
    struct WithLayout<'a> {
        name: &'a str,
    }

    let mail =
        Mail::new("bia@exemplo.com", "Layout").with_template(&WithLayout { name: "Bia & Cia" }).expect("renderiza");
    assert_eq!(mail.text(), "Olá, Bia & Cia");
    assert_eq!(mail.html(), Some("<html><body><p>Bia &#38; Cia</p></body></html>"));
}

#[tokio::test]
async fn the_contact_form_refuses_bodies_over_its_body_limit() {
    let app = app().await;
    // Abaixo do `body_limit = "16KiB"` da action: passa do limite e cai na validação (`422`).
    let long = "a".repeat(8 * 1024);
    let res = app.post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": long })).await;
    res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    // Acima do limite: `413` antes de qualquer desserialização, com o código estável.
    let huge = "a".repeat(20 * 1024);
    let res = app
        .post_json("/contato", &json!({ "email": "ana@exemplo.com", "message": huge }))
        .await
        .assert_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert!(res.text().contains("RORS-WEB-413"), "{}", res.text());

    // As outras actions seguem o padrão de 2 MiB: 20 KiB passam do extrator.
    let res = app.post_json("/products", &json!({ "name": "x".repeat(20 * 1024), "price_cents": 1 })).await;
    assert_ne!(res.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", res.text());
}
