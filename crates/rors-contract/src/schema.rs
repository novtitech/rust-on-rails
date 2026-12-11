//! JSON Schema (2020-12, o dialeto do OpenAPI 3.1) dos contratos (ADR 0074): os blocos que o
//! `#[derive(Contract)]` monta e o `components.schemas` de todos os contratos.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{ContractDef, ContractError};

/// Inteiro com o formato do OpenAPI (`int32`, `int64`) e, sem sinal, mínimo zero.
pub fn integer(format: &str, unsigned: bool) -> Value {
    let mut out = json!({ "type": "integer", "format": format });
    if unsigned && let Some(object) = out.as_object_mut() {
        object.insert("minimum".to_owned(), 0.into());
    }
    out
}

/// O esquema aceitando também `null`: `"type": ["x", "null"]` quando dá, senão `anyOf`.
pub fn nullable(schema: Value) -> Value {
    if accepts_null(&schema) {
        return schema;
    }
    match schema.get("type") {
        Some(Value::String(kind)) if schema.get("$ref").is_none() => {
            let mut out = schema.clone();
            if let Some(object) = out.as_object_mut() {
                object.insert("type".to_owned(), json!([kind, "null"]));
            }
            out
        }
        _ => json!({ "anyOf": [schema, { "type": "null" }] }),
    }
}

pub(crate) fn accepts_null(schema: &Value) -> bool {
    match schema.get("type") {
        Some(Value::String(kind)) => kind == "null",
        Some(Value::Array(kinds)) => kinds.iter().any(|k| k == "null"),
        // `{}` aceita qualquer valor.
        _ => schema.as_object().is_some_and(Map::is_empty),
    }
}

/// Lista de `items`.
pub fn array(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}

/// Tupla: lista de tamanho fixo, um esquema por posição.
pub fn tuple(items: Vec<Value>) -> Value {
    let n = items.len();
    json!({ "type": "array", "prefixItems": items, "minItems": n, "maxItems": n })
}

/// Referência a um contrato em `components.schemas`.
pub fn reference(name: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{name}") })
}

/// Texto com um dos valores listados (enum sem dados).
pub fn string_enum(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}

/// Texto com exatamente o valor `value` (o nome de uma variante de enum).
pub fn const_string(value: &str) -> Value {
    json!({ "type": "string", "const": value })
}

/// Exatamente um dos esquemas: as variantes de um enum com etiqueta, que nunca se confundem.
pub fn one_of(schemas: Vec<Value>) -> Value {
    json!({ "oneOf": schemas })
}

/// Ao menos um dos esquemas: as variantes de um enum `untagged`, que podem coincidir.
pub fn any_of(schemas: Vec<Value>) -> Value {
    json!({ "anyOf": schemas })
}

/// Todos os esquemas ao mesmo tempo: a etiqueta junto dos campos de uma variante newtype.
pub fn all_of(schemas: Vec<Value>) -> Value {
    json!({ "allOf": schemas })
}

/// Um campo de objeto: nome no JSON, esquema, se sempre aparece e a documentação.
#[derive(Debug, Clone)]
pub struct Property {
    pub name: &'static str,
    pub schema: Value,
    pub required: bool,
    pub description: Option<&'static str>,
}

/// Objeto com as propriedades na ordem dada; `description` vem da documentação do tipo.
pub fn object(properties: Vec<Property>, description: Option<&str>) -> Value {
    let mut props = Map::new();
    let mut required = Vec::new();
    for p in properties {
        let schema = match p.description {
            Some(text) => describe(p.schema, text),
            None => p.schema,
        };
        if p.required {
            required.push(Value::String(p.name.to_owned()));
        }
        props.insert(p.name.to_owned(), schema);
    }
    let mut out = json!({ "type": "object", "properties": props });
    if !required.is_empty()
        && let Some(object) = out.as_object_mut()
    {
        object.insert("required".to_owned(), Value::Array(required));
    }
    match description {
        Some(text) => describe(out, text),
        None => out,
    }
}

/// O esquema com `description`. Numa referência, o 2020-12 aceita palavras ao lado do `$ref`.
pub fn describe(mut schema: Value, text: &str) -> Value {
    if let Some(object) = schema.as_object_mut() {
        object.insert("description".to_owned(), Value::String(text.to_owned()));
    }
    schema
}

/// O esquema com `deprecated: true` (JSON Schema 2020-12, vocabulário de metadados): o campo
/// ainda existe, mas não deve ser usado (ADR 0336).
pub fn deprecated(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        object.insert("deprecated".to_owned(), Value::Bool(true));
    }
    schema
}

/// `components.schemas`: o esquema de cada contrato, pelo nome, em ordem alfabética.
///
/// # Errors
///
/// `RORS-CONTRACT-001` se dois tipos tiverem o mesmo nome.
pub fn components(defs: &[ContractDef]) -> Result<Value, ContractError> {
    let mut by_name: BTreeMap<&str, Vec<&ContractDef>> = BTreeMap::new();
    for def in defs {
        by_name.entry(def.name).or_default().push(def);
    }
    let mut out = Map::new();
    for (name, defs) in by_name {
        if let [_, _, ..] = defs.as_slice() {
            let mut paths: Vec<_> = defs.iter().map(|d| format!("`{}`", d.rust_path)).collect();
            paths.sort();
            return Err(ContractError::DuplicateName { name: name.to_owned(), paths: paths.join(", ") });
        }
        if let Some(def) = defs.first() {
            out.insert(name.to_owned(), (def.schema)());
        }
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TsType;

    #[test]
    fn standard_types_match_their_json() {
        assert_eq!(<Vec<Option<u32>>>::json_schema()["items"]["type"], json!(["integer", "null"]));
        assert_eq!(<Option<f64>>::json_schema(), json!({ "type": ["number", "null"] }), "já aceita null");
        assert_eq!(<Option<Option<String>>>::json_schema(), json!({ "type": ["string", "null"] }));
        assert_eq!(<Option<serde_json::Value>>::json_schema(), json!({}), "`{{}}` já aceita null");
        assert_eq!(<(i32, String)>::json_schema()["prefixItems"][1], json!({ "type": "string" }));
        assert_eq!(<[u8; 3]>::json_schema()["maxItems"], 3);
        let map = <BTreeMap<String, bool>>::json_schema();
        assert_eq!(map, json!({ "type": "object", "additionalProperties": { "type": "boolean" } }));
        assert_eq!(i64::json_schema(), json!({ "type": "integer", "format": "int64" }));
        assert_eq!(u16::json_schema()["minimum"], 0);
    }

    #[test]
    fn a_nullable_reference_uses_any_of() {
        assert_eq!(
            nullable(reference("Product")),
            json!({ "anyOf": [{ "$ref": "#/components/schemas/Product" }, { "type": "null" }] })
        );
    }

    #[test]
    fn objects_list_required_properties_and_descriptions() {
        let schema = object(
            vec![
                Property { name: "id", schema: i64::json_schema(), required: true, description: None },
                Property { name: "note", schema: string_enum(&["a"]), required: false, description: Some("Nota.") },
            ],
            Some("Um item."),
        );
        assert_eq!(schema["required"], json!(["id"]));
        assert_eq!(schema["properties"]["note"]["description"], "Nota.");
        assert_eq!(schema["description"], "Um item.");
        assert!(object(Vec::new(), None).get("required").is_none());
    }

    #[test]
    fn duplicate_names_are_refused_like_in_typescript() {
        fn decl() -> String {
            String::new()
        }
        fn schema() -> Value {
            json!({ "type": "null" })
        }
        let def = |rust_path| ContractDef { name: "Dup", rust_path, declaration: decl, schema };
        let err = components(&[def("a::Dup"), def("b::Dup")]).unwrap_err();
        assert!(err.to_string().starts_with("[RORS-CONTRACT-001]"), "{err}");
        assert_eq!(components(&[def("a::Dup")]).unwrap(), json!({ "Dup": { "type": "null" } }));
    }
}
