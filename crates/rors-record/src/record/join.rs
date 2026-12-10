//! Join tipado no query builder (ADR 0155): `Post::query().join(posts::author)` junta cada
//! Record ao alvo do `belongs_to` e aceita filtros, ordem e projeção com colunas das duas
//! tabelas.
//!
//! Cada lado vira uma subconsulta com os próprios filtros e o soft delete, e as duas se juntam
//! por `INNER JOIN` na chave: as colunas de um lado nunca ficam ambíguas com as do outro. O
//! lado de cada item (`Expr`, `Order`, coluna) sai do tipo do Record dele, por uma marca
//! ([`OnBase`] ou [`OnJoined`]) que o compilador deduz.

use std::fmt;

use crate::db::Dialect;
use crate::error::DbError;
use crate::record::assoc::{BelongsTo, References};
use crate::record::exec::{Conn, Executor};
use crate::record::query::{Expr, Numeric, Order, Ordered, QueryOf, SqlBuf, TypedColumn, limit_sql, order_term};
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
    fk: &'static str,
    /// Os critérios do `ORDER BY`, já com o apelido do lado.
    order: Vec<String>,
    limit: Option<u32>,
    offset: Option<u64>,
}

impl<R, T> Clone for Joined<R, T> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            joined: self.joined.clone(),
            fk: self.fk,
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
        }
    }
}

/// Mostra o SQL (dialeto SQLite) com `?` no lugar dos valores.
impl<R: Record, T: Record> fmt::Debug for Joined<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sql = self.sql(Dialect::Sqlite, &pair_list::<R, T>(), true, self.limit, self.offset);
        write!(f, "Joined({})", sql.text)
    }
}

impl<R: Record> QueryOf<R> {
    /// Junta cada Record ao alvo do `belongs_to` (`INNER JOIN`, ADR 0155):
    /// `Post::query().join(posts::author)`. Depois dele, `filter`, `order` e `select` aceitam
    /// colunas das duas tabelas. Records sem alvo (chave nula, ou alvo apagado por soft delete)
    /// ficam de fora.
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
    pub fn join<T: Record, F: References<T>>(mut self, association: BelongsTo<R, T, F>) -> Joined<R, T> {
        let (order, limit, offset) = self.take_order_and_limits();
        Joined {
            base: self,
            joined: QueryOf::new(),
            fk: association.foreign_key(),
            order: order.into_iter().map(|(column, direction)| order_term(Some(BASE), column, direction)).collect(),
            limit,
            offset,
        }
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

/// Critério aceito pelo [`Joined::order`]: um `Order` sobre qualquer uma das duas tabelas.
pub trait JoinOrder<R, T, M>: sealed::Sealed {
    #[doc(hidden)]
    fn __term(&self) -> String;
}

impl<R, T> JoinOrder<R, T, OnBase> for Order<R> {
    fn __term(&self) -> String {
        let (column, direction) = self.parts();
        order_term(Some(BASE), column, direction)
    }
}

impl<R, T> JoinOrder<R, T, OnJoined> for Order<T> {
    fn __term(&self) -> String {
        let (column, direction) = self.parts();
        order_term(Some(JOINED), column, direction)
    }
}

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

/// O que [`Joined::select`] aceita: uma coluna de qualquer das duas tabelas ou uma tupla de até
/// 4, e o tipo que cada linha vira.
pub trait JoinProjection<R, T, M>: Send {
    /// O valor de cada linha: o tipo da coluna, ou a tupla dos tipos.
    type Output: Send;
    #[doc(hidden)]
    fn __sources(&self) -> Vec<(&'static str, &'static str, &'static str)>;
    #[doc(hidden)]
    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError>;
}

/// A tabela do item `i` da projeção, para a mensagem de erro.
fn table_of(tables: &[&'static str], i: usize) -> &'static str {
    tables.get(i).copied().unwrap_or("?")
}

impl<R, T, M, C: JoinColumn<R, T, M>> JoinProjection<R, T, (M,)> for C {
    type Output = C::Output;

    fn __sources(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        vec![self.__source()]
    }

    fn __decode(row: &Row, tables: &[&'static str]) -> Result<Self::Output, DbError> {
        C::__decode(row, table_of(tables, 0), "p0")
    }
}

macro_rules! join_tuples {
    ($(($($item:ident $marker:ident $idx:tt),+)),* $(,)?) => {$(
        impl<R, T, $($marker,)+ $($item: JoinColumn<R, T, $marker>),+> JoinProjection<R, T, ($($marker,)+)>
            for ($($item,)+)
        {
            type Output = ($($item::Output,)+);

            fn __sources(&self) -> Vec<(&'static str, &'static str, &'static str)> {
                vec![$(self.$idx.__source()),+]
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
    /// consulta desempata no fim.
    #[must_use]
    pub fn order<M>(mut self, order: impl JoinOrder<R, T, M>) -> Self {
        self.order.push(order.__term());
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
    /// devolve `(String, String)` por linha.
    pub fn select<M, P: JoinProjection<R, T, M>>(self, projection: P) -> JoinedSelect<R, T, P, M> {
        JoinedSelect { query: self, projection, _marker: std::marker::PhantomData }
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
    /// termina no `id` da tabela da consulta, então as páginas não se sobrepõem.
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
        let rows = self.fetch(conn, &pair_list::<R, T>(), limit, offset).await?;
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
        let out = self.sql(conn.dialect(), "COUNT(*) AS \"count\"", false, None, None);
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
        let expression = function(&format!("\"{side}\".{}", sql::quote(name)));
        let out = self.sql(conn.dialect(), &format!("{expression} AS \"value\""), false, None, None);
        let context = || format!("agregação em `{}` com `{}`", R::TABLE, T::TABLE);
        let row = self
            .run(conn, out)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| DbError::driver(context(), "o banco não devolveu linhas"))?;
        row.get::<Option<V>>(R::TABLE, "value")
    }

    /// `SELECT <list> FROM (<R>) AS "p" INNER JOIN (<T>) AS "j" ON "j"."id" = "p"."<fk>"`,
    /// com a ordem e os limites quando `ordered`.
    fn sql(&self, dialect: Dialect, list: &str, ordered: bool, limit: Option<u32>, offset: Option<u64>) -> SqlBuf {
        let mut out = SqlBuf::new(dialect);
        // Nomes de colunas e tabelas dos Records (do derive), não texto externo. Os parâmetros
        // da subconsulta de `R` vêm antes dos de `T`, na ordem do texto.
        out.push(&format!("SELECT {list} FROM ("));
        self.base.write_source(&mut out);
        out.push(&format!(") AS \"{BASE}\" INNER JOIN ("));
        self.joined.write_source(&mut out);
        out.push(&format!(") AS \"{JOINED}\" ON \"{JOINED}\".\"id\" = \"{BASE}\".{}", sql::quote(self.fk)));
        if ordered {
            let mut terms = self.order.clone();
            terms.push(format!("\"{BASE}\".\"id\" ASC"));
            out.push(&format!(" ORDER BY {}", terms.join(", ")));
            out.push(&limit_sql(dialect, limit, offset));
        }
        out
    }

    async fn fetch(
        &self,
        conn: Conn<'_>,
        list: &str,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<Row>, DbError> {
        let out = self.sql(conn.dialect(), list, true, limit, offset);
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
    _marker: std::marker::PhantomData<fn() -> M>,
}

impl<R: Record, T: Record, P, M> fmt::Debug for JoinedSelect<R, T, P, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JoinedSelect({:?})", self.query)
    }
}

impl<R: Record, T: Record, M, P: JoinProjection<R, T, M>> JoinedSelect<R, T, P, M> {
    /// As linhas, na ordem pedida.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<P::Output>, DbError> {
        let (limit, offset) = (self.query.limit, self.query.offset);
        self.run(exec.conn(), limit, offset).await
    }

    /// A primeira linha, ou `None`. Respeita o `offset`; o `limit` é sempre 1.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<P::Output>, DbError> {
        let offset = self.query.offset;
        Ok(self.run(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página (a partir de 1) da projeção e o total de pares que passam nos filtros, como
    /// [`Joined::paginate`] (ADR 0275).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Joined::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<P::Output>, DbError> {
        let (page, per_page, offset) = page_window(page, per_page);
        let mut conn = exec.conn();
        let total = u64::try_from(self.query.count_pairs(conn.reborrow()).await?).unwrap_or(0);
        let items = self.run(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }

    async fn run(&self, conn: Conn<'_>, limit: Option<u32>, offset: Option<u64>) -> Result<Vec<P::Output>, DbError> {
        let sources = self.projection.__sources();
        let list: Vec<String> = sources
            .iter()
            .enumerate()
            .map(|(i, (table, column, _))| format!("\"{table}\".{} AS \"p{i}\"", sql::quote(column)))
            .collect();
        let tables: Vec<&'static str> = sources.iter().map(|(_, _, table)| *table).collect();
        let rows = self.query.fetch(conn, &list.join(", "), limit, offset).await?;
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
