//! Documento OpenAPI 3.1 das actions de API (ADR 0075): o que o `#[action]` lê da assinatura
//! ([`Shape`]) e a montagem do `openapi.json` ([`openapi_json`]).

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;

use serde_json::{Map, Value, json};

use crate::{ContractDef, ContractError, TsType, schema};

/// Esquema de um tipo, se ele tiver um (`None` quando o tipo não implementa [`TsType`]).
pub type SchemaFn = fn() -> Option<Value>;

/// A expressão TypeScript de um tipo, se ele tiver uma (`TsType`), para o `api-client.ts`
/// (ADR 0196).
pub type TsFn = fn() -> Option<String>;

/// O que a assinatura de uma action diz sobre a API: corpo, query, caminho e resposta.
///
/// Montado pelo `#[action]`; cada campo é `None` quando a assinatura não tem o extrator.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// A primeira frase do `///` da action.
    pub summary: Option<&'static str>,
    /// `Json<T>` ou `Body<T>`.
    pub body: Option<SchemaFn>,
    /// `Query<T>`.
    pub query: Option<SchemaFn>,
    /// `Path<T>`.
    pub path: Option<SchemaFn>,
    /// `Filter<T>` (ADR 0180): cada campo de `T` vira um parâmetro `filter[campo][op]`.
    pub filter: Option<SchemaFn>,
    /// O status da resposta: `"200"` para `Json<T>`, `"2XX"` quando a action escolhe o status.
    pub status: &'static str,
    /// O corpo da resposta (`Json<T>`), se houver.
    pub response: Option<SchemaFn>,
    /// Se a action recebe `BearerToken` (ou `Option<BearerToken>`).
    pub bearer: bool,
    /// Se a action recebe `Session` ou `CsrfField` (ou `Option` deles): uma credencial por
    /// cookie, que o `RORS-SEC-001` não deixa sob uma isenção de CSRF.
    pub cookies: bool,
    /// Se a action recebe `Fields` (ADR 0168): o parâmetro `fields` na query.
    pub fields: bool,
    /// Se a action recebe `Sorting` (ADR 0179): o parâmetro `sort` na query.
    pub sort: bool,
    /// Se a action recebe `IdempotencyKey` (obrigatório) ou `Option<IdempotencyKey>` (ADR 0175):
    /// o cabeçalho `Idempotency-Key`.
    pub idempotency_key: Option<Requirement>,
    /// Se a resposta leva `PageLinks` (ADR 0187): o cabeçalho `Link` da paginação.
    pub links: bool,
    /// O tipo TypeScript do corpo da requisição, para o `api-client.ts` (ADR 0196).
    pub body_ts: Option<TsFn>,
    /// O tipo TypeScript da query (`Query<T>`).
    pub query_ts: Option<TsFn>,
    /// O tipo TypeScript do corpo da resposta.
    pub response_ts: Option<TsFn>,
}

/// Se um parâmetro é obrigatório.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// Sem ele, a action responde com erro.
    Required,
    /// Pode faltar.
    Optional,
}

impl Shape {
    /// Uma action sem nada que a API descreva (páginas, redirecionamentos).
    pub const EMPTY: Shape = Shape {
        summary: None,
        body: None,
        query: None,
        path: None,
        filter: None,
        status: "200",
        response: None,
        bearer: false,
        cookies: false,
        fields: false,
        sort: false,
        idempotency_key: None,
        links: false,
        body_ts: None,
        query_ts: None,
        response_ts: None,
    };
}

/// O parâmetro de um campo de `Filter<T>`: `price_gte` é `filter[price][gte]`, e `category`
/// (igualdade) é `filter[category]`. Os sufixos são os operadores do `rors-web`.
fn filter_param(field: &str) -> String {
    const OPS: [&str; 7] = ["ne", "gt", "gte", "lt", "lte", "contains", "in"];
    OPS.iter()
        .find_map(|op| {
            field.strip_suffix(&format!("_{op}")).filter(|f| !f.is_empty()).map(|f| format!("filter[{f}][{op}]"))
        })
        .unwrap_or_else(|| format!("filter[{field}]"))
}

/// Sonda usada pelo `#[action]`: `(&&Probe::<T>::NEW).schema_or_none()` dá o esquema de `T`
/// se `T: TsType` e `None` se não, sem erro de compilação (resolução de métodos por
/// auto-referência).
#[doc(hidden)]
pub struct Probe<T: ?Sized>(PhantomData<fn() -> PhantomData<T>>);

impl<T: ?Sized> std::fmt::Debug for Probe<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Probe")
    }
}

impl<T: ?Sized> Probe<T> {
    pub const NEW: Self = Probe(PhantomData);
}

#[doc(hidden)]
pub trait WithSchema {
    fn schema_or_none(&self) -> Option<Value>;
    fn ts_or_none(&self) -> Option<String>;
}

impl<T: TsType + ?Sized> WithSchema for &Probe<T> {
    fn schema_or_none(&self) -> Option<Value> {
        Some(T::json_schema())
    }

    fn ts_or_none(&self) -> Option<String> {
        Some(T::ts_type())
    }
}

#[doc(hidden)]
pub trait WithoutSchema {
    fn schema_or_none(&self) -> Option<Value>;
    fn ts_or_none(&self) -> Option<String>;
}

impl<T: ?Sized> WithoutSchema for Probe<T> {
    fn schema_or_none(&self) -> Option<Value> {
        None
    }

    fn ts_or_none(&self) -> Option<String> {
        None
    }
}

/// Uma operação do documento: a rota e a [`Shape`] da action.
#[derive(Debug, Clone, Copy)]
pub struct Operation<'a> {
    /// Nome da rota (`api.v1.products.index`), vira o `operationId`.
    pub name: &'a str,
    /// Método HTTP em maiúsculas.
    pub method: &'a str,
    /// Caminho no formato do Axum (`/api/v1/products/{id}`).
    pub path: &'a str,
    pub shape: &'a Shape,
    /// Num prefixo de `[[web.deprecations]]` (ADR 0164): `deprecated: true` no documento.
    pub deprecated: bool,
}

/// Nome do esquema do corpo de erro (`application/problem+json`) em `components.schemas`.
pub const PROBLEM: &str = "RorsProblem";

/// O documento OpenAPI 3.1 (`openapi.json`) das operações, com os contratos que elas usam.
///
/// `title` é o nome da aplicação; a versão do documento são as versões dos caminhos
/// (`/api/v1/…`), ou `1` sem nenhuma.
///
/// # Errors
///
/// `RORS-CONTRACT-001` se dois contratos tiverem o mesmo nome (ou um se chamar `RorsProblem`).
pub fn openapi_json(title: &str, ops: &[Operation<'_>], defs: &[ContractDef]) -> Result<String, ContractError> {
    let all = match schema::components(defs)? {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    if let Some(def) = defs.iter().find(|d| d.name == PROBLEM) {
        return Err(ContractError::DuplicateName {
            name: PROBLEM.to_owned(),
            paths: format!("`{}` e o corpo de erro do RoRs", def.rust_path),
        });
    }
    let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut bearer = false;
    for op in ops {
        bearer |= op.shape.bearer;
        let (path, names) = openapi_path(op.path);
        paths.entry(path).or_default().insert(op.method.to_ascii_lowercase(), operation(op, &names, &all));
    }
    let paths: Map<String, Value> = paths.into_iter().map(|(k, v)| (k, Value::Object(v))).collect();
    let paths = Value::Object(paths);

    let mut used = Map::new();
    let mut pending: Vec<String> = refs(&paths).into_iter().collect();
    while let Some(name) = pending.pop() {
        if used.contains_key(&name) {
            continue;
        }
        if let Some(schema) = all.get(&name) {
            pending.extend(refs(schema));
            used.insert(name, schema.clone());
        }
    }
    used.insert(PROBLEM.to_owned(), problem());

    let mut components = json!({ "schemas": used });
    if bearer && let Some(object) = components.as_object_mut() {
        object.insert(
            "securitySchemes".to_owned(),
            json!({ "bearerAuth": { "type": "http", "scheme": "bearer", "description": "Token de API pessoal (`rors_pat_…`)" } }),
        );
    }
    let doc = json!({
        "openapi": "3.1.0",
        "info": { "title": title, "version": version(ops) },
        "paths": paths,
        "components": components,
    });
    let mut out = serde_json::to_string_pretty(&doc).unwrap_or_default();
    out.push('\n');
    Ok(out)
}

/// As versões dos caminhos (`/api/v1/…` dá `v1`), separadas por vírgula.
fn version(ops: &[Operation<'_>]) -> String {
    let found: BTreeSet<&str> = ops
        .iter()
        .filter_map(|op| op.path.strip_prefix("/api/")?.split('/').next())
        .filter(|seg| seg.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .collect();
    if found.is_empty() { "1".to_owned() } else { found.into_iter().collect::<Vec<_>>().join(", ") }
}

/// O caminho no formato do OpenAPI (`{*resto}` vira `{resto}`) e os nomes dos parâmetros.
fn openapi_path(path: &str) -> (String, Vec<String>) {
    let mut names = Vec::new();
    let segments: Vec<String> = path
        .split('/')
        .map(|seg| match seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(name) => {
                let name = name.trim_start_matches('*').to_owned();
                let out = format!("{{{name}}}");
                names.push(name);
                out
            }
            None => seg.to_owned(),
        })
        .collect();
    (segments.join("/"), names)
}

fn operation(op: &Operation<'_>, names: &[String], all: &Map<String, Value>) -> Value {
    let shape = op.shape;
    let mut out = Map::new();
    out.insert("operationId".to_owned(), op.name.into());
    if let Some(summary) = shape.summary {
        out.insert("summary".to_owned(), summary.into());
    }
    if op.deprecated {
        out.insert("deprecated".to_owned(), true.into());
    }
    let mut params = Vec::new();
    let path_schema = shape.path.and_then(|f| f());
    for (i, name) in names.iter().enumerate() {
        let schema = path_param(path_schema.as_ref(), names.len(), i, name, all);
        params.push(json!({ "name": name, "in": "path", "required": true, "schema": schema }));
    }
    if let Some(query) = shape.query.and_then(|f| f()) {
        let query = resolve(&query, all);
        let required: BTreeSet<&str> = query
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if let Some(props) = query.get("properties").and_then(Value::as_object) {
            for (name, schema) in props {
                // Na entrada, o serde aceita a falta de um campo `Option`: só é obrigatório o
                // que está em `required` e não aceita `null`.
                let needed = required.contains(name.as_str()) && !schema::accepts_null(schema);
                let param = json!({ "name": name, "in": "query", "required": needed, "schema": schema });
                params.push(with_field_metadata(param, schema));
            }
        }
    }
    if let Some(filter) = shape.filter.and_then(|f| f()) {
        let filter = resolve(&filter, all);
        if let Some(props) = filter.get("properties").and_then(Value::as_object) {
            for (name, schema) in props {
                let param = json!({ "name": filter_param(name), "in": "query", "required": false, "schema": schema });
                params.push(with_field_metadata(param, schema));
            }
        }
    }
    if shape.fields && !params.iter().any(|p| p["in"] == "query" && p["name"] == "fields") {
        params.push(json!({
            "name": "fields",
            "in": "query",
            "required": false,
            "style": "form",
            "explode": false,
            "schema": {
                "type": "array",
                "items": { "type": "string", "pattern": "^[A-Za-z0-9_]+$" },
                "minItems": 1,
                "maxItems": 64
            },
            "description": "Só estes campos na resposta, separados por vírgula (`?fields=id,name`), e `.` para os de um objeto aninhado (`author.name`, até 4 níveis); um campo que a resposta não tem é `400`."
        }));
    }
    if shape.sort && !params.iter().any(|p| p["in"] == "query" && p["name"] == "sort") {
        params.push(json!({
            "name": "sort",
            "in": "query",
            "required": false,
            "style": "form",
            "explode": false,
            "schema": {
                "type": "array",
                "items": { "type": "string", "pattern": "^-?[A-Za-z0-9_]+$" },
                "minItems": 1,
                "maxItems": 8
            },
            "description": "Ordenação, separada por vírgula, com `-` na frente para decrescente (`?sort=-created_at,name`); um campo que a action não aceita é `400`."
        }));
    }
    if let Some(requirement) = shape.idempotency_key {
        let required = requirement == Requirement::Required;
        let description = if required {
            "Um UUID novo por operação; repita a mesma chave só ao repetir a mesma requisição. Sem ela, `428` (`RORS-WEB-008`)."
        } else {
            "Um UUID novo por operação; repita a mesma chave só ao repetir a mesma requisição."
        };
        params.push(json!({
            "name": "Idempotency-Key",
            "in": "header",
            "required": required,
            "schema": { "type": "string", "minLength": 16, "maxLength": 255, "pattern": "^[\\x21-\\x7E]+$" },
            "description": description
        }));
    }
    if !params.is_empty() {
        out.insert("parameters".to_owned(), Value::Array(params));
    }
    if let Some(body) = shape.body {
        let schema = body().unwrap_or_else(|| json!({}));
        out.insert(
            "requestBody".to_owned(),
            json!({ "required": true, "content": { "application/json": { "schema": schema } } }),
        );
    }
    let mut ok = json!({ "description": "Sucesso" });
    if let (Some(schema), Some(object)) = (shape.response.and_then(|f| f()), ok.as_object_mut()) {
        object.insert("content".to_owned(), json!({ "application/json": { "schema": schema } }));
    }
    if let (true, Some(object)) = (shape.links, ok.as_object_mut()) {
        object.insert(
            "headers".to_owned(),
            json!({
                "Link": {
                    "description": "Os endereços das páginas vizinhas (RFC 8288): `rel=\"next\"` na paginação por cursor, com `first` fora da primeira página; `first`, `prev`, `next` e `last` na paginação por página. Ausente quando não há vizinha.",
                    "schema": { "type": "string" }
                }
            }),
        );
    }
    out.insert(
        "responses".to_owned(),
        json!({
            shape.status: ok,
            "default": {
                "description": "Erro (RFC 9457)",
                "content": { "application/problem+json": { "schema": schema::reference(PROBLEM) } }
            }
        }),
    );
    if shape.bearer {
        // `{}`: a action também aceita a sessão do navegador.
        out.insert("security".to_owned(), json!([{ "bearerAuth": [] }, {}]));
    }
    Value::Object(out)
}

/// O esquema do parâmetro `name` (posição `i` de `n`) a partir do tipo de `Path<T>`: o próprio
/// tipo com um parâmetro, a posição numa tupla ou o campo de um struct; texto se não der.
fn path_param(schema: Option<&Value>, n: usize, i: usize, name: &str, all: &Map<String, Value>) -> Value {
    let text = json!({ "type": "string" });
    let Some(schema) = schema else { return text };
    let resolved = resolve(schema, all);
    if let Some(items) = resolved.get("prefixItems").and_then(Value::as_array) {
        return items.get(i).cloned().unwrap_or(text);
    }
    if let Some(prop) = resolved.get("properties").and_then(|p| p.get(name)) {
        return prop.clone();
    }
    if n == 1 { schema.clone() } else { text }
}

/// O esquema apontado por um `$ref` local, ou o próprio esquema.
fn resolve<'a>(schema: &'a Value, all: &'a Map<String, Value>) -> &'a Value {
    schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix("#/components/schemas/"))
        .and_then(|name| all.get(name))
        .unwrap_or(schema)
}

/// Os nomes referidos por `$ref` em qualquer ponto do valor.
fn refs(value: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(map) => {
                if let Some(name) =
                    map.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/components/schemas/"))
                {
                    out.insert(name.to_owned());
                }
                stack.extend(map.values());
            }
            Value::Array(items) => stack.extend(items),
            _ => {}
        }
    }
    out
}

/// O corpo `application/problem+json` do RoRs (`rors::Problem`).
fn problem() -> Value {
    json!({
        "type": "object",
        "description": "Erro no formato RFC 9457, com o código estável do RoRs",
        "properties": {
            "type": { "type": "string" },
            "title": { "type": "string" },
            "status": { "type": "integer", "format": "int32", "minimum": 0 },
            "detail": { "type": "string" },
            "code": { "type": "string", "description": "Código estável `RORS-<ÁREA>-<NNN>` ou da aplicação" },
            "errors": {
                "type": "object",
                "description": "Mensagens por campo (validação, `422`)",
                "additionalProperties": { "type": "array", "items": { "type": "string" } }
            }
        },
        "required": ["type", "title", "status", "detail", "code"]
    })
}

/// O parâmetro com a `description` do campo e, se o campo é `deprecated` (ADR 0336), o
/// `deprecated: true` do próprio parâmetro, que é onde as ferramentas do OpenAPI o leem
/// (ADR 0337).
fn with_field_metadata(mut param: Value, schema: &Value) -> Value {
    if let Some(object) = param.as_object_mut() {
        if let Some(text) = schema.get("description") {
            object.insert("description".to_owned(), text.clone());
        }
        if schema.get("deprecated") == Some(&Value::Bool(true)) {
            object.insert("deprecated".to_owned(), Value::Bool(true));
        }
    }
    param
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoContract;

    fn product() -> Value {
        json!({ "type": "object", "properties": { "id": { "type": "integer", "format": "int64" }, "tag": schema::reference("Tag") }, "required": ["id"] })
    }
    fn tag() -> Value {
        json!({ "type": "string", "enum": ["a"] })
    }
    fn page_unused() -> Value {
        json!({ "type": "object" })
    }
    fn params() -> Value {
        json!({ "type": "object", "properties": { "cursor": { "type": ["string", "null"], "description": "De onde seguir" }, "limit": { "type": "integer" } }, "required": ["limit"] })
    }

    const DEFS: [ContractDef; 4] = [
        ContractDef { name: "Product", rust_path: "a::Product", declaration: || String::new(), schema: product },
        ContractDef { name: "Tag", rust_path: "a::Tag", declaration: || String::new(), schema: tag },
        ContractDef { name: "Page", rust_path: "a::Page", declaration: || String::new(), schema: page_unused },
        ContractDef { name: "Params", rust_path: "a::Params", declaration: || String::new(), schema: params },
    ];

    fn doc(ops: &[Operation<'_>]) -> Value {
        serde_json::from_str(&openapi_json("loja", ops, &DEFS).expect("documento")).expect("JSON válido")
    }

    #[test]
    #[expect(clippy::needless_borrow, reason = "o `&&` escolhe a implementação com esquema")]
    fn the_probe_gives_the_schema_only_for_contract_types() {
        use super::{WithSchema as _, WithoutSchema as _};
        assert_eq!((&&Probe::<u8>::NEW).schema_or_none(), Some(u8::json_schema()));
        assert_eq!((&&Probe::<NoContract>::NEW).schema_or_none(), None);
    }

    #[test]
    fn filter_fields_become_bracketed_query_parameters() {
        assert_eq!(super::filter_param("price_gte"), "filter[price][gte]");
        assert_eq!(super::filter_param("price_gt"), "filter[price][gt]");
        assert_eq!(super::filter_param("name_contains"), "filter[name][contains]");
        assert_eq!(super::filter_param("category"), "filter[category]");
        assert_eq!(super::filter_param("id_in"), "filter[id][in]");
        assert_eq!(super::filter_param("_lt"), "filter[_lt]", "sem campo antes do sufixo");
        let shape = Shape {
            filter: Some(|| {
                Some(json!({ "type": "object", "properties": {
                    "category": { "type": ["string", "null"] },
                    "price_gte": { "type": ["integer", "null"], "description": "Preço mínimo" }
                } }))
            }),
            ..Shape::EMPTY
        };
        let doc = doc(&[Operation { name: "p.index", method: "GET", path: "/p", shape: &shape, deprecated: false }]);
        let params = &doc["paths"]["/p"]["get"]["parameters"];
        assert_eq!(params[0]["name"], "filter[category]");
        assert_eq!(params[1]["name"], "filter[price][gte]");
        assert_eq!((&params[1]["required"], &params[1]["description"]), (&json!(false), &json!("Preço mínimo")));
    }

    /// ADR 0337: um campo `deprecated` da query ou do filtro vira um parâmetro `deprecated`;
    /// os outros, não.
    #[test]
    fn deprecated_query_and_filter_fields_become_deprecated_parameters() {
        let shape = Shape {
            query: Some(|| {
                Some(json!({ "type": "object", "properties": {
                    "page": { "type": ["integer", "null"], "deprecated": true, "description": "Use `cursor`." },
                    "cursor": { "type": ["string", "null"] }
                } }))
            }),
            filter: Some(|| {
                Some(json!({ "type": "object", "properties": {
                    "name_contains": { "type": ["string", "null"], "deprecated": true },
                    "category": { "type": ["string", "null"] }
                } }))
            }),
            ..Shape::EMPTY
        };
        let doc = doc(&[Operation { name: "p.index", method: "GET", path: "/p", shape: &shape, deprecated: false }]);
        let params = doc["paths"]["/p"]["get"]["parameters"].as_array().unwrap();
        let by_name = |n: &str| params.iter().find(|p| p["name"] == n).unwrap();
        assert_eq!(by_name("page")["deprecated"], json!(true), "{params:?}");
        assert_eq!(by_name("page")["description"], "Use `cursor`.");
        assert_eq!(by_name("filter[name][contains]")["deprecated"], json!(true), "{params:?}");
        assert!(by_name("cursor").get("deprecated").is_none(), "{params:?}");
        assert!(by_name("filter[category]").get("deprecated").is_none(), "{params:?}");
    }

    #[test]
    fn an_operation_has_parameters_body_responses_and_only_the_schemas_it_uses() {
        let shape = Shape {
            summary: Some("Atualiza um produto."),
            body: Some(|| Some(schema::reference("Product"))),
            query: Some(|| Some(schema::reference("Params"))),
            path: Some(|| Some(json!({ "type": "integer", "format": "int64" }))),
            filter: None,
            status: "200",
            response: Some(|| Some(schema::reference("Product"))),
            bearer: true,
            cookies: false,
            fields: true,
            sort: true,
            idempotency_key: Some(Requirement::Required),
            links: true,
            ..Shape::EMPTY
        };
        let doc = doc(&[Operation {
            name: "api.v1.products.update",
            method: "PATCH",
            path: "/api/v1/products/{id}",
            shape: &shape,
            deprecated: true,
        }]);
        assert_eq!(doc["openapi"], "3.1.0");
        assert_eq!(doc["info"], json!({ "title": "loja", "version": "v1" }));
        let op = &doc["paths"]["/api/v1/products/{id}"]["patch"];
        assert_eq!(op["operationId"], "api.v1.products.update");
        assert_eq!(op["deprecated"], true, "num prefixo de `[[web.deprecations]]`");
        assert_eq!(op["summary"], "Atualiza um produto.");
        assert_eq!(
            op["parameters"][0],
            json!({ "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "format": "int64" } })
        );
        assert_eq!(op["parameters"][1]["name"], "cursor");
        assert_eq!(op["parameters"][1]["required"], false);
        assert_eq!(op["parameters"][1]["description"], "De onde seguir");
        assert_eq!(op["parameters"][2]["required"], true);
        assert_eq!(op["parameters"][3]["name"], "fields", "a action recebe `Fields`");
        assert_eq!(op["parameters"][3]["explode"], false);
        assert_eq!(op["parameters"][4]["name"], "sort", "a action recebe `Sorting`");
        assert_eq!(op["parameters"][4]["schema"]["maxItems"], 8);
        assert_eq!(op["parameters"][5]["name"], "Idempotency-Key", "a action recebe `IdempotencyKey`");
        assert_eq!((&op["parameters"][5]["in"], &op["parameters"][5]["required"]), (&json!("header"), &json!(true)));
        assert_eq!(op["requestBody"]["content"]["application/json"]["schema"]["$ref"], "#/components/schemas/Product");
        assert_eq!(
            op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Product"
        );
        assert_eq!(
            op["responses"]["default"]["content"]["application/problem+json"]["schema"]["$ref"],
            "#/components/schemas/RorsProblem"
        );
        assert_eq!(op["responses"]["200"]["headers"]["Link"]["schema"], json!({ "type": "string" }));
        assert!(op["responses"]["default"].get("headers").is_none(), "o `Link` é só da resposta de sucesso");
        assert_eq!(op["security"], json!([{ "bearerAuth": [] }, {}]));
        assert_eq!(doc["components"]["securitySchemes"]["bearerAuth"]["scheme"], "bearer");
        let names: Vec<&String> = doc["components"]["schemas"].as_object().expect("schemas").keys().collect();
        assert_eq!(
            names,
            ["Product", "RorsProblem", "Tag"],
            "`Tag` vem pelo `Product`; `Page` não é usado e a query vira parâmetros"
        );
    }

    #[test]
    fn an_action_that_picks_its_status_and_has_no_body_is_2xx_without_content() {
        let shape = Shape { status: "2XX", ..Shape::EMPTY };
        let doc = doc(&[Operation {
            name: "x.delete",
            method: "DELETE",
            path: "/api/x/{*rest}",
            shape: &shape,
            deprecated: false,
        }]);
        let op = &doc["paths"]["/api/x/{rest}"]["delete"];
        assert_eq!(op["responses"]["2XX"], json!({ "description": "Sucesso" }), "sem `PageLinks`, sem `headers`");
        assert_eq!(op["parameters"][0]["schema"], json!({ "type": "string" }), "sem `Path<T>`, texto");
        assert!(op.get("security").is_none());
        assert!(op.get("deprecated").is_none(), "fora dos prefixos depreciados, o campo não aparece");
        assert!(doc["components"].get("securitySchemes").is_none());
        assert_eq!(doc["info"]["version"], "1");
    }

    #[test]
    fn path_parameters_come_from_tuples_and_structs() {
        let tuple = Shape { path: Some(|| Some(<(String, i64)>::json_schema())), ..Shape::EMPTY };
        let doc_ =
            doc(&[Operation { name: "t", method: "GET", path: "/api/{a}/{b}", shape: &tuple, deprecated: false }]);
        assert_eq!(doc_["paths"]["/api/{a}/{b}"]["get"]["parameters"][1]["schema"]["format"], "int64");
        let by_name = Shape { path: Some(|| Some(schema::reference("Product"))), ..Shape::EMPTY };
        let doc_ =
            doc(&[Operation { name: "s", method: "GET", path: "/api/{tag}/{id}", shape: &by_name, deprecated: false }]);
        assert_eq!(
            doc_["paths"]["/api/{tag}/{id}"]["get"]["parameters"][0]["schema"]["$ref"],
            "#/components/schemas/Tag"
        );
        assert_eq!(doc_["paths"]["/api/{tag}/{id}"]["get"]["parameters"][1]["schema"]["format"], "int64");
    }

    #[test]
    fn a_contract_named_like_the_error_body_is_rejected() {
        let defs =
            [ContractDef { name: PROBLEM, rust_path: "a::RorsProblem", declaration: || String::new(), schema: tag }];
        let err = openapi_json("x", &[], &defs).expect_err("nome reservado");
        assert!(err.to_string().contains("RORS-CONTRACT-001"), "{err}");
    }

    #[test]
    fn versions_of_the_paths_become_the_document_version() {
        let s = Shape::EMPTY;
        let ops = [
            Operation { name: "a", method: "GET", path: "/api/v2/a", shape: &s, deprecated: false },
            Operation { name: "b", method: "GET", path: "/api/v1/b", shape: &s, deprecated: false },
            Operation { name: "c", method: "GET", path: "/api/vx/c", shape: &s, deprecated: false },
        ];
        assert_eq!(version(&ops), "v1, v2");
    }
}
