//! Organizações e o tenant pelo subdomínio (gerado por `rors generate tenant`).
//!
//! Nos testes, `app.url` é `http://localhost:3000` (`config/test.toml`): a organização `acme`
//! responde em `acme.localhost`.

use __CRATE__::features::accounts::{User, add_member, create_organization, remove_member};
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(__CRATE__::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}

const PASSWORD: &str = "cavalo correto bateria grampo";

/// Um cliente logado numa conta nova (fictícia) e a conta.
async fn signed_in<'a>(app: &'a TestApp, email: &str) -> (TestClient<'a>, User) {
    let client = app.client();
    let account = json!({ "email": email, "password": PASSWORD });
    client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED);
    let users = User::query().all(&app.ctx().db()).await.expect("contas");
    let user = users.into_iter().find(|u| u.email == email).expect("a conta criada");
    (client, user)
}

/// `GET /organization` no host dado.
async fn organization_on(client: &TestClient<'_>, host: &str) -> TestResponse {
    let req = Request::get("/organization").header(header::HOST, host).body(Body::empty()).expect("requisição");
    client.request(req).await
}

#[tokio::test]
async fn only_members_enter_the_organization_of_the_subdomain() {
    let app = app().await;
    let db = app.ctx().db();
    let (ana, ana_user) = signed_in(&app, "ana@example.com").await;
    let (bia, bia_user) = signed_in(&app, "bia@example.com").await;

    let mut tx = db.begin().await.expect("transação");
    let acme = create_organization("Acme", "acme", ana_user.id, &mut tx).await.expect("organização");
    tx.commit().await.expect("commit");

    let body: Value = organization_on(&ana, "acme.localhost:3000").await.assert_status(StatusCode::OK).json();
    assert_eq!(body["slug"], "acme");
    assert_eq!(body["name"], "Acme");

    // Quem não é membro e o subdomínio que não existe recebem a mesma resposta.
    let outsider = organization_on(&bia, "acme.localhost").await.assert_status(StatusCode::NOT_FOUND);
    let unknown = organization_on(&ana, "globex.localhost").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(outsider.text(), unknown.text());
    // Sem login, não há tenant: a action pede login.
    organization_on(&app.client(), "acme.localhost").await.assert_status(StatusCode::UNAUTHORIZED);
    // O domínio sem subdomínio não tem organização.
    organization_on(&ana, "localhost:3000").await.assert_status(StatusCode::NOT_FOUND);

    add_member(acme.id, bia_user.id, &db).await.expect("Bia entra");
    organization_on(&bia, "acme.localhost").await.assert_status(StatusCode::OK);
    assert!(add_member(acme.id, bia_user.id, &db).await.is_err(), "membro uma vez só");

    // Sair da organização vale na próxima requisição.
    assert!(remove_member(acme.id, bia_user.id, &db).await.expect("Bia sai"));
    organization_on(&bia, "acme.localhost").await.assert_status(StatusCode::NOT_FOUND);
    assert!(!remove_member(acme.id, bia_user.id, &db).await.expect("já saiu"));
}

#[tokio::test]
async fn the_slug_must_be_a_subdomain() {
    let app = app().await;
    let db = app.ctx().db();
    let (_ana, ana_user) = signed_in(&app, "ana@example.com").await;
    for slug in ["Acme", "acme corp", "-acme", "acme-", "", "a.b"] {
        let mut tx = db.begin().await.expect("transação");
        assert!(create_organization("Acme", slug, ana_user.id, &mut tx).await.is_err(), "{slug:?}");
    }
    let mut tx = db.begin().await.expect("transação");
    create_organization("Acme", "acme-2", ana_user.id, &mut tx).await.expect("slug válido");
    tx.commit().await.expect("commit");
    let mut tx = db.begin().await.expect("transação");
    assert!(create_organization("Outra", "acme-2", ana_user.id, &mut tx).await.is_err(), "slug repetido");
}
