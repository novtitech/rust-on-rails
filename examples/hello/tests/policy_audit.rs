//! A trilha de auditoria do `authorize!` (ADRs 0383 e 0385), com a sessão de verdade.
//!
//! Um arquivo e um teste só: o `tracing` guarda, por ponto de log, se algum subscriber se
//! interessa por ele. Outro teste da mesma binária, noutra thread e sem subscriber, passando
//! pelo mesmo `authorize!` antes, faria o subscriber desta thread perder o evento.
#![expect(clippy::expect_used, reason = "cookies e requisições montados no próprio teste")]

use hello::features::catalog::Product;
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::testing::TestApp;
use serde_json::json;

const SESSION: &str = "__Host-rors_session";
const SECRET: &str = "__Host-rors_csrf";
const XSRF: &str = "XSRF-TOKEN";

/// Cookies e token contra CSRF de uma sessão logada como `user`.
struct Login {
    session: String,
    secret: String,
    token: String,
}

async fn login(app: &TestApp, user: &str) -> Login {
    let req = Request::builder()
        .method("POST")
        .uri("/conta/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user": user }).to_string()))
        .expect("requisição");
    let res = app.request(req).await.assert_status(StatusCode::NO_CONTENT);
    Login {
        session: res.cookie(SESSION).expect("sessão"),
        secret: res.cookie(SECRET).expect("segredo do CSRF"),
        token: res.cookie(XSRF).expect("token contra CSRF"),
    }
}

async fn delete_as(app: &TestApp, login: &Login, id: u64) -> rors::testing::TestResponse {
    let req = Request::builder()
        .method("DELETE")
        .uri(format!("/products/{id}"))
        .header(header::COOKIE, format!("{SESSION}={}; {SECRET}={}", login.session, login.secret))
        .header("x-xsrf-token", &login.token)
        .body(Body::empty())
        .expect("requisição");
    app.request(req).await
}

/// Os eventos do alvo `rors.policy`, cada um como `campo=valor` separados por espaço.
#[derive(Clone, Default)]
struct PolicyEvents(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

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

// `products.delete` é `sensitive` (ADR 0383): a negação e o permitido levam o `subject` da
// sessão como ator (ADR 0385). `tokio::test` roda numa thread só: o subscriber vê as requisições.
#[tokio::test]
async fn the_audit_events_carry_the_session_subject_as_the_actor() {
    use tracing_subscriber::layer::SubscriberExt as _;

    let events = PolicyEvents::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(events.clone()));
    let app = TestApp::new(hello::app());
    let p: Product = app
        .post_json("/products", &json!({ "name": "Café", "price_cents": 1_000, "stock": 1 }))
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let ana = login(&app, "ana").await;
    delete_as(&app, &ana, p.id).await.assert_status(StatusCode::FORBIDDEN);
    let admin = login(&app, "admin").await;
    delete_as(&app, &admin, p.id).await.assert_status(StatusCode::NO_CONTENT);

    let policy = "policy=policy::delete(&subject) action=products.delete";
    assert_eq!(
        *events.0.lock().expect("eventos"),
        [
            format!(
                "message=acesso negado pela policy {policy} actor=ana decision=deny reason=only_admin_deletes_products"
            ),
            format!(
                "message=acesso permitido a uma ação sensível {policy} actor=admin decision=allow reason=only_admin_deletes_products"
            ),
        ]
    );
}
