//! Camada de dados do Rust on Rails: conexão (`Db`), transações (`Tx`) e migrations.
//!
//! Este é o incremento M2.1 descrito na ADR 0003. O banco vem da seção `[database]` da
//! configuração e chega às actions por `ctx.db()`:
//!
//! ```ignore
//! use rors::prelude::*;
//!
//! #[action(GET "/health/db")]
//! pub async fn db_health(ctx: Ctx) -> Result<&'static str> {
//!     ctx.db().ping().await?;
//!     Ok("ok")
//! }
//! ```
//!
//! Migrations são funções registradas com `#[migration]`:
//!
//! ```ignore
//! #[migration("20261205120000_create_products")]
//! fn create_products(m: &mut Migration) {
//!     m.create_table("products", |t| {
//!         t.string("name");
//!         t.timestamps();
//!     });
//! }
//! ```

#[cfg(not(any(feature = "sqlite", feature = "postgres")))]
compile_error!("rors-record precisa de ao menos um dialeto: ative a feature `sqlite` ou `postgres`");

mod contract;
mod db;
mod error;
mod lifecycle;
pub mod migration;
mod plan;
pub mod policy;
mod read_query;
mod record;
mod registry;
pub mod schema;

use std::sync::Arc;

use rors_core::admin::{AdminFuture, DatabaseAdmin, MigrationInfo};
use rors_core::{Config, Ctx, Services};

pub use db::{Db, Dialect, Isolation, Tx};
pub use error::DbError;
pub use migration::{
    Column, ColumnType, DATA_MIGRATIONS, DataMigrationDef, DataMigrationInfo, DataMigrator, DataStep, DefaultValue,
    Lint, MIGRATIONS, Migration, MigrationDef, Migrator, OnDelete, StepFuture, TableBuilder,
};
pub use record::audit::{self, AUDITS_TABLE, create_audits_table};
pub use record::tenant;
pub use record::{
    Aggregate, AggregateOrder, Assign, Batches, BelongsTo, BelongsToPoly, Changeset, Columns, CursorKey, CursorPage,
    Date, DbEnum, Executor, Expr, FieldType, Filtered, FromRow, HasMany, HasManyThrough, HasOne, Having, Id, Item,
    Join2Column, Join2Filter, Join2Order, Join2Projection, JoinColumn, JoinFilter, JoinGroup, JoinHaving, JoinItem,
    JoinLoad, JoinOrder, JoinProjection, JoinQuery, JoinSelectOrder, JoinVia, JoinWithQuery, Joined, Joined2,
    Joined2Select, JoinedSelect, Json, LimitPer, Load, MAX_PAGE_SIZE, ManyToMany, Nest, Numeric, OnBase, OnJoined,
    OnSecond, Operand, Order, Ordered, Over, Paginated, ParseError, PolyTarget, Projection, QueryOf, QueryOrder,
    Ranking, Record, References, SelectOrder, Selected, Sort, Sql, Then, Timestamp, ToParam, TypedColumn, Upsert, Uuid,
    Window, With, WithQuery, WritesNested, avg, count, count_distinct, count_star, dense_rank, max, min, order_by,
    partition_by, preload, rank, row_number, sum,
};
#[doc(hidden)]
pub use registry::{RECORDS, RecordDef, SQL_QUERIES, SqlDef};
pub use schema::{ColumnDef, Schema, SqlType, TableDef};
/// Reexportação deliberada do `sqlx`, para SQL escrito à mão com [`Db::as_sqlite`] e
/// [`Db::as_postgres`]: escape hatch (docs/17) sem verificação de schema. A versão do `sqlx` faz parte do contrato.
pub use sqlx;

/// Cria o [`Db`] a partir da configuração e registra nos serviços o `Db` e a porta
/// [`DatabaseAdmin`] usada por `db migrate`, `db rollback` e `db status`.
///
/// Não abre conexões (pool preguiçoso), mas valida a URL e as migrations declaradas.
///
/// # Errors
///
/// Os de [`Db::connect_lazy`] e de [`Migrator::new`].
pub fn install(config: &Config, services: &mut Services) -> Result<(), DbError> {
    let db = Db::from_config(config)?;
    let migrator =
        Migrator::new(db.clone())?.with_lock_timeout(config.framework().database.migration_lock_timeout.as_duration());
    tracing::debug!(dialect = %db.dialect(), url = db.masked_url(), "banco configurado");
    services.insert(Arc::new(db));
    let admin = Admin { migrator, section: config.framework().database.clone(), root: config.root().to_path_buf() };
    services.insert::<dyn DatabaseAdmin>(Arc::new(admin));
    Ok(())
}

/// Acesso ao banco a partir do contexto: `ctx.db()`.
pub trait CtxDbExt {
    /// O banco registrado por `.database()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.database()` em `App::builder()` (`RORS-DB-010`). O boot
    /// não detecta esse esquecimento; cubra a action com um teste via `TestApp`.
    fn db(&self) -> Arc<Db>;
}

impl CtxDbExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn db(&self) -> Arc<Db> {
        self.try_get::<Db>().unwrap_or_else(|| {
            panic!(
                "[RORS-DB-010] `ctx.db()` sem banco configurado: chame `.database()` em `App::builder()` \
                 e defina `database.url` (ex.: `RORS__DATABASE__URL`)"
            )
        })
    }
}

/// Itens usados pelo código gerado por `#[derive(Record)]` e `#[derive(Changeset)]`.
#[doc(hidden)]
pub mod __private {
    pub use crate::record::ops::*;
    pub use crate::record::validate::{self, Length};
    pub use crate::record::{Conn, DbEnum, FieldType, Param, Row, ToParam, enum_field};
    pub use crate::record::{NestedParts, WriteNested, nested_rows};
    /// Itens usados pelo código gerado por `sql!`.
    pub mod sql {
        pub use crate::record::Sql;
        pub use crate::record::{BindTo, bind, param, types};
    }
    pub use rors_core::FieldErrors;
}

struct Admin {
    migrator: Migrator,
    /// `[database]`, para `db create` e `db drop` (ADR 0053).
    section: rors_core::config::DatabaseSection,
    root: std::path::PathBuf,
}

impl Admin {
    /// As migrations de dados do binário, com o mesmo prazo de lock das de schema (ADR 0341).
    fn data_migrator(&self) -> Result<DataMigrator, rors_core::admin::AdminError> {
        Ok(DataMigrator::new(self.migrator.db().clone())
            .map_err(boxed)?
            .with_lock_timeout(self.section.migration_lock_timeout.as_duration()))
    }
}

fn boxed(e: DbError) -> rors_core::admin::AdminError {
    Box::new(e)
}

impl DatabaseAdmin for Admin {
    fn describe(&self) -> String {
        let db = self.migrator.db();
        format!("{} · {}", db.dialect(), db.masked_url())
    }

    fn check(&self) -> AdminFuture<'_, ()> {
        Box::pin(async move { self.migrator.db().ping().await.map_err(boxed) })
    }

    fn migrate(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
        Box::pin(async move { self.migrator.migrate().await.map_err(boxed) })
    }

    fn rollback(&self, steps: u32) -> AdminFuture<'_, Vec<MigrationInfo>> {
        Box::pin(async move { self.migrator.rollback(steps).await.map_err(boxed) })
    }

    fn status(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
        Box::pin(async move { self.migrator.status().await.map_err(boxed) })
    }

    fn create(&self) -> AdminFuture<'_, bool> {
        Box::pin(async move { lifecycle::create(&self.section, &self.root).await.map_err(boxed) })
    }

    fn is_local(&self) -> bool {
        db::is_local(&self.section.url)
    }

    fn drop_database(&self) -> AdminFuture<'_, bool> {
        Box::pin(async move { lifecycle::drop(&self.section, &self.root).await.map_err(boxed) })
    }

    fn lint(&self) -> Option<Vec<rors_core::admin::MigrationLint>> {
        Some(self.migrator.lint())
    }

    fn schema(&self) -> AdminFuture<'_, String> {
        Box::pin(async move {
            let db = self.migrator.db();
            let schema = db.introspect().await.map_err(boxed)?;
            Ok(schema.to_rust(db.dialect()))
        })
    }

    fn records(&self) -> Vec<rors_core::admin::RecordInfo> {
        registry::records(self.migrator.db().dialect())
    }

    fn check_sql(&self) -> AdminFuture<'_, Vec<rors_core::admin::SqlCheck>> {
        Box::pin(async move {
            let db = self.migrator.db();
            let mut out = Vec::new();
            for def in registry::sql_queries() {
                let sql = match db.dialect() {
                    Dialect::Postgres => def.postgres,
                    _ => def.sqlite,
                };
                let error = db.prepare(sql).await?;
                out.push(rors_core::admin::SqlCheck::new(def.file.replace('\\', "/"), def.line, sql, error));
            }
            Ok(out)
        })
    }

    fn data_migrate(&self) -> AdminFuture<'_, Vec<rors_core::admin::DataMigrationInfo>> {
        Box::pin(async move { self.data_migrator()?.run().await.map_err(boxed) })
    }

    fn data_status(&self) -> AdminFuture<'_, Vec<rors_core::admin::DataMigrationInfo>> {
        Box::pin(async move { self.data_migrator()?.status().await.map_err(boxed) })
    }

    fn pool_stats(&self) -> Option<rors_core::PoolStats> {
        Some(self.migrator.db().pool_stats())
    }

    fn query(&self, sql: String, limit: usize) -> AdminFuture<'_, rors_core::admin::QueryResult> {
        Box::pin(async move { read_query::run(self.migrator.db(), &sql, limit).await.map_err(boxed) })
    }

    fn plan(&self, sql: String) -> AdminFuture<'_, String> {
        Box::pin(async move { plan::plan(self.migrator.db(), &sql).await.map_err(boxed) })
    }
}
