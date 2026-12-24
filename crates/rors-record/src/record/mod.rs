//! Nível 1 do `rors-record`: Records e changesets (M2.2, ADR 0004).
//!
//! `#[derive(Record)]` liga um struct a uma tabela e gera `find`, `all`, `page`, `count`,
//! `create`, `update` e `delete`. `#[derive(Changeset)]` descreve os dados aceitos para
//! criar ou alterar um Record, com validações e normalização (`prepare`), no lugar de
//! callbacks.
//!
//! ```ignore
//! use rors::prelude::*;
//!
//! #[derive(Record, Debug, Serialize)]
//! #[record(table = "products", timestamps)]
//! pub struct Product {
//!     pub id: ProductId,
//!     pub name: String,
//!     pub price_cents: i64,
//!     pub created_at: Timestamp,
//!     pub updated_at: Timestamp,
//! }
//!
//! #[derive(Changeset, Deserialize)]
//! #[changeset(for = Product)]
//! #[serde(deny_unknown_fields)]
//! pub struct ProductForm {
//!     #[validate(not_blank, length(max = 120))]
//!     pub name: String,
//!     #[validate(range(min = 0))]
//!     pub price_cents: i64,
//! }
//!
//! let p = Product::create(form, &ctx.db()).await?;   // 422 se inválido
//! let p = Product::find(id, &ctx.db()).await?;       // 404 se não existe
//! ```

mod assoc;
pub mod audit;
mod datetime;
mod exec;
mod id;
mod join;
pub(crate) mod nested;
mod query;
mod raw;
pub(crate) mod select;
pub(crate) mod sql;
pub mod tenant;
mod upsert;
mod uuid_type;
pub mod validate;
mod value;

use rors_core::{ErrorClass, FieldErrors};

pub use assoc::{
    BelongsTo, BelongsToPoly, Filtered, HasMany, HasManyThrough, HasOne, JoinLoad, JoinQuery, JoinWithQuery, LimitPer,
    Load, ManyToMany, Nest, PolyTarget, References, Then, With, WithQuery, preload,
};
pub use datetime::{Date, ParseError, Timestamp};
pub use exec::{Conn, Executor};
pub use id::Id;
pub use join::{
    Join2Column, Join2Filter, Join2Order, Join2Projection, JoinColumn, JoinFilter, JoinGroup, JoinHaving, JoinItem,
    JoinOrder, JoinProjection, JoinSelectOrder, JoinVia, Joined, Joined2, Joined2Select, JoinedSelect, OnBase,
    OnJoined, OnSecond,
};
pub use nested::WritesNested;
#[doc(hidden)]
pub use nested::{NestedParts, WriteNested, nested_rows};
pub use query::{
    Assign, Batches, CursorKey, CursorPage, Expr, Numeric, Operand, Order, Ordered, Paginated, QueryOf, QueryOrder,
    Sort, TypedColumn,
};
#[doc(hidden)]
pub use raw::{BindTo, bind, param, types};
pub use raw::{FromRow, Sql, ToParam};
pub use select::{
    Aggregate, AggregateOrder, Having, Item, Over, Projection, Ranking, SelectOrder, Selected, Window, avg, count,
    count_distinct, count_star, dense_rank, max, min, order_by, partition_by, rank, row_number, sum,
};
pub use upsert::{Columns, Upsert};
pub use uuid_type::Uuid;
pub use value::{DbEnum, FieldType, Json, Param, Row, enum_field};

use crate::error::DbError;

/// Maior tamanho de página aceito por `page`; pedidos maiores são limitados a ele.
pub const MAX_PAGE_SIZE: u32 = 1000;

/// Struct ligado a uma tabela. Implementado por `#[derive(Record)]`.
///
/// Implemente só com o derive: itens novos (colunas tipadas, chave UUID) podem ser
/// acrescentados em versões menores, e implementações manuais deixariam de compilar.
pub trait Record: Sized + Send + Sync + 'static {
    /// Nome da tabela.
    const TABLE: &'static str;
    #[doc(hidden)]
    const COLUMNS: &'static [&'static str];
    #[doc(hidden)]
    const TIMESTAMPS: bool;
    /// `#[record(soft_delete)]`: a coluna `deleted_at` marca as linhas apagadas, e as consultas
    /// as escondem (ADR 0148).
    #[doc(hidden)]
    const SOFT_DELETE: bool = false;
    /// `#[record(audited)]`: `create`, `update`, `delete`, `hard_delete` e `restore` gravam
    /// uma linha em `rors_audits` na mesma transação (ADR 0348).
    #[doc(hidden)]
    const AUDITED: bool = false;
    /// `#[record(dual_write(campo = "coluna"))]`: pares `(campo, coluna nova)`; toda escrita do
    /// campo grava o mesmo valor na coluna nova, na fase "expand" de um expand/contract (ADR 0350).
    #[doc(hidden)]
    const DUAL_WRITES: &'static [(&'static str, &'static str)] = &[];
    /// `#[record(tenant = "account_id")]`: a coluna do tenant; toda consulta e escrita vale só
    /// para o tenant do escopo de `tenant::with_tenant` (ADR 0387).
    #[doc(hidden)]
    const TENANT: Option<&'static str> = None;

    /// A chave primária.
    fn id(&self) -> Id<Self>;

    #[doc(hidden)]
    fn __decode(row: &Row) -> Result<Self, DbError>;

    /// Valor da chave (`Id<T>` ou `Option<Id<T>>`) na coluna `column`, para o carregamento
    /// antecipado de associações; `None` se a coluna for nula ou não for chave.
    #[doc(hidden)]
    fn __key(&self, column: &str) -> Option<i64>;
}

/// Dados aceitos para criar ou alterar um Record. Implementado por `#[derive(Changeset)]`.
///
/// Só os campos do changeset são gravados: é uma lista branca, sem *mass assignment*.
/// Implemente só com o derive (os itens ocultos podem mudar em versões menores).
pub trait Changeset: Sized + Send {
    /// O Record alterado por este changeset.
    type Record: Record;

    /// Executa as validações declaradas em `#[validate(...)]`, sem acessar o banco e sem
    /// chamar `prepare`.
    ///
    /// # Errors
    ///
    /// `DbError::Validation` (`RORS-VAL-001`, `422`) com os erros por campo.
    fn validate(&self) -> Result<(), DbError>;

    /// Pares `(coluna, campo)`: erros da coluna aparecem no campo (`#[changeset(errors_on = "...")]`).
    #[doc(hidden)]
    const __ERRORS_ON: &'static [(&'static str, &'static str)] = &[];

    /// Colunas gravadas pelo changeset (os campos sem `skip`).
    #[doc(hidden)]
    const __FIELDS: &'static [&'static str] = &[];

    #[doc(hidden)]
    fn __prepare(&mut self) {}

    #[doc(hidden)]
    fn __into_params(self) -> Vec<(&'static str, Param)>;

    /// As colunas e os campos de dentro de um changeset que os grava (`WritesNested`), para
    /// que um changeset de dentro grave também os dele (ADR 0273); `Err(self)` nos demais.
    #[doc(hidden)]
    fn __into_nested_parts(self) -> Result<nested::NestedParts, Self> {
        Err(self)
    }
}

/// Operações chamadas pelos métodos que o `#[derive(Record)]` gera.
#[doc(hidden)]
pub mod ops {
    use super::tenant::{self, TenantScope};
    use super::*;

    fn decode_one<R: Record>(row: Option<Row>, id: i64) -> Result<R, DbError> {
        match row {
            Some(row) => R::__decode(&row),
            None => Err(not_found::<R>(Some(id))),
        }
    }

    pub use super::assoc::{
        Refine, belongs_to, belongs_to_poly, child, children, has_many, has_many_through, has_one, linked,
        many_to_many, parent, poly_unknown, through,
    };
    pub use super::query::{column, find_by, query};
    pub use super::upsert::upsert;

    /// Acrescenta a coluna nova de cada `dual_write` cujo campo a escrita grava (ADR 0350).
    pub(crate) fn dual_params<R: Record>(params: &mut Vec<(&'static str, Param)>) {
        for (source, target) in R::DUAL_WRITES {
            if params.iter().any(|(c, _)| c == target) {
                continue;
            }
            if let Some(value) = params.iter().find(|(c, _)| c == source).map(|(_, v)| v.clone()) {
                params.push((target, value));
            }
        }
    }

    pub(crate) fn not_found<R: Record>(id: Option<i64>) -> DbError {
        DbError::NotFound {
            table: R::TABLE,
            id,
            class: ErrorClass::not_found("RORS-DB-012", "Registro não encontrado."),
        }
    }

    /// Se a linha `id` existe, com o soft delete (ADR 0281).
    pub async fn exists<'e, R: Record>(id: Id<R>, exec: impl Executor<'e>) -> Result<bool, DbError> {
        query::<R>().filter(by_id(id)).exists(exec).await
    }

    /// As associações de um Record já lido (ADR 0281).
    pub async fn preload_one<'e, R: Record, L: Load<R>>(
        record: R,
        associations: L,
        exec: impl Executor<'e>,
    ) -> Result<With<R, L::Output>, DbError> {
        let loaded = super::assoc::preload(vec![record], associations, exec).await?;
        // `preload` devolve um item por Record recebido; com um Record, há exatamente um.
        loaded.into_iter().next().ok_or_else(|| DbError::driver(format!("carga em `{}`", R::TABLE), "sem o Record"))
    }

    pub async fn find<'e, R: Record>(id: Id<R>, exec: impl Executor<'e>) -> Result<R, DbError> {
        // Soft delete e tenant (ADR 0387) passam pelo `WHERE` do `QueryOf`.
        if R::SOFT_DELETE || R::TENANT.is_some() {
            return query::<R>().filter(by_id(id)).first(exec).await?.ok_or_else(|| not_found::<R>(Some(id.get())));
        }
        let conn = exec.conn();
        let sql = sql::select_by_id(conn.dialect(), R::TABLE, R::COLUMNS);
        let row = conn
            .fetch_optional(sql, vec![Param::I64(id.get())])
            .await
            .map_err(|e| DbError::driver(format!("busca em `{}`", R::TABLE), e))?;
        decode_one(row, id.get())
    }

    pub async fn all<'e, R: Record>(exec: impl Executor<'e>) -> Result<Vec<R>, DbError> {
        // Soft delete e tenant (ADR 0387) passam pelo `WHERE` do `QueryOf`.
        if R::SOFT_DELETE || R::TENANT.is_some() {
            return query::<R>().all(exec).await;
        }
        fetch_list(exec, sql::select_all(R::TABLE, R::COLUMNS, None)).await
    }

    pub async fn page<'e, R: Record>(number: u32, size: u32, exec: impl Executor<'e>) -> Result<Vec<R>, DbError> {
        let size = size.clamp(1, MAX_PAGE_SIZE);
        let offset = u64::from(number.max(1) - 1) * u64::from(size);
        // Soft delete e tenant (ADR 0387) passam pelo `WHERE` do `QueryOf`.
        if R::SOFT_DELETE || R::TENANT.is_some() {
            return query::<R>().limit(size).offset(offset).all(exec).await;
        }
        fetch_list(exec, sql::select_all(R::TABLE, R::COLUMNS, Some((size, offset)))).await
    }

    async fn fetch_list<'e, R: Record>(exec: impl Executor<'e>, sql: String) -> Result<Vec<R>, DbError> {
        let rows = exec
            .conn()
            .fetch_all(sql, Vec::new())
            .await
            .map_err(|e| DbError::driver(format!("listagem de `{}`", R::TABLE), e))?;
        rows.iter().map(R::__decode).collect()
    }

    pub async fn count<'e, R: Record>(exec: impl Executor<'e>) -> Result<i64, DbError> {
        // Soft delete e tenant (ADR 0387) passam pelo `WHERE` do `QueryOf`.
        if R::SOFT_DELETE || R::TENANT.is_some() {
            return query::<R>().count(exec).await;
        }
        let row = exec
            .conn()
            .fetch_optional(sql::count(R::TABLE), Vec::new())
            .await
            .map_err(|e| DbError::driver(format!("contagem de `{}`", R::TABLE), e))?
            .ok_or_else(|| DbError::driver(format!("contagem de `{}`", R::TABLE), "o banco não devolveu linhas"))?;
        row.get(R::TABLE, "count")
    }

    pub async fn create<'e, C: Changeset>(mut changeset: C, exec: impl Executor<'e>) -> Result<C::Record, DbError> {
        changeset.__prepare();
        changeset.validate()?;
        let params = changeset.__into_params();
        if !C::Record::AUDITED {
            return insert_params::<C>(params, exec.conn()).await;
        }
        let columns: Vec<&'static str> = params.iter().map(|(c, _)| *c).collect();
        let mut scope = audit::Scoped::begin(exec.conn()).await?;
        let result = async {
            let record = insert_params::<C>(params, scope.conn()).await?;
            audit::write(scope.conn(), C::Record::TABLE, record.id().get(), audit::AuditAction::Create, &columns)
                .await?;
            Ok(record)
        }
        .await;
        scope.finish(result).await
    }

    /// O de fora e os changesets de dentro num passo só (ADR 0162).
    pub async fn create_nested<'e, C: super::nested::WritesNested>(
        changeset: C,
        exec: impl Executor<'e>,
    ) -> Result<C::Record, DbError> {
        super::nested::create_nested(changeset, exec).await
    }

    /// Inclui uma linha com as colunas de um changeset já preparado e validado.
    pub(crate) async fn insert_params<C: Changeset>(
        mut params: Vec<(&'static str, Param)>,
        conn: Conn<'_>,
    ) -> Result<C::Record, DbError> {
        dual_params::<C::Record>(&mut params);
        if let Some(column) = C::Record::TENANT {
            tenant::fill_insert(C::Record::TABLE, column, &mut params)?;
        }
        if C::Record::TIMESTAMPS {
            let now = now();
            for column in ["created_at", "updated_at"] {
                if !params.iter().any(|(c, _)| *c == column) {
                    params.push((column, Param::Timestamp(now)));
                }
            }
        }
        let (columns, values): (Vec<&str>, Vec<Param>) = params.into_iter().unzip();
        let table = C::Record::TABLE;
        let sql = sql::insert(conn.dialect(), table, &columns, C::Record::COLUMNS);
        let row = conn
            .fetch_optional(sql, values)
            .await
            .map_err(|e| write_error(Write::Insert, table, C::__FIELDS, C::__ERRORS_ON, e))?;
        let row =
            row.ok_or_else(|| DbError::driver(format!("inserção em `{table}`"), "o banco não devolveu a linha"))?;
        C::Record::__decode(&row)
    }

    /// Inclui todos os changesets num só comando por lote (ADR 0089): valida todos antes, e
    /// nada é gravado se algum for inválido. Com o pool, abre uma transação: tudo ou nada.
    pub async fn insert_all<'e, C: Changeset>(
        changesets: impl IntoIterator<Item = C>,
        exec: impl Executor<'e>,
    ) -> Result<Vec<C::Record>, DbError> {
        insert_many(changesets, exec, Prepare::Run).await
    }

    /// O `insert_all` de changesets que o `prepare` já normalizou (os de dentro, ADR 0162).
    pub(crate) async fn insert_prepared<'e, C: Changeset>(
        changesets: impl IntoIterator<Item = C>,
        exec: impl Executor<'e>,
    ) -> Result<Vec<C::Record>, DbError> {
        insert_many(changesets, exec, Prepare::Done).await
    }

    /// Se o `insert_many` chama o `prepare` de cada changeset.
    enum Prepare {
        Run,
        Done,
    }

    async fn insert_many<'e, C: Changeset>(
        changesets: impl IntoIterator<Item = C>,
        exec: impl Executor<'e>,
        prepare: Prepare,
    ) -> Result<Vec<C::Record>, DbError> {
        let now = now();
        let mut errors = FieldErrors::new();
        let mut rows: Vec<Vec<(&'static str, Param)>> = Vec::new();
        for (index, mut changeset) in changesets.into_iter().enumerate() {
            if matches!(prepare, Prepare::Run) {
                changeset.__prepare();
            }
            match changeset.validate() {
                Ok(()) => {}
                Err(DbError::Validation(class)) => {
                    for (field, messages) in class.fields {
                        errors.insert(format!("{index}.{field}"), messages);
                    }
                    continue;
                }
                Err(other) => return Err(other),
            }
            let mut params = changeset.__into_params();
            dual_params::<C::Record>(&mut params);
            if let Some(column) = C::Record::TENANT {
                tenant::fill_insert(C::Record::TABLE, column, &mut params)?;
            }
            if C::Record::TIMESTAMPS {
                for column in ["created_at", "updated_at"] {
                    if !params.iter().any(|(c, _)| *c == column) {
                        params.push((column, Param::Timestamp(now)));
                    }
                }
            }
            rows.push(params);
        }
        if !errors.is_empty() {
            return Err(validate::validation_error(errors));
        }
        let Some(first) = rows.first() else { return Ok(Vec::new()) };
        let columns: Vec<&'static str> = first.iter().map(|(c, _)| *c).collect();
        if columns.is_empty() {
            return Err(DbError::driver(
                format!("inclusão em massa em `{}`", C::Record::TABLE),
                "o changeset não grava nenhuma coluna",
            ));
        }
        match exec.conn() {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => {
                let mut tx = pool.begin().await.map_err(|e| DbError::driver("início da transação", e))?;
                let result = async {
                    let out = insert_chunks::<C>(Conn::Sqlite(&mut tx), &columns, rows).await?;
                    audit_created::<C>(Conn::Sqlite(&mut tx), &out, &columns).await?;
                    Ok(out)
                }
                .await;
                audit::finish_tx(tx, result).await
            }
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => {
                let mut tx = pool.begin().await.map_err(|e| DbError::driver("início da transação", e))?;
                let result = async {
                    let out = insert_chunks::<C>(Conn::Postgres(&mut tx), &columns, rows).await?;
                    audit_created::<C>(Conn::Postgres(&mut tx), &out, &columns).await?;
                    Ok(out)
                }
                .await;
                audit::finish_tx(tx, result).await
            }
            mut conn => {
                let out = insert_chunks::<C>(conn.reborrow(), &columns, rows).await?;
                audit_created::<C>(conn, &out, &columns).await?;
                Ok(out)
            }
        }
    }

    /// Com `#[record(audited)]`, uma linha `create` da auditoria por Record incluído (ADR 0349).
    async fn audit_created<C: Changeset>(
        conn: Conn<'_>,
        records: &[C::Record],
        columns: &[&'static str],
    ) -> Result<(), DbError> {
        if !C::Record::AUDITED {
            return Ok(());
        }
        let ids: Vec<i64> = records.iter().map(|r| r.id().get()).collect();
        // A trilha lista os campos do Record, não as colunas novas de `dual_write` (ADR 0350).
        let fields: Vec<&str> =
            columns.iter().copied().filter(|c| !C::Record::DUAL_WRITES.iter().any(|(_, t)| t == c)).collect();
        audit::write_many(conn, C::Record::TABLE, &ids, audit::AuditAction::Create, &fields).await
    }

    async fn insert_chunks<C: Changeset>(
        mut conn: Conn<'_>,
        columns: &[&'static str],
        rows: Vec<Vec<(&'static str, Param)>>,
    ) -> Result<Vec<C::Record>, DbError> {
        let table = C::Record::TABLE;
        let per_chunk = (query::max_params(conn.dialect()) / columns.len()).clamp(1, 1000);
        let mut out = Vec::with_capacity(rows.len());
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            let chunk: Vec<Vec<(&'static str, Param)>> = rows.by_ref().take(per_chunk).collect();
            let sql = sql::insert_rows(conn.dialect(), table, columns, chunk.len(), C::Record::COLUMNS);
            let values: Vec<Param> = chunk.into_iter().flatten().map(|(_, value)| value).collect();
            let fetched = conn
                .reborrow()
                .fetch_all(sql, values)
                .await
                .map_err(|e| write_error(Write::Insert, table, C::__FIELDS, C::__ERRORS_ON, e))?;
            let mut records = fetched.iter().map(C::Record::__decode).collect::<Result<Vec<_>, _>>()?;
            // O `RETURNING` não garante a ordem: os `id` crescem na ordem da inclusão.
            records.sort_by_key(|r| r.id().get());
            out.extend(records);
        }
        Ok(out)
    }

    pub async fn update<'e, C: Changeset>(
        id: Id<C::Record>,
        mut changeset: C,
        exec: impl Executor<'e>,
    ) -> Result<C::Record, DbError> {
        changeset.__prepare();
        changeset.validate()?;
        let params = changeset.__into_params();
        if !C::Record::AUDITED || params.is_empty() {
            return update_params::<C>(id, params, exec.conn()).await;
        }
        let columns: Vec<&'static str> = params.iter().map(|(c, _)| *c).collect();
        let mut scope = audit::Scoped::begin(exec.conn()).await?;
        let result = async {
            let record = update_params::<C>(id, params, scope.conn()).await?;
            audit::write(scope.conn(), C::Record::TABLE, id.get(), audit::AuditAction::Update, &columns).await?;
            Ok(record)
        }
        .await;
        scope.finish(result).await
    }

    /// O de fora e os changesets de dentro, que trocam os que a linha tinha (ADR 0210).
    pub async fn update_nested<'e, C: super::nested::WritesNested>(
        id: Id<C::Record>,
        changeset: C,
        exec: impl Executor<'e>,
    ) -> Result<C::Record, DbError> {
        super::nested::update_nested(id, changeset, exec).await
    }

    /// Altera a linha `id` com as colunas de um changeset já preparado e validado.
    pub(crate) async fn update_params<C: Changeset>(
        id: Id<C::Record>,
        mut params: Vec<(&'static str, Param)>,
        conn: Conn<'_>,
    ) -> Result<C::Record, DbError> {
        dual_params::<C::Record>(&mut params);
        let scope = match C::Record::TENANT {
            Some(column) => Some((column, tenant::check_update(C::Record::TABLE, column, &params)?)),
            None => None,
        };
        if C::Record::TIMESTAMPS && !params.iter().any(|(c, _)| *c == "updated_at") {
            params.push(("updated_at", Param::Timestamp(now())));
        }
        if params.is_empty() {
            return find(id, conn).await;
        }
        let (columns, mut values): (Vec<&str>, Vec<Param>) = params.into_iter().unzip();
        values.push(Param::I64(id.get()));
        let table = C::Record::TABLE;
        let mut sql = sql::update(conn.dialect(), table, &columns, C::Record::COLUMNS);
        // Só a linha do tenant do escopo (ADR 0387): a de outro tenant é `404`, como a que não existe.
        if let Some((column, TenantScope::One(tenant))) = scope {
            values.push(Param::I64(tenant));
            sql = sql::and_tenant(conn.dialect(), &sql, column, values.len());
        }
        let row = conn
            .fetch_optional(sql, values)
            .await
            .map_err(|e| write_error(Write::Update, table, C::__FIELDS, C::__ERRORS_ON, e))?;
        decode_one(row, id.get())
    }

    /// `id = <id>`, para as operações por chave de um Record com soft delete.
    fn by_id<R: Record>(id: Id<R>) -> Expr<R> {
        super::query::column::<R, i64>("id").eq(id.get())
    }

    pub async fn delete<'e, R: Record>(id: Id<R>, exec: impl Executor<'e>) -> Result<(), DbError> {
        let mut scope = audited_scope::<R>(exec.conn()).await?;
        let result = async {
            if R::SOFT_DELETE {
                let affected = query::<R>().filter(by_id(id)).mark_deleted(scope.conn()).await?;
                if affected == 0 {
                    return Err(not_found::<R>(Some(id.get())));
                }
            } else {
                remove(id, scope.conn()).await?;
            }
            write_audit::<R>(&mut scope, id, audit::AuditAction::Delete).await
        }
        .await;
        scope.finish(result).await
    }

    /// Apaga a linha de vez, mesmo com soft delete (ADR 0148).
    pub async fn hard_delete<'e, R: Record>(id: Id<R>, exec: impl Executor<'e>) -> Result<(), DbError> {
        let mut scope = audited_scope::<R>(exec.conn()).await?;
        let result = async {
            remove(id, scope.conn()).await?;
            write_audit::<R>(&mut scope, id, audit::AuditAction::HardDelete).await
        }
        .await;
        scope.finish(result).await
    }

    async fn remove<R: Record>(id: Id<R>, conn: Conn<'_>) -> Result<(), DbError> {
        let (sql, values) = by_id_in_tenant::<R>(conn.dialect(), sql::delete(conn.dialect(), R::TABLE), id)?;
        let affected =
            conn.execute(sql, values).await.map_err(|e| write_error(Write::Delete, R::TABLE, &[], &[], e))?;
        if affected == 0 { Err(not_found::<R>(Some(id.get()))) } else { Ok(()) }
    }

    /// O comando por `id` e os parâmetros dele; num Record com tenant, também o tenant do escopo
    /// (`RORS-DB-044` sem escopo, ADR 0387).
    fn by_id_in_tenant<R: Record>(
        dialect: crate::db::Dialect,
        statement: String,
        id: Id<R>,
    ) -> Result<(String, Vec<Param>), DbError> {
        let mut values = vec![Param::I64(id.get())];
        let Some(column) = R::TENANT else { return Ok((statement, values)) };
        match tenant::require(R::TABLE, column)? {
            TenantScope::One(tenant) => {
                values.push(Param::I64(tenant));
                Ok((sql::and_tenant(dialect, &statement, column, values.len()), values))
            }
            TenantScope::All | TenantScope::Missing => Ok((statement, values)),
        }
    }

    /// Desfaz o soft delete da linha e a devolve (ADR 0148).
    pub async fn restore<'e, R: Record>(id: Id<R>, exec: impl Executor<'e>) -> Result<R, DbError> {
        let mut scope = audited_scope::<R>(exec.conn()).await?;
        let result = async {
            let conn = scope.conn();
            let (sql, values) =
                by_id_in_tenant::<R>(conn.dialect(), sql::restore(conn.dialect(), R::TABLE, R::COLUMNS), id)?;
            let row = conn
                .fetch_optional(sql, values)
                .await
                .map_err(|e| write_error(Write::Update, R::TABLE, &[], &[], e))?;
            let record = decode_one(row, id.get())?;
            write_audit::<R>(&mut scope, id, audit::AuditAction::Restore).await?;
            Ok(record)
        }
        .await;
        scope.finish(result).await
    }

    /// Sem `#[record(audited)]`, a própria conexão; com, a transação da auditoria.
    async fn audited_scope<R: Record>(conn: Conn<'_>) -> Result<audit::Scoped<'_>, DbError> {
        if R::AUDITED { audit::Scoped::begin(conn).await } else { Ok(audit::Scoped::Borrowed(conn)) }
    }

    /// Grava a linha da auditoria (com `#[record(audited)]`); quem chama confirma a transação.
    async fn write_audit<R: Record>(
        scope: &mut audit::Scoped<'_>,
        id: Id<R>,
        action: audit::AuditAction,
    ) -> Result<(), DbError> {
        if R::AUDITED {
            audit::write(scope.conn(), R::TABLE, id.get(), action, &[]).await?;
        }
        Ok(())
    }

    fn now() -> Timestamp {
        Timestamp::now()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    Insert,
    Update,
    Delete,
}

impl Write {
    fn label(self) -> &'static str {
        match self {
            Self::Insert => "inserção",
            Self::Update => "atualização",
            Self::Delete => "exclusão",
        }
    }
}

/// Erro de escrita: violação de unicidade vira erro de validação no campo; o resto é
/// `RORS-DB-003`.
///
/// Só colunas que o changeset grava (ou redireciona com `errors_on`) viram erro de campo:
/// as demais (ex.: `tenant_id` numa unicidade composta) dariam ao cliente nomes do schema que
/// ele não enviou, então o erro vira `409` genérico (`RORS-DB-013`/`RORS-DB-014`).
fn write_error(
    write: Write,
    table: &'static str,
    fields: &[&'static str],
    errors_on: &[(&'static str, &'static str)],
    err: sqlx::Error,
) -> DbError {
    let sqlx::Error::Database(db_err) = &err else {
        return DbError::driver(format!("{} em `{table}`", write.label()), err);
    };
    if db_err.is_unique_violation() {
        return field_errors(unique_columns(db_err.as_ref()), fields, errors_on, "já está em uso").unwrap_or_else(
            || DbError::Conflict {
                table,
                class: ErrorClass::conflict("RORS-DB-013", "O registro conflita com outro já existente."),
            },
        );
    }
    // O SQLite reporta a exclusão bloqueada com outro código (1811), só pela mensagem.
    if db_err.is_foreign_key_violation() || db_err.message().contains("FOREIGN KEY constraint failed") {
        // Excluir um registro ainda referenciado nunca é erro de campo.
        let columns = if write == Write::Delete { Vec::new() } else { fk_columns(table, db_err.as_ref()) };
        return field_errors(columns, fields, errors_on, "não existe").unwrap_or_else(|| DbError::Conflict {
            table,
            class: ErrorClass::conflict("RORS-DB-014", "O registro referencia ou é referenciado por outro registro."),
        });
    }
    DbError::driver(format!("{} em `{table}`", write.label()), err)
}

/// Erro `422` com `message` em cada campo, ou `None` se alguma coluna não for de um campo do
/// changeset (ou se nenhuma for conhecida).
fn field_errors(
    columns: Vec<String>,
    fields: &[&'static str],
    errors_on: &[(&'static str, &'static str)],
    message: &str,
) -> Option<DbError> {
    if columns.is_empty() {
        return None;
    }
    let mut errors = FieldErrors::new();
    for column in &columns {
        let field = match errors_on.iter().find(|(c, _)| c == column) {
            Some((_, field)) => *field,
            None => *fields.iter().find(|f| *f == column)?,
        };
        validate::push(&mut errors, field, message);
    }
    Some(validate::validation_error(errors))
}

/// Colunas da chave estrangeira violada ao inserir ou alterar. Só o PostgreSQL as informa; a
/// violação é desta tabela quando `table()` é ela (ao excluir, seria a tabela que referencia).
/// Não depende do idioma do servidor (lê só `(colunas)=(`).
#[cfg_attr(not(feature = "postgres"), expect(unused_variables, reason = "a coluna só é conhecida no PostgreSQL"))]
fn fk_columns(table: &str, err: &dyn sqlx::error::DatabaseError) -> Vec<String> {
    #[cfg(feature = "postgres")]
    if let Some(pg) = err.try_downcast_ref::<sqlx::postgres::PgDatabaseError>()
        && pg.table() == Some(table)
    {
        return pg.detail().map(pg_key_columns).unwrap_or_default();
    }
    Vec::new()
}

/// Colunas da restrição de unicidade violada, lidas da mensagem do banco (só o nome das
/// colunas; o valor duplicado nunca é usado).
fn unique_columns(err: &dyn sqlx::error::DatabaseError) -> Vec<String> {
    #[cfg(feature = "postgres")]
    if let Some(pg) = err.try_downcast_ref::<sqlx::postgres::PgDatabaseError>() {
        return pg.detail().map(pg_key_columns).unwrap_or_default();
    }
    sqlite_unique_columns(err.message())
}

/// PostgreSQL: `Key (email)=(ana@exemplo.com) already exists.` → `["email"]`. Lê o que está
/// entre o primeiro `(` e `)=(`, então funciona com o servidor em outro idioma
/// (`Chave (email)=(...) já existe.`).
#[cfg_attr(
    all(not(feature = "postgres"), not(test)),
    expect(dead_code, reason = "só o PostgreSQL informa as colunas assim")
)]
fn pg_key_columns(detail: &str) -> Vec<String> {
    let columns = detail
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(")=("))
        .map(|(cols, _)| cols.split(',').map(|c| c.trim().trim_matches('"').to_owned()).collect())
        .unwrap_or_default();
    only_plain_columns(columns)
}

/// SQLite: `UNIQUE constraint failed: products.slug, products.name` → `["slug", "name"]`.
fn sqlite_unique_columns(message: &str) -> Vec<String> {
    let columns = message
        .split_once("UNIQUE constraint failed: ")
        .map(|(_, cols)| {
            cols.split(',').filter_map(|c| c.trim().rsplit_once('.').map(|(_, col)| col.to_owned())).collect()
        })
        .unwrap_or_default();
    only_plain_columns(columns)
}

/// Índices de expressão (`lower(email)`) não apontam para um campo: nesse caso, nenhuma
/// coluna (o erro vira `409`).
fn only_plain_columns(columns: Vec<String>) -> Vec<String> {
    let plain = |c: &String| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if columns.iter().all(plain) { columns } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_violations_name_their_columns_but_never_the_values() {
        assert_eq!(pg_key_columns("Key (email)=(ana@exemplo.com) already exists."), ["email"]);
        assert_eq!(pg_key_columns("Key (author_id, title)=(1, Olá) already exists."), ["author_id", "title"]);
        assert!(pg_key_columns("Key (lower(email::text))=(ana) already exists.").is_empty());
        assert!(pg_key_columns("algo inesperado").is_empty());
        assert_eq!(pg_key_columns("Chave (email)=(ana@exemplo.com) já existe."), ["email"]);
        assert_eq!(pg_key_columns("Key (category_id)=(9) is not present in table \"categories\"."), ["category_id"]);
        assert_eq!(
            sqlite_unique_columns("UNIQUE constraint failed: posts.author_id, posts.title"),
            ["author_id", "title"]
        );
        assert!(sqlite_unique_columns("UNIQUE constraint failed: index 'idx_lower_email'").is_empty());
    }
}
