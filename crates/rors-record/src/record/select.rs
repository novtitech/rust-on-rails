//! Projeções tipadas: `query.select(coluna ou tupla)` (ADR 0090).

use std::fmt;

use crate::error::DbError;
use crate::record::Record;
use crate::record::exec::Executor;
use crate::record::query::{QueryOf, TypedColumn};
use crate::record::value::{FieldType, Row};

mod sealed {
    pub trait Sealed {}
}

/// O que `select` aceita: uma coluna do Record `R` ou uma tupla de até 4, e o tipo que cada
/// linha vira.
pub trait Projection<R>: sealed::Sealed + Send {
    /// O valor de cada linha: o tipo da coluna, ou a tupla dos tipos.
    type Output: Send;
    #[doc(hidden)]
    fn columns(&self) -> Vec<&'static str>;
    #[doc(hidden)]
    fn decode(row: &Row, table: &str) -> Result<Self::Output, DbError>;
}

impl<R, T> sealed::Sealed for TypedColumn<R, T> {}

impl<R: Record, T: FieldType> Projection<R> for TypedColumn<R, T> {
    type Output = T;

    fn columns(&self) -> Vec<&'static str> {
        vec![self.name()]
    }

    fn decode(row: &Row, table: &str) -> Result<T, DbError> {
        row.get(table, "p0")
    }
}

macro_rules! tuples {
    ($(($($t:ident $v:ident $alias:literal),+)),* $(,)?) => {$(
        impl<R, $($t),+> sealed::Sealed for ($(TypedColumn<R, $t>,)+) {}

        impl<R: Record, $($t: FieldType),+> Projection<R> for ($(TypedColumn<R, $t>,)+) {
            type Output = ($($t,)+);

            fn columns(&self) -> Vec<&'static str> {
                let ($($v,)+) = self;
                vec![$($v.name()),+]
            }

            fn decode(row: &Row, table: &str) -> Result<Self::Output, DbError> {
                Ok(($(row.get::<$t>(table, $alias)?,)+))
            }
        }
    )*};
}

tuples!(
    (A a "p0", B b "p1"),
    (A a "p0", B b "p1", C c "p2"),
    (A a "p0", B b "p1", C c "p2", D d "p3"),
);

/// Consulta com projeção, criada por [`QueryOf::select`].
pub struct Selected<R, P> {
    query: QueryOf<R>,
    projection: P,
}

impl<R: Record, P> fmt::Debug for Selected<R, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Selected").field("query", &self.query).finish_non_exhaustive()
    }
}

impl<R: Record, P: Projection<R>> Selected<R, P> {
    pub(crate) fn new(query: QueryOf<R>, projection: P) -> Self {
        Self { query, projection }
    }

    /// As linhas, na ordem pedida, com só as colunas da projeção.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<P::Output>, DbError> {
        let (limit, offset) = self.query.limits();
        let columns = self.projection.columns();
        let rows = self.query.fetch_projection(exec.conn(), &columns, limit, offset).await?;
        rows.iter().map(|row| P::decode(row, R::TABLE)).collect()
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<P::Output>, DbError> {
        let (_, offset) = self.query.limits();
        let columns = self.projection.columns();
        let rows = self.query.fetch_projection(exec.conn(), &columns, Some(1), offset).await?;
        rows.first().map(|row| P::decode(row, R::TABLE)).transpose()
    }
}
