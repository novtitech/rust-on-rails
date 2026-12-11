//! Join tipado no query builder (ADR 0155): `Post::query().join(posts::author)` junta cada
//! Record ao alvo do `belongs_to`, e `Author::query().join(authors::posts)` às linhas do
//! `has_many` (ADR 0282); os dois aceitam filtros, ordem e projeção com colunas das duas
//! tabelas.
//!
//! Cada lado vira uma subconsulta com os próprios filtros e o soft delete, e as duas se juntam
//! por `INNER JOIN` na chave: as colunas de um lado nunca ficam ambíguas com as do outro. O
//! lado de cada item (`Expr`, `Order`, coluna) sai do tipo do Record dele, por uma marca
//! ([`OnBase`] ou [`OnJoined`]) que o compilador deduz.

use std::fmt;

use crate::db::Dialect;
use crate::error::DbError;
use crate::record::assoc::{BelongsTo, HasMany, HasManyThrough, HasOne, ManyToMany, References};
use crate::record::exec::{Conn, Executor};
use crate::record::query::{
    Direction, Expr, HavingCond, Links, Numeric, Order, Ordered, QueryOf, SqlBuf, TypedColumn, aggregate_order_term,
    limit_sql, order_term,
};
use crate::record::select::{Aggregate, AggregateOrder, Having};
use crate::record::value::{FieldType, Row};
use crate::record::{MAX_PAGE_SIZE, Paginated, Record, sql};

/// Apelido da subconsulta da tabela da consulta.
const BASE: &str = "p";
/// Apelido da subconsulta da tabela ligada.
const JOINED: &str = "j";

mod sealed {
    pub trait Sealed {}
}

impl<R> sealed::Sealed for Expr<R> {}
impl<R> sealed::Sealed for Order<R> {}
impl<R, X> sealed::Sealed for TypedColumn<R, X> {}
impl<R, O> sealed::Sealed for Aggregate<R, O> {}
impl<R> sealed::Sealed for Having<R> {}
impl<R> sealed::Sealed for AggregateOrder<R> {}

/// Um critério de ordem pedido na projeção do join (ADR 0278).
#[derive(Clone, Debug)]
enum JoinTerm {
    /// Uma coluna de um dos lados.
    Column(Key, Direction),
    /// Uma agregação, com a coluna já qualificada pelo lado.
    Aggregate(String, Direction),
}

impl JoinTerm {
    fn sql(&self) -> String {
        match self {
            Self::Column((side, column), direction) => order_term(Some(side), column, *direction),
            Self::Aggregate(expression, direction) => aggregate_order_term(expression, *direction),
        }
    }
}

/// Critério aceito pelo [`JoinedSelect::order`]: a ordem por uma coluna ou por uma agregação,
/// de qualquer das duas tabelas (`authors::name.asc()`, `count_star::<Post>().desc()`; ADR 0278),
/// ou uma tupla de dois a quatro deles, com as tabelas misturadas (ADR 0291).
pub trait JoinSelectOrder<R, T, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>);
}

impl<R, T> JoinSelectOrder<R, T, OnBase> for Order<R> {
    fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>) {
        let (column, direction) = self.parts();
        select.order.push(JoinTerm::Column((BASE, column), direction));
    }
}

impl<R, T> JoinSelectOrder<R, T, OnJoined> for Order<T> {
    fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>) {
        let (column, direction) = self.parts();
        select.order.push(JoinTerm::Column((JOINED, column), direction));
    }
}

impl<R, T> JoinSelectOrder<R, T, OnBase> for AggregateOrder<R> {
    fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>) {
        let (function, direction) = self.parts();
        select.order.push(JoinTerm::Aggregate(function.sql_on(Some(BASE)), direction));
    }
}

impl<R, T> JoinSelectOrder<R, T, OnJoined> for AggregateOrder<T> {
    fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>) {
        let (function, direction) = self.parts();
        select.order.push(JoinTerm::Aggregate(function.sql_on(Some(JOINED)), direction));
    }
}

/// Uma coluna no join: o apelido do lado ([`BASE`] ou [`JOINED`]) e o nome.
type Key = (&'static str, &'static str);

/// Marca de um item sobre a tabela da consulta (o `R` de `Joined<R, T>`), deduzida pelo
/// compilador.
#[derive(Debug)]
pub enum OnBase {}

/// Marca de um item sobre a tabela ligada pelo join (o `T` de `Joined<R, T>`), deduzida pelo
/// compilador.
#[derive(Debug)]
pub enum OnJoined {}

/// Consulta com join, criada por [`QueryOf::join`]. Termina em `all` (pares `(R, T)`),
/// `first`, `count` ou numa projeção com [`Joined::select`].
pub struct Joined<R, T> {
    base: QueryOf<R>,
    joined: QueryOf<T>,
    on: On<T>,
    /// Os critérios do `ORDER BY`, com o apelido do lado.
    order: Vec<(Key, Direction)>,
    limit: Option<u32>,
    offset: Option<u64>,
}

impl<R, T> Clone for Joined<R, T> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            joined: self.joined.clone(),
            on: self.on.clone(),
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
        }
    }
}

/// Mostra o SQL (dialeto SQLite) com `?` no lugar dos valores.
impl<R: Record, T: Record> fmt::Debug for Joined<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sql = self.sql(Dialect::Sqlite, &pair_list::<R, T>(), Shape::Rows(&[], self.limit, self.offset));
        write!(f, "Joined({})", sql.text)
    }
}

/// A condição do `INNER JOIN`.
enum On<T> {
    /// `belongs_to`: a chave está na tabela da consulta (`"j"."id" = "p"."<fk>"`).
    Parent(&'static str),
    /// `has_many`: a chave está na tabela ligada (`"j"."<fk>" = "p"."id"`, ADR 0282).
    Children(&'static str),
    /// `has_one`: a linha ligada é a primeira do Record, na ordem e no escopo da associação
    /// (`"j"."id" = (SELECT "id" .. LIMIT 1)`, ADR 0287).
    FirstChild(&'static str, QueryOf<T>),
    /// `many_to_many` e `has_many(.., through = ..)`: a ligada está na junção com o Record
    /// (`"j"."id" IN (SELECT <alvo> FROM <junção> WHERE <fk> = "p"."id")`, ADRs 0288 e 0289).
    Linked(Links),
}

impl<T: Record> On<T> {
    /// A condição do `INNER JOIN` com a tabela ligada sob o apelido `alias`; o Record da
    /// consulta é sempre `"p"`.
    fn write(&self, out: &mut SqlBuf, alias: &str) {
        match self {
            On::Parent(fk) => out.push(&format!("{} = {}", qualified(alias, "id"), qualified(BASE, fk))),
            On::Children(fk) => out.push(&format!("{} = {}", qualified(alias, fk), qualified(BASE, "id"))),
            On::FirstChild(fk, first) => {
                out.push(&format!("{} = ", qualified(alias, "id")));
                first.write_first_child(out, fk);
            }
            On::Linked(links) => links.write(out, alias),
        }
    }

    /// Se um Record pode ter várias linhas ligadas (`has_many`, `many_to_many` e `through`): o
    /// `id` da ligada desempata a ordem.
    fn many(&self) -> bool {
        matches!(self, On::Children(_) | On::Linked(_))
    }
}

impl<T> Clone for On<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Parent(fk) => Self::Parent(fk),
            Self::Children(fk) => Self::Children(fk),
            Self::FirstChild(fk, first) => Self::FirstChild(fk, first.clone()),
            Self::Linked(links) => Self::Linked(links.clone()),
        }
    }
}

/// Associação aceita pelo [`QueryOf::join`]: um `belongs_to` (`posts::author`, ADR 0155), um
/// `has_many` (`authors::posts`, ADR 0282), um `has_one` (`authors::profile`, ADR 0287) ou um
/// `many_to_many` (`posts::tags`, ADR 0288) ou um `has_many(.., through = ..)`
/// (`readers::books`, ADR 0289).
pub trait JoinVia<R>: sealed::Sealed {
    /// O Record da tabela ligada.
    type Target: Record;
    #[doc(hidden)]
    fn __join(self, base: QueryOf<R>) -> Joined<R, Self::Target>;
}

impl<R, T, F> sealed::Sealed for BelongsTo<R, T, F> {}
impl<R, T> sealed::Sealed for HasMany<R, T> {}
impl<R, T> sealed::Sealed for HasOne<R, T> {}
impl<R, T> sealed::Sealed for ManyToMany<R, T> {}
impl<R, T, J> sealed::Sealed for HasManyThrough<R, T, J> {}

impl<R: Record, T: Record, F: References<T>> JoinVia<R> for BelongsTo<R, T, F> {
    type Target = T;

    fn __join(self, base: QueryOf<R>) -> Joined<R, T> {
        Joined::new(base, QueryOf::new(), On::Parent(self.foreign_key()))
    }
}

impl<R: Record, T: Record> JoinVia<R> for HasMany<R, T> {
    type Target = T;

    fn __join(self, base: QueryOf<R>) -> Joined<R, T> {
        let (fk, joined) = self.join_parts();
        Joined::new(base, joined, On::Children(fk))
    }
}

impl<R: Record, T: Record> JoinVia<R> for HasOne<R, T> {
    type Target = T;

    fn __join(self, base: QueryOf<R>) -> Joined<R, T> {
        let (fk, first) = self.join_parts();
        Joined::new(base, QueryOf::new(), On::FirstChild(fk, first))
    }
}

impl<R: Record, T: Record> JoinVia<R> for ManyToMany<R, T> {
    type Target = T;

    fn __join(self, base: QueryOf<R>) -> Joined<R, T> {
        let (join_table, fk, target_fk) = self.columns();
        Joined::new(base, QueryOf::new(), On::Linked(Links::table(join_table, fk, target_fk)))
    }
}

impl<R: Record, T: Record, J: Record> JoinVia<R> for HasManyThrough<R, T, J> {
    type Target = T;

    fn __join(self, base: QueryOf<R>) -> Joined<R, T> {
        Joined::new(base, QueryOf::new(), On::Linked(self.links()))
    }
}

impl<R: Record, T> Joined<R, T> {
    fn new(mut base: QueryOf<R>, joined: QueryOf<T>, on: On<T>) -> Self {
        let (order, limit, offset) = base.take_order_and_limits();
        Joined {
            base,
            joined,
            on,
            order: order.into_iter().map(|(column, direction)| ((BASE, column), direction)).collect(),
            limit,
            offset,
        }
    }
}

impl<R: Record> QueryOf<R> {
    /// Junta cada Record ao alvo do `belongs_to` (`INNER JOIN`, ADR 0155):
    /// `Post::query().join(posts::author)`, ou às linhas do `has_many` (ADR 0282):
    /// `Author::query().join(authors::posts)`, um par por post, ou à linha do `has_one` (ADR
    /// 0287): `Author::query().join(authors::profile)`, um par por autor, ou aos alvos do
    /// `many_to_many` (ADR 0288): `Post::query().join(posts::tags)`, um par por alvo ligado,
    /// cada alvo uma vez mesmo com a ligação repetida na junção, ou aos do `has_many(..,
    /// through = ..)` (ADR 0289), sem as linhas de junção apagadas. Depois dele, `filter`,
    /// `order` e `select` aceitam colunas das duas tabelas. Records sem alvo (chave nula, alvo
    /// apagado por soft delete ou, no `has_many` e no `has_one`, sem linhas associadas) ficam de
    /// fora.
    ///
    /// No `has_many`, o `scope` da associação filtra as linhas ligadas; o `order` dela não vale
    /// (a ordem é a do join). No `has_one`, a linha ligada é a mesma do `with`: a primeira na
    /// ordem e no escopo da associação. Um filtro na tabela ligada vale depois da escolha: o
    /// Record cuja linha não passa fica de fora, sem trocar pela seguinte.
    ///
    /// A ordem, o `limit` e o `offset` já pedidos passam para o join; os filtros continuam
    /// valendo para a tabela da consulta.
    ///
    /// ```ignore
    /// let rows = Post::query()
    ///     .join(posts::author)
    ///     .filter(authors::name.eq("Ana"))
    ///     .order(authors::name.asc())
    ///     .select((posts::title, authors::name))   // Vec<(String, String)>
    ///     .all(&db)
    ///     .await?;
    /// ```
    pub fn join<A: JoinVia<R>>(self, association: A) -> Joined<R, A::Target> {
        association.__join(self)
    }
}

/// Condição aceita pelo [`Joined::filter`]: um `Expr` sobre qualquer uma das duas tabelas.
pub trait JoinFilter<R, T, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply(self, query: Joined<R, T>) -> Joined<R, T>;
}

impl<R: Record, T: Record> JoinFilter<R, T, OnBase> for Expr<R> {
    fn __apply(self, mut query: Joined<R, T>) -> Joined<R, T> {
        query.base = query.base.filter(self);
        query
    }
}

impl<R: Record, T: Record> JoinFilter<R, T, OnJoined> for Expr<T> {
    fn __apply(self, mut query: Joined<R, T>) -> Joined<R, T> {
        query.joined = query.joined.filter(self);
        query
    }
}

/// Critério aceito pelo [`Joined::order`]: um `Order` sobre qualquer uma das duas tabelas, ou
/// uma tupla de até quatro, com as tabelas misturadas, na ordem da tupla (ADR 0290).
pub trait JoinOrder<R, T, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply(&self, query: &mut Joined<R, T>);
}

impl<R, T> JoinOrder<R, T, OnBase> for Order<R> {
    fn __apply(&self, query: &mut Joined<R, T>) {
        let (column, direction) = self.parts();
        query.order.push(((BASE, column), direction));
    }
}

impl<R, T> JoinOrder<R, T, OnJoined> for Order<T> {
    fn __apply(&self, query: &mut Joined<R, T>) {
        let (column, direction) = self.parts();
        query.order.push(((JOINED, column), direction));
    }
}

macro_rules! join_order_tuple {
    ($(($name:ident, $marker:ident, $index:tt)),+) => {
        impl<$($name),+> sealed::Sealed for ($($name,)+) {}

        impl<R, T, $($marker,)+ $($name: JoinOrder<R, T, $marker>),+> JoinOrder<R, T, ($($marker,)+)> for ($($name,)+) {
            fn __apply(&self, query: &mut Joined<R, T>) {
                $(self.$index.__apply(query);)+
            }
        }

        impl<R, T, $($marker,)+ $($name: JoinSelectOrder<R, T, $marker>),+> JoinSelectOrder<R, T, ($($marker,)+)>
            for ($($name,)+)
        {
            fn __apply<P, N>(&self, select: &mut JoinedSelect<R, T, P, N>) {
                $(self.$index.__apply(select);)+
            }
        }
    };
}

join_order_tuple!((A, MA, 0), (B, MB, 1));
join_order_tuple!((A, MA, 0), (B, MB, 1), (C, MC, 2));
join_order_tuple!((A, MA, 0), (B, MB, 1), (C, MC, 2), (D, MD, 3));

/// Coluna aceita na projeção do [`Joined::select`]: uma coluna tipada de qualquer uma das duas
/// tabelas.
pub trait JoinColumn<R, T, M>: sealed::Sealed + Send {
    /// O valor lido.
    type Output: Send;
    /// O apelido do lado, a coluna e a tabela (para a mensagem de erro).
    #[doc(hidden)]
    fn __source(&self) -> (&'static str, &'static str, &'static str);
    #[doc(hidden)]
    fn __decode(row: &Row, table: &str, alias: &str) -> Result<Self::Output, DbError>;
}

impl<R: Record, T, X: FieldType> JoinColumn<R, T, OnBase> for TypedColumn<R, X> {
    type Output = X;

    fn __source(&self) -> (&'static str, &'static str, &'static str) {
        (BASE, self.name(), R::TABLE)
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

impl<R, T: Record, X: FieldType> JoinColumn<R, T, OnJoined> for TypedColumn<T, X> {
    type Output = X;

    fn __source(&self) -> (&'static str, &'static str, &'static str) {
        (JOINED, self.name(), T::TABLE)
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

/// Item da projeção do [`Joined::select`]: uma coluna tipada ou uma agregação ([`count`](crate::record::count),
/// [`sum`](crate::record::sum)…) sobre uma coluna de qualquer das duas tabelas (ADR 0276).
pub trait JoinItem<R, T, M>: sealed::Sealed + Send {
    /// O valor lido.
    type Output: Send;
    /// A expressão SQL, com a coluna qualificada pelo apelido do lado.
    #[doc(hidden)]
    fn __expression(&self) -> String;
    /// A coluna, se o item for uma coluna solta (precisa estar no `group_by`).
    #[doc(hidden)]
    fn __plain(&self) -> Option<Key>;
    /// A tabela, para a mensagem de erro.
    #[doc(hidden)]
    fn __table(&self) -> &'static str;
    #[doc(hidden)]
    fn __decode(row: &Row, table: &str, alias: &str) -> Result<Self::Output, DbError>;
}

/// A coluna `name` do lado `side`, qualificada.
fn qualified(side: &str, name: &str) -> String {
    format!("{}.{}", sql::quote(side), sql::quote(name))
}

impl<R: Record, T, X: FieldType> JoinItem<R, T, OnBase> for TypedColumn<R, X> {
    type Output = X;

    fn __expression(&self) -> String {
        qualified(BASE, self.name())
    }

    fn __plain(&self) -> Option<Key> {
        Some((BASE, self.name()))
    }

    fn __table(&self) -> &'static str {
        R::TABLE
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

impl<R, T: Record, X: FieldType> JoinItem<R, T, OnJoined> for TypedColumn<T, X> {
    type Output = X;

    fn __expression(&self) -> String {
        qualified(JOINED, self.name())
    }

    fn __plain(&self) -> Option<Key> {
        Some((JOINED, self.name()))
    }

    fn __table(&self) -> &'static str {
        T::TABLE
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

impl<R: Record, T, O: FieldType> JoinItem<R, T, OnBase> for Aggregate<R, O> {
    type Output = O;

    fn __expression(&self) -> String {
        self.sql_on(Some(BASE))
    }

    fn __plain(&self) -> Option<Key> {
        None
    }

    fn __table(&self) -> &'static str {
        R::TABLE
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<O, DbError> {
        row.get(table, alias)
    }
}

impl<R, T: Record, O: FieldType> JoinItem<R, T, OnJoined> for Aggregate<T, O> {
    type Output = O;

    fn __expression(&self) -> String {
        self.sql_on(Some(JOINED))
    }

    fn __plain(&self) -> Option<Key> {
        None
    }

    fn __table(&self) -> &'static str {
        T::TABLE
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<O, DbError> {
        row.get(table, alias)
    }
}

/// O que [`Joined::select`] aceita: um item ([`JoinItem`]) de qualquer das duas tabelas ou uma
/// tupla de até 4, e o tipo que cada linha vira.
pub trait JoinProjection<R, T, M>: Send {
    /// O valor de cada linha: o tipo do item, ou a tupla dos tipos.
    type Output: Send;
    /// A expressão, a coluna solta (se for) e a tabela de cada item.
    #[doc(hidden)]
    fn __items(&self) -> Vec<(String, Option<Key>, &'static str)>;
    #[doc(hidden)]
    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError>;
}

/// Condição aceita pelo [`JoinedSelect::having`]: uma comparação sobre uma agregação de qualquer
/// das duas tabelas (`count_star::<Post>().gt(1)`, `sum(authors::age).ge(30)`; ADR 0277).
pub trait JoinHaving<R, T, M>: sealed::Sealed + Send {
    #[doc(hidden)]
    fn __apply<P, N>(self, select: &mut JoinedSelect<R, T, P, N>);
}

impl<R, T> JoinHaving<R, T, OnBase> for Having<R> {
    fn __apply<P, N>(self, select: &mut JoinedSelect<R, T, P, N>) {
        select.having.push(self.cond_on(Some(BASE)));
    }
}

impl<R, T> JoinHaving<R, T, OnJoined> for Having<T> {
    fn __apply<P, N>(self, select: &mut JoinedSelect<R, T, P, N>) {
        select.having.push(self.cond_on(Some(JOINED)));
    }
}

/// O que [`JoinedSelect::group_by`] aceita: uma coluna de qualquer das duas tabelas ou uma tupla
/// de até 4 (ADR 0276).
pub trait JoinGroup<R, T, M>: Send {
    #[doc(hidden)]
    fn __keys(&self) -> Vec<Key>;
}

impl<R, T, M, C: JoinColumn<R, T, M>> JoinGroup<R, T, (M,)> for C {
    fn __keys(&self) -> Vec<Key> {
        let (side, name, _) = self.__source();
        vec![(side, name)]
    }
}

/// A tabela do item `i` da projeção, para a mensagem de erro.
fn table_of(tables: &[&'static str], i: usize) -> &'static str {
    tables.get(i).copied().unwrap_or("?")
}

/// A expressão, a coluna solta e a tabela de um item.
fn item_parts<R, T, M, I: JoinItem<R, T, M>>(item: &I) -> (String, Option<Key>, &'static str) {
    (item.__expression(), item.__plain(), item.__table())
}

impl<R, T, M, C: JoinItem<R, T, M>> JoinProjection<R, T, (M,)> for C {
    type Output = C::Output;

    fn __items(&self) -> Vec<(String, Option<Key>, &'static str)> {
        vec![item_parts(self)]
    }

    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError> {
        C::__decode(row, table_of(tables, 0), "p0")
    }
}

macro_rules! join_tuples {
    ($(($($item:ident $marker:ident $idx:tt),+)),* $(,)?) => {$(
        impl<R, T, $($marker,)+ $($item: JoinItem<R, T, $marker>),+> JoinProjection<R, T, ($($marker,)+)>
            for ($($item,)+)
        {
            type Output = ($($item::Output,)+);

            fn __items(&self) -> Vec<(String, Option<Key>, &'static str)> {
                vec![$(item_parts(&self.$idx)),+]
            }

            fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError> {
                Ok(($($item::__decode(row, table_of(tables, $idx), concat!("p", stringify!($idx)))?,)+))
            }
        }
    )*};
}

join_tuples!(
    (A MA 0, B MB 1),
    (A MA 0, B MB 1, C MC 2),
    (A MA 0, B MB 1, C MC 2, D MD 3),
);

macro_rules! group_tuples {
    ($(($($item:ident $marker:ident $idx:tt),+)),* $(,)?) => {$(
        impl<R, T, $($marker,)+ $($item: JoinColumn<R, T, $marker>),+> JoinGroup<R, T, ($($marker,)+)>
            for ($($item,)+)
        {
            fn __keys(&self) -> Vec<Key> {
                vec![$({ let (side, name, _) = self.$idx.__source(); (side, name) }),+]
            }
        }
    )*};
}

group_tuples!(
    (A MA 0, B MB 1),
    (A MA 0, B MB 1, C MC 2),
    (A MA 0, B MB 1, C MC 2, D MD 3),
);

/// O formato da consulta sobre o join.
#[derive(Clone, Copy)]
enum Shape<'a> {
    /// Sem ordem nem limites (contagem e agregação).
    Unordered,
    /// A ordem pedida (a do join e a da projeção, ADR 0278), o `id` da tabela da consulta
    /// desempatando, e os limites.
    Rows(&'a [JoinTerm], Option<u32>, Option<u64>),
    /// `GROUP BY` nas colunas e o `HAVING` (ADR 0277); com `Some`, a ordem pedida, as colunas
    /// do grupo desempatando, e os limites (ADR 0276).
    Groups(&'a [Key], &'a [HavingCond], Option<(&'a [JoinTerm], Option<u32>, Option<u64>)>),
}

/// As colunas dos dois Records: as de `R` com o próprio nome e as de `T` apelidadas `"j.<coluna>"`,
/// como no `join_load` (ADR 0107).
fn pair_list<R: Record, T: Record>() -> String {
    let base = R::COLUMNS.iter().map(|c| format!("\"{BASE}\".{} AS {}", sql::quote(c), sql::quote(c)));
    let joined =
        T::COLUMNS.iter().map(|c| format!("\"{JOINED}\".{} AS {}", sql::quote(c), sql::quote(&format!("j.{c}"))));
    base.chain(joined).collect::<Vec<_>>().join(", ")
}

impl<R: Record, T: Record> Joined<R, T> {
    /// Acrescenta uma condição sobre qualquer uma das tabelas (`posts::title.eq(..)` ou
    /// `authors::name.eq(..)`), somada com `AND` às anteriores.
    #[must_use]
    pub fn filter<M>(self, condition: impl JoinFilter<R, T, M>) -> Self {
        condition.__apply(self)
    }

    /// Acrescenta um critério de ordenação sobre qualquer uma das tabelas; o `id` da tabela da
    /// consulta desempata no fim e, no join por `has_many`, depois dele o da ligada.
    #[must_use]
    pub fn order<M>(mut self, order: impl JoinOrder<R, T, M>) -> Self {
        order.__apply(&mut self);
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

    /// Lê só as colunas pedidas, das duas tabelas: `select((posts::title, authors::name))`
    /// devolve `(String, String)` por linha. Aceita também agregações, com
    /// [`JoinedSelect::group_by`] (ADR 0276).
    pub fn select<M, P: JoinProjection<R, T, M>>(self, projection: P) -> JoinedSelect<R, T, P, M> {
        JoinedSelect {
            query: self,
            projection,
            group: Vec::new(),
            having: Vec::new(),
            order: Vec::new(),
            _marker: std::marker::PhantomData,
        }
    }

    /// Os pares `(Record, alvo)`, na ordem pedida.
    ///
    /// # Errors
    ///
    /// `RORS-DB-015` se houver parâmetros demais; `RORS-DB-003` em falha do banco.
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<(R, T)>, DbError> {
        self.pairs(exec.conn(), self.limit, self.offset).await
    }

    /// Uma página (a partir de 1) dos pares e o total de pares que passam nos filtros (ADR 0275),
    /// no mesmo formato do [`QueryOf::paginate`]. O tamanho fica entre 1 e [`MAX_PAGE_SIZE`]; o
    /// `limit` e o `offset` do join (também os pedidos antes dele) são ignorados, e a ordem
    /// termina no `id` da tabela da consulta (e no da ligada, no `has_many`), então as páginas
    /// não se sobrepõem.
    ///
    /// São duas consultas no mesmo executor: numa transação, total e página são consistentes.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<(R, T)>, DbError> {
        let (page, per_page, offset) = page_window(page, per_page);
        let mut conn = exec.conn();
        let total = u64::try_from(self.count_pairs(conn.reborrow()).await?).unwrap_or(0);
        let items = self.pairs(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    async fn pairs(&self, conn: Conn<'_>, limit: Option<u32>, offset: Option<u64>) -> Result<Vec<(R, T)>, DbError> {
        let rows = self.fetch(conn, &pair_list::<R, T>(), Shape::Rows(&[], limit, offset)).await?;
        rows.into_iter()
            .map(|mut row| {
                let record = R::__decode(&row)?;
                row.1 = Some("j.");
                Ok((record, T::__decode(&row)?))
            })
            .collect()
    }

    /// O primeiro par, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn first<'e>(mut self, exec: impl Executor<'e>) -> Result<Option<(R, T)>, DbError> {
        self.limit = Some(1);
        Ok(self.all(exec).await?.into_iter().next())
    }

    /// Quantos pares passam nos filtros (o `limit` e o `offset` não contam).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn count<'e>(self, exec: impl Executor<'e>) -> Result<i64, DbError> {
        self.count_pairs(exec.conn()).await
    }

    async fn count_pairs(&self, conn: Conn<'_>) -> Result<i64, DbError> {
        let out = self.sql(conn.dialect(), "COUNT(*) AS \"count\"", Shape::Unordered);
        self.count_of(conn, out).await
    }

    /// Quantos grupos a projeção agrupada `list` tem (ADR 0276).
    async fn count_groups(
        &self,
        conn: Conn<'_>,
        list: &str,
        group: &[Key],
        having: &[HavingCond],
    ) -> Result<i64, DbError> {
        let mut out = SqlBuf::new(conn.dialect());
        out.push("SELECT COUNT(*) AS \"count\" FROM (");
        self.write(&mut out, list, Shape::Groups(group, having, None));
        out.push(") AS \"g\"");
        self.count_of(conn, out).await
    }

    async fn count_of(&self, conn: Conn<'_>, out: SqlBuf) -> Result<i64, DbError> {
        let context = || format!("contagem em `{}` com `{}`", R::TABLE, T::TABLE);
        let row = self
            .run(conn, out)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get(R::TABLE, "count")
    }

    /// Quantos valores diferentes a coluna (de qualquer das duas tabelas) tem nos pares que
    /// passam nos filtros; `NULL` não conta (ADR 0274). O `limit` e o `offset` do join não contam.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn count_distinct<'e, M, C>(&self, column: C, exec: impl Executor<'e>) -> Result<i64, DbError>
    where
        C: JoinColumn<R, T, M>,
    {
        let value: Option<i64> = self.aggregate(|c| format!("COUNT(DISTINCT {c})"), &column, exec).await?;
        Ok(value.unwrap_or(0))
    }

    /// A soma da coluna nos pares que passam nos filtros, como `i64` em colunas inteiras e `f64`
    /// nas fracionárias; `None` sem pares. `NULL` é ignorado (ADR 0274).
    ///
    /// ```ignore
    /// // A soma das idades dos autores, uma vez por post de cada um (`authors.age` é `Option<i32>`).
    /// let total: Option<i64> = Post::query().join(posts::author).filter(posts::title.ne("SQL")).sum(authors::age, &db).await?;
    /// ```
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn sum<'e, M, C>(
        &self,
        column: C,
        exec: impl Executor<'e>,
    ) -> Result<Option<<<C::Output as FieldType>::Base as Numeric>::Sum>, DbError>
    where
        C: JoinColumn<R, T, M>,
        C::Output: FieldType,
        <C::Output as FieldType>::Base: Numeric,
    {
        let cast = <<C::Output as FieldType>::Base as Numeric>::SUM_CAST;
        self.aggregate(|c| format!("CAST(SUM({c}) AS {cast})"), &column, exec).await
    }

    /// A média da coluna nos pares que passam nos filtros, como `f64`; `None` sem pares.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn avg<'e, M, C>(&self, column: C, exec: impl Executor<'e>) -> Result<Option<f64>, DbError>
    where
        C: JoinColumn<R, T, M>,
        C::Output: FieldType,
        <C::Output as FieldType>::Base: Numeric,
    {
        self.aggregate(|c| format!("CAST(AVG({c}) AS DOUBLE PRECISION)"), &column, exec).await
    }

    /// O menor valor da coluna nos pares que passam nos filtros; `None` sem pares.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn min<'e, M, C>(
        &self,
        column: C,
        exec: impl Executor<'e>,
    ) -> Result<Option<<C::Output as FieldType>::Base>, DbError>
    where
        C: JoinColumn<R, T, M>,
        C::Output: FieldType,
        <C::Output as FieldType>::Base: Ordered,
    {
        self.aggregate(|c| format!("MIN({c})"), &column, exec).await
    }

    /// O maior valor da coluna nos pares que passam nos filtros; `None` sem pares.
    ///
    /// # Errors
    ///
    /// Os de [`QueryOf::sum`].
    pub async fn max<'e, M, C>(
        &self,
        column: C,
        exec: impl Executor<'e>,
    ) -> Result<Option<<C::Output as FieldType>::Base>, DbError>
    where
        C: JoinColumn<R, T, M>,
        C::Output: FieldType,
        <C::Output as FieldType>::Base: Ordered,
    {
        self.aggregate(|c| format!("MAX({c})"), &column, exec).await
    }

    /// `SELECT <função>("<lado>"."<coluna>") AS "value"` sobre o join, sem ordem nem limites.
    async fn aggregate<'e, M, C, V>(
        &self,
        function: impl FnOnce(&str) -> String,
        column: &C,
        exec: impl Executor<'e>,
    ) -> Result<Option<V>, DbError>
    where
        C: JoinColumn<R, T, M>,
        V: FieldType,
    {
        let conn = exec.conn();
        // O apelido e a coluna vêm do Record (do derive), nunca de texto externo.
        let (side, name, _) = column.__source();
        let expression = function(&qualified(side, name));
        let out = self.sql(conn.dialect(), &format!("{expression} AS \"value\""), Shape::Unordered);
        let context = || format!("agregação em `{}` com `{}`", R::TABLE, T::TABLE);
        let row = self
            .run(conn, out)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get::<Option<V>>(R::TABLE, "value")
    }

    /// `SELECT <list> FROM (<R>) AS "p" INNER JOIN (<T>) AS "j" ON "j"."id" = "p"."<fk>"` (ou
    /// `"j"."<fk>" = "p"."id"` no `has_many`),
    /// no formato `shape`.
    fn sql(&self, dialect: Dialect, list: &str, shape: Shape<'_>) -> SqlBuf {
        let mut out = SqlBuf::new(dialect);
        self.write(&mut out, list, shape);
        out
    }

    fn write(&self, out: &mut SqlBuf, list: &str, shape: Shape<'_>) {
        self.write_from(out, list);
        self.write_tail(out, shape, &[]);
    }

    /// `SELECT <list> FROM (<R>) AS "p" INNER JOIN (<T>) AS "j" ON ..`, sem ordem nem limites.
    fn write_from(&self, out: &mut SqlBuf, list: &str) {
        // Nomes de colunas e tabelas dos Records (do derive), não texto externo. Os parâmetros
        // da subconsulta de `R` vêm antes dos de `T`, na ordem do texto.
        out.push(&format!("SELECT {list} FROM ("));
        self.base.write_source(out);
        out.push(&format!(") AS \"{BASE}\" INNER JOIN ("));
        self.joined.write_source(out);
        out.push(&format!(") AS \"{JOINED}\" ON "));
        self.on.write(out, JOINED);
    }

    /// O `GROUP BY`, o `HAVING`, a ordem e os limites do formato `shape`; em `Rows`, as colunas
    /// `tie` desempatam depois dos `id` das duas tabelas.
    fn write_tail(&self, out: &mut SqlBuf, shape: Shape<'_>, tie: &[Key]) {
        let mut order: Vec<JoinTerm> = self.order.iter().map(|(key, d)| JoinTerm::Column(*key, *d)).collect();
        let limits = match shape {
            Shape::Unordered => return,
            Shape::Rows(extra, limit, offset) => {
                order.extend_from_slice(extra);
                order.push(JoinTerm::Column((BASE, "id"), Direction::Asc));
                // No `has_many`, no `many_to_many` e no `through`, um Record tem vários pares: o
                // `id` da ligada desempata (ADRs 0282, 0288 e 0289).
                if self.on.many() {
                    order.push(JoinTerm::Column((JOINED, "id"), Direction::Asc));
                }
                order.extend(tie.iter().map(|key| JoinTerm::Column(*key, Direction::Asc)));
                (limit, offset)
            }
            Shape::Groups(group, having, limits) => {
                if !group.is_empty() {
                    let columns: Vec<String> = group.iter().map(|(side, name)| qualified(side, name)).collect();
                    out.push(&format!(" GROUP BY {}", columns.join(", ")));
                }
                // A coluna de cada agregação já vem qualificada pelo lado (ADR 0277).
                out.having(having);
                let Some((extra, limit, offset)) = limits else { return };
                order.extend_from_slice(extra);
                for key in group {
                    if !order.iter().any(|t| matches!(t, JoinTerm::Column(k, _) if k == key)) {
                        order.push(JoinTerm::Column(*key, Direction::Asc));
                    }
                }
                (limit, offset)
            }
        };
        if !order.is_empty() {
            let terms: Vec<String> = order.iter().map(JoinTerm::sql).collect();
            out.push(&format!(" ORDER BY {}", terms.join(", ")));
        }
        out.push(&limit_sql(out.dialect, limits.0, limits.1));
    }

    async fn fetch(&self, conn: Conn<'_>, list: &str, shape: Shape<'_>) -> Result<Vec<Row>, DbError> {
        let out = self.sql(conn.dialect(), list, shape);
        self.run(conn, out).await
    }

    async fn run(&self, conn: Conn<'_>, out: SqlBuf) -> Result<Vec<Row>, DbError> {
        if self.base.locks() && conn.is_pool() {
            return Err(DbError::LockOutsideTransaction { table: R::TABLE });
        }
        out.check::<R>()?;
        conn.fetch_all(out.text, out.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}` com `{}`", R::TABLE, T::TABLE), e))
    }
}

/// Projeção de uma consulta com join, criada por [`Joined::select`].
pub struct JoinedSelect<R, T, P, M> {
    query: Joined<R, T>,
    projection: P,
    /// As colunas do `group_by` (ADR 0276).
    group: Vec<Key>,
    /// As condições do `having` (ADR 0277).
    having: Vec<HavingCond>,
    /// A ordem pedida depois do `select`, depois da do join (ADR 0278).
    order: Vec<JoinTerm>,
    _marker: std::marker::PhantomData<fn() -> M>,
}

impl<R: Record, T: Record, P, M> fmt::Debug for JoinedSelect<R, T, P, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JoinedSelect({:?}, group: {:?}, having: {})", self.query, self.group, self.having.len())
    }
}

/// `tabela.coluna` da coluna do join, para as mensagens de erro.
fn label<R: Record, T: Record>((side, column): Key) -> String {
    let table = if side == BASE { R::TABLE } else { T::TABLE };
    format!("{table}.{column}")
}

impl<R: Record, T: Record, M, P: JoinProjection<R, T, M>> JoinedSelect<R, T, P, M> {
    /// Agrupa pelas colunas, de qualquer das duas tabelas (`authors::name` ou `(a, b)`): uma
    /// linha por grupo, com as agregações da projeção calculadas sobre os pares de cada um (ADR
    /// 0276). Toda coluna solta da projeção e da ordem precisa estar no grupo.
    ///
    /// ```ignore
    /// let views = Post::query()
    ///     .join(posts::author)
    ///     .select((authors::name, count_star::<Post>(), sum(posts::views)))
    ///     .group_by(authors::name)
    ///     .all(&db)
    ///     .await?;                                  // Vec<(String, i64, Option<i64>)>
    /// ```
    #[must_use]
    pub fn group_by<G>(mut self, columns: impl JoinGroup<R, T, G>) -> Self {
        self.group = columns.__keys();
        self
    }

    /// Só os grupos que passam na condição, sobre uma agregação de qualquer das duas tabelas,
    /// somada com `AND` às anteriores (ADR 0277). A agregação não precisa estar na projeção.
    ///
    /// ```ignore
    /// let prolific = Post::query()
    ///     .join(posts::author)
    ///     .select((authors::name, count_star::<Post>()))
    ///     .group_by(authors::name)
    ///     .having(count_star::<Post>().gt(1))
    ///     .all(&db)
    ///     .await?;
    /// ```
    #[must_use]
    pub fn having<H>(mut self, condition: impl JoinHaving<R, T, H>) -> Self {
        condition.__apply(&mut self);
        self
    }

    /// Acrescenta um critério de ordem, depois dos pedidos antes do `select`: uma coluna ou uma
    /// agregação, de qualquer das duas tabelas (ADR 0278). A agregação exige `group_by` ou
    /// agregação na projeção.
    ///
    /// ```ignore
    /// let top = Post::query()
    ///     .join(posts::author)
    ///     .select((authors::name, count_star::<Post>()))
    ///     .group_by(authors::name)
    ///     .order(count_star::<Post>().desc())
    ///     .all(&db)
    ///     .await?;
    /// ```
    #[must_use]
    pub fn order<O>(mut self, order: impl JoinSelectOrder<R, T, O>) -> Self {
        order.__apply(&mut self);
        self
    }

    /// As linhas (ou os grupos), na ordem pedida.
    ///
    /// # Errors
    ///
    /// `RORS-DB-031` se uma coluna solta da projeção ou da ordem não estiver no `group_by`
    /// (havendo agrupamento ou agregação); os mesmos de [`Joined::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<P::Output>, DbError> {
        let (limit, offset) = (self.query.limit, self.query.offset);
        self.run(exec.conn(), limit, offset).await
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinedSelect::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<P::Output>, DbError> {
        let offset = self.query.offset;
        Ok(self.run(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página (a partir de 1) da projeção e o total, como [`Joined::paginate`] (ADR 0275).
    /// Com agrupamento, o total é o de grupos (ADR 0276).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinedSelect::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<P::Output>, DbError> {
        let (page, per_page, offset) = page_window(page, per_page);
        let mut conn = exec.conn();
        let total = match self.grouping()? {
            Some(group) => self.query.count_groups(conn.reborrow(), &self.list(), group, &self.having).await?,
            None => self.query.count_pairs(conn.reborrow()).await?,
        };
        let total = u64::try_from(total).unwrap_or(0);
        let items = self.run(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    /// `None` sem agrupamento nem agregação; senão, as colunas do grupo, depois de conferir que
    /// toda coluna solta da projeção e da ordem está nele (ADR 0276).
    fn grouping(&self) -> Result<Option<&[Key]>, DbError> {
        let items = self.projection.__items();
        let aggregated = items.iter().any(|(_, plain, _)| plain.is_none());
        let invalid = |problem: String| DbError::InvalidGrouping { table: R::TABLE, problem };
        if self.group.is_empty() && !aggregated {
            if !self.having.is_empty() {
                return Err(invalid("`having` sem `group_by` nem agregação na projeção".to_owned()));
            }
            if self.order.iter().any(|t| matches!(t, JoinTerm::Aggregate(..))) {
                return Err(invalid("ordem por agregação sem `group_by` nem agregação na projeção".to_owned()));
            }
            return Ok(None);
        }
        for key in items.iter().filter_map(|(_, plain, _)| *plain) {
            if !self.group.contains(&key) {
                return Err(invalid(format!(
                    "a coluna `{}` está na projeção sem agregação; acrescente-a ao `group_by` ou agregue-a",
                    label::<R, T>(key)
                )));
            }
        }
        let ordered = self.order.iter().filter_map(|t| match t {
            JoinTerm::Column(key, _) => Some(key),
            JoinTerm::Aggregate(..) => None,
        });
        for key in self.query.order.iter().map(|(key, _)| key).chain(ordered) {
            if !self.group.contains(key) {
                return Err(invalid(format!("a ordem usa `{}`, que não está no `group_by`", label::<R, T>(*key))));
            }
        }
        Ok(Some(&self.group))
    }

    /// A lista do `SELECT`, com os apelidos `p0`, `p1`…
    fn list(&self) -> String {
        let items = self.projection.__items();
        let list: Vec<String> =
            items.iter().enumerate().map(|(i, (expression, _, _))| format!("{expression} AS \"p{i}\"")).collect();
        list.join(", ")
    }

    async fn run(&self, conn: Conn<'_>, limit: Option<u32>, offset: Option<u64>) -> Result<Vec<P::Output>, DbError> {
        let shape = match self.grouping()? {
            Some(group) => Shape::Groups(group, &self.having, Some((&self.order, limit, offset))),
            None => Shape::Rows(&self.order, limit, offset),
        };
        let tables: Vec<&'static str> = self.projection.__items().iter().map(|(_, _, table)| *table).collect();
        let rows = self.query.fetch(conn, &self.list(), shape).await?;
        rows.iter().map(|row| P::__decode(row, &tables)).collect()
    }
}

/// A página (a partir de 1), o tamanho (entre 1 e [`MAX_PAGE_SIZE`]) e o deslocamento dela, como
/// no [`QueryOf::paginate`].
fn page_window(page: u32, per_page: u32) -> (u32, u32, u64) {
    let page = page.max(1);
    let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
    (page, per_page, u64::from(page - 1) * u64::from(per_page))
}

/// Apelido da subconsulta da tabela do segundo join (ADR 0343).
const SECOND: &str = "k";

/// Marca de um item sobre a tabela do segundo join (o `U` de `Joined2<R, T, U>`, ADR 0343),
/// deduzida pelo compilador.
#[derive(Debug)]
pub enum OnSecond {}

/// Consulta com dois joins a partir da tabela da consulta, criada por [`Joined::join`] (ADR
/// 0343): `Post::query().join(posts::author).join(posts::category)`. Termina em `all` (trios
/// `(R, T, U)`), `first`, `count` ou `paginate` (ADR 0344).
pub struct Joined2<R, T, U> {
    first: Joined<R, T>,
    second: QueryOf<U>,
    second_on: On<U>,
}

impl<R, T, U> Clone for Joined2<R, T, U> {
    fn clone(&self) -> Self {
        Self { first: self.first.clone(), second: self.second.clone(), second_on: self.second_on.clone() }
    }
}

/// Mostra o SQL (dialeto SQLite) com `?` no lugar dos valores.
impl<R: Record, T: Record, U: Record> fmt::Debug for Joined2<R, T, U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sql =
            self.sql(Dialect::Sqlite, &trio_list::<R, T, U>(), Shape::Rows(&[], self.first.limit, self.first.offset));
        write!(f, "Joined2({})", sql.text)
    }
}

impl<R: Record, T: Record> Joined<R, T> {
    /// Junta também a tabela de outra associação do Record da consulta (ADR 0343):
    /// `Post::query().join(posts::author).join(posts::category)` dá um trio `(Post, Author,
    /// Category)` por linha. Vale qualquer associação do [`QueryOf::join`], com as mesmas regras:
    /// Records sem alvo em qualquer dos dois joins ficam de fora.
    ///
    /// ```ignore
    /// let rows = Post::query()
    ///     .join(posts::author)
    ///     .join(posts::category)
    ///     .filter(categories::name.eq("Rust"))
    ///     .order(authors::name.asc())
    ///     .all(&db)   // Vec<(Post, Author, Category)>
    ///     .await?;
    /// ```
    pub fn join<A: JoinVia<R>>(self, association: A) -> Joined2<R, T, A::Target> {
        let second = association.__join(QueryOf::new());
        Joined2 { first: self, second: second.joined, second_on: second.on }
    }
}

/// Condição aceita pelo [`Joined2::filter`]: um `Expr` sobre qualquer uma das três tabelas.
pub trait Join2Filter<R, T, U, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply(self, query: Joined2<R, T, U>) -> Joined2<R, T, U>;
}

impl<R: Record, T: Record, U: Record> Join2Filter<R, T, U, OnBase> for Expr<R> {
    fn __apply(self, mut query: Joined2<R, T, U>) -> Joined2<R, T, U> {
        query.first.base = query.first.base.filter(self);
        query
    }
}

impl<R: Record, T: Record, U: Record> Join2Filter<R, T, U, OnJoined> for Expr<T> {
    fn __apply(self, mut query: Joined2<R, T, U>) -> Joined2<R, T, U> {
        query.first.joined = query.first.joined.filter(self);
        query
    }
}

impl<R: Record, T: Record, U: Record> Join2Filter<R, T, U, OnSecond> for Expr<U> {
    fn __apply(self, mut query: Joined2<R, T, U>) -> Joined2<R, T, U> {
        query.second = query.second.filter(self);
        query
    }
}

/// Critério aceito pelo [`Joined2::order`]: um `Order` sobre qualquer uma das três tabelas.
pub trait Join2Order<R, T, U, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __apply(&self, query: &mut Joined2<R, T, U>);
}

impl<R, T, U> Join2Order<R, T, U, OnBase> for Order<R> {
    fn __apply(&self, query: &mut Joined2<R, T, U>) {
        let (column, direction) = self.parts();
        query.first.order.push(((BASE, column), direction));
    }
}

impl<R, T, U> Join2Order<R, T, U, OnJoined> for Order<T> {
    fn __apply(&self, query: &mut Joined2<R, T, U>) {
        let (column, direction) = self.parts();
        query.first.order.push(((JOINED, column), direction));
    }
}

impl<R, T, U> Join2Order<R, T, U, OnSecond> for Order<U> {
    fn __apply(&self, query: &mut Joined2<R, T, U>) {
        let (column, direction) = self.parts();
        query.first.order.push(((SECOND, column), direction));
    }
}

/// As colunas dos três Records: as de `R` com o próprio nome, as de `T` apelidadas
/// `"j.<coluna>"` e as de `U`, `"k.<coluna>"`.
fn trio_list<R: Record, T: Record, U: Record>() -> String {
    let second =
        U::COLUMNS.iter().map(|c| format!("\"{SECOND}\".{} AS {}", sql::quote(c), sql::quote(&format!("k.{c}"))));
    std::iter::once(pair_list::<R, T>()).chain(second).collect::<Vec<_>>().join(", ")
}

impl<R: Record, T: Record, U: Record> Joined2<R, T, U> {
    /// Acrescenta uma condição sobre qualquer uma das três tabelas, somada com `AND` às
    /// anteriores. Num join que repete uma tabela, o lado vem explícito:
    /// `.filter::<OnSecond>(..)`.
    #[must_use]
    pub fn filter<M>(self, condition: impl Join2Filter<R, T, U, M>) -> Self {
        condition.__apply(self)
    }

    /// Acrescenta um critério de ordenação sobre qualquer uma das três tabelas; os `id` da
    /// tabela da consulta e, quando um Record tem várias linhas ligadas, os das ligadas
    /// desempatam no fim.
    #[must_use]
    pub fn order<M>(mut self, order: impl Join2Order<R, T, U, M>) -> Self {
        order.__apply(&mut self);
        self
    }

    /// No máximo `n` linhas.
    #[must_use]
    pub fn limit(mut self, n: u32) -> Self {
        self.first.limit = Some(n);
        self
    }

    /// Pula as primeiras `n` linhas.
    #[must_use]
    pub fn offset(mut self, n: u64) -> Self {
        self.first.offset = Some(n);
        self
    }

    /// Os trios `(Record, alvo do primeiro join, alvo do segundo)`, na ordem pedida.
    ///
    /// # Errors
    ///
    /// `RORS-DB-015` se houver parâmetros demais; `RORS-DB-003` em falha do banco.
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<(R, T, U)>, DbError> {
        self.trios(exec.conn(), self.first.limit, self.first.offset).await
    }

    /// Uma página (a partir de 1) dos trios e o total de trios que passam nos filtros (ADR
    /// 0344), no mesmo formato do [`Joined::paginate`]. O tamanho fica entre 1 e
    /// [`MAX_PAGE_SIZE`]; o `limit` e o `offset` pedidos antes são ignorados, e a ordem termina
    /// nos `id`, então as páginas não se sobrepõem.
    ///
    /// São duas consultas no mesmo executor: numa transação, total e página são consistentes.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<(R, T, U)>, DbError> {
        let (page, per_page, offset) = page_window(page, per_page);
        let mut conn = exec.conn();
        let total = u64::try_from(self.count_trios(conn.reborrow()).await?).unwrap_or(0);
        let items = self.trios(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    async fn trios(&self, conn: Conn<'_>, limit: Option<u32>, offset: Option<u64>) -> Result<Vec<(R, T, U)>, DbError> {
        let out = self.sql(conn.dialect(), &trio_list::<R, T, U>(), Shape::Rows(&[], limit, offset));
        let rows = self.run(conn, out).await?;
        rows.into_iter()
            .map(|mut row| {
                let record = R::__decode(&row)?;
                row.1 = Some("j.");
                let joined = T::__decode(&row)?;
                row.1 = Some("k.");
                Ok((record, joined, U::__decode(&row)?))
            })
            .collect()
    }

    /// O primeiro trio, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn first<'e>(mut self, exec: impl Executor<'e>) -> Result<Option<(R, T, U)>, DbError> {
        self.first.limit = Some(1);
        Ok(self.all(exec).await?.into_iter().next())
    }

    /// Quantos trios passam nos filtros (o `limit` e o `offset` não contam).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn count<'e>(self, exec: impl Executor<'e>) -> Result<i64, DbError> {
        self.count_trios(exec.conn()).await
    }

    async fn count_trios(&self, conn: Conn<'_>) -> Result<i64, DbError> {
        let out = self.sql(conn.dialect(), "COUNT(*) AS \"count\"", Shape::Unordered);
        let context = || format!("contagem em `{}` com `{}` e `{}`", R::TABLE, T::TABLE, U::TABLE);
        let row = self
            .run(conn, out)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get(R::TABLE, "count")
    }

    /// O SQL do primeiro join, mais `INNER JOIN (<U>) AS "k" ON ..`, no formato `shape`.
    fn sql(&self, dialect: Dialect, list: &str, shape: Shape<'_>) -> SqlBuf {
        let mut out = SqlBuf::new(dialect);
        self.first.write_from(&mut out, list);
        // Nomes de colunas e tabelas dos Records (do derive), não texto externo. Os parâmetros
        // da subconsulta de `U` vêm depois dos de `R` e `T`, na ordem do texto.
        out.push(" INNER JOIN (");
        self.second.write_source(&mut out);
        out.push(&format!(") AS \"{SECOND}\" ON "));
        self.second_on.write(&mut out, SECOND);
        let tie: &[Key] = if self.second_on.many() { &[(SECOND, "id")] } else { &[] };
        self.first.write_tail(&mut out, shape, tie);
        out
    }

    async fn run(&self, conn: Conn<'_>, out: SqlBuf) -> Result<Vec<Row>, DbError> {
        if self.first.base.locks() && conn.is_pool() {
            return Err(DbError::LockOutsideTransaction { table: R::TABLE });
        }
        out.check::<R>()?;
        conn.fetch_all(out.text, out.params)
            .await
            .map_err(|e| DbError::driver(format!("consulta em `{}` com `{}` e `{}`", R::TABLE, T::TABLE, U::TABLE), e))
    }
}

/// Coluna aceita na projeção do [`Joined2::select`] (ADR 0345): uma coluna tipada de qualquer
/// uma das três tabelas.
pub trait Join2Column<R, T, U, M>: sealed::Sealed + Send {
    /// O valor lido.
    type Output: Send;
    /// A coluna qualificada pelo apelido do lado e a tabela (para a mensagem de erro).
    #[doc(hidden)]
    fn __source(&self) -> (String, &'static str);
    #[doc(hidden)]
    fn __decode(row: &Row, table: &str, alias: &str) -> Result<Self::Output, DbError>;
}

impl<R: Record, T, U, X: FieldType> Join2Column<R, T, U, OnBase> for TypedColumn<R, X> {
    type Output = X;

    fn __source(&self) -> (String, &'static str) {
        (qualified(BASE, self.name()), R::TABLE)
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

impl<R, T: Record, U, X: FieldType> Join2Column<R, T, U, OnJoined> for TypedColumn<T, X> {
    type Output = X;

    fn __source(&self) -> (String, &'static str) {
        (qualified(JOINED, self.name()), T::TABLE)
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

impl<R, T, U: Record, X: FieldType> Join2Column<R, T, U, OnSecond> for TypedColumn<U, X> {
    type Output = X;

    fn __source(&self) -> (String, &'static str) {
        (qualified(SECOND, self.name()), U::TABLE)
    }

    fn __decode(row: &Row, table: &str, alias: &str) -> Result<X, DbError> {
        row.get(table, alias)
    }
}

/// O que [`Joined2::select`] aceita: uma coluna ([`Join2Column`]) de qualquer das três tabelas
/// ou uma tupla de até 4, e o tipo que cada linha vira (ADR 0345).
pub trait Join2Projection<R, T, U, M>: Send {
    /// O valor de cada linha: o tipo da coluna, ou a tupla dos tipos.
    type Output: Send;
    /// A coluna qualificada e a tabela de cada item.
    #[doc(hidden)]
    fn __items(&self) -> Vec<(String, &'static str)>;
    #[doc(hidden)]
    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError>;
}

impl<R, T, U, M, C: Join2Column<R, T, U, M>> Join2Projection<R, T, U, (M,)> for C {
    type Output = C::Output;

    fn __items(&self) -> Vec<(String, &'static str)> {
        vec![self.__source()]
    }

    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError> {
        C::__decode(row, table_of(tables, 0), "p0")
    }
}

macro_rules! join2_tuples {
    ($(($($item:ident $marker:ident $idx:tt),+)),* $(,)?) => {$(
        impl<R, T, U, $($marker,)+ $($item: Join2Column<R, T, U, $marker>),+>
            Join2Projection<R, T, U, ($($marker,)+)> for ($($item,)+)
        {
            type Output = ($($item::Output,)+);

            fn __items(&self) -> Vec<(String, &'static str)> {
                vec![$(self.$idx.__source()),+]
            }

            fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError> {
                Ok(($($item::__decode(row, table_of(tables, $idx), concat!("p", stringify!($idx)))?,)+))
            }
        }
    )*};
}

join2_tuples!(
    (A MA 0, B MB 1),
    (A MA 0, B MB 1, C MC 2),
    (A MA 0, B MB 1, C MC 2, D MD 3),
);

/// Projeção do segundo join, criada por [`Joined2::select`] (ADR 0345): os filtros, a ordem e os
/// limites do `Joined2`, com só as colunas pedidas em cada linha.
pub struct Joined2Select<R, T, U, P, M> {
    query: Joined2<R, T, U>,
    projection: P,
    _marker: std::marker::PhantomData<fn() -> M>,
}

impl<R: Record, T: Record, U: Record, P, M> fmt::Debug for Joined2Select<R, T, U, P, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Joined2Select").field("query", &self.query).finish_non_exhaustive()
    }
}

impl<R: Record, T: Record, U: Record> Joined2<R, T, U> {
    /// Lê só as colunas pedidas, das três tabelas (ADR 0345):
    /// `select((posts::title, authors::name, tags::name))` devolve `(String, String, String)` por
    /// linha. Os filtros, a ordem e os limites pedidos antes continuam valendo.
    pub fn select<M, P: Join2Projection<R, T, U, M>>(self, projection: P) -> Joined2Select<R, T, U, P, M> {
        Joined2Select { query: self, projection, _marker: std::marker::PhantomData }
    }
}

impl<R: Record, T: Record, U: Record, M, P: Join2Projection<R, T, U, M>> Joined2Select<R, T, U, P, M> {
    /// As linhas, na ordem pedida.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<P::Output>, DbError> {
        let (limit, offset) = (self.query.first.limit, self.query.first.offset);
        self.rows(exec.conn(), limit, offset).await
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<P::Output>, DbError> {
        let offset = self.query.first.offset;
        Ok(self.rows(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página (a partir de 1) das linhas e o total, com as regras do [`Joined2::paginate`].
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined2::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<P::Output>, DbError> {
        let (page, per_page, offset) = page_window(page, per_page);
        let mut conn = exec.conn();
        let total = u64::try_from(self.query.count_trios(conn.reborrow()).await?).unwrap_or(0);
        let items = self.rows(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    async fn rows(&self, conn: Conn<'_>, limit: Option<u32>, offset: Option<u64>) -> Result<Vec<P::Output>, DbError> {
        let items = self.projection.__items();
        // As colunas vêm dos Records (do derive), qualificadas pelo apelido; não texto externo.
        let list: Vec<String> =
            items.iter().enumerate().map(|(i, (column, _))| format!("{column} AS \"p{i}\"")).collect();
        let tables: Vec<&'static str> = items.iter().map(|(_, table)| *table).collect();
        let out = self.query.sql(conn.dialect(), &list.join(", "), Shape::Rows(&[], limit, offset));
        let rows = self.query.run(conn, out).await?;
        rows.iter().map(|row| P::__decode(row, &tables)).collect()
    }
}
