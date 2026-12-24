//! Nível 3: SQL verificado com `sql!` (ADR 0008).
//!
//! A macro valida tabelas e colunas contra `db/schema.rs` na compilação e devolve um [`Sql`]:
//! o texto nos dois dialetos e os parâmetros, prontos para o mesmo [`Executor`] dos Records.

use rors_core::ErrorClass;

use crate::error::DbError;
use crate::record::exec::Executor;
use crate::record::value::{FieldType, Param, Row};
use crate::record::{Date, Id, Timestamp, Uuid};

/// Tipo que pode ser montado a partir de uma linha do banco: todo Record e todo struct com
/// `#[derive(Row)]`.
///
/// ```ignore
/// #[derive(Row, Debug, Serialize)]
/// pub struct TopCategory { pub name: String, pub children: i64 }
/// ```
///
/// Implemente só com os derives (os itens ocultos podem mudar em versões menores).
pub trait FromRow: Sized + Send {
    #[doc(hidden)]
    fn __from_row(row: &Row) -> Result<Self, DbError>;
}

/// Consulta montada por `sql!`: texto validado e parâmetros. Execute com um dos métodos
/// `fetch_*` ou [`Sql::execute`], passando `&db` ou `&mut tx`.
///
/// ```ignore
/// let rows: Vec<TopCategory> = sql!(
///     "SELECT c.name, COUNT(s.id) AS children FROM categories c
///        LEFT JOIN categories s ON s.parent_id = c.id
///       WHERE c.name <> {excluded}
///       GROUP BY c.name ORDER BY children DESC LIMIT {limit}"
/// )
/// .fetch_all(&ctx.db())
/// .await?;
/// ```
#[derive(Debug, Clone)]
#[must_use = "uma consulta `sql!` só executa com `fetch_*` ou `execute`"]
pub struct Sql {
    sqlite: &'static str,
    postgres: &'static str,
    params: Vec<Param>,
}

impl Sql {
    #[doc(hidden)]
    pub fn __new(sqlite: &'static str, postgres: &'static str, params: Vec<Param>) -> Self {
        Self { sqlite, postgres, params }
    }

    /// O SQL enviado ao banco no dialeto indicado, com os marcadores de parâmetro.
    pub fn text(&self, dialect: crate::Dialect) -> &'static str {
        match dialect {
            crate::Dialect::Postgres => self.postgres,
            _ => self.sqlite,
        }
    }

    fn parts(self, dialect: crate::Dialect) -> (String, Vec<Param>) {
        (self.text(dialect).to_owned(), self.params)
    }

    /// Todas as linhas, convertidas em `T`.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` em falha do banco ou se uma coluna não corresponder ao campo de `T`.
    pub async fn fetch_all<'e, T: FromRow>(self, exec: impl Executor<'e>) -> Result<Vec<T>, DbError> {
        let conn = exec.conn();
        let (sql, params) = self.parts(conn.dialect());
        let rows = conn.fetch_all(sql, params).await.map_err(error)?;
        rows.iter().map(T::__from_row).collect()
    }

    /// A primeira linha, se houver.
    ///
    /// # Errors
    ///
    /// Os de [`Sql::fetch_all`].
    pub async fn fetch_optional<'e, T: FromRow>(self, exec: impl Executor<'e>) -> Result<Option<T>, DbError> {
        let conn = exec.conn();
        let (sql, params) = self.parts(conn.dialect());
        let row = conn.fetch_optional(sql, params).await.map_err(error)?;
        row.as_ref().map(T::__from_row).transpose()
    }

    /// A primeira linha; sem nenhuma, `RORS-DB-012` (`404` numa action).
    ///
    /// # Errors
    ///
    /// `RORS-DB-012` sem linhas, e os de [`Sql::fetch_all`].
    pub async fn fetch_one<'e, T: FromRow>(self, exec: impl Executor<'e>) -> Result<T, DbError> {
        self.fetch_optional(exec).await?.ok_or_else(not_found)
    }

    /// A primeira coluna da primeira linha (`SELECT COUNT(*) …`); sem linhas, `RORS-DB-012`.
    ///
    /// # Errors
    ///
    /// `RORS-DB-012` sem linhas, e os de [`Sql::fetch_all`].
    pub async fn fetch_scalar<'e, T: FieldType>(self, exec: impl Executor<'e>) -> Result<T, DbError> {
        let conn = exec.conn();
        let (sql, params) = self.parts(conn.dialect());
        let row = conn.fetch_optional(sql, params).await.map_err(error)?.ok_or_else(not_found)?;
        let column = row.first_column().ok_or_else(not_found)?;
        row.get("sql!", &column)
    }

    /// Executa (`INSERT`, `UPDATE`, `DELETE`) e devolve o número de linhas afetadas.
    ///
    /// # Errors
    ///
    /// `RORS-DB-013` (unicidade) e `RORS-DB-014` (chave estrangeira) como `409`; outros, `RORS-DB-003`.
    pub async fn execute<'e>(self, exec: impl Executor<'e>) -> Result<u64, DbError> {
        let conn = exec.conn();
        let (sql, params) = self.parts(conn.dialect());
        conn.execute(sql, params).await.map_err(error)
    }
}

fn not_found() -> DbError {
    DbError::NotFound {
        table: "sql!",
        id: None,
        class: ErrorClass::not_found("RORS-DB-012", "Registro não encontrado."),
    }
}

/// Unicidade e chave estrangeira viram `409`; o SQL livre não tem changeset para dar erro por campo.
fn error(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(db_err) = &err {
        if db_err.is_unique_violation() {
            return DbError::Conflict {
                table: "sql!",
                class: ErrorClass::conflict("RORS-DB-013", "O registro conflita com outro já existente."),
            };
        }
        if db_err.is_foreign_key_violation() || db_err.message().contains("FOREIGN KEY constraint failed") {
            return DbError::Conflict {
                table: "sql!",
                class: ErrorClass::conflict(
                    "RORS-DB-014",
                    "O registro referencia ou é referenciado por outro registro.",
                ),
            };
        }
    }
    DbError::driver("consulta `sql!`", err)
}

/// Valor que pode ser parâmetro de `sql!`: os tipos de campo, `&str` e `&[u8]`.
#[diagnostic::on_unimplemented(
    message = "[RORS-SQL-007] `{Self}` não pode ser parâmetro de `sql!`",
    label = "use um valor de tipo de campo (String, &str, inteiros, f64, bool, Timestamp, Date, Uuid, Id<T>, Option<T>)"
)]
pub trait ToParam {
    #[doc(hidden)]
    fn to_param(&self) -> Param;
}

macro_rules! to_param {
    ($($ty:ty),*) => {$(
        impl ToParam for $ty {
            fn to_param(&self) -> Param {
                self.clone().into_param()
            }
        }
    )*};
}

to_param!(bool, i16, i32, i64, f32, f64, String, Vec<u8>, Timestamp, Date, Uuid);

impl<T: 'static> ToParam for Id<T> {
    fn to_param(&self) -> Param {
        (*self).into_param()
    }
}

impl<T: FieldType + Clone> ToParam for Option<T> {
    fn to_param(&self) -> Param {
        self.clone().into_param()
    }
}

/// `Option<&str>`: coluna de texto que aceita `NULL`, sem copiar para `Option<String>` antes.
impl ToParam for Option<&str> {
    fn to_param(&self) -> Param {
        match self {
            Some(s) => Param::Text((*s).to_owned()),
            None => Param::Null(crate::record::value::Kind::Text),
        }
    }
}

impl ToParam for str {
    fn to_param(&self) -> Param {
        Param::Text(self.to_owned())
    }
}

impl ToParam for [u8] {
    fn to_param(&self) -> Param {
        Param::Bytes(self.to_vec())
    }
}

impl<T: ToParam + ?Sized> ToParam for &T {
    fn to_param(&self) -> Param {
        (**self).to_param()
    }
}

/// Tipos lógicos de coluna do `db/schema.rs`, como marcadores para conferir parâmetros.
#[doc(hidden)]
pub mod types {
    macro_rules! markers {
        ($($name:ident),*) => {$(
            #[derive(Debug)]
            pub enum $name {}
        )*};
    }
    markers!(SmallInt, Integer, BigInt, Float, Decimal, Bool, Text, Date, Timestamp, Uuid, Json, Binary);
}

/// O parâmetro `Self` pode ser comparado ou gravado numa coluna do tipo lógico `M`.
#[diagnostic::on_unimplemented(
    message = "[RORS-SQL-007] `{Self}` não combina com uma coluna `{M}` do `db/schema.rs`",
    label = "tipo do parâmetro incompatível com a coluna",
    note = "Text aceita String/&str; Integer/BigInt aceitam inteiros e Id<T>; Float aceita f32/f64; \
            Bool aceita bool; Timestamp, Date e Uuid aceitam os tipos do RoRs; Option<T> vale onde T vale"
)]
#[doc(hidden)]
pub trait BindTo<M> {}

macro_rules! bind_to {
    ($marker:ident: $($ty:ty),*) => {$(
        impl BindTo<types::$marker> for $ty {}
    )*};
}

bind_to!(SmallInt: i16, i32, i64);
bind_to!(Integer: i16, i32, i64);
bind_to!(BigInt: i16, i32, i64);
bind_to!(Float: f32, f64);
bind_to!(Bool: bool);
bind_to!(Text: String, str);
bind_to!(Json: String, str);
bind_to!(Date: Date);
bind_to!(Timestamp: Timestamp);
bind_to!(Uuid: Uuid);
// No SQLite, a coluna `t.uuid(..)` é um `BLOB`, e o `db/schema.rs` a vê como `Binary` (ADR 0417).
bind_to!(Binary: Uuid);
bind_to!(Binary: Vec<u8>, [u8]);
impl<T: 'static> BindTo<types::Integer> for Id<T> {}
impl<T: 'static> BindTo<types::BigInt> for Id<T> {}
impl<M, T: BindTo<M>> BindTo<M> for Option<T> {}
impl<M, T: BindTo<M> + ?Sized> BindTo<M> for &T {}

/// Parâmetro sem conferência de tipo (não comparado diretamente a uma coluna).
#[doc(hidden)]
pub fn param<T: ToParam + ?Sized>(value: &T) -> Param {
    value.to_param()
}

/// Parâmetro comparado ou gravado numa coluna do tipo lógico `M`: o tipo é conferido na compilação.
#[doc(hidden)]
pub fn bind<M, T: ToParam + BindTo<M> + ?Sized>(value: &T) -> Param {
    value.to_param()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_become_parameters() {
        assert_eq!(param("x"), Param::Text("x".into()));
        assert_eq!(param(&String::from("y")), Param::Text("y".into()));
        assert_eq!(bind::<types::Integer, _>(&Some(3_i32)), Param::I32(3));
        assert_eq!(bind::<types::BigInt, _>(&Id::<()>::new(7)), Param::I64(7));
        assert_eq!(bind::<types::Text, _>(&None::<String>), Param::Null(crate::record::value::Kind::Text));
        assert_eq!(param(&b"ab"[..]), Param::Bytes(vec![b'a', b'b']));
        assert_eq!(bind::<types::Text, _>(&Some("z")), Param::Text("z".into()));
        assert_eq!(bind::<types::Text, _>(&None::<&str>), Param::Null(crate::record::value::Kind::Text));
    }
}
