//! Os eventos de auditoria do `authorize` (alvo `rors.policy`; ADRs 0383 e 0385).
//!
//! Um arquivo e um teste só: o `tracing` guarda, por ponto de log, se algum subscriber se
//! interessa por ele. Outro teste da mesma binária, noutra thread e sem subscriber, passando
//! pelo mesmo `authorize` antes, faria o subscriber desta thread perder o evento.
#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::sync::{Arc, Mutex};

use rors_web::policy::{Decision, authorize, authorize_sensitive};
use tracing_subscriber::layer::SubscriberExt as _;

/// Os campos dos eventos que `emit` registra, como `nome=valor`.
fn event_fields(emit: impl FnOnce()) -> Vec<String> {
    #[derive(Clone, Default)]
    struct Fields(Arc<Mutex<Vec<String>>>);
    impl tracing::field::Visit for Fields {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.lock().expect("eventos").push(format!("{}={value:?}", field.name()));
        }
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            self.0.lock().expect("eventos").push(format!("{}={value}", field.name()));
        }
    }
    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Fields {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
            event.record(&mut self.clone());
        }
    }
    let fields = Fields::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(fields.clone()), emit);
    fields.0.lock().expect("eventos").clone()
}

#[test]
fn a_sensitive_action_logs_the_allow_too_and_every_event_carries_the_actor() {
    // a action comum registra só a negação
    let plain = event_fields(|| assert!(authorize(Decision::allow().with_reason("dono"), "p::ok").is_ok()));
    assert!(plain.is_empty(), "{plain:?}");
    let plain = event_fields(|| assert!(authorize(false, "p::no").is_err()));
    assert_eq!(
        plain,
        ["message=acesso negado pela policy", "policy=p::no", "actor=", "decision=deny", "reason="],
        "sem login, o ator fica vazio"
    );

    // a sensível registra também o permitido, com o nome da rota
    let allowed = event_fields(|| {
        assert!(authorize_sensitive(Decision::allow().with_reason("dono"), "p::ok", "orders.refund").is_ok());
    });
    assert_eq!(
        allowed,
        [
            "message=acesso permitido a uma ação sensível",
            "policy=p::ok",
            "action=orders.refund",
            "actor=",
            "decision=allow",
            "reason=dono"
        ]
    );
    let mut err = None;
    let denied = event_fields(|| err = authorize_sensitive(false, "p::no", "orders.refund").err());
    assert_eq!(
        denied,
        [
            "message=acesso negado pela policy",
            "policy=p::no",
            "action=orders.refund",
            "actor=",
            "decision=deny",
            "reason="
        ]
    );
    let err = err.expect("negado");
    assert_eq!((err.status(), err.code()), (axum::http::StatusCode::FORBIDDEN, "RORS-SEC-021"));

    // dentro de uma requisição, o ator é o `subject` da sessão (ADR 0385)
    let runtime = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
    let fields = event_fields(|| {
        runtime.block_on(rors_core::actor::in_request(Some("user:42".into()), async {
            assert!(authorize_sensitive(true, "p::ok", "orders.refund").is_ok());
            assert!(authorize(false, "p::no").is_err());
        }));
    });
    assert_eq!(fields.iter().filter(|f| *f == "actor=user:42").count(), 2, "{fields:?}");
}
