//! Executor explícito (`&Db`, `&Arc<Db>`, `&mut Tx`) e execução das consultas por dialeto.

use std::sync::Arc;
use std::time::Instant;

use crate::db::{Db, Dialect, Pool, Tx, TxInner};
use crate::record::value::{Param, Row, RowInner, bind_params};

mod sealed {
    pub trait Sealed {}
}

/// Onde uma operação de Record executa: o pool (`&db`) ou uma transação (`&mut tx`).
///
/// Não existe conexão global (docs/04): toda operação recebe o executor, então fica claro
/// em qual transação ela roda.
///
/// ```ignore
/// let p = Product::find(id, &ctx.db()).await?;           // pool
/// let mut tx = ctx.db().begin().await?;
/// let p = Product::create(form, &mut tx).await?;         // transação
/// tx.commit().await?;
/// ```
pub trait Executor<'e>: sealed::Sealed + Send {
    #[doc(hidden)]
    fn conn(self) -> Conn<'e>;
}

/// Conexão emprestada pelo executor.
#[doc(hidden)]
#[derive(Debug)]
pub enum Conn<'e> {
    #[cfg(feature = "sqlite")]
    SqlitePool(&'e sqlx::SqlitePool),
    #[cfg(feature = "sqlite")]
    Sqlite(&'e mut sqlx::SqliteConnection),
    #[cfg(feature = "postgres")]
    PgPool(&'e sqlx::PgPool),
    #[cfg(feature = "postgres")]
    Postgres(&'e mut sqlx::PgConnection),
}

impl sealed::Sealed for &Db {}

impl<'e> Executor<'e> for &'e Db {
    fn conn(self) -> Conn<'e> {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(pool) => Conn::SqlitePool(pool),
            #[cfg(feature = "postgres")]
            Pool::Postgres(pool) => Conn::PgPool(pool),
        }
    }
}

impl sealed::Sealed for &Arc<Db> {}

/// `ctx.db()` devolve `Arc<Db>`: `Product::find(id, &ctx.db())` funciona sem `&*`.
impl<'e> Executor<'e> for &'e Arc<Db> {
    fn conn(self) -> Conn<'e> {
        self.as_ref().conn()
    }
}

impl sealed::Sealed for &mut Tx {}

impl<'e> Executor<'e> for &'e mut Tx {
    fn conn(self) -> Conn<'e> {
        match &mut self.inner {
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(tx) => Conn::Sqlite(tx),
            #[cfg(feature = "postgres")]
            TxInner::Postgres(tx) => Conn::Postgres(tx),
        }
    }
}

/// No SQLite, instantes viram texto de largura fixa: a comparação de texto fica igual à
/// cronológica (`…:00Z` e `…:00.5Z`, de larguras diferentes, ficariam na ordem errada).
#[cfg(feature = "sqlite")]
fn sqlite_params(params: Vec<Param>) -> Vec<Param> {
    params
        .into_iter()
        .map(|p| match p {
            Param::Timestamp(t) => Param::Text(t.to_fixed_text()),
            other => other,
        })
        .collect()
}

/// Mede uma consulta para o coletor da requisição (`rors_core::query_log`); fora de um
/// escopo, nem copia o SQL.
/// Também alimenta o histograma de duração por operação do `/metrics` (ADR 0111), sem alocar.
struct Traced {
    sql: Option<String>,
    operation: rors_core::db_metrics::Operation,
    started: Instant,
}

impl Traced {
    fn start(sql: &str) -> Self {
        Self {
            sql: rors_core::query_log::is_active().then(|| sql.to_owned()),
            operation: rors_core::db_metrics::Operation::of(sql),
            started: Instant::now(),
        }
    }

    fn finish(self, ok: bool) {
        let elapsed = self.started.elapsed();
        rors_core::db_metrics::record(self.operation, elapsed);
        if let Some(sql) = self.sql {
            rors_core::query_log::record(&sql, elapsed, ok);
        }
    }
}

/// Pede uma conexão ao pool medindo a espera (`db.client.connection.wait_time`, ADR 0240).
///
/// A espera conta mesmo quando o pedido falha (tempo esgotado ou pool fechado): é justamente
/// a saturação que a métrica precisa mostrar.
async fn acquire<DB: sqlx::Database>(pool: &sqlx::Pool<DB>) -> Result<sqlx::pool::PoolConnection<DB>, sqlx::Error> {
    let started = Instant::now();
    let conn = pool.acquire().await;
    rors_core::db_metrics::record_wait(started.elapsed());
    conn
}

impl sealed::Sealed for Conn<'_> {}

/// A conexão já emprestada de um executor, para várias consultas na mesma conexão ou
/// transação (ex.: o enfileiramento de um job único em `rors-jobs`).
impl<'e> Executor<'e> for Conn<'e> {
    fn conn(self) -> Conn<'e> {
        self
    }
}

impl Conn<'_> {
    /// Empresta a mesma conexão para mais uma consulta, fora deste crate.
    #[doc(hidden)]
    pub fn __reborrow(&mut self) -> Conn<'_> {
        self.reborrow()
    }

    /// Empresta a mesma conexão para mais uma consulta (ex.: total e página no `paginate`).
    pub(crate) fn reborrow(&mut self) -> Conn<'_> {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => Conn::SqlitePool(pool),
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(conn) => Conn::Sqlite(conn),
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => Conn::PgPool(pool),
            #[cfg(feature = "postgres")]
            Conn::Postgres(conn) => Conn::Postgres(conn),
        }
    }

    /// Se a conexão é o pool (cada comando na sua própria transação).
    pub(crate) fn is_pool(&self) -> bool {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(_) => true,
            #[cfg(feature = "postgres")]
            Conn::PgPool(_) => true,
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(_) => false,
            #[cfg(feature = "postgres")]
            Conn::Postgres(_) => false,
        }
    }

    pub(crate) fn dialect(&self) -> Dialect {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(_) | Conn::Sqlite(_) => Dialect::Sqlite,
            #[cfg(feature = "postgres")]
            Conn::PgPool(_) | Conn::Postgres(_) => Dialect::Postgres,
        }
    }

    pub(crate) async fn fetch_optional(self, sql: String, params: Vec<Param>) -> Result<Option<Row>, sqlx::Error> {
        let traced = Traced::start(&sql);
        let result = self.fetch_optional_untraced(sql, params).await;
        traced.finish(result.is_ok());
        result
    }

    async fn fetch_optional_untraced(self, sql: String, params: Vec<Param>) -> Result<Option<Row>, sqlx::Error> {
        Param::unencodable(&params)?;
        let sql = sqlx::AssertSqlSafe(sql);
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => bind_params!(sqlx::query(sql), sqlite_params(params))
                .fetch_optional(&mut *acquire(pool).await?)
                .await
                .map(|r| r.map(|r| Row(RowInner::Sqlite(r), None))),
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(conn) => bind_params!(sqlx::query(sql), sqlite_params(params))
                .fetch_optional(conn)
                .await
                .map(|r| r.map(|r| Row(RowInner::Sqlite(r), None))),
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => bind_params!(sqlx::query(sql), params)
                .fetch_optional(&mut *acquire(pool).await?)
                .await
                .map(|r| r.map(|r| Row(RowInner::Postgres(r), None))),
            #[cfg(feature = "postgres")]
            Conn::Postgres(conn) => bind_params!(sqlx::query(sql), params)
                .fetch_optional(conn)
                .await
                .map(|r| r.map(|r| Row(RowInner::Postgres(r), None))),
        }
    }

    pub(crate) async fn fetch_all(self, sql: String, params: Vec<Param>) -> Result<Vec<Row>, sqlx::Error> {
        let traced = Traced::start(&sql);
        let result = self.fetch_all_untraced(sql, params).await;
        traced.finish(result.is_ok());
        result
    }

    async fn fetch_all_untraced(self, sql: String, params: Vec<Param>) -> Result<Vec<Row>, sqlx::Error> {
        Param::unencodable(&params)?;
        let sql = sqlx::AssertSqlSafe(sql);
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => bind_params!(sqlx::query(sql), sqlite_params(params))
                .fetch_all(&mut *acquire(pool).await?)
                .await
                .map(|rows| rows.into_iter().map(|r| Row(RowInner::Sqlite(r), None)).collect()),
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(conn) => bind_params!(sqlx::query(sql), sqlite_params(params))
                .fetch_all(conn)
                .await
                .map(|rows| rows.into_iter().map(|r| Row(RowInner::Sqlite(r), None)).collect()),
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => bind_params!(sqlx::query(sql), params)
                .fetch_all(&mut *acquire(pool).await?)
                .await
                .map(|rows| rows.into_iter().map(|r| Row(RowInner::Postgres(r), None)).collect()),
            #[cfg(feature = "postgres")]
            Conn::Postgres(conn) => bind_params!(sqlx::query(sql), params)
                .fetch_all(conn)
                .await
                .map(|rows| rows.into_iter().map(|r| Row(RowInner::Postgres(r), None)).collect()),
        }
    }

    /// Executa e devolve o número de linhas afetadas.
    pub(crate) async fn execute(self, sql: String, params: Vec<Param>) -> Result<u64, sqlx::Error> {
        let traced = Traced::start(&sql);
        let result = self.execute_untraced(sql, params).await;
        traced.finish(result.is_ok());
        result
    }

    async fn execute_untraced(self, sql: String, params: Vec<Param>) -> Result<u64, sqlx::Error> {
        Param::unencodable(&params)?;
        let sql = sqlx::AssertSqlSafe(sql);
        match self {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => bind_params!(sqlx::query(sql), sqlite_params(params))
                .execute(&mut *acquire(pool).await?)
                .await
                .map(|r| r.rows_affected()),
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(conn) => {
                bind_params!(sqlx::query(sql), sqlite_params(params)).execute(conn).await.map(|r| r.rows_affected())
            }
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => bind_params!(sqlx::query(sql), params)
                .execute(&mut *acquire(pool).await?)
                .await
                .map(|r| r.rows_affected()),
            #[cfg(feature = "postgres")]
            Conn::Postgres(conn) => {
                bind_params!(sqlx::query(sql), params).execute(conn).await.map(|r| r.rows_affected())
            }
        }
    }
}
