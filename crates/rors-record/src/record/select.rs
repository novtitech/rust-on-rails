//! Projeções tipadas: `query.select(coluna, agregação ou tupla)` (ADR 0090) e agrupamento
//! com `group_by` (ADR 0091).

use std::fmt;
use std::marker::PhantomData;

use crate::db::Dialect;
use crate::error::DbError;
use crate::record::exec::Executor;
use crate::record::query::{
    Direction, HavingCond, MAX_DEPTH, Numeric, Operand, Order, OrderTerm, Ordered, ProjectionShape, QueryOf,
    QueryOrder, SqlBuf, TypedColumn, window_order_sql,
};
use crate::record::upsert::Columns;
use crate::record::value::{FieldType, Param, Row};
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
    /// Se o item é uma função de janela (ADR 0108), que não agrupa as linhas.
    #[doc(hidden)]
    fn windowed(&self) -> bool {
        false
    }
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
    function: AggregateSql,
    _types: PhantomData<fn() -> (R, O)>,
}

/// As partes de uma agregação, guardadas separadas para a coluna ganhar o apelido do lado no
/// join (ADRs 0276 e 0277).
#[derive(Clone, Copy, Debug)]
pub(crate) struct AggregateSql {
    /// O começo da função, até o parêntese (`SUM(`, `COUNT(DISTINCT `).
    head: &'static str,
    /// A coluna; `None` no `COUNT(*)`.
    column: Option<&'static str>,
    /// O tipo do `CAST` que fixa o resultado nos dois bancos (`sum`, `avg`).
    cast: Option<&'static str>,
}

impl AggregateSql {
    /// A função sem o `CAST`, com a coluna qualificada pelo apelido `side` quando houver.
    fn function(&self, side: Option<&str>) -> String {
        match (self.column, side) {
            (None, _) => format!("{}*)", self.head),
            (Some(column), None) => format!("{}{})", self.head, sql::quote(column)),
            (Some(column), Some(side)) => format!("{}{}.{})", self.head, sql::quote(side), sql::quote(column)),
        }
    }

    /// A expressão completa, com o `CAST`.
    pub(crate) fn sql_on(&self, side: Option<&str>) -> String {
        self.wrapped(&self.function(side))
    }

    fn wrapped(&self, inner: &str) -> String {
        match self.cast {
            Some(cast) => format!("CAST({inner} AS {cast})"),
            None => inner.to_owned(),
        }
    }
}

impl<R, O> fmt::Debug for Aggregate<R, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Aggregate({})", self.sql_on(None))
    }
}

impl<R, O> sealed::Sealed for Aggregate<R, O> {}

impl<R: Record, O: FieldType> Item<R> for Aggregate<R, O> {
    type Output = O;

    fn expression(&self) -> String {
        self.sql_on(None)
    }

    fn plain(&self) -> Option<&'static str> {
        None
    }

    fn decode(row: &Row, table: &str, alias: &str) -> Result<O, DbError> {
        row.get(table, alias)
    }
}

impl<R, O> Aggregate<R, O> {
    /// A expressão completa, com o `CAST`; a coluna leva o apelido `side` quando houver (no
    /// join, ADR 0276).
    pub(crate) fn sql_on(&self, side: Option<&str>) -> String {
        self.function.sql_on(side)
    }

    /// Ordem crescente pela agregação, com os nulos no fim, para o `order` de uma projeção
    /// agrupada (ADR 0278): `count_star().asc()`.
    pub fn asc(&self) -> AggregateOrder<R> {
        AggregateOrder { function: self.function, direction: Direction::Asc, _record: PhantomData }
    }

    /// Ordem decrescente pela agregação, com os nulos no começo (ADR 0278):
    /// `sum(posts::views).desc()`.
    pub fn desc(&self) -> AggregateOrder<R> {
        AggregateOrder { function: self.function, direction: Direction::Desc, _record: PhantomData }
    }

    /// A agregação como função de janela: calculada sobre a partição de cada linha, sem
    /// agrupar (ADR 0108). `count_star().over(partition_by(posts::author_id))` dá, em cada
    /// post, quantos posts o autor tem.
    pub fn over(self, over: Over<R>) -> Window<R, O> {
        let windowed = format!("{} OVER ({})", self.function.function(None), over.sql(false));
        Window { expression: self.function.wrapped(&windowed), _types: PhantomData }
    }
}

/// A partição e a ordem de uma função de janela, criadas por [`partition_by`] ou
/// [`order_by`] (ADR 0108).
pub struct Over<R> {
    partition: Vec<&'static str>,
    order: Vec<Order<R>>,
}

impl<R> fmt::Debug for Over<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Over").field("partition", &self.partition).field("order", &self.order).finish()
    }
}

/// Janela que reinicia a cada valor das colunas (`posts::author_id` ou `(a, b)`).
pub fn partition_by<R>(columns: impl Columns<R>) -> Over<R> {
    Over { partition: columns.names(), order: Vec::new() }
}

/// Janela sobre todas as linhas, na ordem pedida: um critério ou uma tupla deles (ADR 0292).
pub fn order_by<R>(order: impl QueryOrder<R>) -> Over<R> {
    let mut orders = Vec::new();
    order.__push(&mut orders);
    Over { partition: Vec::new(), order: orders }
}

impl<R> Over<R> {
    /// Mais um critério de ordem dentro da janela, ou uma tupla deles (ADR 0292).
    #[must_use]
    pub fn order(mut self, order: impl QueryOrder<R>) -> Self {
        order.__push(&mut self.order);
        self
    }

    /// `PARTITION BY … ORDER BY …`; com `tie_break`, o `id` desempata no fim.
    fn sql(&self, tie_break: bool) -> String {
        let mut out = String::new();
        if !self.partition.is_empty() {
            let columns: Vec<String> = self.partition.iter().map(|c| sql::quote(c)).collect();
            out.push_str(&format!("PARTITION BY {}", columns.join(", ")));
        }
        if !self.order.is_empty() || tie_break {
            out.push_str(&window_order_sql(&self.order, tie_break));
        }
        out.trim_start().to_owned()
    }
}

/// Uma função de janela na projeção (ADR 0108), criada por [`row_number`], [`rank`],
/// [`dense_rank`] ou `agregação.over(..)`. Não agrupa: cada linha continua na resposta.
pub struct Window<R, O> {
    expression: String,
    _types: PhantomData<fn() -> (R, O)>,
}

impl<R, O> fmt::Debug for Window<R, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Window({})", self.expression)
    }
}

impl<R, O> sealed::Sealed for Window<R, O> {}

impl<R: Record, O: FieldType> Item<R> for Window<R, O> {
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

    fn windowed(&self) -> bool {
        true
    }
}

/// Uma função de janela sem argumentos, à espera do `over`.
pub struct Ranking<R> {
    function: &'static str,
    tie_break: bool,
    _record: PhantomData<fn() -> R>,
}

impl<R> fmt::Debug for Ranking<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}()", self.function)
    }
}

impl<R> Ranking<R> {
    /// A janela da função: `row_number().over(partition_by(..).order(..))`.
    pub fn over(self, over: Over<R>) -> Window<R, i64> {
        Window { expression: format!("{}() OVER ({})", self.function, over.sql(self.tie_break)), _types: PhantomData }
    }
}

/// `ROW_NUMBER()`: a posição da linha na janela, a partir de 1. Empates na ordem pedida são
/// desfeitos pelo `id`, para o número não mudar entre execuções.
pub fn row_number<R>() -> Ranking<R> {
    Ranking { function: "ROW_NUMBER", tie_break: true, _record: PhantomData }
}

/// `RANK()`: a posição na janela, com empates na mesma posição e saltos depois deles
/// (1, 1, 3).
pub fn rank<R>() -> Ranking<R> {
    Ranking { function: "RANK", tie_break: false, _record: PhantomData }
}

/// `DENSE_RANK()`: como [`rank`], sem saltos depois dos empates (1, 1, 2).
pub fn dense_rank<R>() -> Ranking<R> {
    Ranking { function: "DENSE_RANK", tie_break: false, _record: PhantomData }
}

/// Critério de ordem por uma agregação, criado por `agregação.asc()` ou `.desc()` (ADR 0278).
pub struct AggregateOrder<R> {
    function: AggregateSql,
    direction: Direction,
    _record: PhantomData<fn() -> R>,
}

impl<R> fmt::Debug for AggregateOrder<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AggregateOrder({} {:?})", self.function.sql_on(None), self.direction)
    }
}

impl<R> AggregateOrder<R> {
    /// A agregação e a direção (para o join, ADR 0278).
    pub(crate) fn parts(&self) -> (AggregateSql, Direction) {
        (self.function, self.direction)
    }
}

impl<R> sealed::Sealed for AggregateOrder<R> {}
impl<R> sealed::Sealed for Order<R> {}

/// Critério aceito pelo [`Selected::order`]: a ordem por uma coluna (`posts::title.asc()`) ou
/// por uma agregação (`count_star().desc()`; ADR 0278), ou uma tupla de dois a quatro deles,
/// na ordem da tupla (ADR 0291).
pub trait SelectOrder<R>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply<P>(&self, selected: &mut Selected<R, P>);
}

impl<R> SelectOrder<R> for Order<R> {
    fn __apply<P>(&self, selected: &mut Selected<R, P>) {
        let (column, direction) = self.parts();
        selected.order.push(OrderTerm::Column(column, direction));
    }
}

impl<R> SelectOrder<R> for AggregateOrder<R> {
    fn __apply<P>(&self, selected: &mut Selected<R, P>) {
        selected.order.push(OrderTerm::Aggregate(self.function, self.direction));
    }
}

macro_rules! select_order_tuple {
    ($($t:ident $v:ident),+) => {
        impl<R, $($t: SelectOrder<R>),+> SelectOrder<R> for ($($t,)+) {
            fn __apply<P>(&self, selected: &mut Selected<R, P>) {
                let ($($v,)+) = self;
                $($v.__apply(selected);)+
            }
        }
    };
}

select_order_tuple!(A a, B b);
select_order_tuple!(A a, B b, C c);
select_order_tuple!(A a, B b, C c, D d);

/// Condição de `HAVING` sobre uma agregação, criada por `count_star().gt(10)` (ADR 0092) e
/// combinada com [`Having::and`], [`Having::or`] e [`Having::not`] (ADR 0279).
pub struct Having<R> {
    node: HavingNode,
    /// A profundidade da árvore, limitada como a do `Expr`.
    depth: u16,
    _record: PhantomData<fn() -> R>,
}

/// A árvore da condição, com as agregações em partes, para a coluna ganhar o apelido do lado
/// no join (ADR 0277).
#[derive(Clone, Debug)]
enum HavingNode {
    Compare { function: AggregateSql, op: &'static str, value: Param },
    And(Vec<HavingNode>),
    Or(Vec<HavingNode>),
    Not(Box<HavingNode>),
    TooDeep,
}

impl HavingNode {
    /// A condição pronta, com a coluna de cada agregação qualificada por `side` quando houver.
    fn cond(&self, side: Option<&str>) -> HavingCond {
        match self {
            Self::Compare { function, op, value } => {
                HavingCond::Compare { expression: function.sql_on(side), op, value: value.clone() }
            }
            Self::And(items) => HavingCond::And(items.iter().map(|i| i.cond(side)).collect()),
            Self::Or(items) => HavingCond::Or(items.iter().map(|i| i.cond(side)).collect()),
            Self::Not(inner) => HavingCond::Not(Box::new(inner.cond(side))),
            Self::TooDeep => HavingCond::TooDeep,
        }
    }
}

impl<R> Having<R> {
    fn nested(node: HavingNode, depth: u16) -> Self {
        let (node, depth) = if depth > MAX_DEPTH { (HavingNode::TooDeep, 1) } else { (node, depth) };
        Self { node, depth, _record: PhantomData }
    }

    /// A condição com a coluna de cada agregação qualificada pelo apelido `side` (no join, ADR
    /// 0277) ou sem apelido.
    pub(crate) fn cond_on(&self, side: Option<&str>) -> HavingCond {
        self.node.cond(side)
    }

    /// `AND`/`OR` n-ários: `a.or(b).or(c)` não aumenta a profundidade.
    fn join(self, other: Having<R>, or: bool) -> Having<R> {
        let (mut items, mut deepest) = match self.node {
            HavingNode::And(children) if !or => (children, self.depth - 1),
            HavingNode::Or(children) if or => (children, self.depth - 1),
            node => (vec![node], self.depth),
        };
        match other.node {
            HavingNode::And(children) if !or => {
                deepest = deepest.max(other.depth - 1);
                items.extend(children);
            }
            HavingNode::Or(children) if or => {
                deepest = deepest.max(other.depth - 1);
                items.extend(children);
            }
            node => {
                deepest = deepest.max(other.depth);
                items.push(node);
            }
        }
        Self::nested(if or { HavingNode::Or(items) } else { HavingNode::And(items) }, deepest + 1)
    }

    /// As duas condições (ADR 0279).
    #[must_use]
    pub fn and(self, other: Having<R>) -> Having<R> {
        self.join(other, false)
    }

    /// Uma das duas condições (ADR 0279): `count_star().gt(10).or(sum(posts::views).ge(1000))`.
    #[must_use]
    pub fn or(self, other: Having<R>) -> Having<R> {
        self.join(other, true)
    }

    /// A negação (`NOT`, ADR 0279). Como no SQL, uma comparação com `NULL` continua falsa
    /// negada.
    #[must_use]
    #[expect(clippy::should_implement_trait, reason = "lê como SQL: `count_star().gt(1).not()`")]
    pub fn not(self) -> Having<R> {
        if matches!(self.node, HavingNode::TooDeep) {
            return self;
        }
        Self::nested(HavingNode::Not(Box::new(self.node)), self.depth + 1)
    }
}

impl<R> fmt::Debug for Having<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Os valores ficam de fora (`?`): podem vir de quem chamou.
        let mut out = SqlBuf::new(Dialect::Sqlite);
        out.having_cond(&self.cond_on(None));
        write!(f, "Having({})", out.text.trim())
    }
}

impl<R, O: FieldType> Aggregate<R, O> {
    fn compare(&self, op: &'static str, value: impl Operand<O::Base>) -> Having<R> {
        Having::nested(HavingNode::Compare { function: self.function, op, value: value.into_param() }, 1)
    }

    /// `agregação = valor`, para [`Selected::having`] e [`JoinedSelect::having`](crate::record::JoinedSelect::having).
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

fn aggregate<R, O>(head: &'static str, column: Option<&'static str>) -> Aggregate<R, O> {
    Aggregate { function: AggregateSql { head, column, cast: None }, _types: PhantomData }
}

fn cast_aggregate<R, O>(head: &'static str, column: &'static str, cast: &'static str) -> Aggregate<R, O> {
    Aggregate { function: AggregateSql { head, column: Some(column), cast: Some(cast) }, _types: PhantomData }
}

/// `COUNT(*)`: as linhas de cada grupo, como `i64`.
pub fn count_star<R>() -> Aggregate<R, i64> {
    aggregate("COUNT(", None)
}

/// `COUNT(coluna)`: as linhas do grupo com a coluna preenchida (sem `NULL`), como `i64`
/// (ADR 0093).
pub fn count<R, T: FieldType>(column: TypedColumn<R, T>) -> Aggregate<R, i64> {
    aggregate("COUNT(", Some(column.name()))
}

/// `COUNT(DISTINCT coluna)`: os valores diferentes do grupo, sem `NULL`, como `i64`
/// (ADR 0093).
pub fn count_distinct<R, T: FieldType>(column: TypedColumn<R, T>) -> Aggregate<R, i64> {
    aggregate("COUNT(DISTINCT ", Some(column.name()))
}

/// `SUM(coluna)`: `Option<i64>` em colunas inteiras, `Option<f64>` nas fracionárias; `None`
/// se o grupo só tiver `NULL`.
pub fn sum<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<<T::Base as Numeric>::Sum>>
where
    T: FieldType,
    T::Base: Numeric,
{
    let cast = <T::Base as Numeric>::SUM_CAST;
    cast_aggregate("SUM(", column.name(), cast)
}

/// `AVG(coluna)` como `Option<f64>`.
pub fn avg<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<f64>>
where
    T: FieldType,
    T::Base: Numeric,
{
    cast_aggregate("AVG(", column.name(), "DOUBLE PRECISION")
}

/// `MIN(coluna)`, no tipo dela.
pub fn min<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<T::Base>>
where
    T: FieldType,
    T::Base: Ordered,
{
    aggregate("MIN(", Some(column.name()))
}

/// `MAX(coluna)`, no tipo dela.
pub fn max<R, T>(column: TypedColumn<R, T>) -> Aggregate<R, Option<T::Base>>
where
    T: FieldType,
    T::Base: Ordered,
{
    aggregate("MAX(", Some(column.name()))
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
    /// Quais itens são funções de janela.
    #[doc(hidden)]
    fn windowed(&self) -> Vec<bool>;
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

            fn windowed(&self) -> Vec<bool> {
                vec![Item::<R>::windowed(self)]
            }
        }
    )*};
}

single!(TypedColumn<T> => T, Aggregate<O> => O, Window<O> => O);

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

            fn windowed(&self) -> Vec<bool> {
                let ($($v,)+) = self;
                vec![$($v.windowed()),+]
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
    /// A ordem pedida depois do `select`, depois da ordem da consulta (ADR 0278).
    order: Vec<OrderTerm>,
}

impl<R: Record, P> fmt::Debug for Selected<R, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Selected").field("query", &self.query).field("group", &self.group).finish_non_exhaustive()
    }
}

impl<R: Record, P: Projection<R>> Selected<R, P> {
    pub(crate) fn new(query: QueryOf<R>, projection: P) -> Self {
        Self { query, projection, group: Vec::new(), having: Vec::new(), order: Vec::new() }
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
        self.having.push(condition.cond_on(None));
        self
    }

    /// Acrescenta um critério de ordem, depois dos pedidos antes do `select`: uma coluna
    /// (`posts::title.asc()`) ou uma agregação (`count_star().desc()`), que exige agrupamento
    /// ou agregação na projeção (ADR 0278).
    ///
    /// ```ignore
    /// let top = Post::query()
    ///     .select((posts::author_id, count_star()))
    ///     .group_by(posts::author_id)
    ///     .order(count_star().desc())
    ///     .all(&db)
    ///     .await?;
    /// ```
    #[must_use]
    pub fn order(mut self, order: impl SelectOrder<R>) -> Self {
        order.__apply(&mut self);
        self
    }

    /// `None` sem agrupamento nem agregação; senão, as colunas do grupo, depois de conferir
    /// que toda coluna solta da projeção e da ordem está nele.
    fn grouping(&self) -> Result<Option<&[&'static str]>, DbError> {
        let windowed = self.projection.windowed();
        let plain = self.projection.plain();
        let invalid = |problem: String| DbError::InvalidGrouping { table: R::TABLE, problem };
        let aggregated = plain.iter().zip(&windowed).any(|(column, window)| column.is_none() && !window);
        let by_aggregate = self.order.iter().any(|t| matches!(t, OrderTerm::Aggregate(..)));
        if windowed.contains(&true) {
            // Uma janela não agrupa: as colunas soltas ficam como estão (ADR 0108).
            if aggregated || by_aggregate || !self.group.is_empty() || !self.having.is_empty() {
                return Err(invalid(
                    "função de janela com agregação, `group_by`, `having` ou ordem por agregação; agrupe numa \
                     consulta e calcule a janela em outra"
                        .to_owned(),
                ));
            }
            return Ok(None);
        }
        if self.group.is_empty() && !aggregated {
            if !self.having.is_empty() {
                return Err(invalid("`having` sem `group_by` nem agregação na projeção".to_owned()));
            }
            if by_aggregate {
                return Err(invalid("ordem por agregação sem `group_by` nem agregação na projeção".to_owned()));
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
        let ordered = self.order.iter().filter_map(|t| match t {
            OrderTerm::Column(column, _) => Some(*column),
            OrderTerm::Aggregate(..) => None,
        });
        for column in self.query.order_columns().chain(ordered) {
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
        let shape = ProjectionShape { grouped, having: &self.having, order: &self.order };
        self.query.fetch_projection(exec.conn(), &expressions, &shape, limit, offset).await
    }
}
