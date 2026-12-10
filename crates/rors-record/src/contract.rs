//! Tipos TypeScript dos tipos da camada de dados, como o serde os escreve (ADR 0016).

use rors_contract::serde_json::{Value, json};
use rors_contract::{TsType, array_of, schema};

use crate::{CursorPage, Date, Id, Paginated, Timestamp};

impl<T> TsType for Id<T> {
    /// O id é escrito como número.
    fn ts_type() -> String {
        "number".to_owned()
    }

    fn json_schema() -> Value {
        schema::integer("int64", false)
    }
}

impl TsType for Timestamp {
    /// RFC 3339 (`2026-12-07T10:00:00Z`).
    fn ts_type() -> String {
        "string".to_owned()
    }

    fn json_schema() -> Value {
        json!({ "type": "string", "format": "date-time" })
    }
}

impl TsType for Date {
    /// `AAAA-MM-DD`.
    fn ts_type() -> String {
        "string".to_owned()
    }

    fn json_schema() -> Value {
        json!({ "type": "string", "format": "date" })
    }
}

impl<T: TsType> TsType for Paginated<T> {
    fn ts_type() -> String {
        format!(
            "{{ items: {}; page: number; per_page: number; total: number; total_pages: number }}",
            array_of(&T::ts_type())
        )
    }

    fn json_schema() -> Value {
        let count = || schema::integer("int64", true);
        object(vec![
            ("items", schema::array(T::json_schema())),
            ("page", schema::integer("int32", true)),
            ("per_page", schema::integer("int32", true)),
            ("total", count()),
            ("total_pages", count()),
        ])
    }
}

/// Objeto com todas as propriedades obrigatórias.
fn object(properties: Vec<(&'static str, Value)>) -> Value {
    let properties = properties
        .into_iter()
        .map(|(name, schema)| schema::Property { name, schema, required: true, description: None })
        .collect();
    schema::object(properties, None)
}

impl<T: TsType> TsType for CursorPage<T> {
    fn ts_type() -> String {
        format!("{{ items: {}; limit: number; next_cursor: string | null }}", array_of(&T::ts_type()))
    }

    fn json_schema() -> Value {
        object(vec![
            ("items", schema::array(T::json_schema())),
            ("limit", schema::integer("int32", true)),
            ("next_cursor", json!({ "type": ["string", "null"] })),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_types_match_their_json() {
        assert_eq!(<Id<String>>::ts_type(), "number");
        assert_eq!(<Option<Timestamp>>::ts_type(), "string | null");
        assert_eq!(
            <Paginated<Option<Date>>>::ts_type(),
            "{ items: (string | null)[]; page: number; per_page: number; total: number; total_pages: number }"
        );
        assert_eq!(
            <CursorPage<Id<String>>>::ts_type(),
            "{ items: number[]; limit: number; next_cursor: string | null }"
        );
    }

    #[test]
    fn data_types_have_json_schemas_that_match_their_json() {
        assert_eq!(<Id<String>>::json_schema(), json!({ "type": "integer", "format": "int64" }));
        assert_eq!(Timestamp::json_schema()["format"], "date-time");
        assert_eq!(<Option<Date>>::json_schema(), json!({ "type": ["string", "null"], "format": "date" }));
        let page = <CursorPage<Id<String>>>::json_schema();
        assert_eq!(page["required"], json!(["items", "limit", "next_cursor"]));
        assert_eq!(page["properties"]["items"]["items"]["type"], "integer");
        let paginated = <Paginated<Date>>::json_schema();
        assert_eq!(paginated["required"], json!(["items", "page", "per_page", "total", "total_pages"]));
    }
}
