//! Associações entre Records (M2.4, ADR 0006).
//!
//! `belongs_to`, `has_one` e `has_many` são declarados no `#[record(...)]` e geram:
//!
//! - um método de navegação no Record, com o `await` visível (`post.author(&db).await?`) ou
//!   uma consulta que o chamador executa (`author.posts().all(&db).await?`);
//! - um descritor no módulo de colunas (`posts::author`), usado para carregar a associação de
//!   uma lista inteira ([`QueryOf::with`]) e para filtrar por ela (`posts::author.has(..)`).
//!
//! ```ignore
//! #[derive(Record)]
//! #[record(table = "posts", belongs_to(Author))]
//! pub struct Post { pub id: PostId, pub author_id: AuthorId, pub title: String }
//!
//! let author = post.author(&db).await?;                              // 1 consulta
//! let rows = Post::query().with(posts::author).all(&db).await?;       // 2 consultas, N posts
//! let by_ana = Post::query().filter(posts::author.has(authors::name.eq("Ana"))).all(&db).await?;
//! ```

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::ops::Deref;

use crate::error::DbError;
use crate::record::exec::{Conn, Executor};
use crate::record::query::{Expr, Link, Order, Paginated, QueryOf, TypedColumn, fetch_links, write_link};
use crate::record::value::{FieldType, Param};
use crate::record::{Id, MAX_PAGE_SIZE, Record, ops};
use rors_core::ErrorClass;

mod sealed {
    pub trait Sealed {}
}

/// Marca os tipos de um descritor sem possuí-los (`Send + Sync + Copy` para quaisquer tipos).
type Types<T> = PhantomData<fn() -> T>;

/// `scope = ".."` e `order = ".."` de `has_many`/`has_one` (ADR 0082), aplicados à consulta
/// das linhas associadas: na navegação, no `with` e nos filtros `has`/`exists` (só a condição).
pub type Refine<T> = fn(QueryOf<T>) -> QueryOf<T>;

/// A consulta base das linhas associadas: vazia, ou com o `scope` e o `order`.
fn base<T: Record>(refine: Option<Refine<T>>) -> QueryOf<T> {
    let query = QueryOf::new();
    match refine {
        Some(refine) => refine(query),
        None => query,
    }
}

/// Chaves por consulta no carregamento antecipado: abaixo do limite de parâmetros dos dois
/// dialetos (`RORS-DB-015`), com folga para listas grandes.
const LOAD_CHUNK: usize = 10_000;

// -------------------------------------------------------------------------------------------
// Chave estrangeira
// -------------------------------------------------------------------------------------------

/// Tipo de uma chave estrangeira para o Record `T`: `Id<T>` ou, se a coluna aceitar `NULL`,
/// `Option<Id<T>>`.
///
/// Garante na compilação que a chave de uma associação aponta para o Record certo.
#[diagnostic::on_unimplemented(
    message = "a chave do tipo `{Self}` não referencia `{T}`",
    note = "a chave estrangeira de uma associação com `{T}` tem o tipo `Id<{T}>` (ou `Option<Id<{T}>>`, se aceitar NULL)",
    note = "confira o campo apontado por `fk = \"...\"` ou o padrão `<nome>_id`"
)]
pub trait References<T>: FieldType + Copy + sealed::Sealed {
    /// O que a navegação devolve: `T`, ou `Option<T>` para a chave opcional.
    type Loaded: Send;

    #[doc(hidden)]
    fn resolve(key: Option<i64>, found: Option<T>) -> Result<Self::Loaded, DbError>;
}

impl<T: Record> sealed::Sealed for Id<T> {}

impl<T: Record> References<T> for Id<T> {
    type Loaded = T;

    fn resolve(key: Option<i64>, found: Option<T>) -> Result<T, DbError> {
        // A chave é obrigatória; sem a linha, a integridade foi quebrada fora do framework.
        found.ok_or_else(|| ops::not_found::<T>(key))
    }
}

impl<T: Record> sealed::Sealed for Option<Id<T>> {}

impl<T: Record> References<T> for Option<Id<T>> {
    type Loaded = Option<T>;

    fn resolve(key: Option<i64>, found: Option<T>) -> Result<Option<T>, DbError> {
        match (key, found) {
            (None, _) => Ok(None),
            (Some(_), Some(found)) => Ok(Some(found)),
            (Some(key), None) => Err(ops::not_found::<T>(Some(key))),
        }
    }
}

// -------------------------------------------------------------------------------------------
// Descritores
// -------------------------------------------------------------------------------------------

macro_rules! descriptor_common {
    ($name:ident < $($param:ident),+ >) => {
        impl<$($param),+> Clone for $name<$($param),+> {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<$($param),+> Copy for $name<$($param),+> {}

        impl<$($param),+> fmt::Debug for $name<$($param),+> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({}, fk = {})", stringify!($name), self.name, self.fk)
            }
        }

        impl<$($param),+> $name<$($param),+> {
            /// Nome da associação (o do método de navegação).
            pub const fn name(self) -> &'static str {
                self.name
            }

            /// Coluna da chave estrangeira.
            pub const fn foreign_key(self) -> &'static str {
                self.fk
            }
        }

        impl<$($param),+> sealed::Sealed for $name<$($param),+> {}
    };
}

/// `belongs_to`: a chave estrangeira `F` está neste Record (`R`) e aponta para `T`
/// (`posts::author`).
pub struct BelongsTo<R, T, F> {
    name: &'static str,
    fk: &'static str,
    _types: Types<(R, T, F)>,
}

descriptor_common!(BelongsTo<R, T, F>);

impl<R: Record, T: Record, F: References<T>> BelongsTo<R, T, F> {
    /// Records cujo alvo passa na condição:
    /// `posts::author.has(authors::name.eq("Ana"))` gera
    /// `("author_id" IS NOT NULL AND "author_id" IN (SELECT "id" FROM "authors" WHERE ...))`.
    /// Negada (`.not()`), inclui os Records de chave nula.
    pub fn has(self, condition: Expr<T>) -> Expr<R> {
        Expr::subquery((self.fk, true), T::TABLE, "id", false, QueryOf::<T>::new().filter(condition).into_filter())
    }

    /// Records com a chave preenchida e o alvo existente (e não apagado por soft delete).
    /// `.not()` dá os que não têm alvo, inclusive os de chave nula.
    pub fn exists(self) -> Expr<R> {
        Expr::subquery::<T>((self.fk, true), T::TABLE, "id", false, QueryOf::<T>::new().into_filter())
    }
}

/// `has_many`: a chave estrangeira está em `T` e aponta para este Record (`R`)
/// (`authors::posts`).
pub struct HasMany<R, T> {
    name: &'static str,
    fk: &'static str,
    refine: Option<Refine<T>>,
    _types: Types<(R, T)>,
}

descriptor_common!(HasMany<R, T>);

impl<R, T: Record> HasMany<R, T> {
    /// A chave estrangeira no alvo e a consulta base das linhas associadas, com o `scope` e o
    /// `order` (ADR 0082), para o join (ADR 0282).
    pub(crate) fn join_parts(self) -> (&'static str, QueryOf<T>) {
        (self.fk, base(self.refine))
    }
}

/// `has_one`: como `has_many`, mas com no máximo uma linha por Record (`authors::profile`).
pub struct HasOne<R, T> {
    name: &'static str,
    fk: &'static str,
    refine: Option<Refine<T>>,
    _types: Types<(R, T)>,
}

descriptor_common!(HasOne<R, T>);

impl<R, T: Record> HasOne<R, T> {
    /// A chave estrangeira no alvo e a consulta com o `scope` e o `order` da associação, que
    /// escolhem a linha do Record, para o join (ADR 0287).
    pub(crate) fn join_parts(self) -> (&'static str, QueryOf<T>) {
        (self.fk, base(self.refine))
    }
}

macro_rules! children_filters {
    ($name:ident) => {
        impl<R: Record, T: Record> $name<R, T> {
            /// Records com ao menos uma linha associada que passa na condição:
            /// `authors::posts.has(posts::title.contains("rust"))` gera
            /// `"id" IN (SELECT "author_id" FROM "posts" WHERE "author_id" IS NOT NULL AND ...)`.
            /// Com `scope = ".."`, só as linhas do escopo contam.
            pub fn has(self, condition: Expr<T>) -> Expr<R> {
                let condition = match base(self.refine).into_filter() {
                    Some(scope) => scope.and(condition),
                    None => condition,
                };
                Expr::subquery(("id", false), T::TABLE, self.fk, true, Some(condition))
            }

            /// Records com ao menos uma linha associada (do escopo, com `scope = ".."`).
            /// `.not()` dá os que não têm nenhuma (a subconsulta ignora chaves nulas, então o
            /// `NOT IN` funciona).
            pub fn exists(self) -> Expr<R> {
                Expr::subquery(("id", false), T::TABLE, self.fk, true, base(self.refine).into_filter())
            }
        }
    };
}

children_filters!(HasMany);
children_filters!(HasOne);

impl<R, T> HasMany<R, T> {
    /// No carregamento com `with`, no máximo `n` linhas por Record, as primeiras na ordem da
    /// associação (`order = ".."`, depois o `id`): `.with(authors::posts.limit_per(3))`.
    /// Uma consulta só, com `ROW_NUMBER() OVER (PARTITION BY …)` (ADR 0100).
    pub const fn limit_per(self, n: u32) -> LimitPer<R, T> {
        LimitPer { association: self, per: n }
    }

    /// No carregamento com `with`, só as linhas associadas que passam na condição, além do
    /// escopo da associação: `.with(authors::posts.filter(posts::title.contains("rust")))`
    /// (ADR 0106). Encadeia com [`Filtered::order`] e [`Filtered::limit_per`].
    pub fn filter(self, condition: Expr<T>) -> Filtered<R, T> {
        Filtered { association: self, filter: condition, order: Vec::new(), per: None }
    }
}

/// Uma associação `has_many` carregada no `with` com filtro, ordem e limite próprios
/// (ADR 0106), criada por [`HasMany::filter`].
pub struct Filtered<R, T> {
    association: HasMany<R, T>,
    filter: Expr<T>,
    order: Vec<Order<T>>,
    per: Option<u32>,
}

impl<R, T> Clone for Filtered<R, T> {
    fn clone(&self) -> Self {
        Self { association: self.association, filter: self.filter.clone(), order: self.order.clone(), per: self.per }
    }
}

/// Mostra o filtro com `?` no lugar dos valores, como [`Expr`].
impl<R, T> fmt::Debug for Filtered<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}.filter({:?})", self.association, self.filter)?;
        for order in &self.order {
            write!(f, ".order({order:?})")?;
        }
        match self.per {
            Some(per) => write!(f, ".limit_per({per})"),
            None => Ok(()),
        }
    }
}

impl<R, T> sealed::Sealed for Filtered<R, T> {}

impl<R, T: Record> Filtered<R, T> {
    /// Mais uma condição, junto (`AND`) com as anteriores.
    #[must_use]
    pub fn filter(mut self, condition: Expr<T>) -> Self {
        self.filter = self.filter.and(condition);
        self
    }

    /// A ordem das linhas de cada Record. Substitui o `order = ".."` da associação; o `id`
    /// continua desempatando no fim. Chamadas seguidas acrescentam critérios.
    #[must_use]
    pub fn order(mut self, order: Order<T>) -> Self {
        self.order.push(order);
        self
    }

    /// No máximo `n` linhas por Record, as primeiras na ordem pedida (ADR 0100).
    #[must_use]
    pub const fn limit_per(mut self, n: u32) -> Self {
        self.per = Some(n);
        self
    }

    /// A consulta das linhas associadas: escopo da associação, filtro e ordem.
    fn query(&self) -> QueryOf<T> {
        let query = base(self.association.refine).filter(self.filter.clone());
        if self.order.is_empty() {
            return query;
        }
        self.order.iter().fold(query.without_order(), |query, order| query.order(*order))
    }
}

/// Uma associação `has_many` com no máximo `per` linhas por Record no `with` (ADR 0100).
pub struct LimitPer<R, T> {
    association: HasMany<R, T>,
    per: u32,
}

impl<R, T> Clone for LimitPer<R, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R, T> Copy for LimitPer<R, T> {}

impl<R, T> fmt::Debug for LimitPer<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}.limit_per({})", self.association, self.per)
    }
}

impl<R, T> sealed::Sealed for LimitPer<R, T> {}

/// `has_many(T, through = J)`: este Record (`R`) chega a `T` pelas linhas de um Record de
/// junção `J`, que tem uma chave para cada lado (`products::tags`, por `ProductTag`).
pub struct HasManyThrough<R, T, J> {
    name: &'static str,
    /// Chave em `J` que aponta para `R`.
    fk: &'static str,
    /// Chave em `J` que aponta para `T`.
    target_fk: &'static str,
    _types: Types<(R, T, J)>,
}

descriptor_common!(HasManyThrough<R, T, J>);

impl<R, T, J> HasManyThrough<R, T, J> {
    /// Coluna da chave, no Record de junção, que aponta para o alvo.
    pub const fn target_key(self) -> &'static str {
        self.target_fk
    }
}

impl<R, T, J: Record> HasManyThrough<R, T, J> {
    /// As linhas de `J` que ligam o Record aos alvos, sem as apagadas (soft delete), para o
    /// join (ADR 0289).
    pub(crate) fn links(self) -> crate::record::query::Links {
        QueryOf::<J>::new().links(self.fk, self.target_fk)
    }
}

impl<R: Record, T: Record, J: Record> HasManyThrough<R, T, J> {
    /// Records ligados a ao menos um alvo que passa na condição:
    /// `products::tags.has(tags::name.eq("promo"))` gera
    /// `"id" IN (SELECT "product_id" FROM "product_tags" WHERE "product_id" IS NOT NULL AND
    /// ("tag_id" IS NOT NULL AND "tag_id" IN (SELECT "id" FROM "tags" WHERE ...)))`.
    pub fn has(self, condition: Expr<T>) -> Expr<R> {
        let target = QueryOf::<T>::new().filter(condition).into_filter();
        let target = Expr::<J>::subquery((self.target_fk, true), T::TABLE, "id", false, target);
        Expr::subquery(("id", false), J::TABLE, self.fk, true, QueryOf::<J>::new().filter(target).into_filter())
    }

    /// Records com ao menos uma linha de junção. `.not()` dá os que não têm nenhuma.
    pub fn exists(self) -> Expr<R> {
        Expr::subquery::<J>(("id", false), J::TABLE, self.fk, true, QueryOf::<J>::new().into_filter())
    }
}

/// `many_to_many(T, join_table = "..")`: este Record (`R`) chega a `T` por uma tabela de
/// junção sem Record, só com as duas chaves (`posts::tags`, por `post_tags`). ADR 0150.
pub struct ManyToMany<R, T> {
    name: &'static str,
    /// Tabela de junção.
    join_table: &'static str,
    /// Chave na junção que aponta para `R`.
    fk: &'static str,
    /// Chave na junção que aponta para `T`.
    target_fk: &'static str,
    _types: Types<(R, T)>,
}

descriptor_common!(ManyToMany<R, T>);

impl<R, T> ManyToMany<R, T> {
    /// Tabela de junção.
    pub const fn join_table(self) -> &'static str {
        self.join_table
    }

    /// Coluna da chave, na tabela de junção, que aponta para o alvo.
    pub const fn target_key(self) -> &'static str {
        self.target_fk
    }

    /// A tabela de junção, a chave que aponta para `R` e a que aponta para `T` (também para o
    /// join, ADR 0288).
    pub(crate) fn columns(self) -> (&'static str, &'static str, &'static str) {
        (self.join_table, self.fk, self.target_fk)
    }
}

impl<R: Record, T: Record> ManyToMany<R, T> {
    /// Records ligados a ao menos um alvo que passa na condição:
    /// `posts::tags.has(tags::name.eq("rust"))` gera
    /// `"id" IN (SELECT "post_id" FROM "post_tags" WHERE "post_id" IS NOT NULL AND
    /// ("tag_id" IS NOT NULL AND "tag_id" IN (SELECT "id" FROM "tags" WHERE ...)))`.
    pub fn has(self, condition: Expr<T>) -> Expr<R> {
        self.linked_to(QueryOf::<T>::new().filter(condition).into_filter())
    }

    /// Records com ao menos um alvo ligado. `.not()` dá os que não têm nenhum.
    pub fn exists(self) -> Expr<R> {
        self.linked_to(QueryOf::<T>::new().into_filter())
    }

    /// Ligados a um alvo que passa em `target` (ou a qualquer linha da junção, sem condição).
    fn linked_to(self, target: Option<Expr<T>>) -> Expr<R> {
        let links = target.map(|t| Expr::<T>::subquery((self.target_fk, true), T::TABLE, "id", false, Some(t)));
        Expr::subquery(("id", false), self.join_table, self.fk, true, links)
    }

    /// Liga `from` a `to` com uma linha na tabela de junção. Devolve `false` se já estavam
    /// ligados (com o índice único em `(fk, target_fk)`, que a migration deve criar).
    ///
    /// # Errors
    ///
    /// `RORS-DB-014` (`409`) se um dos dois não existir (pela chave estrangeira da junção);
    /// num Record com tenant, `RORS-DB-012` (`404`) se o lado for de outro tenant e
    /// `RORS-DB-044` sem escopo (ADR 0407); `RORS-DB-003` em falha do banco.
    pub async fn link<'e>(self, from: Id<R>, to: Id<T>, exec: impl Executor<'e>) -> Result<bool, DbError> {
        let mut conn = exec.conn();
        same_tenant(from, to, &mut conn).await?;
        write_link(conn, Link::Insert, self.columns(), (from.get(), to.get())).await
    }

    /// Desliga `from` de `to`, apagando a linha da junção. Devolve `false` se não estavam
    /// ligados.
    ///
    /// # Errors
    ///
    /// Num Record com tenant, `RORS-DB-012` (`404`) se o lado for de outro tenant e
    /// `RORS-DB-044` sem escopo (ADR 0407); `RORS-DB-003` em falha do banco.
    pub async fn unlink<'e>(self, from: Id<R>, to: Id<T>, exec: impl Executor<'e>) -> Result<bool, DbError> {
        let mut conn = exec.conn();
        same_tenant(from, to, &mut conn).await?;
        write_link(conn, Link::Delete, self.columns(), (from.get(), to.get())).await
    }
}

/// Num Record com tenant (ADR 0407), o lado do vínculo precisa estar visível no escopo: o id de
/// outro tenant é `404` (`RORS-DB-012`), como um id que não existe, e sem escopo é
/// `RORS-DB-044`. Sem tenant nos dois lados, não consulta nada.
async fn same_tenant<R: Record, T: Record>(from: Id<R>, to: Id<T>, conn: &mut Conn<'_>) -> Result<(), DbError> {
    if R::TENANT.is_some() && !ops::exists(from, conn.reborrow()).await? {
        return Err(ops::not_found::<R>(Some(from.get())));
    }
    if T::TENANT.is_some() && !ops::exists(to, conn.reborrow()).await? {
        return Err(ops::not_found::<T>(Some(to.get())));
    }
    Ok(())
}

/// Marca os Records que uma associação polimórfica aceita: o `belongs_to_poly` gera
/// `impl PolyTarget<Product> for Commentable {}` para cada alvo (ADR 0154). É o que impede,
/// na compilação, filtrar por um Record que não é alvo da associação.
pub trait PolyTarget<T> {}

/// `belongs_to_poly(commentable: [Product, Order])`: este Record (`R`) aponta para um dos
/// alvos do enum `E` pelo par `commentable_type` (a tabela do alvo) e `commentable_id`.
pub struct BelongsToPoly<R, E> {
    name: &'static str,
    /// Coluna com a tabela do alvo.
    type_fk: &'static str,
    /// Coluna com o `id` do alvo.
    fk: &'static str,
    _types: Types<(R, E)>,
}

descriptor_common!(BelongsToPoly<R, E>);

impl<R, E> BelongsToPoly<R, E> {
    /// Coluna com a tabela do alvo (`commentable_type`).
    pub const fn type_column(self) -> &'static str {
        self.type_fk
    }
}

impl<R: Record, E> BelongsToPoly<R, E> {
    /// Records que apontam para o alvo `id`: `comments::commentable.is(product.id)` gera
    /// `"commentable_type" = 'products' AND "commentable_id" = ?`.
    pub fn is<T: Record>(self, id: Id<T>) -> Expr<R>
    where
        E: PolyTarget<T>,
    {
        self.of_type::<T>().and(Expr::key_eq(self.fk, Param::I64(id.get())))
    }

    /// Records que apontam para qualquer linha do Record `T`.
    pub fn of_type<T: Record>(self) -> Expr<R>
    where
        E: PolyTarget<T>,
    {
        Expr::key_eq(self.type_fk, Param::Text(T::TABLE.to_owned()))
    }

    /// Os valores das duas colunas para apontar para `target`, para o changeset:
    /// `let (commentable_type, commentable_id) = comments::commentable.key(&product);`.
    pub fn key<T: Record>(self, target: &T) -> (String, i64)
    where
        E: PolyTarget<T>,
    {
        (T::TABLE.to_owned(), target.id().get())
    }
}

/// Descritor de `belongs_to_poly`, para o código gerado (nomes já validados na compilação).
pub const fn belongs_to_poly<R, E>(name: &'static str, type_fk: &'static str, fk: &'static str) -> BelongsToPoly<R, E> {
    BelongsToPoly { name, type_fk, fk, _types: PhantomData }
}

/// Navegação de `belongs_to_poly` com um tipo que não é de nenhum alvo: o alvo não existe para
/// o app (`RORS-DB-012`, `404`), como um `belongs_to` cuja linha sumiu.
pub fn poly_unknown(name: &'static str, id: i64) -> DbError {
    DbError::NotFound {
        table: name,
        id: Some(id),
        class: ErrorClass::not_found("RORS-DB-012", "Registro não encontrado."),
    }
}

/// Descritor de `belongs_to`, para o código gerado (`key` é a coluna tipada da chave).
pub const fn belongs_to<R, T, F: References<T>>(name: &'static str, key: TypedColumn<R, F>) -> BelongsTo<R, T, F> {
    BelongsTo { name, fk: key.name(), _types: PhantomData }
}

/// Descritor de `has_many`, para o código gerado (`key` é a coluna tipada da chave em `T`).
pub const fn has_many<R, T, F: References<R>>(
    name: &'static str,
    key: TypedColumn<T, F>,
    refine: Option<Refine<T>>,
) -> HasMany<R, T> {
    HasMany { name, fk: key.name(), refine, _types: PhantomData }
}

/// Descritor de `has_many(.., through = J)`, para o código gerado (`key` e `target_key` são as
/// colunas tipadas das duas chaves em `J`).
pub const fn has_many_through<R, T, J, F: References<R>, G: References<T>>(
    name: &'static str,
    key: TypedColumn<J, F>,
    target_key: TypedColumn<J, G>,
) -> HasManyThrough<R, T, J> {
    HasManyThrough { name, fk: key.name(), target_fk: target_key.name(), _types: PhantomData }
}

/// Descritor de `many_to_many`, para o código gerado (nomes já validados na compilação).
pub const fn many_to_many<R, T>(
    name: &'static str,
    join_table: &'static str,
    fk: &'static str,
    target_fk: &'static str,
) -> ManyToMany<R, T> {
    ManyToMany { name, join_table, fk, target_fk, _types: PhantomData }
}

/// Descritor de `has_one`, para o código gerado.
pub const fn has_one<R, T, F: References<R>>(
    name: &'static str,
    key: TypedColumn<T, F>,
    refine: Option<Refine<T>>,
) -> HasOne<R, T> {
    HasOne { name, fk: key.name(), refine, _types: PhantomData }
}

// -------------------------------------------------------------------------------------------
// Navegação (um Record)
// -------------------------------------------------------------------------------------------

/// Navegação de `belongs_to`: o alvo da chave, ou `None` se a chave opcional for nula.
pub async fn parent<'e, T: Record, F: References<T>>(key: F, exec: impl Executor<'e>) -> Result<F::Loaded, DbError> {
    match key.__as_key() {
        None => F::resolve(None, None),
        Some(id) => {
            let found = ops::find::<T>(Id::new(id), exec).await?;
            F::resolve(Some(id), Some(found))
        }
    }
}

/// Navegação de `has_many`: a consulta das linhas de `T` que apontam para `id` (com o `scope`
/// e o `order` da associação).
pub fn children<R: Record, T: Record>(assoc: HasMany<R, T>, id: Id<R>) -> QueryOf<T> {
    base(assoc.refine).filter(Expr::key_eq(assoc.fk, Param::I64(id.get())))
}

/// Navegação de `has_many(.., through = J)`: a consulta das linhas de `T` ligadas a `id` por
/// alguma linha de `J`. Cada alvo aparece uma vez, mesmo com mais de uma linha de junção.
pub fn through<R: Record, T: Record, J: Record>(assoc: HasManyThrough<R, T, J>, id: Id<R>) -> QueryOf<T> {
    // Pelo `QueryOf` de `J`, as linhas de junção apagadas (soft delete) não ligam nada.
    let links = QueryOf::<J>::new().filter(Expr::key_eq(assoc.fk, Param::I64(id.get()))).into_filter();
    QueryOf::new().filter(Expr::subquery(("id", false), J::TABLE, assoc.target_fk, true, links))
}

/// Navegação de `many_to_many`: a consulta das linhas de `T` ligadas a `id` pela tabela de
/// junção, cada uma uma vez, na ordem de `id`.
pub fn linked<R: Record, T: Record>(assoc: ManyToMany<R, T>, id: Id<R>) -> QueryOf<T> {
    let links = Expr::<T>::key_eq(assoc.fk, Param::I64(id.get()));
    QueryOf::new().filter(Expr::subquery(("id", false), assoc.join_table, assoc.target_fk, true, Some(links)))
}

/// Navegação de `has_one`: a primeira linha de `T` que aponta para `id`, na ordem de `order`
/// (padrão: `id`), entre as do `scope`.
pub async fn child<'e, R: Record, T: Record>(
    assoc: HasOne<R, T>,
    id: Id<R>,
    exec: impl Executor<'e>,
) -> Result<Option<T>, DbError> {
    base(assoc.refine).filter(Expr::key_eq(assoc.fk, Param::I64(id.get()))).first(exec).await
}

// -------------------------------------------------------------------------------------------
// Carregamento antecipado (uma lista)
// -------------------------------------------------------------------------------------------

/// Uma ou mais associações que [`QueryOf::with`] carrega para todos os Records da consulta:
/// um descritor (`posts::author`) ou uma tupla de até quatro.
pub trait Load<R>: sealed::Sealed + Send + Sync {
    /// O que fica carregado em cada Record: `T`, `Option<T>`, `Vec<T>` ou uma tupla deles.
    type Output: Send;

    #[doc(hidden)]
    fn load<'a>(
        &'a self,
        parents: &'a [R],
        conn: Conn<'a>,
    ) -> impl Future<Output = Result<Vec<Self::Output>, DbError>> + Send + 'a;
}

fn distinct(keys: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut keys: Vec<i64> = keys.collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// As linhas de `T` com `column` em `keys`, em blocos de [`LOAD_CHUNK`]. Dentro de cada
/// bloco, na ordem de `base` (padrão: `id`); o `limit` de um escopo não vale aqui.
/// Com `per`, no máximo `per` linhas por valor de `column` (ADR 0100).
async fn fetch_by<T: Record>(
    column: &'static str,
    keys: Vec<i64>,
    base: &QueryOf<T>,
    per: Option<u32>,
    mut conn: Conn<'_>,
) -> Result<Vec<T>, DbError> {
    let mut rows = Vec::new();
    for chunk in keys.chunks(LOAD_CHUNK) {
        let values = chunk.iter().map(|key| Param::I64(*key)).collect();
        let query = base.clone().filter(Expr::key_in(column, values));
        rows.extend(match per {
            Some(per) => query.fetch_per(conn.reborrow(), column, per).await?,
            None => query.fetch(conn.reborrow(), None, None).await?,
        });
    }
    Ok(rows)
}

/// Agrupa as linhas de `T` pela chave que aponta para o Record pai.
async fn fetch_children<R: Record, T: Record>(
    fk: &'static str,
    parents: &[R],
    base: &QueryOf<T>,
    per: Option<u32>,
    conn: Conn<'_>,
) -> Result<HashMap<i64, Vec<T>>, DbError> {
    let ids = distinct(parents.iter().map(|p| p.id().get()));
    let mut groups: HashMap<i64, Vec<T>> = HashMap::new();
    // Os filhos de um pai vêm todos do bloco do id dele, já na ordem da associação.
    for child in fetch_by::<T>(fk, ids, base, per, conn).await? {
        if let Some(key) = child.__key(fk) {
            groups.entry(key).or_default().push(child);
        }
    }
    Ok(groups)
}

impl<R: Record, T: Record + Clone, F: References<T>> Load<R> for BelongsTo<R, T, F> {
    type Output = F::Loaded;

    async fn load<'a>(&'a self, parents: &'a [R], conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let keys: Vec<Option<i64>> = parents.iter().map(|p| p.__key(self.fk)).collect();
        let found: HashMap<i64, T> =
            fetch_by::<T>("id", distinct(keys.iter().flatten().copied()), &QueryOf::new(), None, conn)
                .await?
                .into_iter()
                .map(|t| (t.id().get(), t))
                .collect();
        keys.into_iter().map(|key| F::resolve(key, key.and_then(|k| found.get(&k).cloned()))).collect()
    }
}

impl<R: Record, T: Record> Load<R> for HasMany<R, T> {
    type Output = Vec<T>;

    async fn load<'a>(&'a self, parents: &'a [R], conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let mut groups = fetch_children::<R, T>(self.fk, parents, &base(self.refine), None, conn).await?;
        Ok(parents.iter().map(|p| groups.remove(&p.id().get()).unwrap_or_default()).collect())
    }
}

impl<R: Record, T: Record> Load<R> for LimitPer<R, T> {
    type Output = Vec<T>;

    async fn load<'a>(&'a self, parents: &'a [R], conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let HasMany { fk, refine, .. } = self.association;
        let mut groups = fetch_children::<R, T>(fk, parents, &base(refine), Some(self.per), conn).await?;
        Ok(parents.iter().map(|p| groups.remove(&p.id().get()).unwrap_or_default()).collect())
    }
}

impl<R: Record, T: Record> Load<R> for Filtered<R, T> {
    type Output = Vec<T>;

    async fn load<'a>(&'a self, parents: &'a [R], conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let mut groups = fetch_children::<R, T>(self.association.fk, parents, &self.query(), self.per, conn).await?;
        Ok(parents.iter().map(|p| groups.remove(&p.id().get()).unwrap_or_default()).collect())
    }
}

impl<R: Record, T: Record> Load<R> for HasOne<R, T> {
    type Output = Option<T>;

    async fn load<'a>(&'a self, parents: &'a [R], conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        // Só a primeira linha de cada Record sai do banco.
        let mut groups = fetch_children::<R, T>(self.fk, parents, &base(self.refine), Some(1), conn).await?;
        Ok(parents.iter().map(|p| groups.remove(&p.id().get()).and_then(|g| g.into_iter().next())).collect())
    }
}

impl<R: Record, T: Record + Clone, J: Record> Load<R> for HasManyThrough<R, T, J> {
    type Output = Vec<T>;

    /// Duas consultas: as linhas de junção dos Records e os alvos delas. Cada Record recebe os
    /// alvos na ordem das linhas de junção (`id` de `J`), sem repetir um alvo.
    async fn load<'a>(&'a self, parents: &'a [R], mut conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let links = fetch_children::<R, J>(self.fk, parents, &QueryOf::new(), None, conn.reborrow()).await?;
        let targets = distinct(links.values().flatten().filter_map(|link| link.__key(self.target_fk)));
        let found: HashMap<i64, T> = fetch_by::<T>("id", targets, &QueryOf::new(), None, conn)
            .await?
            .into_iter()
            .map(|t| (t.id().get(), t))
            .collect();
        Ok(parents
            .iter()
            .map(|p| {
                let mut seen = HashSet::new();
                links
                    .get(&p.id().get())
                    .into_iter()
                    .flatten()
                    .filter_map(|link| link.__key(self.target_fk))
                    .filter(|key| seen.insert(*key))
                    .filter_map(|key| found.get(&key).cloned())
                    .collect()
            })
            .collect())
    }
}

impl<R: Record, T: Record + Clone> Load<R> for ManyToMany<R, T> {
    type Output = Vec<T>;

    /// Duas consultas: os pares da tabela de junção e os alvos deles. Cada Record recebe os
    /// alvos na ordem de `id`, como na navegação, sem repetir um alvo.
    async fn load<'a>(&'a self, parents: &'a [R], mut conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let ids = distinct(parents.iter().map(|p| p.id().get()));
        let mut links: HashMap<i64, Vec<i64>> = HashMap::new();
        for chunk in ids.chunks(LOAD_CHUNK) {
            for (from, to) in fetch_links(conn.reborrow(), self.join_table, self.fk, self.target_fk, chunk).await? {
                links.entry(from).or_default().push(to);
            }
        }
        let targets = distinct(links.values().flatten().copied());
        let found: HashMap<i64, T> = fetch_by::<T>("id", targets, &QueryOf::new(), None, conn)
            .await?
            .into_iter()
            .map(|t| (t.id().get(), t))
            .collect();
        Ok(parents
            .iter()
            .map(|p| {
                let mut keys = links.get(&p.id().get()).cloned().unwrap_or_default();
                keys.sort_unstable();
                keys.dedup();
                keys.into_iter().filter_map(|key| found.get(&key).cloned()).collect()
            })
            .collect())
    }
}

/// `(A, B, ...)`: carrega cada associação em ordem, no mesmo executor.
macro_rules! tuple_load {
    ($(($ty:ident, $list:ident, $item:ident, $idx:tt)),+) => {
        impl<$($ty),+> sealed::Sealed for ($($ty,)+) {}

        impl<R: Record, $($ty: Load<R>),+> Load<R> for ($($ty,)+) {
            type Output = ($($ty::Output,)+);

            async fn load<'a>(
                &'a self,
                parents: &'a [R],
                mut conn: Conn<'a>,
            ) -> Result<Vec<Self::Output>, DbError> {
                $(let mut $list = self.$idx.load(parents, conn.reborrow()).await?.into_iter();)+
                let mut out = Vec::with_capacity(parents.len());
                while let ($(Some($item),)+) = ($($list.next(),)+) {
                    out.push(($($item,)+));
                }
                Ok(out)
            }
        }
    };
}

tuple_load!((A, a, ia, 0), (B, b, ib, 1));
tuple_load!((A, a, ia, 0), (B, b, ib, 1), (C, c, ic, 2));
tuple_load!((A, a, ia, 0), (B, b, ib, 1), (C, c, ic, 2), (D, d, id, 3));

/// Formato do que uma associação carrega em cada Record (`T`, `Option<T>` ou `Vec<T>`), para
/// o carregamento aninhado com `then` (ADR 0099).
pub trait Nest: nest_sealed::Sealed + Send + Sized {
    /// O Record carregado.
    type Item: Record;
    /// O mesmo formato, com cada Record acompanhado do que foi carregado nele.
    type Mapped<L: Send>: Send;

    #[doc(hidden)]
    fn into_items(self) -> Vec<Self::Item>;

    #[doc(hidden)]
    fn rebuild<L: Send>(rows: Vec<With<Self::Item, L>>) -> Option<Self::Mapped<L>>;
}

mod nest_sealed {
    pub trait Sealed {}
}

impl<T: super::Record> nest_sealed::Sealed for T {}
impl<T: super::Record> nest_sealed::Sealed for Option<T> {}
impl<T: super::Record> nest_sealed::Sealed for Vec<T> {}

impl<T: Record> Nest for T {
    type Item = T;
    type Mapped<L: Send> = With<T, L>;

    fn into_items(self) -> Vec<T> {
        vec![self]
    }

    fn rebuild<L: Send>(rows: Vec<With<T, L>>) -> Option<With<T, L>> {
        rows.into_iter().next()
    }
}

impl<T: Record> Nest for Option<T> {
    type Item = T;
    type Mapped<L: Send> = Option<With<T, L>>;

    fn into_items(self) -> Vec<T> {
        self.into_iter().collect()
    }

    fn rebuild<L: Send>(rows: Vec<With<T, L>>) -> Option<Option<With<T, L>>> {
        Some(rows.into_iter().next())
    }
}

impl<T: Record> Nest for Vec<T> {
    type Item = T;
    type Mapped<L: Send> = Vec<With<T, L>>;

    fn into_items(self) -> Vec<T> {
        self
    }

    fn rebuild<L: Send>(rows: Vec<With<T, L>>) -> Option<Vec<With<T, L>>> {
        Some(rows)
    }
}

/// Uma associação seguida das associações dos Records que ela carrega:
/// `posts::author.then(authors::posts)` (ADR 0099).
#[derive(Debug, Clone, Copy)]
pub struct Then<A, N> {
    first: A,
    next: N,
}

impl<A, N> sealed::Sealed for Then<A, N> {}

impl<R: Record, A, N> Load<R> for Then<A, N>
where
    A: Load<R>,
    A::Output: Nest,
    <A::Output as Nest>::Item: Clone,
    N: Load<<A::Output as Nest>::Item>,
    N::Output: Clone,
{
    type Output = <A::Output as Nest>::Mapped<N::Output>;

    /// Uma consulta por nível: os alvos de todos os Records juntos recebem a associação seguinte.
    /// Um alvo repetido (o mesmo autor de vários posts) é carregado uma vez e copiado.
    async fn load<'a>(&'a self, parents: &'a [R], mut conn: Conn<'a>) -> Result<Vec<Self::Output>, DbError> {
        let outputs = self.first.load(parents, conn.reborrow()).await?;
        let mut counts = Vec::with_capacity(outputs.len());
        let mut flat = Vec::new();
        for output in outputs {
            let items = output.into_items();
            counts.push(items.len());
            flat.extend(items);
        }
        let mut position: HashMap<i64, usize> = HashMap::new();
        let mut unique = Vec::new();
        let slots: Vec<usize> = flat
            .iter()
            .map(|item| {
                *position.entry(item.id().get()).or_insert_with(|| {
                    unique.push(item.clone());
                    unique.len() - 1
                })
            })
            .collect();
        let nested = self.next.load(&unique, conn).await?;
        let missing = || DbError::driver("carregamento aninhado", "faltou o carregado de um Record");
        let mut rows = Vec::with_capacity(flat.len());
        for (record, slot) in flat.into_iter().zip(slots) {
            rows.push(With { record, loaded: nested.get(slot).cloned().ok_or_else(missing)? });
        }
        let mut rows = rows.into_iter();
        counts
            .into_iter()
            .map(|n| {
                <A::Output as Nest>::rebuild(rows.by_ref().take(n).collect()).ok_or_else(|| {
                    DbError::driver("carregamento aninhado", "a associação obrigatória não trouxe o Record")
                })
            })
            .collect()
    }
}

macro_rules! then_method {
    ($name:ident < $($param:ident),+ >) => {
        impl<$($param),+> $name<$($param),+> {
            /// Carrega também `next`, uma associação (ou tupla delas) dos Records que esta
            /// carrega: `.with(posts::author.then(authors::posts))`. Uma consulta a mais por
            /// nível (ADR 0099).
            pub fn then<N>(self, next: N) -> Then<Self, N> {
                Then { first: self, next }
            }
        }
    };
}

then_method!(BelongsTo<R, T, F>);
then_method!(HasMany<R, T>);
then_method!(HasOne<R, T>);
then_method!(HasManyThrough<R, T, J>);
then_method!(ManyToMany<R, T>);
then_method!(LimitPer<R, T>);
then_method!(Filtered<R, T>);

/// Um Record com as associações carregadas por [`QueryOf::with`]: o tipo prova o
/// carregamento, então o acesso não tem `Result`.
///
/// O Record é acessível por `Deref` (`row.title`) ou [`With::record`]; o carregado, por
/// [`With::loaded`]. Não implementa `Serialize`: a resposta monta o próprio formato a partir
/// de [`With::into_parts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct With<R, L> {
    record: R,
    loaded: L,
}

impl<R, L> With<R, L> {
    /// O Record.
    pub fn record(&self) -> &R {
        &self.record
    }

    /// O que foi carregado: `T`, `Option<T>`, `Vec<T>` ou uma tupla, na ordem do `with`.
    pub fn loaded(&self) -> &L {
        &self.loaded
    }

    /// Separa o Record do que foi carregado.
    pub fn into_parts(self) -> (R, L) {
        (self.record, self.loaded)
    }
}

impl<R, L> Deref for With<R, L> {
    type Target = R;

    fn deref(&self) -> &R {
        &self.record
    }
}

/// Consulta que carrega associações, criada por [`QueryOf::with`]. Executa com `all`, `first`
/// ou `paginate`: uma consulta para os Records e mais uma por associação (não uma por Record).
pub struct WithQuery<R, L> {
    query: QueryOf<R>,
    associations: L,
}

impl<R, L: Clone> Clone for WithQuery<R, L> {
    fn clone(&self) -> Self {
        Self { query: self.query.clone(), associations: self.associations.clone() }
    }
}

impl<R: Record, L> fmt::Debug for WithQuery<R, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WithQuery({:?})", self.query)
    }
}

impl<R: Record> QueryOf<R> {
    /// Carrega associações para todos os Records da consulta: `posts::author`, ou uma tupla
    /// `(authors::posts, authors::profile)`. É a última chamada antes de `all`, `first` ou
    /// `paginate`.
    ///
    /// `has_many` carrega **todas** as linhas associadas de cada Record: o `limit` e o
    /// `paginate` limitam os Records, não as linhas associadas. Para uma coleção sem teto
    /// (comentários de um post popular), use a navegação com `limit` ou `paginate`
    /// (`post.comments().paginate(..)`).
    ///
    /// ```ignore
    /// let rows = Post::query().with(posts::author).all(&db).await?;
    /// for row in &rows {
    ///     println!("{} por {}", row.title, row.loaded().name);
    /// }
    /// ```
    pub fn with<L: Load<R>>(self, associations: L) -> WithQuery<R, L> {
        WithQuery { query: self, associations }
    }
}

/// Carrega associações para Records já lidos, com uma consulta por associação (não uma por
/// Record), como o [`QueryOf::with`] (ADR 0281). Serve para Records que vieram de outro
/// caminho (`find_by`, `sql!`, um `paginate` já feito); para um Record só, há o
/// `record.preload(..)` gerado pelo `#[derive(Record)]`.
///
/// ```ignore
/// let posts = Post::query().filter(posts::title.contains("Rust")).all(&db).await?;
/// let rows = rors::record::preload(posts, posts::author, &db).await?;   // Vec<With<Post, Author>>
/// ```
///
/// # Errors
///
/// Os mesmos de [`WithQuery::all`].
pub async fn preload<'e, R: Record, L: Load<R>>(
    records: Vec<R>,
    associations: L,
    exec: impl Executor<'e>,
) -> Result<Vec<With<R, L::Output>>, DbError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let loaded = associations.load(&records, exec.conn()).await?;
    Ok(records.into_iter().zip(loaded).map(|(record, loaded)| With { record, loaded }).collect())
}

impl<R: Record, L: Load<R>> WithQuery<R, L> {
    async fn run(
        &self,
        mut conn: Conn<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<With<R, L::Output>>, DbError> {
        let records = self.query.fetch(conn.reborrow(), limit, offset).await?;
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let loaded = self.associations.load(&records, conn).await?;
        Ok(records.into_iter().zip(loaded).map(|(record, loaded)| With { record, loaded }).collect())
    }

    /// Os Records, na ordem pedida, com as associações.
    ///
    /// # Errors
    ///
    /// `RORS-DB-012` (`404`) se um `belongs_to` obrigatório apontar para uma linha que não
    /// existe; os mesmos de [`QueryOf::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<With<R, L::Output>>, DbError> {
        let (limit, offset) = self.query.limits();
        self.run(exec.conn(), limit, offset).await
    }

    /// O primeiro Record, com as associações, ou `None`.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`WithQuery::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<With<R, L::Output>>, DbError> {
        let (_, offset) = self.query.limits();
        Ok(self.run(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página com as associações e o total, como em [`QueryOf::paginate`].
    ///
    /// # Errors
    ///
    /// Os mesmos de [`WithQuery::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<With<R, L::Output>>, DbError> {
        let page = page.max(1);
        let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
        let mut conn = exec.conn();
        let total = u64::try_from(self.query.count_rows(conn.reborrow()).await?).unwrap_or(0);
        let offset = u64::from(page - 1) * u64::from(per_page);
        let items = self.run(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }
}

/// Como o alvo de um [`JoinLoad`] se liga à consulta principal: pela chave do Record
/// (`belongs_to`) ou pela primeira linha que aponta para ele (`has_one`).
#[doc(hidden)]
#[derive(Debug)]
pub enum JoinOn<T: Record> {
    /// `"j"."id" = "p".<fk>`.
    Key(&'static str),
    /// `"j"."id"` = a primeira linha de `T` com `<fk> = "p"."id"`, na ordem e no escopo da base.
    FirstChild(&'static str, Box<QueryOf<T>>),
}

/// Associação que o [`QueryOf::join_load`] traz no mesmo `SELECT`: `belongs_to` (ADR 0107) ou
/// `has_one` (ADR 0115).
pub trait JoinLoad<R: Record>: Copy + fmt::Debug + sealed::Sealed {
    /// O Record do outro lado.
    type Target: Record;
    /// O que vem em `With<R, _>`: `T`, ou `Option<T>` com a chave opcional e no `has_one`.
    type Loaded;

    #[doc(hidden)]
    fn __on(&self) -> JoinOn<Self::Target>;

    #[doc(hidden)]
    fn __resolve(&self, record: &R, found: Option<Self::Target>) -> Result<Self::Loaded, DbError>;
}

impl<R: Record, T: Record, F: References<T>> JoinLoad<R> for BelongsTo<R, T, F> {
    type Target = T;
    type Loaded = F::Loaded;

    fn __on(&self) -> JoinOn<T> {
        JoinOn::Key(self.fk)
    }

    fn __resolve(&self, record: &R, found: Option<T>) -> Result<F::Loaded, DbError> {
        F::resolve(record.__key(self.fk), found)
    }
}

impl<R: Record, T: Record> JoinLoad<R> for HasOne<R, T> {
    type Target = T;
    type Loaded = Option<T>;

    fn __on(&self) -> JoinOn<T> {
        JoinOn::FirstChild(self.fk, Box::new(base(self.refine)))
    }

    fn __resolve(&self, _record: &R, found: Option<T>) -> Result<Option<T>, DbError> {
        Ok(found)
    }
}

/// Consulta que carrega um `belongs_to` ou um `has_one` no mesmo `SELECT`, com `LEFT JOIN`
/// (ADRs 0107 e 0115), criada por [`QueryOf::join_load`]. Termina em `all`, `first` ou
/// `paginate`, como [`WithQuery`].
pub struct JoinQuery<R, A> {
    query: QueryOf<R>,
    association: A,
}

impl<R, A: Copy> Clone for JoinQuery<R, A> {
    fn clone(&self) -> Self {
        Self { query: self.query.clone(), association: self.association }
    }
}

impl<R: Record, A: fmt::Debug> fmt::Debug for JoinQuery<R, A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JoinQuery({:?}, {:?})", self.query, self.association)
    }
}

impl<R: Record> QueryOf<R> {
    /// Carrega um `belongs_to` ou um `has_one` na mesma consulta, com `LEFT JOIN`, em vez de
    /// uma consulta a mais como o [`QueryOf::with`] (ADRs 0107 e 0115):
    /// `Post::query().join_load(posts::author)`, `Author::query().join_load(authors::profile)`.
    /// Devolve o mesmo `With<R, _>` do `with`: `T` ou `Option<T>` no `belongs_to`, conforme a
    /// chave, e `Option<T>` no `has_one`, com a primeira linha na ordem e no escopo da associação.
    ///
    /// Vale a pena quando cada Record aponta para um alvo diferente; com muitos Records
    /// apontando para poucos alvos, o `with` traz cada alvo uma vez só.
    pub fn join_load<A: JoinLoad<R>>(self, association: A) -> JoinQuery<R, A> {
        JoinQuery { query: self, association }
    }
}

impl<R: Record, A: JoinLoad<R>> JoinQuery<R, A> {
    async fn run(
        &self,
        conn: Conn<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<With<R, A::Loaded>>, DbError> {
        let target = A::Target::TABLE;
        let rows = self.query.fetch_joined::<A::Target>(conn, &self.association.__on(), limit, offset).await?;
        rows.into_iter()
            .map(|mut row| {
                let record = R::__decode(&row)?;
                let missing = row
                    .is_null("j.id")
                    .map_err(|e| DbError::driver(format!("leitura de `{target}` no `join_load`"), e))?;
                row.1 = Some("j.");
                let found = if missing { None } else { Some(A::Target::__decode(&row)?) };
                let loaded = self.association.__resolve(&record, found)?;
                Ok(With { record, loaded })
            })
            .collect()
    }

    /// Os Records, na ordem pedida, com o alvo da associação.
    ///
    /// # Errors
    ///
    /// `RORS-DB-012` (`404`) se um `belongs_to` obrigatório apontar para uma linha que não
    /// existe; os mesmos de [`QueryOf::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<With<R, A::Loaded>>, DbError> {
        let (limit, offset) = self.query.limits();
        self.run(exec.conn(), limit, offset).await
    }

    /// O primeiro Record, com o alvo da associação, ou `None`.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinQuery::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<With<R, A::Loaded>>, DbError> {
        let (_, offset) = self.query.limits();
        Ok(self.run(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página com o alvo da associação e o total, como em [`QueryOf::paginate`].
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinQuery::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<With<R, A::Loaded>>, DbError> {
        let page = page.max(1);
        let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
        let mut conn = exec.conn();
        let total = u64::try_from(self.query.count_rows(conn.reborrow()).await?).unwrap_or(0);
        let offset = u64::from(page - 1) * u64::from(per_page);
        let items = self.run(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }
}

impl<R: Record, A: JoinLoad<R>> JoinQuery<R, A> {
    /// Carrega também associações de [`QueryOf::with`] para os Records da consulta com join:
    /// `Author::query().join_load(authors::latest_post).with(authors::posts)`. Cada `with` é
    /// uma consulta a mais, depois da do join; `loaded()` devolve `(alvo do join, carregado)`.
    pub fn with<L: Load<R>>(self, associations: L) -> JoinWithQuery<R, A, L> {
        JoinWithQuery { join: self, associations }
    }
}

/// Consulta com um `join_load` e associações de `with`, criada por [`JoinQuery::with`]
/// (ADR 0116). Termina em `all`, `first` ou `paginate`.
pub struct JoinWithQuery<R, A, L> {
    join: JoinQuery<R, A>,
    associations: L,
}

impl<R, A: Copy, L: Clone> Clone for JoinWithQuery<R, A, L> {
    fn clone(&self) -> Self {
        Self { join: self.join.clone(), associations: self.associations.clone() }
    }
}

impl<R: Record, A: fmt::Debug, L> fmt::Debug for JoinWithQuery<R, A, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JoinWithQuery({:?}, {})", self.join, std::any::type_name::<L>())
    }
}

impl<R: Record, A: JoinLoad<R>, L: Load<R>> JoinWithQuery<R, A, L> {
    async fn run(
        &self,
        mut conn: Conn<'_>,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<With<R, (A::Loaded, L::Output)>>, DbError> {
        let rows = self.join.run(conn.reborrow(), limit, offset).await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let (records, joined): (Vec<R>, Vec<A::Loaded>) = rows.into_iter().map(With::into_parts).unzip();
        let loaded = self.associations.load(&records, conn).await?;
        Ok(records
            .into_iter()
            .zip(joined.into_iter().zip(loaded))
            .map(|(record, loaded)| With { record, loaded })
            .collect())
    }

    /// Os Records, na ordem pedida, com o alvo do join e as associações.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinQuery::all`] e de [`WithQuery::all`].
    pub async fn all<'e>(self, exec: impl Executor<'e>) -> Result<Vec<With<R, (A::Loaded, L::Output)>>, DbError> {
        let (limit, offset) = self.join.query.limits();
        self.run(exec.conn(), limit, offset).await
    }

    /// O primeiro Record, com o alvo do join e as associações, ou `None`.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinWithQuery::all`].
    pub async fn first<'e>(self, exec: impl Executor<'e>) -> Result<Option<With<R, (A::Loaded, L::Output)>>, DbError> {
        let (_, offset) = self.join.query.limits();
        Ok(self.run(exec.conn(), Some(1), offset).await?.into_iter().next())
    }

    /// Uma página com o alvo do join, as associações e o total, como em [`QueryOf::paginate`].
    ///
    /// # Errors
    ///
    /// Os mesmos de [`JoinWithQuery::all`].
    pub async fn paginate<'e>(
        self,
        page: u32,
        per_page: u32,
        exec: impl Executor<'e>,
    ) -> Result<Paginated<With<R, (A::Loaded, L::Output)>>, DbError> {
        let page = page.max(1);
        let per_page = per_page.clamp(1, MAX_PAGE_SIZE);
        let mut conn = exec.conn();
        let total = u64::try_from(self.join.query.count_rows(conn.reborrow()).await?).unwrap_or(0);
        let offset = u64::from(page - 1) * u64::from(per_page);
        let items = self.run(conn, Some(per_page), Some(offset)).await?;
        Ok(Paginated::new(items, page, per_page, total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Target;

    impl Record for Target {
        const TABLE: &'static str = "targets";
        const COLUMNS: &'static [&'static str] = &["id"];
        const TIMESTAMPS: bool = false;

        fn id(&self) -> Id<Self> {
            Id::new(1)
        }

        fn __decode(_: &crate::record::Row) -> Result<Self, DbError> {
            Ok(Target)
        }

        fn __key(&self, _: &str) -> Option<i64> {
            None
        }
    }

    #[test]
    fn a_required_key_without_its_row_is_a_404_and_an_empty_optional_key_is_none() {
        let missing = <Id<Target> as References<Target>>::resolve(Some(7), None);
        assert!(matches!(missing, Err(DbError::NotFound { table: "targets", id: Some(7), .. })));
        assert!(<Id<Target> as References<Target>>::resolve(Some(7), Some(Target)).is_ok());
        let optional = |key, found| <Option<Id<Target>> as References<Target>>::resolve(key, found);
        assert!(matches!(optional(None, None), Ok(None)));
        assert!(matches!(optional(Some(7), Some(Target)), Ok(Some(Target))));
        assert!(matches!(optional(Some(7), None), Err(DbError::NotFound { id: Some(7), .. })));
    }

    #[test]
    fn keys_are_sorted_without_repetition() {
        assert_eq!(distinct([3, 1, 3, 2, 1].into_iter()), [1, 2, 3]);
        assert!(distinct(std::iter::empty()).is_empty());
    }
}
