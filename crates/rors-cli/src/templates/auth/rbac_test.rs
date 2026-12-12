//! Papéis e permissões (gerado por `rors generate rbac`).

use __CRATE__::features::accounts::{Perm, User, assign_role, create_role, permissions_of, revoke_role, set_role_permissions};
use rors::axum::http::StatusCode;
use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestClient};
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

#[tokio::test]
async fn an_account_has_the_permissions_of_its_roles() {
    let app = app().await;
    let db = app.ctx().db();
    let (ana, ana_user) = signed_in(&app, "ana@example.com").await;
    let (bia, bia_user) = signed_in(&app, "bia@example.com").await;

    let mut tx = db.begin().await.expect("transação");
    let admin = create_role("admin", &[Perm::RolesManage], &mut tx).await.expect("papel");
    tx.commit().await.expect("commit");
    assign_role(ana_user.id, admin.id, &db).await.expect("papel da Ana");

    assert!(permissions_of(ana_user.id, &db).await.expect("permissões").can(Perm::RolesManage));
    let none = permissions_of(bia_user.id, &db).await.expect("permissões");
    assert!(!none.can(Perm::RolesManage), "sem papel, nenhuma permissão");
    assert!(none.require(Perm::RolesManage).is_denied());

    let listed: Value = ana.get("/permissions").await.assert_status(StatusCode::OK).json();
    assert_eq!(listed, json!(["roles.manage"]));
    let listed: Value = bia.get("/permissions").await.assert_status(StatusCode::OK).json();
    assert_eq!(listed, json!([]));
    app.client().get("/permissions").await.assert_status(StatusCode::UNAUTHORIZED);

    // a mesma conta não recebe o mesmo papel duas vezes
    assert!(assign_role(ana_user.id, admin.id, &db).await.is_err());

    // trocar as permissões do papel vale para quem o tem, na próxima requisição
    let mut tx = db.begin().await.expect("transação");
    set_role_permissions(admin.id, &[], &mut tx).await.expect("papel sem permissões");
    tx.commit().await.expect("commit");
    let listed: Value = ana.get("/permissions").await.assert_status(StatusCode::OK).json();
    assert_eq!(listed, json!([]));
    let mut tx = db.begin().await.expect("transação");
    set_role_permissions(admin.id, &[Perm::RolesManage, Perm::RolesManage], &mut tx).await.expect("repetida conta uma vez");
    tx.commit().await.expect("commit");
    let listed: Value = ana.get("/permissions").await.assert_status(StatusCode::OK).json();
    assert_eq!(listed, json!(["roles.manage"]));

    // tirar o papel vale na próxima requisição: as permissões não ficam em cache na sessão
    assert!(revoke_role(ana_user.id, admin.id, &db).await.expect("revogação"));
    let listed: Value = ana.get("/permissions").await.assert_status(StatusCode::OK).json();
    assert_eq!(listed, json!([]));
    assert!(!permissions_of(ana_user.id, &db).await.expect("permissões").can(Perm::RolesManage));
    assert!(!revoke_role(ana_user.id, admin.id, &db).await.expect("revogação"), "a conta não tem mais o papel");
}
