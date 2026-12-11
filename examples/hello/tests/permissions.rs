//! `#[derive(Permission)]` e `Permissions` de ponta a ponta (ADR 0379): a permissão exigida
//! pela action, aplicada com `authorize!`, e a auditoria da action `sensitive` (ADR 0383).
#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::sync::{Arc, Mutex};

use rors::axum::http::request::Parts;
use rors::prelude::*;
use rors::testing::TestApp;

/// As permissões do exemplo, com a chave gravada nos papéis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Permission)]
pub enum Perm {
    #[perm("orders.refund")]
    OrdersRefund,
    #[perm("products.create")]
    ProductsCreate,
}

/// Quem pede, com as chaves dos papéis no cabeçalho fictício `X-Demo-Perms` (só para o teste;
/// numa aplicação, vêm do banco).
#[derive(Debug, Clone)]
pub struct Staff {
    perms: Permissions<Perm>,
}

impl Authenticated for Staff {
    async fn authenticate(_ctx: &Ctx, parts: &mut Parts) -> Result<Option<Self>> {
        let Some(value) = parts.headers.get("x-demo-perms") else { return Ok(None) };
        let keys = value.to_str().map_err(|_| AppError::bad_request("`X-Demo-Perms` inválido."))?;
        Ok(Some(Self { perms: Permissions::from_keys(keys.split(',').map(str::trim)) }))
    }
}

#[action(POST "/permissions/refund", name = "permissions.refund")]
pub async fn refund(Current(staff): Current<Staff>) -> Result<StatusCode> {
    authorize!(staff.perms.require(Perm::OrdersRefund))?;
    Ok(StatusCode::NO_CONTENT)
}

/// A mesma decisão numa action sensível: o `authorize!` registra também o "permitido".
#[action(POST "/permissions/audited_refund", name = "permissions.audited_refund", sensitive)]
pub async fn audited_refund(Current(staff): Current<Staff>) -> Result<StatusCode> {
    authorize!(staff.perms.require(Perm::OrdersRefund))?;
    Ok(StatusCode::NO_CONTENT)
}

fn post_to(uri: &'static str, perms: &str) -> rors::axum::http::Request<rors::axum::body::Body> {
    rors::axum::http::Request::builder()
        .method("POST")
        .uri(uri)
        .header("X-Demo-Perms", perms)
        .header("Sec-Fetch-Site", "same-origin")
        .body(rors::axum::body::Body::empty())
        .expect("requisição")
}

/// Os eventos do alvo `rors.policy`, cada um como `campo=valor` separados por espaço.
#[derive(Clone, Default)]
struct PolicyEvents(Arc<Mutex<Vec<String>>>);

struct Fields(Vec<String>);
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}={value:?}", field.name()));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push(format!("{}={value}", field.name()));
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for PolicyEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "rors.policy" {
            let mut fields = Fields(Vec::new());
            event.record(&mut fields);
            self.0.lock().expect("eventos").push(fields.0.join(" "));
        }
    }
}

// `tokio::test` roda numa thread só: o subscriber da thread vê os eventos das requisições.
#[tokio::test]
async fn a_sensitive_action_audits_the_allow_and_a_plain_one_only_the_deny() {
    use tracing_subscriber::layer::SubscriberExt as _;

    let events = PolicyEvents::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(events.clone()));
    let app = TestApp::new(hello::app());

    app.request(post_to("/permissions/refund", "orders.refund")).await.assert_status(StatusCode::NO_CONTENT);
    assert!(events.0.lock().expect("eventos").is_empty(), "a action comum não registra o permitido");

    app.request(post_to("/permissions/audited_refund", "orders.refund")).await.assert_status(StatusCode::NO_CONTENT);
    app.request(post_to("/permissions/audited_refund", "products.create")).await.assert_status(StatusCode::FORBIDDEN);
    // o `Staff` vem de um cabeçalho, sem sessão: o ator fica vazio (ADR 0385)
    let policy = "policy=staff.perms.require(Perm::OrdersRefund) action=permissions.audited_refund actor=";
    assert_eq!(
        *events.0.lock().expect("eventos"),
        [
            format!("message=acesso permitido a uma ação sensível {policy} decision=allow reason=orders.refund"),
            format!("message=acesso negado pela policy {policy} decision=deny reason=orders.refund"),
        ]
    );
}

#[tokio::test]
async fn the_action_requires_the_permission_and_an_unknown_key_grants_nothing() {
    let app = TestApp::new(hello::app());
    let post = |perms: &str| {
        rors::axum::http::Request::builder()
            .method("POST")
            .uri("/permissions/refund")
            .header("X-Demo-Perms", perms)
            .header("Sec-Fetch-Site", "same-origin")
            .body(rors::axum::body::Body::empty())
            .expect("requisição")
    };

    app.request(post("products.create, orders.refund")).await.assert_status(StatusCode::NO_CONTENT);
    for perms in ["products.create", "orders.refund_all, orders", ""] {
        let res = app.request(post(perms)).await.assert_status(StatusCode::FORBIDDEN);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-021"), "{perms}");
        assert!(!res.text().contains("orders.refund"), "a resposta não diz qual permissão faltou");
    }
}
