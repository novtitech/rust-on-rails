//! Documento OpenAPI 3.1 das actions em `/api` (ADR 0075): o `#[action]` lê corpo, query,
//! caminho, token e resposta da assinatura, e o `rors contracts` grava o `openapi.json`.
#![expect(clippy::expect_used, reason = "asserções sobre o documento gerado")]

use rors::prelude::*;
use rors::record::Id;
use rors::testing::TestApp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Uma nota de exemplo.
#[derive(Debug, Serialize, Contract)]
pub struct Note {
    pub id: Id<Note>,
    /// O texto, sem formatação.
    pub text: String,
    pub color: Color,
}

#[derive(Debug, Serialize, Deserialize, Contract)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    Yellow,
    Blue,
}

#[derive(Debug, Deserialize, Contract)]
#[serde(deny_unknown_fields)]
pub struct NoteInput {
    pub text: String,
    pub color: Color,
}

/// Sem `Contract`: a query não aparece no documento, mas a action compila.
#[derive(Debug, Deserialize)]
pub struct Untyped {
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, Contract)]
#[serde(deny_unknown_fields)]
pub struct NotesQuery {
    /// De onde a página continua.
    pub cursor: Option<String>,
    pub limit: Option<u32>,
    /// A ordem pedida (ADR 0193).
    pub sort: Option<Sorting>,
    /// Um filtro declarado na própria query (ADR 0194).
    #[serde(rename = "filter[id][gte]")]
    pub min_id: Option<i64>,
}

/// Os filtros da lista (ADR 0180).
#[derive(Debug, Default, Deserialize, Contract)]
#[serde(deny_unknown_fields)]
pub struct NoteFilter {
    pub color: Option<Color>,
    /// Só as notas com este texto.
    pub text_contains: Option<String>,
}

fn note() -> Note {
    Note { id: Id::new(1), text: "comprar pão".into(), color: Color::Yellow }
}

/// Lista as notas.
#[action(GET "/api/v1/notes", name = "api.v1.notes.index", skip_authz = "exemplo sem dados")]
pub async fn list_notes(
    links: PageLinks,
    Query(_q): Query<NotesQuery>,
    Filter(_f): Filter<NoteFilter>,
) -> Result<(PageLinks, Json<Vec<Note>>)> {
    Ok((links.next(None), Json(vec![note()])))
}

/// Cria uma nota.
#[action(POST "/api/v1/notes", name = "api.v1.notes.create", skip_authz = "exemplo sem dados")]
pub async fn create_note(
    token: Option<BearerToken>,
    _key: Option<IdempotencyKey>,
    body: Body<NoteInput>,
) -> Result<(StatusCode, Json<Note>)> {
    let _ = (token, body);
    Ok((StatusCode::CREATED, Json(note())))
}

#[action(GET "/api/v1/notes/{id}", name = "api.v1.notes.show", skip_authz = "exemplo sem dados")]
pub async fn show_note(Path(_id): Path<Id<Note>>, Query(_u): Query<Untyped>, fields: Fields) -> Result<Sparse<Note>> {
    Ok(fields.select(note()))
}

/// Sem `Contract` no corpo: o cliente ainda recebe o argumento, como `unknown` (ADR 0196).
#[action(PUT "/api/v1/notes/{id}", name = "api.v1.notes.replace", skip_authz = "exemplo sem dados")]
pub async fn replace_note(Path(_id): Path<Id<Note>>, Json(_body): Json<Untyped>) -> Result<NoContent> {
    Ok(NoContent)
}

#[action(DELETE "/api/v1/notes/{id}", name = "api.v1.notes.delete", skip_authz = "exemplo sem dados")]
pub async fn delete_note(Path(_id): Path<Id<Note>>) -> Result<NoContent> {
    Ok(NoContent)
}

fn document() -> Value {
    let app = TestApp::new(hello::app());
    let files = app.app().typescript().expect("arquivos gerados");
    let names: Vec<&str> = files.iter().map(|f| f.name).collect();
    assert_eq!(names, ["contracts.ts", "routes.ts", "i18n.ts", "openapi.json", "api-client.ts"]);
    let text = &files.iter().find(|f| f.name == "openapi.json").expect("openapi.json").content;
    serde_json::from_str(text).expect("JSON válido")
}

/// O `api-client.ts` gerado (ADR 0196).
fn api_client() -> String {
    let app = TestApp::new(hello::app());
    let files = app.app().typescript().expect("arquivos gerados");
    files.into_iter().find(|f| f.name == "api-client.ts").expect("api-client.ts").content
}

#[tokio::test]
async fn the_api_client_has_one_typed_function_per_api_action() {
    let ts = api_client();
    assert!(ts.contains("from \"./contracts\";"), "importa os contratos: {ts}");
    for expected in [
        // a query tipada, com `sort` e o filtro declarado (ADR 0193 e 0194), e a lista na resposta
        "index: (query?: NotesQuery, options?: ApiOptions): Promise<Note[]> => request<Note[]>(\"get\", `/api/v1/notes`, query, undefined, options),",
        // o corpo do `Body<NoteInput>` e o `Created`/`(StatusCode, Json<Note>)` na resposta
        "create: (body: NoteInput, options?: ApiOptions): Promise<Note> => request<Note>(\"post\", `/api/v1/notes`, undefined, body, options),",
        // o parâmetro do caminho; a query sem `Contract` é um objeto qualquer
        "show: (params: { \"id\": string | number }, query?: Record<string, string | number | boolean | null | undefined>, options?: ApiOptions): Promise<Note>",
        // o corpo sem `Contract` continua um argumento
        "replace: (params: { \"id\": string | number }, body: unknown, options?: ApiOptions): Promise<void>",
        // sem corpo na resposta (`NoContent`)
        "delete: (params: { \"id\": string | number }, options?: ApiOptions): Promise<void>",
        "export class ApiError extends Error",
        "headers[\"Authorization\"] = `Bearer ${options.token}`;",
    ] {
        assert!(ts.contains(expected), "falta {expected}:\n{ts}");
    }
    assert!(!ts.contains("categories"), "só as actions em `/api`: {ts}");
}

#[tokio::test]
async fn only_the_api_actions_become_operations() {
    let doc = document();
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"], json!({ "title": "hello", "version": "v1" }));
    let paths: Vec<&String> = doc["paths"].as_object().expect("paths").keys().collect();
    assert_eq!(paths, ["/api/v1/notes", "/api/v1/notes/{id}"], "`/products` e as páginas ficam de fora");
}

#[tokio::test]
async fn the_list_has_query_parameters_and_a_list_of_notes() {
    let doc = document();
    let op = &doc["paths"]["/api/v1/notes"]["get"];
    assert_eq!(op["operationId"], "api.v1.notes.index");
    assert_eq!(op["summary"], "Lista as notas.");
    let names: Vec<&str> =
        op["parameters"].as_array().expect("parâmetros").iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(
        names,
        ["cursor", "filter[id][gte]", "limit", "sort", "filter[color]", "filter[text][contains]"],
        "`Filter<NoteFilter>` vira `filter[..]` (ADR 0180)"
    );
    assert_eq!(
        op["parameters"][0],
        json!({ "name": "cursor", "in": "query", "required": false, "schema": { "type": ["string", "null"], "description": "De onde a página continua." }, "description": "De onde a página continua." })
    );
    assert_eq!(
        op["parameters"][2],
        json!({ "name": "limit", "in": "query", "required": false, "schema": { "type": ["integer", "null"], "format": "int64", "minimum": 0 } })
    );
    // `Sorting` como campo da query é um texto opcional no contrato (ADR 0193).
    assert_eq!(op["parameters"][3]["required"], false);
    assert_eq!(op["parameters"][3]["schema"]["type"], json!(["string", "null"]));
    assert_eq!(op["parameters"][3]["description"], "A ordem pedida (ADR 0193).");
    // um campo com `#[serde(rename = "filter[..]")]` sai com o nome da query (ADR 0194)
    assert_eq!(op["parameters"][1]["description"], "Um filtro declarado na própria query (ADR 0194).");
    assert_eq!(op["parameters"][1]["schema"]["type"], json!(["integer", "null"]));
    assert_eq!(op["parameters"][5]["description"], "Só as notas com este texto.");
    assert_eq!(op["parameters"][5]["required"], false);
    let page = &op["responses"]["200"]["content"]["application/json"]["schema"];
    assert_eq!(*page, json!({ "type": "array", "items": { "$ref": "#/components/schemas/Note" } }));
    // `(PageLinks, Json<T>)` é `200`, não `2XX`, e documenta o `Link` (ADR 0187).
    assert_eq!(op["responses"]["200"]["headers"]["Link"]["schema"], json!({ "type": "string" }));
    assert_eq!(
        op["responses"]["default"]["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/RorsProblem"
    );
}

#[tokio::test]
async fn the_create_takes_a_body_and_a_token_and_picks_its_status() {
    let doc = document();
    let op = &doc["paths"]["/api/v1/notes"]["post"];
    assert_eq!(
        op["requestBody"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/NoteInput" })
    );
    assert_eq!(op["requestBody"]["required"], true);
    assert_eq!(
        op["responses"]["2XX"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/Note" })
    );
    assert_eq!(op["security"], json!([{ "bearerAuth": [] }, {}]), "token ou sessão");
    let key = &op["parameters"][0];
    assert_eq!(key["name"], "Idempotency-Key", "`Option<IdempotencyKey>` vira o cabeçalho (ADR 0175)");
    assert_eq!((&key["in"], &key["required"]), (&json!("header"), &json!(false)));
    assert_eq!(key["schema"]["minLength"], 16);
    assert_eq!(
        doc["components"]["securitySchemes"]["bearerAuth"],
        json!({ "type": "http", "scheme": "bearer", "description": "Token de API pessoal (`rors_pat_…`)" })
    );
}

#[tokio::test]
async fn path_ids_are_integers_and_untyped_queries_are_left_out() {
    let doc = document();
    let show = &doc["paths"]["/api/v1/notes/{id}"]["get"];
    assert_eq!(
        show["parameters"][0],
        json!({ "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "format": "int64" } })
    );
    let names: Vec<&str> =
        show["parameters"].as_array().expect("lista").iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(names, ["id", "fields"], "`Fields` vira o parâmetro `fields` (ADR 0168)");
    assert_eq!(
        show["responses"]["200"]["content"]["application/json"]["schema"]["$ref"], "#/components/schemas/Note",
        "`Sparse<Note>` documenta a `Note` inteira"
    );
    assert!(show.get("summary").is_none(), "sem `///`, sem resumo");
    let delete = &doc["paths"]["/api/v1/notes/{id}"]["delete"];
    assert_eq!(delete["responses"]["204"], json!({ "description": "Sucesso" }), "`NoContent` é `204` (ADR 0170)");
}

#[tokio::test]
async fn components_hold_only_the_schemas_the_operations_use() {
    let doc = document();
    let names: Vec<&String> = doc["components"]["schemas"].as_object().expect("schemas").keys().collect();
    assert_eq!(
        names,
        ["Color", "Note", "NoteInput", "RorsProblem"],
        "a query vira parâmetros; `HomeProps` não é da API"
    );
    assert_eq!(doc["components"]["schemas"]["Note"]["properties"]["text"]["description"], "O texto, sem formatação.");
}

#[tokio::test]
async fn the_api_actions_still_answer() {
    let app = TestApp::new(hello::app());
    let res = app.get("/api/v1/notes").await;
    assert_eq!(res.status, StatusCode::OK);
    let body: Value = res.json();
    assert_eq!(body[0]["color"], "yellow");
    let sparse: Value = app.get("/api/v1/notes/1?fields=text").await.json();
    assert_eq!(sparse, json!({ "text": "comprar pão" }));
}

#[tokio::test]
async fn the_document_is_served_at_web_openapi_path() {
    let app = TestApp::new(hello::app());
    let file = app.app().openapi().expect("documento").expect("há actions em /api");
    let res = app.get("/api/openapi.json").await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.header("content-type"), Some("application/json"));
    assert_eq!(res.text(), file, "o mesmo conteúdo do `openapi.json` do `rors contracts`");
    assert!(res.header("x-content-type-options").is_some(), "passa pela pilha padrão");

    let moved = TestApp::new(hello::app().set("web.openapi_path", "/docs/api.json"));
    assert_eq!(moved.get("/docs/api.json").await.status, StatusCode::OK);
    assert_eq!(moved.get("/api/openapi.json").await.status, StatusCode::NOT_FOUND);

    let off = TestApp::new(hello::app().set("web.openapi_path", ""));
    assert_eq!(off.get("/api/openapi.json").await.status, StatusCode::NOT_FOUND, "vazio desliga");
}

#[tokio::test]
async fn the_docs_page_shows_the_document_without_javascript() {
    let app = TestApp::new(hello::app());
    let res = app.get("/api/docs").await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.header("content-type"), Some("text/html; charset=utf-8"));
    let html = res.text();
    assert!(html.contains("<a href=\"/api/openapi.json\">"), "liga o JSON: {html}");
    assert!(html.contains("<code>/api/v1/notes</code>") && html.contains("Lista as notas."), "{html}");
    assert!(html.contains("<code>filter[id][gte]</code>"), "os parâmetros da query: {html}");
    assert!(html.contains("<h3 id=\"schema-Note\"><code>Note</code></h3>"), "os esquemas: {html}");
    assert!(!html.contains("<script"), "sem JavaScript");
    // o `<style>` leva o nonce da CSP da resposta, que continua sem `unsafe-inline`
    let csp = res.header("content-security-policy").expect("CSP").to_owned();
    let nonce = csp.split("'nonce-").nth(1).and_then(|r| r.split('\'').next()).expect("nonce na CSP");
    assert!(html.contains(&format!("<style nonce=\"{nonce}\">")), "{csp}");
    assert!(!csp.contains("unsafe-inline"), "{csp}");

    let moved = TestApp::new(hello::app().set("web.openapi_docs_path", "/docs"));
    assert_eq!(moved.get("/docs").await.status, StatusCode::OK);
    assert_eq!(moved.get("/api/docs").await.status, StatusCode::NOT_FOUND);
    let off = TestApp::new(hello::app().set("web.openapi_docs_path", ""));
    assert_eq!(off.get("/api/docs").await.status, StatusCode::NOT_FOUND, "vazio desliga");
    assert_eq!(off.get("/api/openapi.json").await.status, StatusCode::OK, "o JSON continua");
    let no_json = TestApp::new(hello::app().set("web.openapi_path", ""));
    assert_eq!(no_json.get("/api/docs").await.status, StatusCode::NOT_FOUND, "sem documento, sem página");
}

#[tokio::test]
async fn an_action_on_the_openapi_path_is_a_boot_error() {
    let err = hello::app().env("test").set("web.openapi_path", "/api/v1/notes").build().expect_err("conflito");
    assert!(err.to_string().contains("/api/v1/notes"), "{err}");
}

/// Fora de `development` e `test`, o `///` das actions e dos contratos só fica público com
/// `web.openapi_public`.
#[tokio::test]
async fn outside_local_environments_the_document_needs_openapi_public() {
    let vars = [
        ("RORS__DATABASE__URL", "sqlite::memory:"),
        ("RORS__MAILER__DELIVERY", "smtp"),
        ("RORS__MAILER__SMTP__HOST", "smtp.exemplo.invalid"),
    ];
    let staging = TestApp::in_env(hello::app().env_vars(vars), "staging");
    assert_eq!(staging.get("/api/openapi.json").await.status, StatusCode::NOT_FOUND);
    assert_eq!(staging.get("/api/docs").await.status, StatusCode::NOT_FOUND, "a página segue o documento");
    let public = TestApp::in_env(hello::app().env_vars(vars).set("web.openapi_public", true), "staging");
    assert_eq!(public.get("/api/openapi.json").await.status, StatusCode::OK);
    assert_eq!(public.get("/api/docs").await.status, StatusCode::OK);
}

#[tokio::test]
async fn operations_under_a_deprecated_prefix_are_marked_deprecated() {
    let mut rule = toml::Table::new();
    rule.insert("path".into(), "/api/v1".into());
    rule.insert("since".into(), "2026-12-01".into());
    let app = TestApp::new(hello::app().set("web.deprecations", vec![toml::Value::Table(rule)]));
    let doc: Value = app.get("/api/openapi.json").await.json();
    let paths = doc["paths"].as_object().expect("paths");
    let ops: Vec<&Value> = paths.values().flat_map(|p| p.as_object().expect("métodos").values()).collect();
    assert_eq!(ops.len(), 5);
    assert!(ops.iter().all(|op| op["deprecated"] == true), "ADR 0164: {ops:?}");
    // As rotas do prefixo também avisam nos cabeçalhos.
    assert!(app.get("/api/v1/notes").await.header("deprecation").is_some());
    // O `rors contracts` grava o mesmo documento.
    let file = app.app().openapi().expect("documento").expect("há actions em /api");
    assert!(file.contains("\"deprecated\": true"));
    // Sem regras, nenhuma operação é marcada.
    assert!(!document().to_string().contains("deprecated"));
}
