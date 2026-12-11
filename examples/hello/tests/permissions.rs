//! `#[derive(Permission)]` e `Permissions` de ponta a ponta (ADR 0379): a permissão exigida
//! pela action, aplicada com `authorize!`.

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
