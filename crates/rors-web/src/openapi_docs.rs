//! A página HTML do documento OpenAPI (ADR 0195): operações, parâmetros, respostas e
//! esquemas, montada no servidor a partir do mesmo `openapi.json`, sem JavaScript.
//!
//! O corpo é montado uma vez no boot; a cada requisição só entra o `<style>` com o nonce da
//! CSP. Todo texto do documento passa pelo [`escape`], também o `///` das actions e dos
//! contratos.

use std::fmt::Write as _;

use serde_json::{Map, Value};

use crate::html::escape;

/// Profundidade máxima ao descrever um tipo: o documento é do próprio app, mas um esquema
/// aninhado demais não pode estourar a pilha.
const MAX_DEPTH: usize = 8;

/// Os métodos na ordem em que aparecem em cada caminho.
const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:0 auto;max-width:72rem;padding:1rem 1.5rem;color:#1f2328}\
code{font:13px ui-monospace,monospace}h1 small{font-weight:400;color:#59636e}nav ul{columns:2;padding-left:1.2rem}\
article{border-top:1px solid #d1d9e0;padding:.5rem 0 1rem}table{border-collapse:collapse;width:100%;margin:.5rem 0}\
th,td{border:1px solid #d1d9e0;padding:.25rem .5rem;text-align:left;vertical-align:top}th{background:#f6f8fa}\
.m{display:inline-block;min-width:4.5rem;font:600 12px ui-monospace,monospace;text-transform:uppercase}\
.dep{color:#9a6700;font-weight:600}";

/// O corpo da página (de `<header>` a `</main>`), a partir do JSON do documento.
///
/// # Errors
///
/// O JSON não é um objeto (o documento gerado sempre é).
pub(crate) fn render_body(document: &str, json_path: &str) -> Result<String, String> {
    let doc: Value = serde_json::from_str(document).map_err(|e| format!("openapi.json inválido: {e}"))?;
    let doc = doc.as_object().ok_or("openapi.json não é um objeto")?;
    let empty = Map::new();
    let info = doc.get("info").and_then(Value::as_object).unwrap_or(&empty);
    let title = info.get("title").and_then(Value::as_str).unwrap_or("API");
    let version = info.get("version").and_then(Value::as_str).unwrap_or("");
    let paths = doc.get("paths").and_then(Value::as_object).unwrap_or(&empty);
    let schemas = doc.get("components").and_then(|c| c.get("schemas")).and_then(Value::as_object).unwrap_or(&empty);

    let mut out = String::with_capacity(16 * 1024);
    // escrever numa `String` não falha
    let _ = write!(
        out,
        "<header><h1>{} <small>{}</small></h1><p>OpenAPI 3.1 · <a href=\"{}\">{}</a></p></header><nav><ul>",
        escape(title),
        escape(version),
        escape(json_path),
        escape(json_path)
    );
    let operations = operations(paths);
    for (path, method, op) in &operations {
        let _ = write!(
            out,
            "<li><a href=\"#{}\"><span class=\"m\">{method}</span> <code>{}</code></a></li>",
            escape(&anchor(op, method, path)),
            escape(path)
        );
    }
    out.push_str("</ul></nav><main>");
    for (path, method, op) in &operations {
        operation(&mut out, path, method, op);
    }
    if !schemas.is_empty() {
        out.push_str("<section id=\"schemas\"><h2>Esquemas</h2>");
        for (name, schema) in schemas {
            schema_section(&mut out, name, schema);
        }
        out.push_str("</section>");
    }
    out.push_str("</main>");
    Ok(out)
}

/// A página inteira, com o `<style>` no nonce da CSP da requisição.
pub(crate) fn page(title: &str, body: &str, nonce: Option<&str>) -> String {
    let nonce_attr = nonce.map(|n| format!(" nonce=\"{}\"", escape(n))).unwrap_or_default();
    format!(
        "<!DOCTYPE html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width,initial-scale=1\"><title>{} · API</title><style{nonce_attr}>{STYLE}</style>\
         </head><body>{body}</body></html>",
        escape(title)
    )
}

/// `(caminho, método, operação)` na ordem dos caminhos e de [`METHODS`].
fn operations(paths: &Map<String, Value>) -> Vec<(&str, &'static str, &Map<String, Value>)> {
    let mut out = Vec::new();
    for (path, item) in paths {
        for method in METHODS {
            if let Some(op) = item.get(method).and_then(Value::as_object) {
                out.push((path.as_str(), method, op));
            }
        }
    }
    out
}

/// A âncora da operação: o `operationId` ou, sem ele, o método e o caminho.
fn anchor(op: &Map<String, Value>, method: &str, path: &str) -> String {
    match op.get("operationId").and_then(Value::as_str) {
        Some(id) => format!("op-{id}"),
        None => format!("op-{method}-{path}"),
    }
}

fn operation(out: &mut String, path: &str, method: &str, op: &Map<String, Value>) {
    let _ = write!(
        out,
        "<article id=\"{}\"><h2><span class=\"m\">{method}</span> <code>{}</code>",
        escape(&anchor(op, method, path)),
        escape(path)
    );
    if op.get("deprecated").and_then(Value::as_bool) == Some(true) {
        out.push_str(" <span class=\"dep\">depreciada</span>");
    }
    out.push_str("</h2>");
    if let Some(summary) = op.get("summary").and_then(Value::as_str) {
        let _ = write!(out, "<p>{}</p>", escape(summary));
    }
    if let Some(id) = op.get("operationId").and_then(Value::as_str) {
        let _ = write!(out, "<p><code>{}</code></p>", escape(id));
    }
    if let Some(params) = op.get("parameters").and_then(Value::as_array).filter(|p| !p.is_empty()) {
        out.push_str(
            "<h3>Parâmetros</h3><table><tr><th>Nome</th><th>Onde</th><th>Obrigatório</th><th>Tipo</th><th>Descrição</th></tr>",
        );
        for p in params {
            let text = |key: &str| p.get(key).and_then(Value::as_str).unwrap_or_default();
            let required = if p.get("required").and_then(Value::as_bool) == Some(true) { "sim" } else { "não" };
            let _ = write!(
                out,
                "<tr><td><code>{}</code>{}</td><td>{}</td><td>{required}</td><td>{}</td><td>{}</td></tr>",
                escape(text("name")),
                deprecated_mark(p),
                escape(text("in")),
                type_of(p.get("schema"), 0),
                escape(text("description"))
            );
        }
        out.push_str("</table>");
    }
    if let Some(content) = op.get("requestBody").and_then(|b| b.get("content")).and_then(Value::as_object) {
        out.push_str("<h3>Corpo</h3><table><tr><th>Tipo de conteúdo</th><th>Esquema</th></tr>");
        for (media, body) in content {
            let _ = write!(
                out,
                "<tr><td><code>{}</code></td><td>{}</td></tr>",
                escape(media),
                type_of(body.get("schema"), 0)
            );
        }
        out.push_str("</table>");
    }
    if let Some(responses) = op.get("responses").and_then(Value::as_object) {
        out.push_str("<h3>Respostas</h3><table><tr><th>Status</th><th>Esquema</th><th>Cabeçalhos</th></tr>");
        for (status, res) in responses {
            let schema = res
                .get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.values().next())
                .map(|media| type_of(media.get("schema"), 0))
                .unwrap_or_default();
            let headers = res
                .get("headers")
                .and_then(Value::as_object)
                .map(|h| h.keys().map(|k| format!("<code>{}</code>", escape(k))).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            let _ = write!(out, "<tr><td>{}</td><td>{schema}</td><td>{headers}</td></tr>", escape(status));
        }
        out.push_str("</table>");
    }
    out.push_str("</article>");
}

/// A marca de um parâmetro ou campo com `deprecated: true` (ADR 0337), ou nada.
fn deprecated_mark(item: &Value) -> &'static str {
    if item.get("deprecated").and_then(Value::as_bool) == Some(true) {
        " <span class=\"dep\">depreciado</span>"
    } else {
        ""
    }
}

fn schema_section(out: &mut String, name: &str, schema: &Value) {
    let _ = write!(out, "<h3 id=\"schema-{0}\"><code>{0}</code></h3>", escape(name));
    if let Some(text) = schema.get("description").and_then(Value::as_str) {
        let _ = write!(out, "<p>{}</p>", escape(text));
    }
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        let _ = write!(out, "<p>{}</p>", type_of(Some(schema), 0));
        return;
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    out.push_str("<table><tr><th>Campo</th><th>Tipo</th><th>Obrigatório</th><th>Descrição</th></tr>");
    for (field, prop) in properties {
        let mark = if required.contains(&field.as_str()) { "sim" } else { "não" };
        let text = prop.get("description").and_then(Value::as_str).unwrap_or_default();
        let _ = write!(
            out,
            "<tr><td><code>{}</code>{}</td><td>{}</td><td>{mark}</td><td>{}</td></tr>",
            escape(field),
            deprecated_mark(prop),
            type_of(Some(prop), 0),
            escape(text)
        );
    }
    out.push_str("</table>");
}

/// O tipo de um esquema, em HTML já escapado: `$ref` vira link para o esquema, listas ganham
/// `[]`, e `enum`, `oneOf` e `anyOf` listam as opções.
fn type_of(schema: Option<&Value>, depth: usize) -> String {
    let Some(schema) = schema else { return String::new() };
    if depth > MAX_DEPTH {
        return "…".to_owned();
    }
    if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
        let name = target.rsplit('/').next().unwrap_or(target);
        return format!("<a href=\"#schema-{0}\"><code>{0}</code></a>", escape(name));
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        let list: Vec<String> = values.iter().map(|v| format!("<code>{}</code>", escape(&v.to_string()))).collect();
        return list.join(" | ");
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(options) = schema.get(key).and_then(Value::as_array) {
            return options.iter().map(|o| type_of(Some(o), depth + 1)).collect::<Vec<_>>().join(" | ");
        }
    }
    let types: Vec<String> = match schema.get("type") {
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let rendered: Vec<String> = types
        .iter()
        .map(|t| match t.as_str() {
            "array" => format!("{}[]", type_of(schema.get("items"), depth + 1)),
            other => {
                let format = schema.get("format").and_then(Value::as_str);
                match format {
                    Some(f) if other != "null" => format!("{} ({})", escape(other), escape(f)),
                    _ => escape(other),
                }
            }
        })
        .collect();
    if rendered.is_empty() { "qualquer".to_owned() } else { rendered.join(" | ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_parameters_responses_and_schemas_are_listed_and_escaped() {
        let doc = serde_json::json!({
            "openapi": "3.1.0",
            "info": { "title": "loja <b>", "version": "v1" },
            "paths": { "/api/v1/notes": {
                "get": {
                    "operationId": "api.v1.notes.index",
                    "summary": "Lista as <script>notas</script>.",
                    "deprecated": true,
                    "parameters": [{ "name": "sort", "in": "query", "required": false,
                        "schema": { "type": ["string", "null"] }, "description": "A ordem." },
                        { "name": "page", "in": "query", "required": false, "deprecated": true,
                        "schema": { "type": ["integer", "null"], "deprecated": true } }],
                    "responses": { "200": {
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/Note" } } } },
                        "headers": { "Link": { "schema": { "type": "string" } } }
                    } }
                },
                "post": { "requestBody": { "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Note" } } } } }
            } },
            "components": { "schemas": { "Note": {
                "type": "object", "description": "Uma nota.", "required": ["id"],
                "properties": { "id": { "type": "integer", "format": "int64" }, "color": { "enum": ["yellow", "blue"] },
                    "title": { "type": "string", "deprecated": true } }
            } } }
        });
        let body = render_body(&doc.to_string(), "/api/openapi.json").unwrap();
        assert!(body.contains("loja &lt;b&gt;"), "{body}");
        assert!(body.contains("Lista as &lt;script&gt;notas&lt;/script&gt;."), "{body}");
        assert!(!body.contains("<script"), "nada do documento vira HTML: {body}");
        assert!(body.contains("<a href=\"#op-api.v1.notes.index\"><span class=\"m\">get</span>"), "{body}");
        assert!(body.contains("<span class=\"dep\">depreciada</span>"), "{body}");
        assert!(
            body.contains(
                "<td><code>sort</code></td><td>query</td><td>não</td><td>string | null</td><td>A ordem.</td>"
            ),
            "{body}"
        );
        assert!(body.contains("<a href=\"#schema-Note\"><code>Note</code></a>[]"), "{body}");
        assert!(body.contains("<code>Link</code>"), "{body}");
        assert!(body.contains("<h3>Corpo</h3>"), "{body}");
        assert!(body.contains("<h3 id=\"schema-Note\"><code>Note</code></h3><p>Uma nota.</p>"), "{body}");
        assert!(body.contains("<td><code>id</code></td><td>integer (int64)</td><td>sim</td>"), "{body}");
        // ADR 0337: o parâmetro e o campo depreciados levam a marca; os outros, não.
        assert!(
            body.contains("<td><code>page</code> <span class=\"dep\">depreciado</span></td><td>query</td>"),
            "{body}"
        );
        assert!(
            body.contains("<td><code>title</code> <span class=\"dep\">depreciado</span></td><td>string</td>"),
            "{body}"
        );
        assert_eq!(body.matches("depreciado</span>").count(), 2, "{body}");
        assert!(body.contains("<code>&quot;yellow&quot;</code> | <code>&quot;blue&quot;</code>"), "{body}");
        assert!(body.contains("<a href=\"/api/openapi.json\">"), "{body}");
    }

    #[test]
    fn deep_schemas_stop_at_the_depth_limit_and_bad_json_is_an_error() {
        let mut schema = serde_json::json!({ "type": "string" });
        for _ in 0..50 {
            schema = serde_json::json!({ "type": "array", "items": schema });
        }
        let rendered = type_of(Some(&schema), 0);
        assert!(rendered.contains('…') && rendered.len() < 200, "{rendered}");
        assert!(render_body("[1]", "/x").is_err());
        assert!(render_body("{", "/x").is_err());
    }

    #[test]
    fn the_page_puts_the_nonce_on_the_style() {
        let html = page("loja", "<main></main>", Some("abc"));
        assert!(html.starts_with("<!DOCTYPE html>") && html.contains("<style nonce=\"abc\">"), "{html}");
        assert!(page("loja", "", None).contains("<style>"));
    }
}
