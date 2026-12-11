//! `Load<R, P>` de ponta a ponta (ADR 0374): o registro do `{id}` da rota lido pelo escopo da
//! policy, com `404` igual para o que não existe e para o que a identidade não pode ver.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use hello::features::categories::{Category, categories};
use rors::axum::http::request::Parts;
use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

/// Quem lê, pelo cabeçalho fictício `X-Demo-Reader` (só para o teste).
#[derive(Debug, Clone)]
pub enum Reader {
    /// Vê só as categorias de topo.
    RootsOnly,
    /// Vê todas.
    Everything,
}

impl Authenticated for Reader {
    async fn authenticate(_ctx: &Ctx, parts: &mut Parts) -> Result<Option<Self>> {
        match parts.headers.get("x-demo-reader").map(|v| v.as_bytes()) {
            None => Ok(None),
            Some(b"raiz") => Ok(Some(Self::RootsOnly)),
            Some(b"tudo") => Ok(Some(Self::Everything)),
            Some(_) => Err(AppError::bad_request("`X-Demo-Reader` inválido.")),
        }
    }
}

/// Quem vê só o topo não vê as subcategorias.
#[derive(Debug)]
pub struct CategoryReading;

impl Policy<Category> for CategoryReading {
    type Subject = Reader;

    fn scope(reader: &Reader, query: QueryOf<Category>) -> QueryOf<Category> {
        match reader {
            Reader::RootsOnly => query.filter(categories::parent_id.is_null()),
            Reader::Everything => query,
        }
    }
}

#[action(GET "/load/categories/{id}", name = "load.category")]
pub async fn show(category: Load<Category, CategoryReading>) -> Json<Value> {
    Json(json!({ "name": category.name, "parent_id": category.into_inner().parent_id }))
}

/// Erro do programa: `Load` numa rota sem `{id}`.
#[action(GET "/load/sem-id/{slug}", name = "load.without_id")]
pub async fn without_id(category: Load<Category, CategoryReading>) -> Json<Value> {
    Json(json!({ "name": category.name }))
}

fn get(uri: &str, reader: Option<&str>) -> rors::axum::http::Request<rors::axum::body::Body> {
    let mut req = rors::axum::http::Request::builder().uri(uri);
    if let Some(reader) = reader {
        req = req.header("X-Demo-Reader", reader);
    }
    req.body(rors::axum::body::Body::empty()).expect("requisição")
}

#[tokio::test]
async fn load_reads_the_route_id_through_the_policy_scope() {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let created =
        |res: rors::testing::TestResponse| res.assert_status(StatusCode::CREATED).json::<Value>()["id"].clone();
    let root = created(app.post_json("/categories", &json!({ "name": "Esportes" })).await);
    let child = created(app.post_json("/categories", &json!({ "name": "Corrida", "parent_id": root })).await);

    // sem login: 401 antes de olhar o id, nem o que não existe responde 404
    for id in [root.to_string(), "999999".to_owned()] {
        let res = app.request(get(&format!("/load/categories/{id}"), None)).await;
        res.assert_status(StatusCode::UNAUTHORIZED);
    }

    // dentro do escopo
    let shown: Value =
        app.request(get(&format!("/load/categories/{root}"), Some("raiz"))).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, json!({ "name": "Esportes", "parent_id": null }));
    let shown: Value =
        app.request(get(&format!("/load/categories/{child}"), Some("tudo"))).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, json!({ "name": "Corrida", "parent_id": root }));

    // fora do escopo e inexistente: a mesma resposta, sem revelar que o id existe
    let hidden = app.request(get(&format!("/load/categories/{child}"), Some("raiz"))).await;
    let hidden = hidden.assert_status(StatusCode::NOT_FOUND);
    let missing = app.request(get("/load/categories/999999", Some("raiz"))).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(hidden.problem_code().as_deref(), Some("RORS-DB-012"));
    assert_eq!(missing.problem_code().as_deref(), Some("RORS-DB-012"));
    // o corpo inteiro, menos o que muda a cada requisição, é o mesmo (e os ids são outros)
    let body = |res: &rors::testing::TestResponse| {
        let mut body: Value = res.json();
        if let Some(fields) = body.as_object_mut() {
            fields.retain(|name, _| !matches!(name.as_str(), "instance" | "request_id" | "trace_id"));
        }
        body
    };
    assert_eq!(body(&hidden), body(&missing));

    // id que não é número: 404, como o `Path`
    let res = app.request(get("/load/categories/abc", Some("tudo"))).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-404"));
    // nem UTF-8 válido: vem do cliente, então também é `404`, e não `500`
    let res = app.request(get("/load/categories/%FF", Some("tudo"))).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-404"));

    // rota sem `{id}`: erro do programa
    let res = app.request(get("/load/sem-id/esportes", Some("tudo"))).await;
    let res = res.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-500"));
}
