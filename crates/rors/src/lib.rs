//! # Rust on Rails (RoRs)
//!
//! Crate fachada: é a única dependência que uma aplicação RoRs precisa declarar.
//!
//! ```ignore
//! use rors::prelude::*;
//!
//! #[action(GET "/", name = "home.index")]
//! pub async fn index(ctx: Ctx) -> Html<String> {
//!     Html(format!("<h1>{}</h1>", ctx.config().framework().app.name))
//! }
//!
//! #[tokio::main]
//! async fn main() -> std::process::ExitCode {
//!     rors::run(rors::App::builder().root(rors::project_root!())).await
//! }
//! ```

pub use rors_core::{Config, ConfigError, ConfigLoader, Ctx, ErrorClass, ErrorKind, HumanDuration, Services, config};
pub use rors_macros::action;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub use rors_macros::{migration, schema, sql};
pub use rors_web::{
    ActionKind, App, AppBuilder, AppError, BootError, BootHookError, CspNonce, FieldErrors, HttpMethod, Json, Path,
    Query, RequestId, Result, RouteInfo, RouteTable, Validation, run, testing,
};

pub use axum;
pub use serde;
pub use serde_json;
pub use tokio;

/// Raiz do crate que chama a macro (onde fica o `rors.toml` em desenvolvimento).
#[macro_export]
macro_rules! project_root {
    () => {
        env!("CARGO_MANIFEST_DIR")
    };
}

/// Camada de dados: banco (`Db`), transações, migrations, Records e changesets. Ative a
/// feature `sqlite` e/ou `postgres` do crate `rors`.
///
/// ```ignore
/// use rors::prelude::*;
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).database()
/// }
///
/// #[migration("20261205120000_create_products")]
/// fn create_products(m: &mut Migration) {
///     m.create_table("products", |t| {
///         t.string("name");
///         t.timestamps();
///     });
/// }
/// ```
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub mod record {
    pub use rors_core::admin::{DatabaseAdmin, MigrationInfo, MigrationState};
    pub use rors_macros::{Changeset, Record, Row};
    pub use rors_record::{
        BelongsTo, Changeset, Column, ColumnDef, ColumnType, CtxDbExt, Date, Db, DbError, DefaultValue, Dialect,
        Executor, Expr, FieldType, FromRow, HasMany, HasOne, Id, Load, MAX_PAGE_SIZE, Migration, Migrator, OnDelete,
        Operand, Order, Paginated, ParseError, QueryOf, Record, References, Schema, Sql, SqlType, TableBuilder,
        TableDef, Timestamp, ToParam, Tx, TypedColumn, With, WithQuery, sqlx,
    };

    /// `.database()` em [`AppBuilder`](crate::AppBuilder): conecta o banco da seção `[database]`.
    pub trait DatabaseExt: Sized {
        /// Cria o pool (preguiçoso) a partir de `[database]`, registra o [`Db`] (`ctx.db()`) e
        /// habilita `db migrate | rollback | status`. Sem `database.url`, o boot falha
        /// (`RORS-DB-001`).
        fn database(self) -> Self;
    }

    impl DatabaseExt for crate::AppBuilder {
        fn database(self) -> Self {
            self.on_boot(rors_record::install)
        }
    }
}

/// Importações do dia a dia.
pub mod prelude {
    pub use crate::{App, AppError, Ctx, Json, Path, Query, RequestId, Result, Validation, action};
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::{
        migration,
        record::{
            Changeset, CtxDbExt as _, DatabaseExt as _, Id, Migration, Paginated, QueryOf, Record, Row, Timestamp,
        },
        sql,
    };
    pub use axum::http::StatusCode;
    pub use axum::response::{Html, IntoResponse, Redirect};
    pub use std::sync::Arc;
}

#[doc(hidden)]
pub mod __private {
    pub use axum;
    pub use linkme;
    /// Itens usados por `#[derive(Record)]` e `#[derive(Changeset)]`.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_record::__private as record;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_record::{MIGRATIONS, MigrationDef};
    pub use rors_web::action::{ACTIONS, ActionDef, ActionRoute, HttpMethod};
}
