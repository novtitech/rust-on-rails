//! Quebras de compatibilidade entre duas versões do `openapi.json` (ADR 0181).
//!
//! A conferência é conservadora: aponta o que pode quebrar um cliente que já funciona, sem
//! tentar provar que nada mais quebra.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

/// O que muda de forma incompatível de `old` para `new`, em pt-BR, uma quebra por item.
///
/// - uma operação (método e caminho) que sumiu;
/// - um parâmetro que sumiu ou passou a ser obrigatório;
/// - um corpo de requisição que passou a ser exigido;
/// - um status de sucesso que mudou;
/// - num esquema de `components`, uma propriedade que sumiu ou mudou de tipo e, nos esquemas
///   que chegam no corpo de uma requisição, uma propriedade que passou a ser obrigatória;
/// - num enum com dados (`oneOf` ou `anyOf`, ADR 0270), uma variante que sumiu, uma variante
///   nova num esquema que não chega no corpo de uma requisição e, dentro de cada variante que
///   continua, as mesmas quebras dos campos (ADR 0295).
pub fn breaking_changes(old: &Value, new: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let empty = Map::new();
    let paths = |doc: &Value| doc.get("paths").and_then(Value::as_object).cloned().unwrap_or_default();
    let (old_paths, new_paths) = (paths(old), paths(new));
    for (path, old_item) in &old_paths {
        for method in METHODS {
            let Some(old_op) = old_item.get(method) else { continue };
            let label = format!("`{} {path}`", method.to_uppercase());
            let Some(new_op) = new_paths.get(path).and_then(|item| item.get(method)) else {
                out.push(format!("{label} foi removida"));
                continue;
            };
            operation(&label, old_op, new_op, &mut out);
        }
    }
    let schemas = |doc: &Value| {
        doc.pointer("/components/schemas").and_then(Value::as_object).cloned().unwrap_or_else(|| empty.clone())
    };
    let (old_schemas, new_schemas) = (schemas(old), schemas(new));
    let inputs = request_schemas(new, &new_schemas);
    for (name, old_schema) in &old_schemas {
        if let Some(new_schema) = new_schemas.get(name) {
            schema(name, old_schema, new_schema, inputs.contains(name.as_str()), &mut out);
        }
    }
    out
}

fn operation(label: &str, old: &Value, new: &Value, out: &mut Vec<String>) {
    let params = |op: &Value| -> Vec<(String, String, bool)> {
        op.get("parameters")
            .and_then(Value::as_array)
            .map(|ps| {
                ps.iter()
                    .filter_map(|p| {
                        let name = p.get("name")?.as_str()?.to_owned();
                        let place = p.get("in")?.as_str()?.to_owned();
                        Some((name, place, p.get("required").and_then(Value::as_bool).unwrap_or(false)))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (old_params, new_params) = (params(old), params(new));
    for (name, place, _) in &old_params {
        if !new_params.iter().any(|(n, p, _)| n == name && p == place) {
            out.push(format!("{label}: o parâmetro `{name}` ({place}) foi removido"));
        }
    }
    for (name, place, required) in &new_params {
        let before = old_params.iter().find(|(n, p, _)| n == name && p == place);
        if *required && !before.is_some_and(|(_, _, r)| *r) {
            out.push(format!("{label}: o parâmetro `{name}` ({place}) passou a ser obrigatório"));
        }
    }
    let body_required = |op: &Value| op.pointer("/requestBody/required").and_then(Value::as_bool).unwrap_or(false);
    if body_required(new) && old.get("requestBody").is_none() {
        out.push(format!("{label}: passou a exigir um corpo"));
    }
    let success = |op: &Value| -> BTreeSet<String> {
        op.get("responses")
            .and_then(Value::as_object)
            .map(|r| r.keys().filter(|k| k.starts_with('2')).cloned().collect())
            .unwrap_or_default()
    };
    let (old_ok, new_ok) = (success(old), success(new));
    // Trocar `2XX` por um status dele (`200`) só estreita o que o cliente já aceitava (ADR 0187).
    let covered = new_ok.iter().all(|n| old_ok.iter().any(|o| o == n || o == "2XX"));
    if !old_ok.is_empty() && !(covered && !new_ok.is_empty()) {
        let list = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>().join(", ");
        out.push(format!("{label}: o status de sucesso mudou de {} para {}", list(&old_ok), list(&new_ok)));
    }
}

fn schema(name: &str, old: &Value, new: &Value, input: bool, out: &mut Vec<String>) {
    let props = |s: &Value| s.get("properties").and_then(Value::as_object).cloned().unwrap_or_default();
    let (old_props, new_props) = (props(old), props(new));
    for (prop, old_prop) in &old_props {
        match new_props.get(prop) {
            None => out.push(format!("`{name}`: o campo `{prop}` foi removido")),
            Some(new_prop) if kind(old_prop) != kind(new_prop) => {
                out.push(format!("`{name}`: o campo `{prop}` mudou de tipo"));
            }
            Some(_) => {}
        }
    }
    if input {
        let required = |s: &Value| -> BTreeSet<String> {
            s.get("required")
                .and_then(Value::as_array)
                .map(|r| r.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        for prop in required(new).difference(&required(old)) {
            out.push(format!("`{name}`: o campo `{prop}` passou a ser obrigatório na requisição"));
        }
    }
    let (old_variants, new_variants) = (variants(old), variants(new));
    for (key, old_variant) in &old_variants {
        match new_variants.iter().find(|(k, _)| k == key) {
            None => out.push(format!("`{name}`: a variante `{key}` foi removida")),
            Some((_, new_variant)) => schema(&format!("{name}::{key}"), old_variant, new_variant, input, out),
        }
    }
    // Numa resposta, um cliente que trata cada variante não conhece a nova; na requisição, o
    // servidor só passa a aceitar mais.
    if !input && !old_variants.is_empty() {
        for (key, _) in &new_variants {
            if !old_variants.iter().any(|(k, _)| k == key) {
                out.push(format!("`{name}`: a variante `{key}` foi adicionada"));
            }
        }
    }
}

/// As variantes de um enum com dados: a identidade de cada ramo do `oneOf` (ou do `anyOf`) e o
/// esquema dos dados dela. Um ramo sem identidade (um `untagged` sem etiqueta) fica de fora.
fn variants(schema: &Value) -> Vec<(String, &Value)> {
    let branches = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array);
    branches.into_iter().flatten().filter_map(variant).collect()
}

/// A identidade de um ramo, na ordem em que o `#[derive(Contract)]` os escreve:
/// - um texto (`"pix"`): o próprio `const`;
/// - com `tag` (dentro do objeto ou ao lado de `content`): o `const` da etiqueta, também no
///   primeiro objeto de um `allOf`;
/// - na forma padrão do serde (`{ "card": {..} }`): a única chave, com os dados dentro dela.
fn variant(branch: &Value) -> Option<(String, &Value)> {
    if let Some(value) = branch.get("const").and_then(Value::as_str) {
        return Some((value.to_owned(), branch));
    }
    let tag = |object: &Value| -> Option<String> {
        object.get("properties")?.as_object()?.values().find_map(|p| p.get("const")?.as_str().map(str::to_owned))
    };
    if let Some(value) = tag(branch) {
        return Some((value, branch));
    }
    if let Some(first) = branch.get("allOf").and_then(Value::as_array).and_then(|all| all.first()) {
        return tag(first).map(|value| (value, branch));
    }
    let props = branch.get("properties")?.as_object()?;
    match props.iter().next() {
        Some((key, data)) if props.len() == 1 => Some((key.clone(), data)),
        _ => None,
    }
}

/// O que identifica o tipo de uma propriedade: `type`, `$ref`, `format` e `enum`.
fn kind(schema: &Value) -> [Option<&Value>; 4] {
    ["type", "$ref", "format", "enum"].map(|k| schema.get(k))
}

/// Os esquemas que chegam no corpo de alguma requisição, direta ou indiretamente.
fn request_schemas<'a>(doc: &Value, schemas: &'a Map<String, Value>) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::new();
    let mut pending: Vec<&Value> = Vec::new();
    if let Some(paths) = doc.get("paths").and_then(Value::as_object) {
        for item in paths.values() {
            for method in METHODS {
                if let Some(body) = item.get(method).and_then(|op| op.get("requestBody")) {
                    pending.push(body);
                }
            }
        }
    }
    while let Some(value) = pending.pop() {
        let mut refs = Vec::new();
        collect_refs(value, &mut refs);
        for name in refs {
            if let Some((key, schema)) = schemas.get_key_value(name)
                && found.insert(key.as_str())
            {
                pending.push(schema);
            }
        }
    }
    found
}

fn collect_refs<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::Object(map) => {
            if let Some(name) =
                map.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/components/schemas/"))
            {
                out.push(name);
            }
            map.values().for_each(|v| collect_refs(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| collect_refs(v, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn doc() -> Value {
        json!({
            "paths": {
                "/api/v1/notes": {
                    "get": {
                        "parameters": [{ "name": "limit", "in": "query", "required": false }],
                        "responses": { "200": {} }
                    },
                    "post": {
                        "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/NoteInput" } } } },
                        "responses": { "2XX": {} }
                    }
                }
            },
            "components": { "schemas": {
                "Note": { "type": "object", "properties": { "id": { "type": "integer" }, "text": { "type": "string" } }, "required": ["id", "text"] },
                "NoteInput": { "type": "object", "properties": { "text": { "type": "string" }, "color": { "$ref": "#/components/schemas/Color" } }, "required": ["text"] },
                "Color": { "type": "object", "properties": { "name": { "type": "string" } } }
            } }
        })
    }

    #[test]
    fn compatible_changes_are_not_breaks() {
        let mut new = doc();
        // Uma operação nova, um parâmetro opcional novo e um campo novo obrigatório na resposta.
        new["paths"]["/api/v1/tags"] = json!({ "get": { "responses": { "200": {} } } });
        new["paths"]["/api/v1/notes"]["get"]["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "q", "in": "query", "required": false }));
        new["components"]["schemas"]["Note"]["properties"]["color"] = json!({ "type": "string" });
        new["components"]["schemas"]["Note"]["required"] = json!(["id", "text", "color"]);
        // Um campo e uma operação que passam a depreciados (ADRs 0164 e 0336): ainda existem.
        new["components"]["schemas"]["Note"]["properties"]["text"] = json!({ "type": "string", "deprecated": true });
        new["paths"]["/api/v1/notes"]["get"]["deprecated"] = json!(true);
        // `2XX` que passa a `201`: o cliente já aceitava qualquer `2XX` (ADR 0187).
        new["paths"]["/api/v1/notes"]["post"]["responses"] = json!({ "201": {} });
        assert_eq!(breaking_changes(&doc(), &new), Vec::<String>::new());
        let mut widened = doc();
        widened["paths"]["/api/v1/notes"]["get"]["responses"] = json!({ "2XX": {} });
        assert_eq!(
            breaking_changes(&doc(), &widened),
            ["`GET /api/v1/notes`: o status de sucesso mudou de 200 para 2XX"],
            "o contrário alarga: é quebra"
        );
    }

    #[test]
    fn removals_new_requirements_and_type_changes_are_breaks() {
        let mut new = doc();
        new["paths"]["/api/v1/notes"].as_object_mut().unwrap().remove("post");
        new["paths"]["/api/v1/notes"]["get"]["parameters"] =
            json!([{ "name": "limit", "in": "query", "required": true }]);
        new["paths"]["/api/v1/notes"]["get"]["responses"] = json!({ "206": {} });
        new["components"]["schemas"]["Note"]["properties"]["id"] = json!({ "type": "string" });
        new["components"]["schemas"]["Note"]["properties"].as_object_mut().unwrap().remove("text");
        let breaks = breaking_changes(&doc(), &new);
        assert_eq!(
            breaks,
            [
                "`GET /api/v1/notes`: o parâmetro `limit` (query) passou a ser obrigatório",
                "`GET /api/v1/notes`: o status de sucesso mudou de 200 para 206",
                "`POST /api/v1/notes` foi removida",
                "`Note`: o campo `id` mudou de tipo",
                "`Note`: o campo `text` foi removido",
            ]
        );
    }

    /// Um enum com dados de resposta (`Payment`) e um de requisição (`Shipping`), nas formas que o
    /// `#[derive(Contract)]` gera (ADR 0270).
    fn enum_doc() -> Value {
        let mut doc = doc();
        doc["components"]["schemas"]["Payment"] = json!({ "oneOf": [
            { "type": "string", "const": "pix" },
            { "type": "object", "properties": { "card": { "type": "object",
                "properties": { "last4": { "type": "string" } }, "required": ["last4"] } }, "required": ["card"] },
            { "type": "object", "properties": { "voucher": { "type": "string" } }, "required": ["voucher"] },
        ] });
        doc["components"]["schemas"]["Shipping"] = json!({ "oneOf": [
            { "type": "object", "properties": { "via": { "type": "string", "const": "pickup" } }, "required": ["via"] },
            { "type": "object", "properties": { "via": { "type": "string", "const": "mail" }, "zip": { "type": "string" } },
              "required": ["via", "zip"] },
            { "allOf": [
                { "type": "object", "properties": { "via": { "type": "string", "const": "courier" } }, "required": ["via"] },
                { "$ref": "#/components/schemas/Color" },
            ] },
        ] });
        doc["components"]["schemas"]["NoteInput"]["properties"]["shipping"] =
            json!({ "$ref": "#/components/schemas/Shipping" });
        doc
    }

    #[test]
    fn enum_variants_are_compared_by_their_identity() {
        let mut new = enum_doc();
        let payment = &mut new["components"]["schemas"]["Payment"]["oneOf"];
        // A ordem dos ramos não importa; a variante `voucher` some, a `card` muda um campo e a
        // `boleto` aparece numa resposta.
        payment[2] = json!({ "type": "string", "const": "boleto" });
        payment[1]["properties"]["card"]["properties"]["last4"] = json!({ "type": "integer" });
        payment.as_array_mut().unwrap().reverse();
        let shipping = &mut new["components"]["schemas"]["Shipping"]["oneOf"];
        // Na requisição: `courier` some, `mail` passa a exigir `number`, e `drone` aparece sem quebra.
        shipping[1]["properties"]["number"] = json!({ "type": "string" });
        shipping[1]["required"] = json!(["via", "zip", "number"]);
        shipping[2] = json!({ "type": "object", "properties": { "via": { "type": "string", "const": "drone" } } });
        assert_eq!(
            breaking_changes(&enum_doc(), &new),
            [
                "`Payment::card`: o campo `last4` mudou de tipo",
                "`Payment`: a variante `voucher` foi removida",
                "`Payment`: a variante `boleto` foi adicionada",
                "`Shipping::mail`: o campo `number` passou a ser obrigatório na requisição",
                "`Shipping`: a variante `courier` foi removida",
            ]
        );
        assert_eq!(breaking_changes(&enum_doc(), &enum_doc()), Vec::<String>::new(), "sem mudança, sem quebra");
    }

    #[test]
    fn a_new_required_field_breaks_only_request_schemas_even_nested() {
        let mut new = doc();
        new["components"]["schemas"]["Color"]["properties"]["hex"] = json!({ "type": "string" });
        new["components"]["schemas"]["Color"]["required"] = json!(["hex"]);
        assert_eq!(breaking_changes(&doc(), &new), ["`Color`: o campo `hex` passou a ser obrigatório na requisição"]);
    }
}
