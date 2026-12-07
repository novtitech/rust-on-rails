//! Tipos TypeScript dos tipos da camada de dados, como o serde os escreve (ADR 0016).

use rors_contract::{TsType, array_of};

use crate::{Date, Id, Paginated, Timestamp};

impl<T> TsType for Id<T> {
    /// O id é escrito como número.
    fn ts_type() -> String {
        "number".to_owned()
    }
}

impl TsType for Timestamp {
    /// RFC 3339 (`2026-12-07T10:00:00Z`).
    fn ts_type() -> String {
        "string".to_owned()
    }
}

impl TsType for Date {
    /// `AAAA-MM-DD`.
    fn ts_type() -> String {
        "string".to_owned()
    }
}

impl<T: TsType> TsType for Paginated<T> {
    fn ts_type() -> String {
        format!(
            "{{ items: {}; page: number; per_page: number; total: number; total_pages: number }}",
            array_of(&T::ts_type())
        )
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
    }
}
