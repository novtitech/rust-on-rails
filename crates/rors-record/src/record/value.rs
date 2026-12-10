//! Tipos de campo suportados por Records e a ponte com o driver de cada dialeto.
//!
//! O código gerado pelos derives não tem `#[cfg]`: ele chama [`Row::get`] e
//! [`FieldType::into_param`], e é aqui, onde as features de dialeto são conhecidas, que cada
//! valor é lido e enviado ao banco.

use crate::error::DbError;
use crate::record::{Date, Id, Timestamp};

mod sealed {
    pub trait Sealed {}
}

/// Tipo SQL de um parâmetro, usado para enviar `NULL` com o tipo certo (o PostgreSQL exige).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    I16,
    I32,
    I64,
    F32,
    F64,
    Text,
    Bytes,
    Timestamp,
    Date,
}

/// Valor pronto para ser enviado ao banco como parâmetro (nunca interpolado no SQL).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Null(Kind),
    Bool(bool),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Text(String),
    Bytes(Vec<u8>),
    Timestamp(Timestamp),
    Date(Date),
}

/// Tipo que pode ser campo de um Record ou de um changeset.
///
/// Conjunto fechado (ADR 0004): `bool`, `i16`, `i32`, `i64`, `f32`, `f64`, `String`,
/// `Vec<u8>`, [`Timestamp`], [`Date`], [`Id<T>`] e `Option<T>` de qualquer um deles
/// (coluna que aceita `NULL`). O tipo precisa corresponder ao da coluna: `integer` → `i32`,
/// `big_integer` e `references` → `i64` ou `Id<T>`, `float` → `f64`.
pub trait FieldType: sealed::Sealed + Sized + Send + Sync + 'static {
    /// O tipo sem `Option`: o operando aceito nas comparações do query builder.
    #[doc(hidden)]
    type Base: FieldType;

    #[doc(hidden)]
    const KIND: Kind;

    #[doc(hidden)]
    fn into_param(self) -> Param;

    #[doc(hidden)]
    fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error>;

    /// O valor como chave de associação: `Some` só em `Id<T>` (e `Option<Id<T>>` preenchido).
    #[doc(hidden)]
    fn __as_key(&self) -> Option<i64> {
        None
    }
}

pub(crate) enum RowInner {
    #[cfg(feature = "sqlite")]
    Sqlite(sqlx::sqlite::SqliteRow),
    #[cfg(feature = "postgres")]
    Postgres(sqlx::postgres::PgRow),
}

/// Linha devolvida pelo banco, lida pelo código gerado com [`Row::get`].
///
/// O segundo campo é o prefixo das colunas de um Record apelidadas num `JOIN` (`"j."` no
/// `join_load`, ADR 0107): com ele, `get("title")` lê a coluna `j.title`.
#[doc(hidden)]
pub struct Row(pub(crate) RowInner, pub(crate) Option<&'static str>);

impl std::fmt::Debug for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Row").finish_non_exhaustive()
    }
}

impl Row {
    /// Lê a coluna `column` como `T`.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` com `tabela.coluna` no contexto se a coluna não existir ou o tipo não
    /// corresponder.
    pub fn get<T: FieldType>(&self, table: &str, column: &str) -> Result<T, DbError> {
        let prefixed;
        let name = match self.1 {
            Some(prefix) => {
                prefixed = format!("{prefix}{column}");
                prefixed.as_str()
            }
            None => column,
        };
        T::decode(self, name).map_err(|e| {
            DbError::driver(
                format!("leitura da coluna `{table}.{column}`; o tipo do campo corresponde ao da coluna?"),
                e,
            )
        })
    }

    /// Nome da primeira coluna da linha (usado por `fetch_scalar`).
    pub(crate) fn first_column(&self) -> Option<String> {
        use sqlx::{Column as _, Row as _};
        match &self.0 {
            #[cfg(feature = "sqlite")]
            RowInner::Sqlite(row) => row.columns().first().map(|c| c.name().to_owned()),
            #[cfg(feature = "postgres")]
            RowInner::Postgres(row) => row.columns().first().map(|c| c.name().to_owned()),
        }
    }

    pub(crate) fn is_null(&self, column: &str) -> Result<bool, sqlx::Error> {
        use sqlx::{Row as _, ValueRef as _};
        match &self.0 {
            #[cfg(feature = "sqlite")]
            RowInner::Sqlite(row) => row.try_get_raw(column).map(|v| v.is_null()),
            #[cfg(feature = "postgres")]
            RowInner::Postgres(row) => row.try_get_raw(column).map(|v| v.is_null()),
        }
    }
}

macro_rules! base_types {
    ($($ty:ty => $kind:ident),* $(,)?) => {$(
        impl sealed::Sealed for $ty {}

        impl FieldType for $ty {
            type Base = Self;
            const KIND: Kind = Kind::$kind;

            fn into_param(self) -> Param {
                Param::$kind(self)
            }

            fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
                use sqlx::Row as _;
                match &row.0 {
                    #[cfg(feature = "sqlite")]
                    RowInner::Sqlite(r) => r.try_get::<$ty, _>(column),
                    #[cfg(feature = "postgres")]
                    RowInner::Postgres(r) => r.try_get::<$ty, _>(column),
                }
            }
        }
    )*};
}

base_types! {
    bool => Bool,
    i16 => I16,
    i32 => I32,
    i64 => I64,
    f32 => F32,
    f64 => F64,
    String => Text,
    Vec<u8> => Bytes,
}

/// Tipos próprios lidos pelo tipo equivalente do `time` (fora dos anos 0000 a 9999, erro de
/// leitura).
macro_rules! wrapped_types {
    ($($ty:ty as $inner:ty => $kind:ident),* $(,)?) => {$(
        impl sealed::Sealed for $ty {}

        impl FieldType for $ty {
            type Base = Self;
            const KIND: Kind = Kind::$kind;

            fn into_param(self) -> Param {
                Param::$kind(self)
            }

            fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
                use sqlx::Row as _;
                match &row.0 {
                    #[cfg(feature = "sqlite")]
                    RowInner::Sqlite(r) => r.try_get::<$inner, _>(column).and_then(<$ty>::from_db),
                    #[cfg(feature = "postgres")]
                    RowInner::Postgres(r) => r.try_get::<$inner, _>(column).and_then(<$ty>::from_db),
                }
            }
        }
    )*};
}

impl Timestamp {
    fn from_db(value: time::OffsetDateTime) -> Result<Self, sqlx::Error> {
        Self::from_inner(value).ok_or_else(|| sqlx::Error::Decode("instante fora dos anos 0000 a 9999".into()))
    }
}

impl Date {
    fn from_db(value: time::Date) -> Result<Self, sqlx::Error> {
        Self::from_inner(value).ok_or_else(|| sqlx::Error::Decode("data fora dos anos 0000 a 9999".into()))
    }
}

wrapped_types! {
    Timestamp as time::OffsetDateTime => Timestamp,
    Date as time::Date => Date,
}

/// Enum sem dados gravado como texto: cada variante é o seu nome em snake_case
/// (`Status::InReview` → `"in_review"`), numa coluna `string` (ADR 0076).
///
/// Implementado por `#[derive(DbEnum)]`, que também o torna um [`FieldType`]: o enum vira
/// campo de Record e de changeset e operando do query builder.
pub trait DbEnum: Sized + Send + Sync + 'static {
    /// Os valores gravados, na ordem das variantes.
    const VALUES: &'static [&'static str];

    /// O valor gravado desta variante.
    fn as_str(&self) -> &'static str;

    /// A variante de um valor gravado; `None` se o texto não for um dos [`DbEnum::VALUES`].
    fn from_db_str(value: &str) -> Option<Self>;
}

/// Itens usados pelo código de `#[derive(DbEnum)]`.
#[doc(hidden)]
pub mod enum_field {
    pub use super::sealed::Sealed;
    pub use super::{Kind, Param, Row};
    pub use sqlx::Error as DecodeError;

    use super::{DbEnum, FieldType};

    pub fn param<T: DbEnum>(value: &T) -> Param {
        Param::Text(value.as_str().to_owned())
    }

    /// Lê o texto e o converte; um valor fora da lista é erro de leitura (`RORS-DB-003`).
    pub fn decode<T: DbEnum>(row: &Row, column: &str) -> Result<T, DecodeError> {
        let text = String::decode(row, column)?;
        T::from_db_str(&text).ok_or_else(|| {
            DecodeError::Decode(
                format!(
                    "valor fora do enum ({} aceitos: {}); corrija o dado ou acrescente a variante",
                    T::VALUES.len(),
                    T::VALUES.join(", ")
                )
                .into(),
            )
        })
    }
}

impl<T: FieldType> sealed::Sealed for Option<T> {}

impl<T: FieldType> FieldType for Option<T> {
    type Base = T::Base;
    const KIND: Kind = T::KIND;

    fn into_param(self) -> Param {
        match self {
            Some(value) => value.into_param(),
            None => Param::Null(T::KIND),
        }
    }

    fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
        if row.is_null(column)? { Ok(None) } else { T::decode(row, column).map(Some) }
    }

    fn __as_key(&self) -> Option<i64> {
        self.as_ref().and_then(FieldType::__as_key)
    }
}

impl<T: 'static> sealed::Sealed for Id<T> {}

impl<T: 'static> FieldType for Id<T> {
    type Base = Self;
    const KIND: Kind = Kind::I64;

    fn into_param(self) -> Param {
        Param::I64(self.get())
    }

    fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
        i64::decode(row, column).map(Id::new)
    }

    fn __as_key(&self) -> Option<i64> {
        Some(self.get())
    }
}

/// Envia cada parâmetro à consulta com o tipo do dialeto. Usada nos dois dialetos, com
/// `query` sendo um `sqlx::query::Query` do banco correspondente.
macro_rules! bind_params {
    ($query:expr, $params:expr) => {{
        let mut query = $query;
        for param in $params {
            query = match param {
                $crate::record::value::Param::Null(kind) => match kind {
                    $crate::record::value::Kind::Bool => query.bind(None::<bool>),
                    $crate::record::value::Kind::I16 => query.bind(None::<i16>),
                    $crate::record::value::Kind::I32 => query.bind(None::<i32>),
                    $crate::record::value::Kind::I64 => query.bind(None::<i64>),
                    $crate::record::value::Kind::F32 => query.bind(None::<f32>),
                    $crate::record::value::Kind::F64 => query.bind(None::<f64>),
                    $crate::record::value::Kind::Text => query.bind(None::<String>),
                    $crate::record::value::Kind::Bytes => query.bind(None::<Vec<u8>>),
                    $crate::record::value::Kind::Timestamp => query.bind(None::<time::OffsetDateTime>),
                    $crate::record::value::Kind::Date => query.bind(None::<time::Date>),
                },
                $crate::record::value::Param::Bool(v) => query.bind(v),
                $crate::record::value::Param::I16(v) => query.bind(v),
                $crate::record::value::Param::I32(v) => query.bind(v),
                $crate::record::value::Param::I64(v) => query.bind(v),
                $crate::record::value::Param::F32(v) => query.bind(v),
                $crate::record::value::Param::F64(v) => query.bind(v),
                $crate::record::value::Param::Text(v) => query.bind(v),
                $crate::record::value::Param::Bytes(v) => query.bind(v),
                $crate::record::value::Param::Timestamp(v) => query.bind(v.into_inner()),
                $crate::record::value::Param::Date(v) => query.bind(v.into_inner()),
            };
        }
        query
    }};
}

pub(crate) use bind_params;
