//! Tipos de campo suportados por Records e a ponte com o driver de cada dialeto.
//!
//! O código gerado pelos derives não tem `#[cfg]`: ele chama [`Row::get`] e
//! [`FieldType::into_param`], e é aqui, onde as features de dialeto são conhecidas, que cada
//! valor é lido e enviado ao banco.

use crate::error::DbError;
use crate::record::{Date, Id, Timestamp, Uuid};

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
    Json,
    Uuid,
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
    Json(serde_json::Value),
    Uuid(Uuid),
    /// Valor que não pôde ser convertido (um [`Json<T>`] cujo `Serialize` falhou): a consulta
    /// é recusada antes de chegar ao banco, com a mensagem do serializador.
    Unencodable(String),
}

impl Param {
    /// A primeira falha de conversão dos parâmetros, para recusar a consulta antes de enviá-la.
    pub(crate) fn unencodable(params: &[Self]) -> Result<(), sqlx::Error> {
        match params.iter().find_map(|p| if let Self::Unencodable(m) = p { Some(m) } else { None }) {
            Some(message) => Err(sqlx::Error::Encode(format!("valor JSON não serializável: {message}").into())),
            None => Ok(()),
        }
    }
}

/// Tipo que pode ser campo de um Record ou de um changeset.
///
/// Conjunto fechado (ADR 0004): `bool`, `i16`, `i32`, `i64`, `f32`, `f64`, `String`,
/// `Vec<u8>`, [`Timestamp`], [`Date`], [`Id<T>`], [`Json<T>`] (coluna `json`, ADR 0359) e
/// `Option<T>` de qualquer um deles (coluna que aceita `NULL`). O tipo precisa corresponder ao da coluna: `integer` → `i32`,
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

impl sealed::Sealed for Uuid {}

/// `UUID` no PostgreSQL; no SQLite, os 16 bytes num `BLOB`, a coluna que o `t.uuid(..)` das
/// migrations cria lá (ADR 0417). Outro valor na coluna é erro de leitura.
impl FieldType for Uuid {
    type Base = Self;
    const KIND: Kind = Kind::Uuid;

    fn into_param(self) -> Param {
        Param::Uuid(self)
    }

    fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
        use sqlx::Row as _;
        match &row.0 {
            #[cfg(feature = "sqlite")]
            RowInner::Sqlite(r) => r.try_get::<uuid::Uuid, _>(column).map(Uuid::from_inner),
            #[cfg(feature = "postgres")]
            RowInner::Postgres(r) => r.try_get::<uuid::Uuid, _>(column).map(Uuid::from_inner),
        }
    }
}

/// Valor guardado numa coluna `json` (`JSONB` no PostgreSQL, `TEXT` no SQLite), convertido
/// com `serde` na escrita e na leitura (ADR 0359).
///
/// ```ignore
/// #[derive(Record)]
/// pub struct Product {
///     pub id: Id<Product>,
///     pub specs: Json<Specs>,              // t.json("specs")
///     pub extra: Option<Json<serde_json::Value>>, // t.json("extra").nullable()
/// }
/// ```
///
/// Um JSON gravado que não corresponde a `T` é erro de leitura (`RORS-DB-003`); um `T` cujo
/// `Serialize` falha recusa a consulta antes de ela chegar ao banco. Comparações do query
/// builder com `Json<T>` comparam o documento inteiro: no PostgreSQL, por igualdade de
/// `jsonb`; no SQLite, pelo texto gravado. Para consultar dentro do documento, use [`Sql`](crate::record::Sql).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Json<T>(pub T);

impl<T> Json<T> {
    /// O valor convertido.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> std::ops::Deref for Json<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Json<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T> From<T> for Json<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T: serde::Serialize> serde::Serialize for Json<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Json<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self)
    }
}

impl<T> sealed::Sealed for Json<T> {}

impl<T> FieldType for Json<T>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
{
    type Base = Self;
    const KIND: Kind = Kind::Json;

    fn into_param(self) -> Param {
        serde_json::to_value(&self.0).map_or_else(|e| Param::Unencodable(e.to_string()), Param::Json)
    }

    fn decode(row: &Row, column: &str) -> Result<Self, sqlx::Error> {
        use sqlx::Row as _;
        let value = match &row.0 {
            #[cfg(feature = "sqlite")]
            RowInner::Sqlite(r) => r.try_get::<sqlx::types::Json<serde_json::Value>, _>(column)?,
            #[cfg(feature = "postgres")]
            RowInner::Postgres(r) => r.try_get::<sqlx::types::Json<serde_json::Value>, _>(column)?,
        };
        serde_json::from_value(value.0)
            .map(Self)
            .map_err(|e| sqlx::Error::Decode(format!("o JSON gravado não corresponde ao tipo do campo: {e}").into()))
    }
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
                    $crate::record::value::Kind::Json => query.bind(None::<sqlx::types::Json<serde_json::Value>>),
                    $crate::record::value::Kind::Uuid => query.bind(None::<uuid::Uuid>),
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
                $crate::record::value::Param::Json(v) => query.bind(sqlx::types::Json(v)),
                $crate::record::value::Param::Uuid(v) => query.bind(v.into_inner()),
                // Recusado por `Param::unencodable` antes de montar a consulta; se chegasse
                // aqui, iria como `NULL` de texto, nunca como um valor inventado.
                $crate::record::value::Param::Unencodable(_) => query.bind(None::<String>),
            };
        }
        query
    }};
}

pub(crate) use bind_params;
