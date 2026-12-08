//! Projeções tipadas: `query.select(coluna, agregação ou tupla)` (ADR 0090) e agrupamento
//! com `group_by` (ADR 0091).

use std::fmt;
use std::marker::PhantomData;

use crate::error::DbError;
use crate::record::exec::Executor;
use crate::record::query::{HavingCond, Numeric, Operand, Ordered, QueryOf, TypedColumn};
use crate::record::upsert::Columns;
use crate::record::value::{FieldType, Row};
use crate::record::{Record, sql};

mod sealed {
    pub trait Sealed {}
}

/// Um item de projeção: uma coluna do Record `R` ou uma agregação sobre ela.
pub trait Item<R>: sealed::Sealed + Send {
    /// O valor lido.
    type Output: Send;
    #[doc(hidden)]
    fn expression(&self) -> String;
    /// A coluna, se o item for uma coluna solta (precisa estar no `group_by`).
    #[doc(hidden)]
    fn plain(&self) -> Option<&'static str>;
    #[doc(hidden)]
    fn decode(row: &Row, table: &str, alias: &str) -> Result<Self::Output, DbError>;
}

impl<R, T> sealed::Sealed for TypedColumn<R, T> {}

impl<R: Record, T: FieldType> Item<R> for TypedColumn<R, T> {
    type Output = T;

    fn expression(&self) -> String {
        sql::quote(self.name())
    }

    fn plain(&self) -> Option<&'static str> {
        Some(self.name())
    }

    fn decode(row: &Row, table: &str, alias: &str) -> Result<T, DbError> {
        row.get(table, alias)
    }
}

/// Uma agregação na projeção, criada por [`count_star`], [`count`], [`count_distinct`], [`sum`], [`avg`], [`min`] ou
/// [`max`] (ADR 0091).
pub struct Aggregate<R, O> {
    expression: String,
    _types: PhantomData<fn() -> (R, O)>,
}

impl<R, O> fmt::Debug for Aggregate<R, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Aggregate({})", self.expression)
    }
}

impl<R, O> sealed::Sealed for Aggregate<R, O> {}

impl<R: Record, O: FieldType> Item<R> for Aggregate<R, O> {
    type Output = O;

    fn expression(&self) -> String {
        self.expression.clone()
    }

    fn plain(&self) -> Option<&'static str> {
        None
    }

    fn decode(row: &Row, table: &str, alias: &str) -> Result<O, DbError> {
        row.get(table, alias)
    }
}

/// Condição de `HAVING` sobre uma agregação, criada por `count_star().gt(10)` (ADR 0092).
pub struct Having<R> {
    cond: HavingCond,
    _record: PhantomData<fn() -> R>,
}

impl<R> fmt::Debug for Having<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // O valor fica de fora: pode vir de quem chamou.
        write!(f, "Having({} {} ?)", self.cond.expression, self.cond.op)
    }
}

impl<R, O: FieldType> Aggregate<R, O> {
    fn compare(&self, op: &'static str, value: impl Operand<O::Base>) -> Having<R> {
        Having {
            cond: HavingCond { expression: self.expression.clone(), op, value: value.into_param() },
            _record: PhantomData,
        }
    }

    /// `agregação = valor`, para [`Selected::having`].
    pub fn eq(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare("=", value)
    }

    /// `agregação <> valor`.
    pub fn ne(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare("<>", value)
    }

    /// `agregação > valor`.
    pub fn gt(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare(">", value)
    }

    /// `agregação >= valor`.
    pub fn ge(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare(">=", value)
    }

    /// `agregação < valor`.
    pub fn lt(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare("<", value)
    }

    /// `agregação <= valor`.
    pub fn le(&self, value: impl Operand<O::Base>) -> Having<R> {
        self.compare("<=", value)
    }
}

fn aggregate<R, O>(expression: String) -> Aggregate<R, O> {
    Aggregate { expression, _types: PhantomData }
}

/// `COUNT(*)`: as linhas de cada grupo, como `i64`.
pub fn count_star<R>() -> Aggregate<R, i64> {
    aggregate("COUNT(*)".to_owned())
}

/// `COUNT(coluna)`: as linhas do grupo com a coluna preenchida (sem `NULL`), como `i64`
/// (ADR 0093).
pub fn count<R, T: FieldType>(column: TypedColumn<R, T>) -> Aggregate<R, i64> {
    aggregate(format!("COUNT({})", sql::quote(column.name())))
}

/// `COUNT(DISTINCT coluna)`: os valores diferentes do grupo, sem `NULL`, como `i64`
/// (ADR 0093).
pub fn count_distinct<R, T: FieldType>(column: TypedColumn<R, T>) -> Aggregate<R, i64> {
    aggregate(format!("COUNT(DISTINCT {})", sql::quote(column.name())))
}

/// `SUM(coluna)`: `Option<i64>` em colunas inteiras, `Option<f64>` nas fracionárias; `None`
/// se o grupo só tiver `NULL`.
pub fn sum<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<<T::Base as Numeric>::Sum>>
where
    T: FieldType,
    T::Base: Numeric,
{
    let cast = <T::Base as Numeric>::SUM_CAST;
    aggregate(format!("CAST(SUM({}) AS {cast})", sql::quote(column.name())))
}

/// `AVG(coluna)` como `Option<f64>`.
pub fn avg<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<f64>>
where
    T: FieldType,
    T::Base: Numeric,
{
    aggregate(format!("CAST(AVG({}) AS DOUBLE PRECISION)", sql::quote(column.name())))
}

/// `MIN(coluna)`, no tipo dela.
pub fn min<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<T::Base>>
where
    T: FieldType,
    T::Base: Ordered,
{
    aggregate(format!("MIN({})", sql::quote(column.name())))
}

/// `MAX(coluna)`, no tipo dela.
pub fn max<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<T::Base>>
where
    T: FieldType,
    T::Base: Ordered,
{
    aggregate(format!("MAX({})", sql::quote(column.name())))
}

/// O que `select` aceita: um item (coluna ou agregação) ou uma tupla de até 4, e o tipo que
/// cada linha vira.
pub trait Projection<R>: sealed::Sealed + Send {
    /// O valor de cada linha: o tipo do item, ou a tupla dos tipos.
    type Output: Send;
    #[doc(hidden)]
    fn expressions(&self) -> Vec<String>;
    #[doc(hidden)]
    fn plain(&self) -> Vec<Option<&'static str>>;
    #[doc(hidden)]
    fn decode(row: &Row, table: &str) -> Result<Self::Output, DbError>;
}

macro_rules! single {
    ($($ty:ident<$($p:ident),+> => $out:ty),* $(,)?) => {$(
        impl<R: Record, $($p: FieldType),+> Projection<R> for $ty<R, $($p),+> {
            type Output = $out;

            fn expressions(&self) -> Vec<String> {
                vec![Item::<R>::expression(self)]
            }

            fn plain(&self) -> Vec<Option<&'static str>> {
                vec![Item::<R>::plain(self)]
            }

            fn decode(row: &Row, table: &str) -> Result<Self::Output, DbError> {
                <Self as Item<R>>::decode(row, table, "p0")
            }
        }
    )*};
}

single!(TypedColumn<T> => T, Aggregate<O> => O);

macro_rules! tuples {
    ($(($($t:ident $v:ident $alias:literal),+)),* $(,)?) => {$(
        impl<$($t),+> sealed::Sealed for ($($t,)+) {}

        impl<R: Record, $($t: Item<R>),+> Projection<R> for ($($t,)+) {
            type Output = ($($t::Output,)+);

            fn expressions(&self) -> Vec<String> {
                let ($($v,)+) = self;
                vec![$($v.expression()),+]
            }

            fn plain(&self) -> Vec<Option<&'static str>> {
                let ($($v,)+) = self;
                vec![$($v.plain()),+]
            }

            fn decode(row: &Row, table: &str) -> Result<Self::Output, DbError> {
                Ok(($($t::decode(row, table, $alias)?,)+))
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
    group: Vec<&'static str>,
    having: Vec<HavingCond>,
}

impl<R: Record, P> fmt::Debug for Selected<R, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Selected").field("query", &self.query).field("group", &self.group).finish_non_exhaustive()
    }
}

impl<R: Record, P: Projection<R>> Selected<R, P> {
    pub(crate) fn new(query: QueryOf<R>, projection: P) -> Self {
        Self { query, projection, group: Vec::new(), having: Vec::new() }
    }

    /// Agrupa pelas colunas (`categories::id` ou `(a, b)`): uma linha por grupo, com as
    /// agregações da projeção calculadas em cada um (ADR 0091).
    #[must_use]
    pub fn group_by(mut self, columns: impl Columns<R>) -> Self {
        self.group = columns.names();
        self
    }

    /// Só os grupos que passam na condição (`count_star().gt(10)`), somada com `AND` às
    /// anteriores (ADR 0092). A agregação não precisa estar na projeção.
    #[must_use]
    pub fn having(mut self, condition: Having<R>) -> Self {
        self.having.push(condition.cond);
        self
    }

    /// `None` sem agrupamento nem agregação; senão, as colunas do grupo, depois de conferir
    /// que toda coluna solta da projeção e da ordem está nele.
    fn grouping(&self) -> Result<Option<&[&'static str]>, DbError> {
        let plain = self.projection.plain();
        let aggregated = plain.iter().any(Option::is_none);
        let invalid = |problem: String| DbError::InvalidGrouping { table: R::TABLE, problem };
        if self.group.is_empty() && !aggregated {
            if !self.having.is_empty() {
                return Err(invalid("`having` sem `group_by` nem agregação na projeção".to_owned()));
            }
            return Ok(None);
        }
        for column in plain.into_iter().flatten() {
            if !self.group.contains(&column) {
                return Err(invalid(format!(
                    "a coluna `{column}` está na projeção sem agregação; acrescente-a ao `group_by` ou agregue-a"
                )));
            }
        }
        for column in self.query.order_columns() {
            if !self.group.contains(&column) {
                return Err(invalid(format!("a ordem usa `{column}`, que não está no `group_by`")));
            }
        }
        Ok(Some(&self.group))
    }

    /// As linhas (ou os grupos), na ordem pedida.
    ///
    /// # Errors
    ///
    /// `RORS-DB-031` se uma coluna solta da projeção ou da ordem não estiver no `group_by`
    /// (havendo agrupamento ou agregação); os mesmos de [`QueryOf::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<P::Output>, DbError> {
        let (limit, offset) = self.query.limits();
        let rows = self.fetch(exec, limit, offset).await?;
        rows.iter().map(|row| P::decode(row, R::TABLE)).collect()
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Selected::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<P::Output>, DbError> {
        let (_, offset) = self.query.limits();
        let rows = self.fetch(exec, Some(1), offset).await?;
        rows.first().map(|row| P::decode(row, R::TABLE)).transpose()
    }

    async fn fetch<'e>(
        &self,
        exec: impl Executor<'e>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<Row>, DbError> {
        let grouped = self.grouping()?;
        let expressions = self.projection.expressions();
        self.query.fetch_projection(exec.conn(), &expressions, grouped, &self.having, limit, offset).await
    }
}
