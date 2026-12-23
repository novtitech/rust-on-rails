//! Nível 2: query builder com colunas tipadas (M2.3, ADR 0005).
//!
//! O `#[derive(Record)]` gera, ao lado do struct, um módulo com o nome da tabela e uma
//! [`TypedColumn`] por campo. Uma [`Expr`] guarda o Record no tipo (filtrar `Category` com uma
//! coluna de `Product` não compila), mas o corpo é apagado, então filtros dinâmicos não
//! mudam o tipo da [`QueryOf`].
//!
//! ```ignore
//! let page = Category::query()
//!     .filter(categories::name.icontains(&term))
//!     .order(categories::name.asc())
//!     .paginate(1, 20, &ctx.db())
//!     .await?;
//! ```

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::db::Dialect;
use crate::error::DbError;
use crate::record::audit::{self, AuditAction, Scoped};
use crate::record::exec::{Conn, Executor};
use crate::record::select::AggregateSql;
use crate::record::tenant::{self, TenantScope};
use crate::record::value::{FieldType, Param};
use crate::record::{MAX_PAGE_SIZE, Record, Write, ops, sql, write_error};

mod sealed {
    pub trait Sealed {}
}

// -------------------------------------------------------------------------------------------
// Colunas e operandos
// -------------------------------------------------------------------------------------------

/// Coluna `T` da tabela do Record `R`, gerada pelo `#[derive(Record)]` (`categories::name`).
pub struct TypedColumn<R, T> {
    name: &'static str,
    _types: PhantomData<fn() -> (R, T)>,
}

impl<R, T> Clone for TypedColumn<R, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R, T> Copy for TypedColumn<R, T> {}

impl<R, T> fmt::Debug for TypedColumn<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TypedColumn({})", self.name)
    }
}

impl<R, T> TypedColumn<R, T> {
    /// Nome da coluna no banco.
    pub const fn name(self) -> &'static str {
        self.name
    }
}

/// Valor aceito numa comparação com uma coluna de tipo `T`: o próprio `T` ou uma referência a
/// ele e, em colunas de texto, `&str`. Numa coluna `Option<T>`, o operando é `T` (para `NULL`,
/// use `is_null`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` não pode ser comparado com uma coluna do tipo `{T}`",
    note = "o operando tem o tipo da coluna (ou `&str` em colunas de texto); numa coluna `Option<T>`, passe `T`",
    note = "para comparar com NULL, use `coluna.is_null()` ou `coluna.is_not_null()`"
)]
pub trait Operand<T>: sealed::Sealed + Send {
    #[doc(hidden)]
    fn into_param(self) -> Param;
}

impl<T: FieldType> sealed::Sealed for T {}

impl<T: FieldType> Operand<T> for T {
    fn into_param(self) -> Param {
        FieldType::into_param(self)
    }
}

impl sealed::Sealed for &str {}

impl Operand<String> for &str {
    fn into_param(self) -> Param {
        Param::Text(self.to_owned())
    }
}

impl sealed::Sealed for &String {}

/// `col.eq(&valor)` e `col.eq_any(&lista)` para os tipos `Copy`.
macro_rules! by_reference {
    ($($ty:ty),* $(,)?) => {$(
        impl sealed::Sealed for &$ty {}

        impl Operand<$ty> for &$ty {
            fn into_param(self) -> Param {
                FieldType::into_param(*self)
            }
        }
    )*};
}

by_reference!(bool, i16, i32, i64, f32, f64, crate::record::Timestamp, crate::record::Date);

impl<T: 'static> sealed::Sealed for &crate::record::Id<T> {}

impl<T: 'static> Operand<crate::record::Id<T>> for &crate::record::Id<T> {
    fn into_param(self) -> Param {
        FieldType::into_param(*self)
    }
}

impl Operand<String> for &String {
    fn into_param(self) -> Param {
        Param::Text(self.clone())
    }
}

impl<R: Record, T: FieldType> TypedColumn<R, T> {
    fn compare(self, op: &'static str, value: impl Operand<T::Base>) -> Expr<R> {
        Expr::new(Node::Compare { column: self.name, op, value: value.into_param() })
    }

    /// `coluna IN (SELECT <coluna_da_outra> FROM <outra> WHERE <filtros>)`: as linhas cujo
    /// valor aparece na coluna de outra consulta (ADR 0094). Só os filtros da subconsulta
    /// contam; ordem, limite e deslocamento são ignorados. `NULL` nunca está no conjunto: com
    /// `.not()`, uma linha com a coluna `NULL` entra no resultado (lógica de dois valores, sem
    /// a armadilha do `NOT IN` com `NULL`).
    ///
    /// ```ignore
    /// Product::query().filter(products::category_id.in_query(Category::query().filter(categories::featured.eq(true)), categories::id))
    /// ```
    pub fn in_query<S: Record, U: FieldType<Base = T::Base>>(
        self,
        query: QueryOf<S>,
        column: TypedColumn<S, U>,
    ) -> Expr<R> {
        Expr::subquery((self.name, true), S::TABLE, column.name, true, query.into_filter())
    }

    /// `coluna = valor`.
    pub fn eq(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare("=", value)
    }

    /// `coluna <> valor` (como no SQL, linhas com `NULL` não entram).
    pub fn ne(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare("<>", value)
    }

    /// `coluna > valor`.
    pub fn gt(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare(">", value)
    }

    /// `coluna >= valor`.
    pub fn ge(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare(">=", value)
    }

    /// `coluna < valor`.
    pub fn lt(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare("<", value)
    }

    /// `coluna <= valor`.
    pub fn le(self, value: impl Operand<T::Base>) -> Expr<R> {
        self.compare("<=", value)
    }

    /// `coluna BETWEEN min AND max` (inclui os extremos).
    pub fn between(self, min: impl Operand<T::Base>, max: impl Operand<T::Base>) -> Expr<R> {
        Expr::new(Node::Between { column: self.name, min: min.into_param(), max: max.into_param() })
    }

    /// `coluna IN (...)`. Uma lista vazia é sempre falsa. Cada valor é um parâmetro: listas
    /// acima do limite do banco dão `RORS-DB-015`.
    pub fn eq_any<I>(self, values: I) -> Expr<R>
    where
        I: IntoIterator,
        I::Item: Operand<T::Base>,
    {
        Expr::new(Node::In { column: self.name, values: values.into_iter().map(Operand::into_param).collect() })
    }

    /// Ordem crescente (`NULL` por último, nos dois dialetos).
    pub fn asc(self) -> Order<R> {
        Order::new(self.name, Direction::Asc)
    }

    /// Ordem decrescente (`NULL` primeiro, nos dois dialetos).
    pub fn desc(self) -> Order<R> {
        Order::new(self.name, Direction::Desc)
    }

    /// Ordem na direção `sort`: [`Self::asc`] ou [`Self::desc`]. Serve à ordenação pedida pelo
    /// cliente (`?sort=-created_at`, ADR 0179), cuja direção só se sabe na requisição.
    pub fn by(self, sort: Sort) -> Order<R> {
        match sort {
            Sort::Asc => self.asc(),
            Sort::Desc => self.desc(),
        }
    }
}

impl<R: Record, T: FieldType> TypedColumn<R, Option<T>> {
    /// `coluna IS NULL`.
    pub fn is_null(self) -> Expr<R> {
        Expr::new(Node::Null { column: self.name, negated: false })
    }

    /// `coluna IS NOT NULL`.
    pub fn is_not_null(self) -> Expr<R> {
        Expr::new(Node::Null { column: self.name, negated: true })
    }
}

// -------------------------------------------------------------------------------------------
// Atribuições de `update_all` (ADR 0085)
// -------------------------------------------------------------------------------------------

/// Uma atribuição de [`QueryOf::update_all`], criada por `coluna.set(v)`, `coluna.increment(n)`
/// ou `coluna.decrement(n)`.
pub struct Assign<R> {
    column: &'static str,
    op: AssignOp,
    value: Param,
    _record: PhantomData<fn() -> R>,
}

impl<R> fmt::Debug for Assign<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // O valor fica de fora: pode ser um dado pessoal.
        write!(f, "Assign({} {:?})", self.column, self.op)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssignOp {
    Set,
    Add,
    Sub,
}

mod aggregate {
    pub trait Sealed {}
}

/// Tipo de coluna numérico: aceita `increment`, `decrement`, `sum` e `avg` (ADRs 0085 e 0086).
///
/// Implementado para `i16`, `i32`, `i64`, `f32` e `f64`; não pode ser implementado fora do
/// framework.
pub trait Numeric: aggregate::Sealed + FieldType {
    /// O tipo da soma: `i64` para inteiros, `f64` para fracionários.
    type Sum: FieldType;
    #[doc(hidden)]
    const SUM_CAST: &'static str;
}

/// Tipo de coluna com ordem: aceita `min` e `max` (ADR 0086).
///
/// Implementado para os números, `String`, `Timestamp`, `Date` e `Id<T>`; `bool` e bytes ficam
/// de fora (o PostgreSQL não tem `MIN`/`MAX` para eles).
pub trait Ordered: aggregate::Sealed + FieldType {}

macro_rules! numeric {
    ($($ty:ty => $sum:ty, $cast:literal),* $(,)?) => {$(
        impl aggregate::Sealed for $ty {}
        impl Numeric for $ty {
            type Sum = $sum;
            const SUM_CAST: &'static str = $cast;
        }
        impl Ordered for $ty {}
    )*};
}

numeric!(
    i16 => i64, "BIGINT",
    i32 => i64, "BIGINT",
    i64 => i64, "BIGINT",
    f32 => f64, "DOUBLE PRECISION",
    f64 => f64, "DOUBLE PRECISION",
);

impl aggregate::Sealed for String {}
impl Ordered for String {}
impl aggregate::Sealed for crate::record::Timestamp {}
impl Ordered for crate::record::Timestamp {}
impl aggregate::Sealed for crate::record::Date {}
impl Ordered for crate::record::Date {}
impl<T: 'static> aggregate::Sealed for crate::record::Id<T> {}
impl<T: 'static> Ordered for crate::record::Id<T> {}

impl<R: Record, T: FieldType> TypedColumn<R, T> {
    fn assign(self, op: AssignOp, value: Param) -> Assign<R> {
        Assign { column: self.name, op, value, _record: PhantomData }
    }

    /// `coluna = valor`, para [`QueryOf::update_all`]. Numa coluna `Option<T>`, `None` grava
    /// `NULL`.
    pub fn set(self, value: impl Into<T>) -> Assign<R> {
        self.assign(AssignOp::Set, FieldType::into_param(value.into()))
    }
}

impl<R: Record, T: FieldType> TypedColumn<R, T>
where
    T::Base: Numeric,
{
    /// `coluna = coluna + n`, no próprio comando SQL (sem ler antes): um contador que não perde
    /// incrementos concorrentes. Em `NULL`, continua `NULL`.
    pub fn increment(self, n: T::Base) -> Assign<R> {
        self.assign(AssignOp::Add, FieldType::into_param(n))
    }

    /// `coluna = coluna - n`, como [`TypedColumn::increment`].
    pub fn decrement(self, n: T::Base) -> Assign<R> {
        self.assign(AssignOp::Sub, FieldType::into_param(n))
    }
}

impl<R: Record, T: FieldType<Base = String>> TypedColumn<R, T> {
    fn text(self, needle: impl Operand<String>, mode: TextMode) -> Expr<R> {
        Expr::new(Node::Text { column: self.name, needle: needle.into_param(), mode })
    }

    /// O texto contém `termo`, diferenciando maiúsculas. `%` e `_` não são curingas.
    pub fn contains(self, term: impl Operand<String>) -> Expr<R> {
        self.text(term, TextMode::Contains)
    }

    /// O texto contém `termo`, sem diferenciar maiúsculas (no SQLite, só letras ASCII).
    pub fn icontains(self, term: impl Operand<String>) -> Expr<R> {
        self.text(term, TextMode::IContains)
    }

    /// O texto começa com `prefixo`, diferenciando maiúsculas.
    pub fn starts_with(self, prefix: impl Operand<String>) -> Expr<R> {
        self.text(prefix, TextMode::StartsWith)
    }
}

// -------------------------------------------------------------------------------------------
// Expressões e ordem
// -------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextMode {
    Contains,
    IContains,
    StartsWith,
}

#[derive(Clone)]
enum Node {
    Compare {
        column: &'static str,
        op: &'static str,
        value: Param,
    },
    Between {
        column: &'static str,
        min: Param,
        max: Param,
    },
    In {
        column: &'static str,
        values: Vec<Param>,
    },
    Null {
        column: &'static str,
        negated: bool,
    },
    Text {
        column: &'static str,
        needle: Param,
        mode: TextMode,
    },
    /// `coluna IN (SELECT seleção FROM tabela WHERE ...)`: filtro por associação (ADR 0006).
    /// Com `not_null`, a subconsulta descarta `seleção` nula (sem isso, `NOT IN` sobre uma
    /// lista com `NULL` nunca é verdadeiro). Com `nullable_column`, vira
    /// `(coluna IS NOT NULL AND coluna IN (...))`: negada, a linha de chave nula entra.
    Subquery {
        column: &'static str,
        nullable_column: bool,
        table: &'static str,
        select: &'static str,
        not_null: bool,
        filter: Option<Box<Node>>,
    },
    /// `AND`/`OR` n-ários: `a.or(b).or(c)` (ou `filter` em laço) não aumenta a profundidade.
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    /// Aninhamento acima de [`MAX_DEPTH`]: a subárvore é descartada e a consulta falha com
    /// `RORS-DB-017` ao executar.
    TooDeep,
}

/// Maior profundidade de uma condição. A árvore é percorrida (montagem do SQL, `Debug`,
/// `Drop`) por recursão: sem limite, uma condição montada em laço a partir da entrada estoura
/// a pilha e derruba o processo.
pub(crate) const MAX_DEPTH: u16 = 32;

/// Condição booleana sobre as colunas do Record `R`, usada em [`QueryOf::filter`].
pub struct Expr<R> {
    node: Node,
    depth: u16,
    _record: PhantomData<fn() -> R>,
}

impl<R> Clone for Expr<R> {
    fn clone(&self) -> Self {
        Self { node: self.node.clone(), depth: self.depth, _record: PhantomData }
    }
}

/// Mostra o SQL com `?` no lugar dos valores (que podem ser dados pessoais).
impl<R> fmt::Debug for Expr<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = SqlBuf::new(Dialect::Sqlite);
        out.node(&self.node);
        write!(f, "Expr({})", out.text)
    }
}

impl<R> Expr<R> {
    fn new(node: Node) -> Self {
        Self { node, depth: 1, _record: PhantomData }
    }

    fn nested(node: Node, depth: u16) -> Self {
        if depth > MAX_DEPTH { Self::new(Node::TooDeep) } else { Self { node, depth, _record: PhantomData } }
    }

    /// `coluna = valor`, sem coluna tipada (chave estrangeira de uma associação).
    pub(crate) fn key_eq(column: &'static str, value: Param) -> Self {
        Self::new(Node::Compare { column, op: "=", value })
    }

    /// `coluna IN (valores)`, sem coluna tipada (carregamento antecipado).
    pub(crate) fn key_in(column: &'static str, values: Vec<Param>) -> Self {
        Self::new(Node::In { column, values })
    }

    /// `coluna IN (SELECT seleção FROM tabela [WHERE condição])`, com a condição sobre as
    /// colunas de outro Record. A subconsulta conta na profundidade.
    pub(crate) fn subquery<T>(
        (column, nullable_column): (&'static str, bool),
        table: &'static str,
        select: &'static str,
        not_null: bool,
        condition: Option<Expr<T>>,
    ) -> Self {
        let node = |filter| Node::Subquery { column, nullable_column, table, select, not_null, filter };
        match condition {
            None => Self::new(node(None)),
            Some(inner) if matches!(inner.node, Node::TooDeep) => Self::new(Node::TooDeep),
            Some(inner) => Self::nested(node(Some(Box::new(inner.node))), inner.depth + 1),
        }
    }

    fn join(self, other: Expr<R>, or: bool) -> Expr<R> {
        if matches!(self.node, Node::TooDeep) || matches!(other.node, Node::TooDeep) {
            return Self::new(Node::TooDeep);
        }
        // O vetor do operando da esquerda é reaproveitado: `a.or(b).or(c)...` em laço é linear.
        let Expr { node: left, depth: left_depth, .. } = self;
        let (mut items, mut deepest) = match left {
            Node::And(children) if !or => (children, left_depth - 1),
            Node::Or(children) if or => (children, left_depth - 1),
            node => (vec![node], left_depth),
        };
        let Expr { node: right, depth: right_depth, .. } = other;
        match right {
            Node::And(children) if !or => {
                deepest = deepest.max(right_depth - 1);
                items.extend(children);
            }
            Node::Or(children) if or => {
                deepest = deepest.max(right_depth - 1);
                items.extend(children);
            }
            node => {
                deepest = deepest.max(right_depth);
                items.push(node);
            }
        }
        Self::nested(if or { Node::Or(items) } else { Node::And(items) }, deepest + 1)
    }

    /// As duas condições.
    #[must_use]
    pub fn and(self, other: Expr<R>) -> Expr<R> {
        self.join(other, false)
    }

    /// Uma das duas condições.
    #[must_use]
    pub fn or(self, other: Expr<R>) -> Expr<R> {
        self.join(other, true)
    }

    /// A negação (`NOT`). Como no SQL, uma condição sobre `NULL` continua falsa negada.
    #[must_use]
    #[expect(clippy::should_implement_trait, reason = "lê como SQL: `col.eq(x).not()`")]
    pub fn not(self) -> Expr<R> {
        if matches!(self.node, Node::TooDeep) {
            return self;
        }
        Expr::nested(Node::Not(Box::new(self.node)), self.depth + 1)
    }
}

/// Uma condição de `HAVING` sobre agregações (ADR 0092), combinada com `and`, `or` e `not`
/// (ADR 0279).
#[derive(Clone, Debug)]
pub(crate) enum HavingCond {
    /// `<agregação> <op> <valor>`, com a expressão gerada pelo framework.
    Compare {
        expression: String,
        op: &'static str,
        value: Param,
    },
    And(Vec<HavingCond>),
    Or(Vec<HavingCond>),
    Not(Box<HavingCond>),
    /// Aninhamento acima de [`MAX_DEPTH`]: a consulta falha com `RORS-DB-017` ao executar.
    TooDeep,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Direction {
    Asc,
    Desc,
}

/// Critério de ordenação, criado por `coluna.asc()` ou `coluna.desc()`.
pub struct Order<R> {
    column: &'static str,
    direction: Direction,
    _record: PhantomData<fn() -> R>,
}

impl<R> Clone for Order<R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R> Copy for Order<R> {}

impl<R> fmt::Debug for Order<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Order({} {:?})", self.column, self.direction)
    }
}

impl<R> Order<R> {
    fn new(column: &'static str, direction: Direction) -> Self {
        Self { column, direction, _record: PhantomData }
    }

    /// A coluna e a direção (para o join, ADR 0155).
    pub(crate) fn parts(&self) -> (&'static str, Direction) {
        (self.column, self.direction)
    }
}

mod order_sealed {
    pub trait Sealed {}
}

impl<R> order_sealed::Sealed for Order<R> {}

/// Critério aceito pelo [`QueryOf::order`] e pela ordem de uma janela: um `Order` ou uma
/// tupla de até quatro, na ordem da tupla (ADRs 0290 e 0292):
/// `.order((products::price.desc(), products::name.asc()))`.
pub trait QueryOrder<R>: order_sealed::Sealed {
    #[doc(hidden)]
    fn __push(self, into: &mut Vec<Order<R>>);
}

impl<R> QueryOrder<R> for Order<R> {
    fn __push(self, into: &mut Vec<Order<R>>) {
        into.push(self);
    }
}

macro_rules! query_order_tuple {
    ($($name:ident),+) => {
        impl<$($name),+> order_sealed::Sealed for ($($name,)+) {}

        impl<R, $($name: QueryOrder<R>),+> QueryOrder<R> for ($($name,)+) {
            #[expect(non_snake_case, reason = "os nomes dos tipos da tupla servem de variáveis na macro")]
            fn __push(self, into: &mut Vec<Order<R>>) {
                let ($($name,)+) = self;
                $($name.__push(into);)+
            }
        }
    };
}

query_order_tuple!(A, B);
query_order_tuple!(A, B, C);
query_order_tuple!(A, B, C, D);

// -------------------------------------------------------------------------------------------
// SQL
// -------------------------------------------------------------------------------------------

/// Maior número de parâmetros por consulta: `SQLITE_MAX_VARIABLE_NUMBER` (32766) e o limite
/// do protocolo do PostgreSQL (65535).
pub(crate) fn max_params(dialect: Dialect) -> usize {
    match dialect {
        Dialect::Postgres => 65_535,
        _ => 32_766,
    }
}

pub(crate) struct SqlBuf {
    pub(crate) dialect: Dialect,
    pub(crate) text: String,
    pub(crate) params: Vec<Param>,
    too_deep: bool,
}

impl SqlBuf {
    pub(crate) fn new(dialect: Dialect) -> Self {
        Self { dialect, text: String::new(), params: Vec::new(), too_deep: false }
    }

    pub(crate) fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    fn column(&mut self, name: &str) {
        let quoted = sql::quote(name);
        self.push(&quoted);
    }

    pub(crate) fn param(&mut self, value: Param) {
        self.params.push(value);
        match self.dialect {
            Dialect::Postgres => {
                let n = self.params.len();
                self.push(&format!("${n}"));
            }
            _ => self.push("?"),
        }
    }

    fn node(&mut self, node: &Node) {
        match node {
            Node::Compare { column, op, value } => {
                self.column(column);
                self.push(&format!(" {op} "));
                self.param(value.clone());
            }
            Node::Between { column, min, max } => {
                self.push("(");
                self.column(column);
                self.push(" BETWEEN ");
                self.param(min.clone());
                self.push(" AND ");
                self.param(max.clone());
                self.push(")");
            }
            Node::In { values, .. } if values.is_empty() => self.push("(1 = 0)"),
            Node::In { column, values } => {
                self.column(column);
                self.push(" IN (");
                for (i, value) in values.iter().enumerate() {
                    if i > 0 {
                        self.push(", ");
                    }
                    self.param(value.clone());
                }
                self.push(")");
            }
            Node::Null { column, negated } => {
                self.column(column);
                self.push(if *negated { " IS NOT NULL" } else { " IS NULL" });
            }
            Node::Text { column, needle, mode } => {
                // `instr`/`strpos` não têm curingas e diferenciam maiúsculas nos dois bancos.
                let function = if self.dialect == Dialect::Postgres { "strpos(" } else { "instr(" };
                self.push(function);
                let insensitive = *mode == TextMode::IContains;
                if insensitive {
                    self.push("lower(");
                }
                self.column(column);
                self.push(if insensitive { "), lower(" } else { ", " });
                self.param(needle.clone());
                self.push(if insensitive { "))" } else { ")" });
                self.push(if *mode == TextMode::StartsWith { " = 1" } else { " > 0" });
            }
            Node::And(items) | Node::Or(items) => {
                let op = if matches!(node, Node::And(..)) { " AND " } else { " OR " };
                self.push("(");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push(op);
                    }
                    self.node(item);
                }
                self.push(")");
            }
            Node::TooDeep => {
                self.too_deep = true;
                self.push("(1 = 0)");
            }
            Node::Not(inner) => {
                self.push("(NOT ");
                self.node(inner);
                self.push(")");
            }
            Node::Subquery { column, nullable_column, table, select, not_null, filter } => {
                if *nullable_column {
                    self.push("(");
                    self.column(column);
                    self.push(" IS NOT NULL AND ");
                }
                self.column(column);
                self.push(" IN (SELECT ");
                self.column(select);
                self.push(" FROM ");
                self.column(table);
                if *not_null || filter.is_some() {
                    self.push(" WHERE ");
                }
                if *not_null {
                    self.column(select);
                    self.push(" IS NOT NULL");
                }
                if let Some(inner) = filter {
                    if *not_null {
                        self.push(" AND ");
                    }
                    self.node(inner);
                }
                self.push(if *nullable_column { "))" } else { ")" });
            }
        }
    }

    /// O `HAVING` com as condições somadas com `AND` (ADRs 0092 e 0279).
    pub(crate) fn having(&mut self, conditions: &[HavingCond]) {
        for (i, cond) in conditions.iter().enumerate() {
            self.push(if i == 0 { " HAVING " } else { " AND " });
            self.having_cond(cond);
        }
    }

    /// Uma condição de `HAVING`. A profundidade é limitada na montagem (ADR 0279), como a do
    /// `Expr`, então a recursão é rasa.
    pub(crate) fn having_cond(&mut self, cond: &HavingCond) {
        match cond {
            HavingCond::Compare { expression, op, value } => {
                // Expressão gerada pelo framework (`COUNT(*)`, `SUM("coluna")`), não texto
                // externo; o valor vai como parâmetro.
                self.push(&format!("{expression} {op} "));
                self.param(value.clone());
            }
            HavingCond::And(items) | HavingCond::Or(items) => {
                let op = if matches!(cond, HavingCond::And(_)) { " AND " } else { " OR " };
                self.push("(");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push(op);
                    }
                    self.having_cond(item);
                }
                self.push(")");
            }
            HavingCond::Not(inner) => {
                self.push("(NOT ");
                self.having_cond(inner);
                self.push(")");
            }
            HavingCond::TooDeep => {
                self.too_deep = true;
                self.push("(1 = 0)");
            }
        }
    }

    fn filter(&mut self, filter: Option<&Node>) {
        if let Some(node) = filter {
            self.push(" WHERE ");
            self.node(node);
        }
    }

    pub(crate) fn check<R: Record>(&self) -> Result<(), DbError> {
        if self.too_deep {
            return Err(DbError::TooDeep { table: R::TABLE, max: MAX_DEPTH });
        }
        let max = max_params(self.dialect);
        if self.params.len() > max {
            return Err(DbError::TooManyParameters { table: R::TABLE, count: self.params.len(), max });
        }
        Ok(())
    }
}

// -------------------------------------------------------------------------------------------
// QueryOf
// -------------------------------------------------------------------------------------------

/// Consulta sobre a tabela do Record `R`, criada por `R::query()`.
///
/// Os filtros se somam com `AND`. A ordem sempre termina em `id`, então o resultado é
/// determinístico. Nada é executado até `all`, `first`, `count`, `exists`, `paginate` ou
/// `delete_all`.
pub struct QueryOf<R> {
    filter: Option<Expr<R>>,
    /// O escopo de uma [`Policy`](crate::policy::Policy) (ADR 0373): somado com `AND` a toda
    /// consulta, inclusive às de `*_rows`, que ignoram os filtros.
    policy: Option<Expr<R>>,
    order: Vec<(&'static str, Direction)>,
    limit: Option<u32>,
    offset: Option<u64>,
    lock: Option<Lock>,
    deleted: Deleted,
    _record: PhantomData<fn() -> R>,
}

/// Quais linhas de um Record com `#[record(soft_delete)]` a consulta vê (ADR 0148). Sem soft
/// delete, não muda nada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deleted {
    /// Só as que não foram apagadas (`deleted_at IS NULL`): o padrão.
    Hidden,
    /// Todas.
    Included,
    /// Só as apagadas (`deleted_at IS NOT NULL`).
    Only,
}

/// Trava das linhas lidas (ADR 0097).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// `FOR UPDATE`: espera quem já travou.
    Wait,
    /// `FOR UPDATE SKIP LOCKED`: pula as linhas já travadas.
    SkipLocked,
}

impl<R> Clone for QueryOf<R> {
    fn clone(&self) -> Self {
        Self {
            filter: self.filter.clone(),
            policy: self.policy.clone(),
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
            lock: self.lock,
            deleted: self.deleted,
            _record: PhantomData,
        }
    }
}

/// Mostra o SQL (dialeto SQLite) com `?` no lugar dos valores.
impl<R: Record> fmt::Debug for QueryOf<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "QueryOf({})", self.select_sql(Dialect::Sqlite, self.limit, self.offset).text)
    }
}

impl<R: Record> QueryOf<R> {
    pub(crate) fn new() -> Self {
        Self {
            filter: None,
            policy: None,
            order: Vec::new(),
            limit: None,
            offset: None,
            lock: None,
            deleted: Deleted::Hidden,
            _record: PhantomData,
        }
    }

    /// A condição de soft delete deste modo, se o Record a tem (ADR 0148).
    fn deleted_condition(&self) -> Option<Expr<R>> {
        if !R::SOFT_DELETE {
            return None;
        }
        match self.deleted {
            Deleted::Hidden => Some(Expr::new(Node::Null { column: "deleted_at", negated: false })),
            Deleted::Only => Some(Expr::new(Node::Null { column: "deleted_at", negated: true })),
            Deleted::Included => None,
        }
    }

    /// Com `#[record(tenant = "..")]`, a linha do tenant do escopo (ADR 0387). Sem escopo, uma
    /// condição que nenhuma linha satisfaz: as execuções diretas já falham antes com
    /// `RORS-DB-044` ([`Self::require_tenant`]), e esta cobre o que não passa por elas (o lado
    /// ligado de um `join`, o `with`, as subconsultas). Lida na montagem do SQL, na tarefa que
    /// executa.
    fn tenant_condition(&self) -> Option<Expr<R>> {
        let column_name = R::TENANT?;
        match tenant::current() {
            TenantScope::One(id) => Some(column::<R, i64>(column_name).eq(id)),
            TenantScope::All => None,
            TenantScope::Missing => Some(Expr::new(Node::Null { column: "id", negated: false })),
        }
    }

    /// `RORS-DB-044` num Record com tenant fora de um escopo de tenant (ADR 0387).
    pub(crate) fn require_tenant(&self) -> Result<(), DbError> {
        match R::TENANT {
            Some(column_name) => tenant::require(R::TABLE, column_name).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Os filtros com a condição de soft delete, a do tenant e o escopo da policy: o `WHERE` de
    /// toda consulta. Sem nenhuma das três, empresta os filtros sem copiar.
    fn where_clause(&self) -> Option<Cow<'_, Expr<R>>> {
        match (self.deleted_condition(), self.tenant_condition(), &self.policy, &self.filter) {
            (None, None, None, filter) => filter.as_ref().map(Cow::Borrowed),
            (deleted, tenant, policy, filter) => {
                and_all([deleted, tenant, policy.clone(), filter.clone()]).map(Cow::Owned)
            }
        }
    }

    /// Só a condição, com a de soft delete, a do tenant e o escopo da policy (para as
    /// subconsultas das associações e de `in_query`).
    pub(crate) fn into_filter(self) -> Option<Expr<R>> {
        let tenant = self.tenant_condition();
        and_all([self.deleted_condition(), tenant, self.policy, self.filter])
    }

    /// Aplica o escopo da policy `P` para `subject` (ADR 0373): a consulta passa a ver só os
    /// registros que ele pode ler, com o filtro no SQL. O escopo vale para leituras, contagens,
    /// paginação, `update_all`, `delete_all` e também para `update_all_rows` e `delete_all_rows`,
    /// que ignoram os demais filtros mas não ele.
    ///
    /// ```ignore
    /// let posts = Post::query().scoped::<PostPolicy>(&user).order(posts::id.desc()).all(&db).await?;
    /// let post = Post::query().scoped::<PostPolicy>(&user).find(id, &db).await?; // 404 se não pode ver
    /// ```
    #[must_use]
    pub fn scoped<P: crate::policy::Policy<R>>(mut self, subject: &P::Subject) -> Self {
        // Tudo o que a consulta devolvida restringe: os filtros, o escopo de outra policy que o
        // `scope` aplicou (composição) e o `only_deleted()`. Descartar qualquer um alargaria o
        // escopo em silêncio. O `with_deleted()` só deixaria de estreitar e fica de fora.
        let returned = P::scope(subject, QueryOf::new());
        let only_deleted = (returned.deleted == Deleted::Only).then(|| returned.deleted_condition()).flatten();
        let scope = and_all([returned.policy, only_deleted, returned.filter]);
        if let Some(scope) = scope {
            self.policy = Some(match self.policy.take() {
                Some(current) => current.and(scope),
                None => scope,
            });
        }
        self
    }

    /// O registro de id `id` que passa na consulta (os filtros, o soft delete e o escopo da
    /// policy). Com [`QueryOf::scoped`], é a leitura de um registro sob autorização: o de outro
    /// dono dá o mesmo `RORS-DB-012` (`404`) de um id que não existe, sem revelar que existe.
    ///
    /// # Errors
    ///
    /// `RORS-DB-012` (`404`) se nenhuma linha passa; os de [`QueryOf::all`].
    pub async fn find<'e>(self, id: crate::record::Id<R>, exec: impl Executor<'e>) -> Result<R, DbError> {
        let by_id = column::<R, i64>("id").eq(id.get());
        self.filter(by_id).first(exec).await?.ok_or_else(|| crate::record::ops::not_found::<R>(Some(id.get())))
    }

    /// Inclui as linhas apagadas por soft delete (ADR 0148); sem `#[record(soft_delete)]`, não
    /// muda nada.
    #[must_use]
    pub fn with_deleted(mut self) -> Self {
        self.deleted = Deleted::Included;
        self
    }

    /// Só as linhas apagadas por soft delete (ADR 0148); sem `#[record(soft_delete)]`, não muda
    /// nada.
    #[must_use]
    pub fn only_deleted(mut self) -> Self {
        self.deleted = Deleted::Only;
        self
    }

    /// Acrescenta uma condição (com `AND` às anteriores).
    #[must_use]
    pub fn filter(mut self, condition: Expr<R>) -> Self {
        self.filter = Some(match self.filter.take() {
            Some(current) => current.and(condition),
            None => condition,
        });
        self
    }

    /// Acrescenta um critério de ordenação, ou vários numa tupla, na ordem dela (ADR 0290):
    /// `.order((products::price.desc(), products::name.asc()))`. O `id` desempata no fim.
    #[must_use]
    pub fn order(mut self, order: impl QueryOrder<R>) -> Self {
        let mut orders = Vec::new();
        order.__push(&mut orders);
        self.order.extend(orders.into_iter().map(|o| (o.column, o.direction)));
        self
    }

    /// A mesma consulta sem a ordem pedida (o `id` continua desempatando).
    pub(crate) fn without_order(mut self) -> Self {
        self.order.clear();
        self
    }

    /// No máximo `n` linhas.
    #[must_use]
    pub fn limit(mut self, n: u32) -> Self {
        self.limit = Some(n);
        self
    }

    /// Pula as primeiras `n` linhas.
    #[must_use]
    pub fn offset(mut self, n: u64) -> Self {
        self.offset = Some(n);
        self
    }

    /// Trava as linhas lidas até o fim da transação: outra transação que tente travá-las ou
    /// alterá-las espera (ADR 0097).
    ///
    /// Vale para `all`, `first`, `paginate` e `batches`, e só dentro de uma transação
    /// (`&mut tx`). No PostgreSQL é `SELECT … FOR UPDATE`. O SQLite não trava linhas: ele
    /// serializa as escritas no banco inteiro, e a cláusula é omitida; uma transação que leu e
    /// tenta escrever depois de outra ter escrito falha em vez de sobrescrever.
    ///
    /// ```ignore
    /// let mut tx = db.begin().await?;
    /// let conta = Account::query().filter(accounts::id.eq(id)).for_update().first(&mut tx).await?;
    /// // … altera e grava a conta na mesma transação
    /// tx.commit().await?;
    /// ```
    ///
    /// # Errors
    ///
    /// A consulta executada no pool (`&db`) falha com `RORS-DB-032`.
    #[must_use]
    pub fn for_update(mut self) -> Self {
        self.lock = Some(Lock::Wait);
        self
    }

    /// Como [`QueryOf::for_update`], mas pula as linhas que outra transação já travou em vez de
    /// esperar: `FOR UPDATE SKIP LOCKED` no PostgreSQL. É a forma de vários processos repartirem
    /// uma fila sem pegar a mesma linha (ADR 0097).
    ///
    /// # Errors
    ///
    /// A consulta executada no pool (`&db`) falha com `RORS-DB-032`.
    #[must_use]
    pub fn skip_locked(mut self) -> Self {
        self.lock = Some(Lock::SkipLocked);
        self
    }

    fn select_sql(&self, dialect: Dialect, limit: Option<u32>, offset: Option<u64>) -> SqlBuf {
        let columns: Vec<String> = R::COLUMNS.iter().map(|c| sql::quote(c)).collect();
        let mut out = self.select_list_sql(dialect, &columns.join(", "), &ProjectionShape::default(), limit, offset);
        match (self.lock, dialect) {
            (None, _) | (_, Dialect::Sqlite) => {}
            (Some(Lock::Wait), Dialect::Postgres) => out.push(" FOR UPDATE"),
            (Some(Lock::SkipLocked), Dialect::Postgres) => out.push(" FOR UPDATE SKIP LOCKED"),
        }
        out
    }

    /// `SELECT <list> FROM …` com os filtros, a ordem e os limites da consulta.
    /// Com `grouped` (uma projeção com agregação, ADR 0091), acrescenta o `GROUP BY` e não
    /// desempata pelo `id`, que não está no grupo: a ordem termina nas colunas do grupo.
    fn select_list_sql(
        &self,
        dialect: Dialect,
        list: &str,
        shape: &ProjectionShape<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> SqlBuf {
        let ProjectionShape { grouped, having, order: extra_order } = *shape;
        let mut out = SqlBuf::new(dialect);
        out.push(&format!("SELECT {list} FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        out.filter(scoped.as_deref().map(|e| &e.node));
        // A ordem da consulta, depois a pedida na projeção (ADR 0278).
        let mut order: Vec<(&str, Direction)> = self.order.iter().map(|(c, d)| (*c, *d)).collect();
        let mut terms: Vec<String> = Vec::new();
        for term in extra_order {
            match term {
                OrderTerm::Column(column, direction) => order.push((column, *direction)),
                OrderTerm::Aggregate(function, direction) => {
                    // Antes dos termos de `order` que vierem depois dele, os termos ficam na
                    // ordem pedida: `terms` guarda as colunas já vistas e a agregação.
                    terms.extend(order.drain(..).map(|(c, d)| order_term(None, c, d)));
                    terms.push(aggregate_order_term(&function.sql_on(None), *direction));
                }
            }
        }
        let seen: Vec<&str> = self
            .order
            .iter()
            .map(|(c, _)| *c)
            .chain(extra_order.iter().filter_map(|t| match t {
                OrderTerm::Column(c, _) => Some(*c),
                OrderTerm::Aggregate(..) => None,
            }))
            .collect();
        match grouped {
            None => order.push(("id", Direction::Asc)),
            Some(group) => {
                if !group.is_empty() {
                    let columns: Vec<String> = group.iter().map(|c| sql::quote(c)).collect();
                    out.push(&format!(" GROUP BY {}", columns.join(", ")));
                }
                out.having(having);
                for column in group {
                    if !seen.contains(column) {
                        order.push((column, Direction::Asc));
                    }
                }
            }
        }
        terms.extend(order.iter().map(|(c, d)| order_term(None, c, *d)));
        if !terms.is_empty() {
            out.push(&format!(" ORDER BY {}", terms.join(", ")));
        }
        out.push(&limit_sql(dialect, limit, offset));
        out
    }

    /// `SELECT <colunas> FROM <tabela> WHERE <filtros e soft delete>`, sem ordem nem limites,
    /// no fim de `out`: um lado do join (ADR 0155). A trava, se houver, vai junto.
    pub(crate) fn write_source(&self, out: &mut SqlBuf) {
        let columns: Vec<String> = R::COLUMNS.iter().map(|c| sql::quote(c)).collect();
        out.push(&format!("SELECT {} FROM {}", columns.join(", "), sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        out.filter(scoped.as_deref().map(|e| &e.node));
        match (self.lock, out.dialect) {
            (None, _) | (_, Dialect::Sqlite) => {}
            (Some(Lock::Wait), Dialect::Postgres) => out.push(" FOR UPDATE"),
            (Some(Lock::SkipLocked), Dialect::Postgres) => out.push(" FOR UPDATE SKIP LOCKED"),
        }
    }

    /// As linhas de junção desta tabela que ligam o Record `"p"` a um alvo, para o join por
    /// `has_many(.., through = ..)` (ADR 0289): com o soft delete da junção, como na navegação.
    pub(crate) fn links(&self, fk: &'static str, target_fk: &'static str) -> Links {
        Links { table: R::TABLE, fk, target_fk, filter: self.where_clause().map(|e| e.node.clone()) }
    }

    /// A primeira linha associada de um `has_one`, na ordem da associação e entre as do escopo
    /// (o mesmo do `with`, ADR 0100), numa subconsulta correlacionada com o apelido `"p"`:
    /// `(SELECT "id" FROM <tabela> WHERE <fk> = "p"."id" AND (<escopo>) ORDER BY .., "id" LIMIT 1)`.
    /// Usada pelo `join_load` (ADR 0115) e pelo `join` (ADR 0287).
    pub(crate) fn write_first_child(&self, out: &mut SqlBuf, fk: &'static str) {
        // Nomes de colunas e tabelas do Record (do derive), não texto externo.
        out.push(&format!("(SELECT \"id\" FROM {} WHERE ", sql::quote(R::TABLE)));
        out.column(fk);
        out.push(" = \"p\".\"id\"");
        if let Some(filter) = self.where_clause() {
            out.push(" AND (");
            out.node(&filter.node);
            out.push(")");
        }
        let mut order: Vec<(&str, Direction)> = self.order.iter().map(|(c, d)| (*c, *d)).collect();
        order.push(("id", Direction::Asc));
        out.push(&order_sql_in(None, &order));
        out.push(" LIMIT 1)");
    }

    /// Tira da consulta a ordem e os limites pedidos, que o join passa a aplicar por fora.
    pub(crate) fn take_order_and_limits(&mut self) -> (Vec<(&'static str, Direction)>, Option<u32>, Option<u64>) {
        (std::mem::take(&mut self.order), self.limit.take(), self.offset.take())
    }

    /// Se a consulta trava as linhas lidas (`for_update`).
    pub(crate) fn locks(&self) -> bool {
        self.lock.is_some()
    }

    /// As linhas com no máximo `per` por valor de `partition`, cada grupo na ordem da consulta
    /// (`ROW_NUMBER() OVER (PARTITION BY …)`), para o `limit_per` do `with` (ADR 0100). Volta
    /// agrupado por `partition`, cada grupo na ordem pedida.
    /// As linhas da consulta, cada uma com as colunas de `T` apelidadas `"j.<coluna>"` por um
    /// `LEFT JOIN` em `T` pela chave `fk` (ADR 0107). A consulta (filtros, ordem, limites e
    /// trava) vira uma subconsulta, então os nomes das colunas dela não ficam ambíguos.
    pub(crate) async fn fetch_joined<T: Record>(
        &self,
        conn: Conn<'_>,
        on: &crate::record::assoc::JoinOn<T>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<crate::record::value::Row>, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        if self.lock.is_some() && conn.is_pool() {
            return Err(DbError::LockOutsideTransaction { table: R::TABLE });
        }
        let mut out = self.select_sql(conn.dialect(), limit, offset);
        let parent: Vec<String> = R::COLUMNS.iter().map(|c| format!("\"p\".{}", sql::quote(c))).collect();
        let joined: Vec<String> = T::COLUMNS
            .iter()
            .map(|c| format!("\"j\".{} AS {}", sql::quote(c), sql::quote(&format!("j.{c}"))))
            .collect();
        // Nomes de colunas e tabelas dos Records (do derive), não texto externo. Os parâmetros
        // da consulta principal vêm antes dos da subconsulta do `has_one`, na ordem do texto.
        out.text = format!(
            "SELECT {}, {} FROM ({}) AS \"p\" LEFT JOIN {} AS \"j\" ON \"j\".\"id\" = ",
            parent.join(", "),
            joined.join(", "),
            out.text,
            sql::quote(T::TABLE),
        );
        match on {
            crate::record::assoc::JoinOn::Key(fk) => {
                out.push(&format!("\"p\".{}", sql::quote(fk)));
                // Alvo apagado (soft delete) conta como ausente, como no `with` (ADR 0148).
                if T::SOFT_DELETE {
                    out.push(" AND \"j\".\"deleted_at\" IS NULL");
                }
                // O alvo de outro tenant também conta como ausente (ADR 0387); sem escopo, nenhum.
                if let Some(column_name) = T::TENANT {
                    match tenant::current() {
                        TenantScope::One(id) => {
                            out.push(&format!(" AND \"j\".{} = ", sql::quote(column_name)));
                            out.param(Param::I64(id));
                        }
                        TenantScope::Missing => out.push(" AND \"j\".\"id\" IS NULL"),
                        TenantScope::All => {}
                    }
                }
            }
            crate::record::assoc::JoinOn::FirstChild(fk, base) => base.write_first_child(&mut out, fk),
        }
        let mut order: Vec<(&str, Direction)> = self.order.iter().map(|(c, d)| (*c, *d)).collect();
        order.push(("id", Direction::Asc));
        out.push(&order_sql_in(Some("p"), &order));
        out.check::<R>()?;
        conn.fetch_all(out.text, out.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}` com `{}`", R::TABLE, T::TABLE), e))
    }

    pub(crate) async fn fetch_per(&self, conn: Conn<'_>, partition: &'static str, per: u32) -> Result<Vec<R>, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let columns: Vec<String> = R::COLUMNS.iter().map(|c| sql::quote(c)).collect();
        let columns = columns.join(", ");
        let mut order: Vec<(&str, Direction)> = self.order.iter().map(|(c, d)| (*c, *d)).collect();
        order.push(("id", Direction::Asc));
        let list = format!(
            "{columns}, ROW_NUMBER() OVER (PARTITION BY {}{}) AS \"rors_rank\"",
            sql::quote(partition),
            order_sql(&order)
        );
        let mut out = SqlBuf::new(conn.dialect());
        out.push(&format!("SELECT {list} FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        out.filter(scoped.as_deref().map(|e| &e.node));
        // `per` é um `u32` do próprio framework, não texto externo.
        out.text = format!(
            "SELECT {columns} FROM ({}) AS \"rors_ranked\" WHERE \"rors_rank\" <= {per} ORDER BY {}, \"rors_rank\"",
            out.text,
            sql::quote(partition)
        );
        out.check::<R>()?;
        let rows = conn
            .fetch_all(out.text, out.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}`", R::TABLE), e))?;
        rows.iter().map(R::__decode).collect()
    }

    fn count_sql(&self, dialect: Dialect) -> SqlBuf {
        let mut out = SqlBuf::new(dialect);
        out.push(&format!("SELECT COUNT(*) AS \"count\" FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        out.filter(scoped.as_deref().map(|e| &e.node));
        out
    }

    /// `SELECT <função> AS "value"` com os filtros; `None` quando não há linhas (ou só `NULL`).
    async fn aggregate<'e, V: FieldType>(
        &self,
        expression: String,
        exec: impl Executor<'e>,
    ) -> Result<Option<V>, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let conn = exec.conn();
        let mut query = SqlBuf::new(conn.dialect());
        query.push(&format!("SELECT {expression} AS \"value\" FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        query.filter(scoped.as_deref().map(|e| &e.node));
        query.check::<R>()?;
        let context = || format!("agregação em `{}`", R::TABLE);
        let row = conn
            .fetch_optional(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(context(), e))?
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get::<Option<V>>(R::TABLE, "value")
    }

    /// Quantos valores diferentes a coluna tem nas linhas que passam nos filtros (ordem,
    /// limite e deslocamento não contam); `NULL` não conta (ADR 0093).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn count_distinct<'e, T: FieldType>(
        &self,
        column: TypedColumn<R, T>,
        exec: impl Executor<'e>,
    ) -> Result<i64, DbError> {
        let value: Option<i64> = self.aggregate(format!("COUNT(DISTINCT {})", sql::quote(column.name)), exec).await?;
        Ok(value.unwrap_or(0))
    }

    /// A soma da coluna nas linhas que passam nos filtros (ordem, limite e deslocamento não
    /// contam), como `i64` em colunas inteiras e `f64` nas fracionárias; `None` sem linhas.
    /// `NULL` é ignorado.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` em falha do banco (inclusive soma inteira acima de `i64` no PostgreSQL);
    /// `RORS-DB-015` ou `RORS-DB-017` como em [`QueryOf::all`].
    pub async fn sum<'e, T>(
        &self,
        column: TypedColumn<R, T>,
        exec: impl Executor<'e>,
    ) -> Result<Option<<T::Base as Numeric>::Sum>, DbError>
    where
        T: FieldType,
        T::Base: Numeric,
    {
        let cast = <T::Base as Numeric>::SUM_CAST;
        self.aggregate(format!("CAST(SUM({}) AS {cast})", sql::quote(column.name)), exec).await
    }

    /// A média da coluna, como `f64`; `None` sem linhas. `NULL` é ignorado.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn avg<'e, T>(&self, column: TypedColumn<R, T>, exec: impl Executor<'e>) -> Result<Option<f64>, DbError>
    where
        T: FieldType,
        T::Base: Numeric,
    {
        self.aggregate(format!("CAST(AVG({}) AS DOUBLE PRECISION)", sql::quote(column.name)), exec).await
    }

    /// O menor valor da coluna, no tipo dela; `None` sem linhas. `NULL` é ignorado.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn min<'e, T>(
        &self,
        column: TypedColumn<R, T>,
        exec: impl Executor<'e>,
    ) -> Result<Option<T::Base>, DbError>
    where
        T: FieldType,
        T::Base: Ordered,
    {
        self.aggregate(format!("MIN({})", sql::quote(column.name)), exec).await
    }

    /// O maior valor da coluna, no tipo dela; `None` sem linhas. `NULL` é ignorado.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn max<'e, T>(
        &self,
        column: TypedColumn<R, T>,
        exec: impl Executor<'e>,
    ) -> Result<Option<T::Base>, DbError>
    where
        T: FieldType,
        T::Base: Ordered,
    {
        self.aggregate(format!("MAX({})", sql::quote(column.name)), exec).await
    }

    /// As linhas com só as colunas pedidas, apelidadas `p0`, `p1`… (ADR 0090).
    pub(crate) async fn fetch_projection(
        &self,
        conn: Conn<'_>,
        expressions: &[String],
        shape: &ProjectionShape<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<crate::record::Row>, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let list: Vec<String> = expressions.iter().enumerate().map(|(i, e)| format!("{e} AS \"p{i}\"")).collect();
        let query = self.select_list_sql(conn.dialect(), &list.join(", "), shape, limit, offset);
        query.check::<R>()?;
        conn.fetch_all(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}`", R::TABLE), e))
    }

    pub(crate) async fn fetch(
        &self,
        conn: Conn<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<R>, DbError> {
        let rows = self.fetch_rows(conn, limit, offset).await?;
        rows.iter().map(R::__decode).collect()
    }

    /// As linhas da consulta, sem decodificar.
    async fn fetch_rows(
        &self,
        conn: Conn<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<crate::record::value::Row>, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        if self.lock.is_some() && conn.is_pool() {
            return Err(DbError::LockOutsideTransaction { table: R::TABLE });
        }
        let query = self.select_sql(conn.dialect(), limit, offset);
        query.check::<R>()?;
        conn.fetch_all(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}`", R::TABLE), e))
    }

    pub(crate) async fn count_rows(&self, conn: Conn<'_>) -> Result<i64, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let query = self.count_sql(conn.dialect());
        query.check::<R>()?;
        let context = || format!("contagem em `{}`", R::TABLE);
        let row = conn
            .fetch_optional(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(context(), e))?
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get(R::TABLE, "count")
    }

    /// As linhas, na ordem pedida.
    ///
    /// # Errors
    ///
    /// `RORS-DB-015` se houver parâmetros demais; `RORS-DB-003` em falha do banco.
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<R>, DbError> {
        self.fetch(exec.conn(), self.limit, self.offset).await
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<R>, DbError> {
        Ok(self.fetch(exec.conn(), Some(1), self.offset).await?.into_iter().next())
    }

    /// Número de linhas que passam nos filtros (ordem, limite e deslocamento não contam).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn count<'e>(self, exec: impl Executor<'e>) -> Result<i64, DbError> {
        self.count_rows(exec.conn()).await
    }

    /// Se alguma linha passa nos filtros (ordem, limite e deslocamento não contam).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn exists<'e>(self, exec: impl Executor<'e>) -> Result<bool, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let conn = exec.conn();
        let mut query = SqlBuf::new(conn.dialect());
        query.push(&format!("SELECT 1 AS \"found\" FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        query.filter(scoped.as_deref().map(|e| &e.node));
        query.push(" LIMIT 1");
        query.check::<R>()?;
        let row = conn
            .fetch_optional(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}`", R::TABLE), e))?;
        Ok(row.is_some())
    }

    /// O plano que o banco escolheria para [`QueryOf::all`], um passo por linha (ADR 0096).
    ///
    /// Não executa a consulta: é `EXPLAIN QUERY PLAN` no SQLite e `EXPLAIN` no PostgreSQL, com os
    /// mesmos filtros, ordem e limites. O texto é do banco e muda entre versões: serve para ler
    /// em desenvolvimento (um índice faltando aparece como varredura da tabela), não para
    /// comparar em teste.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn explain<'e>(self, exec: impl Executor<'e>) -> Result<String, DbError> {
        let conn = exec.conn();
        let dialect = conn.dialect();
        let mut query = self.select_sql(dialect, self.limit, self.offset);
        let (prefix, column) = match dialect {
            Dialect::Sqlite => ("EXPLAIN QUERY PLAN ", "detail"),
            Dialect::Postgres => ("EXPLAIN ", "QUERY PLAN"),
        };
        query.text.insert_str(0, prefix);
        query.check::<R>()?;
        let rows = conn
            .fetch_all(query.text, query.params)
            .await
            .map_err(|e| DbError::driver(format!("plano da consulta em `{}`", R::TABLE), e))?;
        let steps = rows.iter().map(|row| row.get::<String>(R::TABLE, column)).collect::<Result<Vec<_>, _>>()?;
        Ok(steps.join("\n"))
    }

    /// O plano com o que de fato aconteceu: **executa a consulta** de [`QueryOf::all`] (ADR 0161).
    ///
    /// No PostgreSQL é `EXPLAIN ANALYZE`, com o tempo e as linhas reais de cada passo e o
    /// `Execution Time`. O SQLite não tem `ANALYZE` no `EXPLAIN`: o texto é o do
    /// [`QueryOf::explain`] seguido de uma linha `execução: <n> linha(s) em <t> ms`, medida
    /// rodando a consulta. As linhas lidas são descartadas, mas o tempo é o da consulta inteira:
    /// numa consulta lenta, chamar isto é tão lento quanto ela. Use em desenvolvimento.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn explain_analyze<'e>(self, exec: impl Executor<'e>) -> Result<String, DbError> {
        let mut conn = exec.conn();
        let dialect = conn.dialect();
        let mut query = self.select_sql(dialect, self.limit, self.offset);
        query.check::<R>()?;
        let context = || format!("plano da consulta em `{}`", R::TABLE);
        match dialect {
            Dialect::Postgres => {
                query.text.insert_str(0, "EXPLAIN ANALYZE ");
                let rows = conn.fetch_all(query.text, query.params).await.map_err(|e| DbError::driver(context(), e))?;
                let steps =
                    rows.iter().map(|row| row.get::<String>(R::TABLE, "QUERY PLAN")).collect::<Result<Vec<_>, _>>()?;
                Ok(steps.join("\n"))
            }
            Dialect::Sqlite => {
                let plan_sql = format!("EXPLAIN QUERY PLAN {}", query.text);
                let plan = conn
                    .reborrow()
                    .fetch_all(plan_sql, query.params.clone())
                    .await
                    .map_err(|e| DbError::driver(context(), e))?;
                let mut steps =
                    plan.iter().map(|row| row.get::<String>(R::TABLE, "detail")).collect::<Result<Vec<_>, _>>()?;
                let started = std::time::Instant::now();
                let rows = conn.fetch_all(query.text, query.params).await.map_err(|e| DbError::driver(context(), e))?;
                let millis = started.elapsed().as_secs_f64() * 1000.0;
                let noun = if rows.len() == 1 { "linha" } else { "linhas" };
                steps.push(format!("execução: {} {noun} em {millis:.3} ms", rows.len()));
                Ok(steps.join("\n"))
            }
        }
    }

    /// As colunas da ordem pedida.
    pub(crate) fn order_columns(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.order.iter().map(|(c, _)| *c)
    }

    pub(crate) fn limits(&self) -> (Option<u32>, Option<u64>) {
        (self.limit, self.offset)
    }

    /// Uma página (a partir de 1) e o total de linhas que passam nos filtros. O tamanho fica
    /// entre 1 e [`MAX_PAGE_SIZE`]; `limit` e `offset` da consulta são ignorados.
    ///
    /// São duas consultas no mesmo executor: numa transação, total e página são consistentes
    /// entre si.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<R>, DbError> {
        let page = page.max(1);
        let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
        let mut conn = exec.conn();
        let total = u64::try_from(self.count_rows(conn.reborrow()).await?).unwrap_or(0);
        let offset = u64::from(page - 1) * u64::from(per_page);
        let items = self.fetch(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    /// Uma página por cursor (ADR 0072): até `limit` linhas (entre 1 e [`MAX_PAGE_SIZE`]) depois
    /// do cursor `after`, na ordem do `id`, e o `next_cursor` da página seguinte (`None` na
    /// última). Sem `after`, começa do início. Ao contrário do [`QueryOf::paginate`], não conta
    /// o total nem pula linhas: o custo não cresce com a página, e uma linha incluída ou apagada
    /// entre duas páginas não faz outra se repetir nem sumir.
    ///
    /// O cursor é opaco para o cliente: repasse o `next_cursor` recebido. `limit` e `offset`
    /// da consulta são ignorados.
    ///
    /// # Errors
    ///
    /// `RORS-DB-026` (`422` no campo `cursor`) se `after` não for um cursor válido;
    /// `RORS-DB-027` se a consulta tiver `order` (a ordem do cursor é a do `id`); os mesmos de
    /// [`QueryOf::all`].
    pub async fn cursor_page<'e>(
        self,
        after: Option<&str>,
        limit: u32,
        exec: impl Executor<'e>,
    ) -> Result<CursorPage<R>, DbError> {
        if !self.order.is_empty() {
            return Err(DbError::CursorWithOrder { table: R::TABLE });
        }
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let mut query = self;
        if let Some(after) = after {
            let id = parse_cursor(after).ok_or_else(|| invalid_cursor(R::TABLE))?;
            query = query.filter(Expr::new(Node::Compare { column: "id", op: ">", value: Param::I64(id) }));
        }
        // Uma linha a mais diz se há página seguinte, sem contar o total.
        let mut items = query.fetch(exec.conn(), Some(limit.saturating_add(1)), None).await?;
        let more = items.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        if more {
            items.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        }
        let next_cursor = if more { items.last().map(|last| last.id().get().to_string()) } else { None };
        Ok(CursorPage { items, limit, next_cursor })
    }

    /// Uma página por cursor na ordem de outra coluna (ADR 0105): como o
    /// [`QueryOf::cursor_page`], mas ordenada por `column` na direção `sort` e, no empate, pelo
    /// `id` na mesma direção. A coluna é de texto, inteiro, [`Timestamp`](crate::record::Timestamp),
    /// [`Date`](crate::record::Date) ou [`Id`](crate::record::Id), sem `Option`.
    ///
    /// ```ignore
    /// Product::query().cursor_page_by(products::created_at, Sort::Desc, params.cursor.as_deref(), 24, &db).await?
    /// ```
    ///
    /// O `next_cursor` leva a coluna, a direção, o valor da coluna e o `id` da última linha
    /// (`title.a.<valor>_<id>`), e só vale para a mesma coluna e direção: um cursor de outra
    /// ordem é `RORS-DB-026`, em vez de páginas que pulam ou repetem linhas (ADR 0193). Uma linha alterada entre duas páginas pode mudar de posição na ordem,
    /// como em qualquer paginação por uma coluna que muda; prefira colunas que não mudam.
    ///
    /// # Errors
    ///
    /// `RORS-DB-026` (`422` no campo `cursor`) se `after` não for um cursor desta paginação;
    /// `RORS-DB-036` se a consulta tiver `order`; os mesmos de [`QueryOf::all`].
    pub async fn cursor_page_by<'e, T: CursorKey>(
        self,
        column: TypedColumn<R, T>,
        sort: Sort,
        after: Option<&str>,
        limit: u32,
        exec: impl Executor<'e>,
    ) -> Result<CursorPage<R>, DbError> {
        if !self.order.is_empty() {
            return Err(DbError::CursorByWithOrder { table: R::TABLE });
        }
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let direction = match sort {
            Sort::Asc => Direction::Asc,
            Sort::Desc => Direction::Desc,
        };
        let mut query = self;
        if let Some(after) = after {
            let (value, id) =
                parse_keyed_cursor::<T>(after, column.name, sort).ok_or_else(|| invalid_cursor(R::TABLE))?;
            let past = match sort {
                Sort::Asc => ">",
                Sort::Desc => "<",
            };
            let compare = |column, op, value| Expr::new(Node::Compare { column, op, value });
            let value = FieldType::into_param(value);
            let ahead = compare(column.name, past, value.clone()).or(compare(column.name, "=", value).and(compare(
                "id",
                past,
                Param::I64(id),
            )));
            query = query.filter(ahead);
        }
        query.order = vec![(column.name, direction), ("id", direction)];
        // Uma linha a mais diz se há página seguinte, sem contar o total.
        let rows = query.fetch_rows(exec.conn(), Some(limit.saturating_add(1)), None).await?;
        let keep = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = rows.len() > keep;
        let rows = rows.get(..keep.min(rows.len())).unwrap_or_default();
        let items = rows.iter().map(R::__decode).collect::<Result<Vec<_>, _>>()?;
        let next_cursor = match (more, rows.last(), items.last()) {
            (true, Some(row), Some(last)) => {
                let value: T = row.get(R::TABLE, column.name)?;
                Some(format!("{}.{}.{}_{}", column.name, sort_tag(sort), value.to_cursor(), last.id().get()))
            }
            _ => None,
        };
        Ok(CursorPage { items, limit, next_cursor })
    }

    /// Só as colunas pedidas, no tipo delas: uma coluna (`products::name` → `String`) ou uma
    /// tupla de até 4 (`(products::id, products::name)` → `(ProductId, String)`), com os
    /// filtros, a ordem e os limites da consulta (ADR 0090).
    pub fn select<P: crate::record::select::Projection<R>>(
        self,
        projection: P,
    ) -> crate::record::select::Selected<R, P> {
        crate::record::select::Selected::new(self, projection)
    }

    /// Percorre as linhas que passam nos filtros em lotes de até `size` (entre 1 e
    /// [`MAX_PAGE_SIZE`]), na ordem do `id`, sem `OFFSET` (ADR 0087). Ordem, limite e
    /// deslocamento da consulta não contam.
    ///
    /// ```ignore
    /// let mut batches = Author::query().filter(authors::active.eq(true)).batches(500);
    /// while let Some(batch) = batches.next(&db).await? {
    ///     for author in batch { /* … */ }
    /// }
    /// ```
    ///
    /// Cada lote é uma consulta: a memória fica limitada a um lote, e uma linha incluída ou
    /// apagada no meio do caminho não faz outra se repetir nem sumir.
    pub fn batches(mut self, size: u32) -> Batches<R> {
        self.order.clear();
        self.limit = None;
        self.offset = None;
        Batches { query: self, size: size.clamp(1, MAX_PAGE_SIZE), after: None, done: false }
    }

    /// Apaga as linhas que passam nos filtros (ordem, limite e deslocamento não contam) e
    /// devolve quantas foram apagadas.
    ///
    /// Uma consulta sem filtro é recusada (`RORS-DB-016`): um filtro opcional que não veio não
    /// pode apagar a tabela. Para apagar todas as linhas, use [`QueryOf::delete_all_rows`].
    ///
    /// # Errors
    ///
    /// `RORS-DB-016` sem filtro; `RORS-DB-014` (`409`) se alguma linha ainda for referenciada
    /// (nada é apagado); `RORS-DB-015` ou `RORS-DB-003` como em [`QueryOf::all`].
    pub async fn delete_all<'e>(self, exec: impl Executor<'e>) -> Result<u64, DbError> {
        if self.filter.is_none() {
            return Err(DbError::UnfilteredDelete { table: R::TABLE });
        }
        self.delete(exec, Trail::Bulk).await
    }

    /// Apaga todas as linhas da tabela (os filtros são ignorados) e devolve quantas foram
    /// apagadas. O nome é explícito de propósito: veja [`QueryOf::delete_all`].
    ///
    /// # Errors
    ///
    /// `RORS-DB-014` (`409`) se alguma linha ainda for referenciada (nada é apagado);
    /// `RORS-DB-003` em falha do banco.
    pub async fn delete_all_rows<'e>(mut self, exec: impl Executor<'e>) -> Result<u64, DbError> {
        self.filter = None;
        self.delete(exec, Trail::Bulk).await
    }

    /// Altera, num só `UPDATE`, as linhas que passam nos filtros (ordem, limite e deslocamento
    /// não contam) e devolve quantas foram alteradas.
    ///
    /// ```ignore
    /// Post::query()
    ///     .filter(posts::author_id.eq(ana.id))
    ///     .update_all([posts::title.set("Revisado"), posts::views.increment(1)], &db)
    ///     .await?;
    /// ```
    ///
    /// Não passa pelo changeset: sem validações, sem `prepare` e sem tocar `updated_at` (para
    /// isso, inclua `posts::updated_at.set(Timestamp::now())`).
    ///
    /// # Errors
    ///
    /// `RORS-DB-028` sem filtro (use [`QueryOf::update_all_rows`]); `RORS-DB-029` sem
    /// atribuições, com coluna repetida ou com o `id`; `RORS-DB-013` ou `RORS-DB-014` (`409`) se
    /// o novo valor violar uma restrição (nada é alterado); `RORS-DB-015`, `RORS-DB-017` ou
    /// `RORS-DB-003` como em [`QueryOf::all`].
    pub async fn update_all<'e>(
        self,
        assignments: impl IntoIterator<Item = Assign<R>>,
        exec: impl Executor<'e>,
    ) -> Result<u64, DbError> {
        if self.filter.is_none() {
            return Err(DbError::UnfilteredUpdate { table: R::TABLE });
        }
        self.update(assignments.into_iter().collect(), exec).await
    }

    /// Altera todas as linhas da tabela (os filtros são ignorados), como
    /// [`QueryOf::update_all`]. O nome é explícito de propósito.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::update_all`], menos o `RORS-DB-028`.
    pub async fn update_all_rows<'e>(
        mut self,
        assignments: impl IntoIterator<Item = Assign<R>>,
        exec: impl Executor<'e>,
    ) -> Result<u64, DbError> {
        self.filter = None;
        self.update(assignments.into_iter().collect(), exec).await
    }

    async fn update<'e>(self, assignments: Vec<Assign<R>>, exec: impl Executor<'e>) -> Result<u64, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let invalid = |problem: String| DbError::InvalidAssignments { table: R::TABLE, problem };
        if assignments.is_empty() {
            return Err(invalid("passe ao menos uma atribuição (`coluna.set(v)`, `coluna.increment(n)`)".to_owned()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for a in &assignments {
            if a.column == "id" {
                return Err(invalid("o `id` não pode ser alterado".to_owned()));
            }
            if !seen.insert(a.column) {
                return Err(invalid(format!("a coluna `{}` aparece mais de uma vez", a.column)));
            }
        }
        // A coluna do tenant só recebe o próprio tenant do escopo (ADR 0387).
        if let Some(column_name) = R::TENANT
            && let TenantScope::One(id) = tenant::current()
            && let Some(a) = assignments.iter().find(|a| a.column == column_name)
        {
            match a.op {
                AssignOp::Set => tenant::same_tenant(R::TABLE, column_name, &a.value, id)?,
                AssignOp::Add | AssignOp::Sub => {
                    return Err(DbError::TenantMismatch { table: R::TABLE, column: column_name });
                }
            }
        }
        let columns: Vec<&'static str> = assignments.iter().map(|a| a.column).collect();
        // `(coluna gravada, coluna de origem, operação, valor)`. A coluna nova de um `dual_write`
        // (ADR 0350) recebe o mesmo valor; num incremento, `nova = antiga + n`: o lado direito do
        // `SET` lê os valores de antes, e as duas terminam iguais.
        let mut sets: Vec<(&'static str, &'static str, AssignOp, Param)> =
            assignments.into_iter().map(|a| (a.column, a.column, a.op, a.value)).collect();
        for (source, target) in R::DUAL_WRITES {
            if sets.iter().any(|(c, ..)| c == target) {
                continue;
            }
            if let Some((_, _, op, value)) = sets.iter().find(|(c, ..)| c == source).cloned() {
                sets.push((target, source, op, value));
            }
        }
        let mut scope = Trail::Bulk.scope::<R>(exec.conn()).await?;
        let mut query = SqlBuf::new(scope.conn().dialect());
        query.push(&format!("UPDATE {} SET ", sql::quote(R::TABLE)));
        for (i, (column, source, op, value)) in sets.into_iter().enumerate() {
            if i > 0 {
                query.push(", ");
            }
            query.column(column);
            query.push(" = ");
            match op {
                AssignOp::Set => {}
                AssignOp::Add | AssignOp::Sub => {
                    query.column(source);
                    query.push(if op == AssignOp::Add { " + " } else { " - " });
                }
            }
            query.param(value);
        }
        let scoped = self.where_clause();
        query.filter(scoped.as_deref().map(|e| &e.node));
        query.check::<R>()?;
        Trail::Bulk.run::<R>(scope, query, Write::Update, AuditAction::Update, &columns).await
    }

    /// Apaga de vez as linhas que passam nos filtros, mesmo num Record com
    /// `#[record(soft_delete)]` (ADR 0148), e devolve quantas foram apagadas. Combine com
    /// `only_deleted()` para limpar as apagadas há muito tempo.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::delete_all`].
    pub async fn hard_delete_all<'e>(self, exec: impl Executor<'e>) -> Result<u64, DbError> {
        if self.filter.is_none() {
            return Err(DbError::UnfilteredDelete { table: R::TABLE });
        }
        self.remove(exec, Trail::Bulk, AuditAction::HardDelete).await
    }

    /// O `delete` por chave de `ops::delete`, que grava a sua própria linha de auditoria.
    pub(crate) async fn mark_deleted(self, conn: Conn<'_>) -> Result<u64, DbError> {
        self.delete(conn, Trail::Skip).await
    }

    /// Num Record com `#[record(soft_delete)]`, marca as linhas em `deleted_at` (só as que ainda
    /// não estavam apagadas); nos demais, apaga.
    async fn delete<'e>(self, exec: impl Executor<'e>, trail: Trail) -> Result<u64, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        if !R::SOFT_DELETE {
            return self.remove(exec, trail, AuditAction::Delete).await;
        }
        let now = Param::Timestamp(crate::record::Timestamp::now());
        let mut scope = trail.scope::<R>(exec.conn()).await?;
        let mut query = SqlBuf::new(scope.conn().dialect());
        query.push(&format!("UPDATE {} SET ", sql::quote(R::TABLE)));
        query.column("deleted_at");
        query.push(" = ");
        query.param(now);
        let alive = Expr::<R>::new(Node::Null { column: "deleted_at", negated: false });
        let condition = match self.where_clause() {
            Some(scoped) => alive.and(scoped.into_owned()),
            None => alive,
        };
        query.filter(Some(&condition.node));
        query.check::<R>()?;
        trail.run::<R>(scope, query, Write::Update, AuditAction::Delete, &[]).await
    }

    /// `DELETE` das linhas que passam nos filtros (com a condição de soft delete do modo).
    async fn remove<'e>(self, exec: impl Executor<'e>, trail: Trail, action: AuditAction) -> Result<u64, DbError> {
        // Num Record com tenant, sem escopo é erro (ADR 0387).
        self.require_tenant()?;
        let mut scope = trail.scope::<R>(exec.conn()).await?;
        let mut query = SqlBuf::new(scope.conn().dialect());
        query.push(&format!("DELETE FROM {}", sql::quote(R::TABLE)));
        let scoped = self.where_clause();
        query.filter(scoped.as_deref().map(|e| &e.node));
        query.check::<R>()?;
        trail.run::<R>(scope, query, Write::Delete, action, &[]).await
    }
}

/// Se uma operação em massa grava a auditoria das linhas que tocou (ADR 0349).
#[derive(Clone, Copy)]
enum Trail {
    /// Com `#[record(audited)]`, uma linha em `rors_audits` por linha tocada.
    Bulk,
    /// Quem chamou grava a sua própria linha (o `delete` por chave).
    Skip,
}

impl Trail {
    fn audits<R: Record>(self) -> bool {
        R::AUDITED && matches!(self, Trail::Bulk)
    }

    /// Com auditoria e o pool, uma transação própria: o comando e a trilha saem juntos.
    async fn scope<R: Record>(self, conn: Conn<'_>) -> Result<Scoped<'_>, DbError> {
        if self.audits::<R>() { Scoped::begin(conn).await } else { Ok(Scoped::Borrowed(conn)) }
    }

    /// Executa o comando. Com auditoria, pede as chaves com `RETURNING` e grava a trilha delas.
    async fn run<R: Record>(
        self,
        mut scope: Scoped<'_>,
        mut query: SqlBuf,
        write: Write,
        action: AuditAction,
        columns: &[&str],
    ) -> Result<u64, DbError> {
        if !self.audits::<R>() {
            return scope
                .conn()
                .execute(query.text, query.params)
                .await
                .map_err(|e| write_error(write, R::TABLE, &[], &[], e));
        }
        query.push(" RETURNING ");
        query.column("id");
        let result = async {
            let rows = scope
                .conn()
                .fetch_all(query.text, query.params)
                .await
                .map_err(|e| write_error(write, R::TABLE, &[], &[], e))?;
            let ids = rows.iter().map(|row| row.get::<i64>(R::TABLE, "id")).collect::<Result<Vec<_>, _>>()?;
            audit::write_many(scope.conn(), R::TABLE, &ids, action, columns).await?;
            Ok(u64::try_from(ids.len()).unwrap_or(u64::MAX))
        }
        .await;
        scope.finish(result).await
    }
}

/// Os pares `(chave, alvo)` da tabela de junção de um `many_to_many` (ADR 0150) com `fk`
/// em `keys`, sem os de alvo nulo. `keys` já vem em blocos abaixo do limite de parâmetros.
pub(crate) async fn fetch_links(
    conn: Conn<'_>,
    table: &'static str,
    fk: &'static str,
    target_fk: &'static str,
    keys: &[i64],
) -> Result<Vec<(i64, i64)>, DbError> {
    let mut query = SqlBuf::new(conn.dialect());
    query.push("SELECT ");
    query.column(fk);
    query.push(", ");
    query.column(target_fk);
    query.push(" FROM ");
    query.column(table);
    let values = keys.iter().map(|key| Param::I64(*key)).collect();
    let condition = Expr::<()>::key_in(fk, values).and(Expr::new(Node::Null { column: target_fk, negated: true }));
    query.filter(Some(&condition.node));
    let rows = conn
        .fetch_all(query.text, query.params)
        .await
        .map_err(|e| DbError::driver(format!("consulta em `{table}`"), e))?;
    rows.iter().map(|row| Ok((row.get::<i64>(table, fk)?, row.get::<i64>(table, target_fk)?))).collect()
}

/// Liga ou desliga `from` e `to` na tabela de junção de um `many_to_many` (ADR 0150).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// `INSERT … ON CONFLICT DO NOTHING`.
    Insert,
    /// `DELETE … WHERE fk = from AND target_fk = to`.
    Delete,
}

/// Executa o [`Link`]; devolve se alguma linha mudou.
pub(crate) async fn write_link<'e>(
    exec: impl Executor<'e>,
    link: Link,
    (table, fk, target_fk): (&'static str, &'static str, &'static str),
    (from, to): (i64, i64),
) -> Result<bool, DbError> {
    let conn = exec.conn();
    let mut query = SqlBuf::new(conn.dialect());
    let write = match link {
        Link::Insert => {
            query.push("INSERT INTO ");
            query.column(table);
            query.push(" (");
            query.column(fk);
            query.push(", ");
            query.column(target_fk);
            query.push(") VALUES (");
            query.param(Param::I64(from));
            query.push(", ");
            query.param(Param::I64(to));
            // Com o índice único `(fk, target_fk)`, ligar de novo não é erro nem duplica.
            query.push(") ON CONFLICT DO NOTHING");
            Write::Insert
        }
        Link::Delete => {
            query.push("DELETE FROM ");
            query.column(table);
            query.push(" WHERE ");
            query.column(fk);
            query.push(" = ");
            query.param(Param::I64(from));
            query.push(" AND ");
            query.column(target_fk);
            query.push(" = ");
            query.param(Param::I64(to));
            Write::Delete
        }
    };
    conn.execute(query.text, query.params).await.map(|n| n > 0).map_err(|e| write_error(write, table, &[], &[], e))
}

/// Lotes de uma consulta, criados por [`QueryOf::batches`] (ADR 0087).
pub struct Batches<R> {
    query: QueryOf<R>,
    size: u32,
    /// O `id` da última linha devolvida.
    after: Option<i64>,
    done: bool,
}

impl<R: Record> fmt::Debug for Batches<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Batches")
            .field("query", &self.query)
            .field("size", &self.size)
            .field("after", &self.after)
            .finish()
    }
}

impl<R: Record> Batches<R> {
    /// O próximo lote, ou `None` quando acabaram as linhas.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`QueryOf::all`]. Depois de um erro, o mesmo lote pode ser pedido de novo.
    pub async fn next<'e>(&mut self, exec: impl Executor<'e>) -> Result<Option<Vec<R>>, DbError> {
        if self.done {
            return Ok(None);
        }
        let mut query = self.query.clone();
        if let Some(after) = self.after {
            query = query.filter(Expr::new(Node::Compare { column: "id", op: ">", value: Param::I64(after) }));
        }
        let items = query.fetch(exec.conn(), Some(self.size), None).await?;
        if items.len() < usize::try_from(self.size).unwrap_or(usize::MAX) {
            self.done = true;
        }
        match items.last() {
            Some(last) => {
                self.after = Some(last.id().get());
                Ok(Some(items))
            }
            None => Ok(None),
        }
    }
}

/// ` ORDER BY …`, com o `NULL` na mesma posição nos dois dialetos (o padrão do PostgreSQL).
/// O `id` nunca é `NULL`, e o desempate fica só `ASC`. Vazio sem colunas.
fn order_sql(order: &[(&str, Direction)]) -> String {
    order_sql_in(None, order)
}

/// O `ORDER BY` de uma janela (ADR 0108), com o `id` no fim quando `tie_break`.
pub(crate) fn window_order_sql<R>(orders: &[Order<R>], tie_break: bool) -> String {
    let mut order: Vec<(&str, Direction)> = orders.iter().map(|o| (o.column, o.direction)).collect();
    if tie_break && !order.iter().any(|(c, _)| *c == "id") {
        order.push(("id", Direction::Asc));
    }
    order_sql(&order)
}

/// `ORDER BY`, com as colunas qualificadas por `table` quando há um.
fn order_sql_in(table: Option<&str>, order: &[(&str, Direction)]) -> String {
    let mut out = String::new();
    for (i, (column, direction)) in order.iter().enumerate() {
        out.push_str(if i == 0 { " ORDER BY " } else { ", " });
        out.push_str(&order_term(table, column, *direction));
    }
    out
}

/// As linhas de uma tabela de junção que ligam o Record `"p"` aos alvos, para o join por
/// `many_to_many` (ADR 0288) e por `has_many(.., through = ..)` (ADR 0289).
#[derive(Clone)]
pub(crate) struct Links {
    table: &'static str,
    /// Coluna que aponta para o Record da consulta.
    fk: &'static str,
    /// Coluna que aponta para o alvo.
    target_fk: &'static str,
    /// A condição da junção (o soft delete do Record de junção); nenhuma na tabela sem Record.
    filter: Option<Node>,
}

impl Links {
    /// Uma tabela de junção sem Record, só com as duas chaves (`many_to_many`).
    pub(crate) fn table(table: &'static str, fk: &'static str, target_fk: &'static str) -> Self {
        Self { table, fk, target_fk, filter: None }
    }

    /// `"<alias>"."id" IN (SELECT <alvo> FROM <junção> WHERE <fk> = "p"."id" AND (<condição>))`.
    pub(crate) fn write(&self, out: &mut SqlBuf, alias: &str) {
        // Nomes de colunas e tabelas dos Records e das associações (do derive), não texto externo.
        out.push(&format!(
            "\"{alias}\".\"id\" IN (SELECT {} FROM {} WHERE {} = \"p\".\"id\"",
            sql::quote(self.target_fk),
            sql::quote(self.table),
            sql::quote(self.fk),
        ));
        if let Some(filter) = &self.filter {
            out.push(" AND (");
            out.node(filter);
            out.push(")");
        }
        out.push(")");
    }
}

/// O agrupamento, o `HAVING` e a ordem pedida de uma projeção (ADRs 0091, 0092 e 0278).
#[derive(Clone, Copy, Default)]
pub(crate) struct ProjectionShape<'a> {
    /// As colunas do grupo, com agrupamento ou agregação; `None` sem eles.
    pub(crate) grouped: Option<&'a [&'static str]>,
    pub(crate) having: &'a [HavingCond],
    /// A ordem pedida depois do `select`.
    pub(crate) order: &'a [OrderTerm],
}

/// Um critério de ordem pedido na projeção (ADR 0278): uma coluna ou uma agregação.
#[derive(Clone, Copy, Debug)]
pub(crate) enum OrderTerm {
    Column(&'static str, Direction),
    Aggregate(AggregateSql, Direction),
}

/// Um critério do `ORDER BY` sobre uma agregação (ADR 0278), com os nulos como nas colunas.
pub(crate) fn aggregate_order_term(expression: &str, direction: Direction) -> String {
    match direction {
        Direction::Asc => format!("{expression} ASC NULLS LAST"),
        Direction::Desc => format!("{expression} DESC NULLS FIRST"),
    }
}

/// Um critério do `ORDER BY`: a coluna (qualificada por `table` quando há um) e a direção,
/// com os nulos no fim na ordem crescente e no começo na decrescente, nos dois bancos.
pub(crate) fn order_term(table: Option<&str>, column: &str, direction: Direction) -> String {
    let mut out = String::new();
    if let Some(table) = table {
        out.push_str(&sql::quote(table));
        out.push('.');
    }
    out.push_str(&sql::quote(column));
    out.push_str(match direction {
        Direction::Asc if column == "id" => " ASC",
        Direction::Asc => " ASC NULLS LAST",
        Direction::Desc => " DESC NULLS FIRST",
    });
    out
}

/// `LIMIT`/`OFFSET`. São números do próprio framework (`u32`/`u64`), não texto externo:
/// seguros no SQL.
pub(crate) fn limit_sql(dialect: Dialect, limit: Option<u32>, offset: Option<u64>) -> String {
    match (limit, offset) {
        (Some(limit), Some(offset)) => format!(" LIMIT {limit} OFFSET {offset}"),
        (Some(limit), None) => format!(" LIMIT {limit}"),
        // O SQLite só aceita OFFSET depois de LIMIT; -1 é "sem limite".
        (None, Some(offset)) if dialect == Dialect::Sqlite => format!(" LIMIT -1 OFFSET {offset}"),
        (None, Some(offset)) => format!(" OFFSET {offset}"),
        (None, None) => String::new(),
    }
}

/// As condições presentes, unidas com `AND`, na ordem dada.
fn and_all<R, const N: usize>(conditions: [Option<Expr<R>>; N]) -> Option<Expr<R>> {
    conditions.into_iter().flatten().reduce(Expr::and)
}

/// Coluna tipada, para o código gerado por `#[derive(Record)]` (fica em `__private`: criar uma
/// coluna à mão contornaria a verificação de tipos).
pub const fn column<R, T>(name: &'static str) -> TypedColumn<R, T> {
    TypedColumn { name, _types: PhantomData }
}

/// Consulta vazia, para o `query()` gerado por `#[derive(Record)]`.
pub fn query<R: Record>() -> QueryOf<R> {
    QueryOf::new()
}

/// Busca a primeira linha que passa na condição; `RORS-DB-012` (`404`) se nenhuma passar.
pub async fn find_by<'e, R: Record>(condition: Expr<R>, exec: impl Executor<'e>) -> Result<R, DbError> {
    QueryOf::new().filter(condition).first(exec).await?.ok_or_else(|| ops::not_found::<R>(None))
}

// -------------------------------------------------------------------------------------------
// Paginated
// -------------------------------------------------------------------------------------------

/// Uma página de resultados com o total, devolvida por [`QueryOf::paginate`].
///
/// Em JSON: `{"items": [...], "page": 2, "per_page": 20, "total": 45, "total_pages": 3}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Paginated<T> {
    /// As linhas desta página.
    pub items: Vec<T>,
    /// Número da página, a partir de 1.
    pub page: u32,
    /// Tamanho de página usado (entre 1 e [`MAX_PAGE_SIZE`]).
    pub per_page: u32,
    /// Total de linhas que passam nos filtros.
    pub total: u64,
    /// Total de páginas (`0` se não houver linhas).
    pub total_pages: u64,
}

impl<T> Paginated<T> {
    /// Página montada fora do [`QueryOf::paginate`] (ex.: um adaptador em memória), no mesmo
    /// formato JSON. `page` e `per_page` são ajustados como no `paginate`.
    pub fn new(items: Vec<T>, page: u32, per_page: u32, total: u64) -> Self {
        let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
        Self { items, page: page.max(1), per_page, total, total_pages: total.div_ceil(u64::from(per_page)) }
    }

    /// Se existe uma página seguinte.
    pub fn has_next(&self) -> bool {
        u64::from(self.page) < self.total_pages
    }

    /// Se existe uma página anterior.
    pub fn has_prev(&self) -> bool {
        self.page > 1
    }

    /// Converte cada item (ex.: para o DTO da resposta), mantendo a paginação.
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> Paginated<U> {
        Paginated {
            items: self.items.into_iter().map(f).collect(),
            page: self.page,
            per_page: self.per_page,
            total: self.total,
            total_pages: self.total_pages,
        }
    }
}

/// O id de um cursor: o texto de um `next_cursor`, um inteiro positivo em decimal, sem sinal
/// nem zero à esquerda e com no máximo 19 dígitos.
fn parse_cursor(cursor: &str) -> Option<i64> {
    let valid = !cursor.is_empty()
        && cursor.len() <= 19
        && !cursor.starts_with('0')
        && cursor.bytes().all(|b| b.is_ascii_digit());
    if valid { cursor.parse().ok() } else { None }
}

/// Maior cursor aceito pelo [`QueryOf::cursor_page_by`]: lê-lo custa pouco, e um texto
/// longo vindo do cliente é recusado antes de qualquer decodificação.
const MAX_CURSOR_LEN: usize = 4096;

/// A direção no cursor do `cursor_page_by`: `a` crescente, `d` decrescente.
fn sort_tag(sort: Sort) -> &'static str {
    match sort {
        Sort::Asc => "a",
        Sort::Desc => "d",
    }
}

/// O valor e o id de um cursor do `cursor_page_by`: `<coluna>.<a|d>.<valor>_<id>` (ADR 0193).
/// Um cursor de outra coluna ou direção é recusado: aplicado a outra ordem, ele pularia ou
/// repetiria linhas sem erro.
fn parse_keyed_cursor<T: CursorKey>(cursor: &str, column: &str, sort: Sort) -> Option<(T, i64)> {
    if cursor.len() > MAX_CURSOR_LEN {
        return None;
    }
    let (name, rest) = cursor.split_once('.')?;
    let (tag, rest) = rest.split_once('.')?;
    if name != column || tag != sort_tag(sort) {
        return None;
    }
    let (value, id) = rest.rsplit_once('_')?;
    Some((T::from_cursor(value)?, parse_cursor(id)?))
}

/// Direção do [`QueryOf::cursor_page_by`] e de [`TypedColumn::by`]; mora no `rors-core` para
/// que o extrator `Sorting` do `rors-web` a entregue (ADR 0179).
pub use rors_core::Sort;

/// Tipo de coluna que pode ordenar um [`QueryOf::cursor_page_by`]: `String`, `i16`, `i32`,
/// `i64`, [`Timestamp`](crate::record::Timestamp), [`Date`](crate::record::Date) e
/// [`Id`](crate::record::Id). Colunas `Option` ficam de fora, porque `NULL` não entra numa
/// comparação; `f32` e `f64`, porque o valor no cursor precisaria ser exato.
#[diagnostic::on_unimplemented(
    message = "uma coluna `{Self}` não pode ordenar o `cursor_page_by`",
    note = "use uma coluna de texto, inteiro, `Timestamp`, `Date` ou `Id`, sem `Option`"
)]
pub trait CursorKey: FieldType + sealed::Sealed {
    #[doc(hidden)]
    fn to_cursor(&self) -> String;

    #[doc(hidden)]
    fn from_cursor(text: &str) -> Option<Self>;
}

macro_rules! integer_cursor_key {
    ($($ty:ty),*) => {$(
        impl CursorKey for $ty {
            fn to_cursor(&self) -> String {
                self.to_string()
            }

            fn from_cursor(text: &str) -> Option<Self> {
                let value: Self = text.parse().ok()?;
                (value.to_string() == text).then_some(value)
            }
        }
    )*};
}

integer_cursor_key!(i16, i32, i64);

impl<T: 'static> CursorKey for crate::record::Id<T> {
    fn to_cursor(&self) -> String {
        self.get().to_string()
    }

    fn from_cursor(text: &str) -> Option<Self> {
        i64::from_cursor(text).map(crate::record::Id::new)
    }
}

impl CursorKey for crate::record::Timestamp {
    fn to_cursor(&self) -> String {
        self.unix_micros().to_string()
    }

    fn from_cursor(text: &str) -> Option<Self> {
        i64::from_cursor(text).and_then(Self::from_unix_micros)
    }
}

impl CursorKey for crate::record::Date {
    fn to_cursor(&self) -> String {
        self.to_string()
    }

    fn from_cursor(text: &str) -> Option<Self> {
        let value: Self = text.parse().ok()?;
        (value.to_string() == text).then_some(value)
    }
}

/// Texto em hexadecimal minúsculo: o valor no cursor fica só com `[0-9a-f]`, sem escape na URL.
impl CursorKey for String {
    fn to_cursor(&self) -> String {
        use std::fmt::Write as _;
        self.bytes().fold(String::with_capacity(self.len() * 2), |mut out, b| {
            // escrever numa `String` não falha
            let _ = write!(out, "{b:02x}");
            out
        })
    }

    fn from_cursor(text: &str) -> Option<Self> {
        let digit = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        };
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let bytes =
            pairs.iter().map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?)).collect::<Option<Vec<u8>>>()?;
        String::from_utf8(bytes).ok()
    }
}

fn invalid_cursor(table: &'static str) -> DbError {
    let mut fields = rors_core::FieldErrors::new();
    crate::record::validate::push(&mut fields, "cursor", "use o `next_cursor` da página anterior");
    DbError::InvalidCursor {
        table,
        class: rors_core::ErrorClass::validation("RORS-DB-026", "O cursor de paginação é inválido.", fields),
    }
}

// -------------------------------------------------------------------------------------------
// CursorPage
// -------------------------------------------------------------------------------------------

/// Uma página por cursor, devolvida por [`QueryOf::cursor_page`] (ADR 0072).
///
/// Em JSON: `{"items": [...], "limit": 20, "next_cursor": "42"}`, com `next_cursor` `null` na
/// última página.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CursorPage<T> {
    /// As linhas desta página.
    pub items: Vec<T>,
    /// Tamanho de página usado (entre 1 e [`MAX_PAGE_SIZE`]).
    pub limit: u32,
    /// O cursor da página seguinte, opaco; `None` na última.
    pub next_cursor: Option<String>,
}

impl<T> CursorPage<T> {
    /// Converte cada item (ex.: para o DTO da resposta), mantendo o cursor.
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> CursorPage<U> {
        CursorPage { items: self.items.into_iter().map(f).collect(), limit: self.limit, next_cursor: self.next_cursor }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Id, Timestamp};

    struct Thing;

    impl Record for Thing {
        const TABLE: &'static str = "things";
        const COLUMNS: &'static [&'static str] = &["id", "name"];
        const TIMESTAMPS: bool = false;

        fn id(&self) -> Id<Self> {
            Id::new(1)
        }

        fn __decode(_: &crate::record::Row) -> Result<Self, DbError> {
            Ok(Thing)
        }

        fn __key(&self, _: &str) -> Option<i64> {
            None
        }
    }

    const NAME: TypedColumn<Thing, String> = column("name");
    const NOTE: TypedColumn<Thing, Option<String>> = column("note");
    const AT: TypedColumn<Thing, Option<Timestamp>> = column("at");

    fn sql(query: &QueryOf<Thing>, dialect: Dialect) -> String {
        query.select_sql(dialect, query.limit, query.offset).text
    }

    #[test]
    fn filters_become_parameters_with_dialect_placeholders() {
        let q = QueryOf::<Thing>::new()
            .filter(NAME.eq("a").or(NOTE.is_null()))
            .filter(NAME.eq_any(["b", "c"]).not())
            .order(AT.desc())
            .limit(10)
            .offset(20);
        assert_eq!(
            sql(&q, Dialect::Postgres),
            r#"SELECT "id", "name" FROM "things" WHERE (("name" = $1 OR "note" IS NULL) AND (NOT "name" IN ($2, $3))) ORDER BY "at" DESC NULLS FIRST, "id" ASC LIMIT 10 OFFSET 20"#
        );
        let buf = q.select_sql(Dialect::Sqlite, None, Some(5));
        assert!(buf.text.ends_with(r#""id" ASC LIMIT -1 OFFSET 5"#), "{}", buf.text);
        assert_eq!(buf.params, [Param::Text("a".into()), Param::Text("b".into()), Param::Text("c".into())]);
    }

    #[test]
    fn text_search_uses_functions_without_wildcards() {
        let render = |e: Expr<Thing>, d| {
            let mut out = SqlBuf::new(d);
            out.node(&e.node);
            out.text
        };
        assert_eq!(render(NAME.contains("50%"), Dialect::Sqlite), r#"instr("name", ?) > 0"#);
        assert_eq!(render(NAME.icontains("x"), Dialect::Postgres), r#"strpos(lower("name"), lower($1)) > 0"#);
        assert_eq!(render(NOTE.starts_with("x"), Dialect::Postgres), r#"strpos("note", $1) = 1"#);
        assert_eq!(render(NAME.eq_any(Vec::<String>::new()), Dialect::Sqlite), "(1 = 0)");
    }

    #[test]
    fn association_filters_are_subqueries_that_ignore_null_keys() {
        let render = |e: Expr<Thing>, d| {
            let mut out = SqlBuf::new(d);
            out.node(&e.node);
            (out.text, out.params.len())
        };
        let has =
            Expr::<Thing>::subquery(("id", false), "posts", "thing_id", true, Some(NAME.eq("x").or(NOTE.is_null())));
        assert_eq!(
            render(has.not(), Dialect::Postgres),
            (
                r#"(NOT "id" IN (SELECT "thing_id" FROM "posts" WHERE "thing_id" IS NOT NULL AND ("name" = $1 OR "note" IS NULL)))"#
                    .to_owned(),
                1
            )
        );
        let parent = Expr::<Thing>::subquery::<Thing>(("owner_id", true), "owners", "id", false, None);
        assert_eq!(
            render(parent.not(), Dialect::Sqlite).0,
            r#"(NOT ("owner_id" IS NOT NULL AND "owner_id" IN (SELECT "id" FROM "owners")))"#
        );

        // a condição da subconsulta conta na profundidade
        let mut deep = NAME.eq("x");
        for _ in 1..MAX_DEPTH {
            deep = deep.not();
        }
        assert!(matches!(Expr::<Thing>::subquery(("id", false), "t", "x", true, Some(deep)).node, Node::TooDeep));
    }

    #[test]
    fn debug_never_shows_values() {
        let shown = format!("{:?}", NAME.eq("segredo@exemplo.com"));
        assert_eq!(shown, r#"Expr("name" = ?)"#);
        let shown = format!("{:?}", QueryOf::<Thing>::new().filter(NAME.eq("segredo")));
        assert!(!shown.contains("segredo"), "{shown}");
    }

    #[test]
    fn long_chains_stay_flat_and_deep_nesting_is_an_error_not_a_stack_overflow() {
        // `or` e `filter` em laço: um nível só, qualquer tamanho
        let mut any = NAME.eq("0");
        let mut query = QueryOf::<Thing>::new();
        for n in 1..50_000 {
            any = any.or(NAME.eq(n.to_string()));
            query = query.filter(NOTE.is_null());
        }
        assert_eq!(any.depth, 2);
        let buf = QueryOf::<Thing>::new().filter(any).select_sql(Dialect::Sqlite, None, None);
        assert_eq!((buf.params.len(), buf.check::<Thing>().is_ok()), (50_000, false), "limite de parâmetros");
        assert!(query.select_sql(Dialect::Sqlite, None, None).check::<Thing>().is_ok());

        // alternância e `not` em laço: profundidade limitada, sem estourar a pilha (nem no Drop)
        let mut deep = NAME.eq("x");
        for n in 0..50_000 {
            deep = if n % 2 == 0 { deep.and(NOTE.is_null()) } else { deep.or(NOTE.is_null()) }.not();
        }
        assert!(format!("{deep:?}").contains("1 = 0"));
        let buf = QueryOf::<Thing>::new().filter(deep).select_sql(Dialect::Sqlite, None, None);
        assert!(matches!(buf.check::<Thing>(), Err(DbError::TooDeep { max: 32, .. })));

        // até o limite, funciona
        let mut ok = NAME.eq("x");
        for _ in 1..MAX_DEPTH {
            ok = ok.not();
        }
        assert_eq!(ok.depth, MAX_DEPTH);
        let buf = QueryOf::<Thing>::new().filter(ok).select_sql(Dialect::Sqlite, None, None);
        assert!(buf.check::<Thing>().is_ok());
    }

    #[test]
    fn too_many_parameters_is_an_error() {
        let mut buf = SqlBuf::new(Dialect::Sqlite);
        buf.node(&NAME.eq_any((0..40_000).map(|n| n.to_string())).node);
        assert!(matches!(buf.check::<Thing>(), Err(DbError::TooManyParameters { count: 40_000, max: 32_766, .. })));
    }

    #[test]
    fn pagination_metadata() {
        let p = Paginated::new(vec![1, 2], 1, 2, 3);
        assert_eq!(p.total_pages, 2);
        assert!(p.has_next() && !p.has_prev());
        let empty = Paginated::<u8>::new(Vec::new(), 0, 0, 0);
        assert_eq!((empty.page, empty.per_page, empty.total_pages), (1, 1, 0));
        let q = p.map(|n| n * 10);
        assert_eq!((q.items, q.total), (vec![10, 20], 3));
    }
}
