//! Migrations de dados (ADR 0103): lotes retomáveis, separados das migrations de schema.
//!
//! Cada migration de dados é uma função que processa **um lote** e diz onde parou. O
//! `DataMigrator` a chama até ela responder [`DataStep::Done`], cada lote numa transação que também
//! grava o cursor em `rors_data_migrations`: um lote vale uma vez só, e uma falha desfaz só o
//! lote, que recomeça do mesmo cursor na próxima execução.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use super::parse_id;
use crate::db::{Db, Dialect, Tx, TxInner};
use crate::error::DbError;

/// Onde um lote parou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum DataStep {
    /// Há mais a fazer: o próximo lote recebe este cursor (normalmente o último `id`
    /// processado). Precisa ser maior que o cursor recebido, senão a migration nunca terminaria
    /// (`RORS-DB-034`).
    Next(i64),
    /// Terminou: a migration de dados não roda de novo.
    Done,
}

/// Future de um lote. Detalhe de implementação da macro `#[data_migration]`.
#[doc(hidden)]
pub type StepFuture<'a> = Pin<Box<dyn Future<Output = Result<DataStep, DbError>> + Send + 'a>>;

/// Uma migration de dados registrada. Normalmente criada pela macro
/// `#[data_migration("AAAAMMDDhhmmss_nome")]`.
#[derive(Clone, Copy)]
pub struct DataMigrationDef {
    /// Versão `AAAAMMDDhhmmss`; define a ordem de execução.
    pub version: i64,
    /// Nome em snake_case.
    pub name: &'static str,
    /// Arquivo onde foi declarada (para mensagens).
    pub file: &'static str,
    /// Processa um lote a partir do cursor (`None` no primeiro).
    pub step: for<'a> fn(&'a mut Tx, Option<i64>) -> StepFuture<'a>,
}

impl std::fmt::Debug for DataMigrationDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataMigrationDef")
            .field("version", &self.version)
            .field("name", &self.name)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl DataMigrationDef {
    /// Identificador completo (`20261208120000_backfill_slugs`).
    pub fn id(&self) -> String {
        format!("{}_{}", self.version, self.name)
    }
}

/// Todas as migrations de dados declaradas com `#[data_migration]` no binário.
#[linkme::distributed_slice]
pub static DATA_MIGRATIONS: [DataMigrationDef];

pub use rors_core::admin::DataMigrationInfo;

/// Executa as migrations de dados (`db data`, ADR 0103).
#[derive(Debug, Clone)]
pub struct DataMigrator {
    db: Db,
    migrations: Vec<DataMigrationDef>,
    /// O `lock_timeout` de cada lote no PostgreSQL (ADR 0341); zero desliga.
    lock_timeout: std::time::Duration,
}

/// A espera por lock padrão de um lote, a mesma de `database.migration_lock_timeout`.
const DEFAULT_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

impl DataMigrator {
    /// Com as migrations de dados registradas por `#[data_migration]`.
    ///
    /// # Errors
    ///
    /// Versão duplicada (`RORS-DB-004`) ou identificador inválido (`RORS-DB-005`).
    pub fn new(db: Db) -> Result<Self, DbError> {
        Self::with_data_migrations(db, DATA_MIGRATIONS.iter().copied())
    }

    /// Com uma lista explícita (útil em testes).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`DataMigrator::new`].
    pub fn with_data_migrations(
        db: Db,
        migrations: impl IntoIterator<Item = DataMigrationDef>,
    ) -> Result<Self, DbError> {
        let mut by_version: BTreeMap<i64, DataMigrationDef> = BTreeMap::new();
        for def in migrations {
            parse_id(&def.id())?;
            if let Some(first) = by_version.insert(def.version, def) {
                return Err(DbError::DuplicateMigration {
                    version: def.version,
                    first: format!("{} ({})", first.id(), first.file),
                    second: format!("{} ({})", def.id(), def.file),
                });
            }
        }
        Ok(Self { db, migrations: by_version.into_values().collect(), lock_timeout: DEFAULT_LOCK_TIMEOUT })
    }

    /// Quanto um lote espera por um lock no PostgreSQL antes de desistir com `RORS-DB-041`
    /// (`database.migration_lock_timeout`, padrão 10s); `Duration::ZERO` espera para sempre. No
    /// SQLite não tem efeito.
    #[must_use]
    pub fn with_lock_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// Estado de cada migration de dados, na ordem das versões.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco estiver inacessível.
    pub async fn status(&self) -> Result<Vec<DataMigrationInfo>, DbError> {
        self.ensure_table().await?;
        let mut out = Vec::with_capacity(self.migrations.len());
        for def in &self.migrations {
            let mut tx = self.db.begin().await?;
            let (cursor, done) = progress(&mut tx, def.version, false).await.map_err(|e| read_failed(def, e))?;
            tx.rollback().await?;
            out.push(info(def, cursor, done, 0));
        }
        Ok(out)
    }

    /// Roda as migrations de dados pendentes até o fim, em ordem de versão, um lote por
    /// transação; devolve as que rodaram algum lote agora.
    ///
    /// # Errors
    ///
    /// Um lote que falha (`RORS-DB-033`: só ele é desfeito, e a próxima execução recomeça do
    /// mesmo cursor), um cursor que não avança (`RORS-DB-034`) ou o banco inacessível
    /// (`RORS-DB-003`).
    pub async fn run(&self) -> Result<Vec<DataMigrationInfo>, DbError> {
        self.ensure_table().await?;
        let mut out = Vec::new();
        for def in &self.migrations {
            // A linha existe antes do primeiro lote, para que o `FOR UPDATE` a trave.
            let mut tx = self.db.begin().await?;
            insert(&mut tx, def).await.map_err(|e| read_failed(def, e))?;
            tx.commit().await?;
            let mut batches = 0u64;
            let (cursor, done) = loop {
                let mut tx = self.db.begin().await?;
                let (cursor, done) = progress(&mut tx, def.version, true).await.map_err(|e| read_failed(def, e))?;
                if done {
                    tx.rollback().await?;
                    break (cursor, true);
                }
                // Depois do `FOR UPDATE` do progresso: um `db data` concorrente continua esperando
                // a vez; o prazo vale só para os locks que o lote pede.
                self.limit_lock_wait(&mut tx).await.map_err(|e| read_failed(def, e))?;
                let step = (def.step)(&mut tx, cursor).await.map_err(|e| match e {
                    // já diz o que fazer; embrulhado, repetiria a mensagem
                    DbError::UnimplementedDataMigration { .. } => e,
                    other if !self.lock_timeout.is_zero() && waited_for_lock(&other) => {
                        DbError::DataMigrationLockTimeout { id: def.id(), cursor, timeout: self.timeout_text() }
                    }
                    other => DbError::DataMigrationFailed { id: def.id(), cursor, source: Box::new(other) },
                })?;
                let next = match step {
                    DataStep::Next(next) if cursor.is_some_and(|previous| next <= previous) => {
                        return Err(DbError::CursorNotAdvancing { id: def.id(), previous: cursor, next });
                    }
                    DataStep::Next(next) => Some(next),
                    DataStep::Done => None,
                };
                save(&mut tx, def.version, next.or(cursor), next.is_none()).await.map_err(|e| read_failed(def, e))?;
                tx.commit().await?;
                batches = batches.saturating_add(1);
                if next.is_none() {
                    break (cursor, true);
                }
                tokio::task::yield_now().await;
            };
            if batches > 0 {
                tracing::info!(version = def.version, name = def.name, batches, "migration de dados concluída");
                out.push(info(def, cursor, done, batches));
            }
        }
        Ok(out)
    }

    /// `SET LOCAL lock_timeout` na transação do lote, no PostgreSQL: vale só até o commit ou
    /// rollback, e não muda a conexão devolvida ao pool.
    async fn limit_lock_wait(&self, tx: &mut Tx) -> Result<(), sqlx::Error> {
        let millis = self.lock_timeout.as_millis();
        if millis == 0 || self.db.dialect() != Dialect::Postgres {
            return Ok(());
        }
        // Um número formatado por nós, não entrada externa: o `SET` não aceita parâmetro.
        tx.execute_script(&format!("SET LOCAL lock_timeout = '{millis}ms'")).await
    }

    fn timeout_text(&self) -> String {
        rors_core::HumanDuration::from_millis(u64::try_from(self.lock_timeout.as_millis()).unwrap_or(u64::MAX))
            .to_string()
    }

    async fn ensure_table(&self) -> Result<(), DbError> {
        let ddl = match self.db.dialect() {
            Dialect::Postgres => {
                "CREATE TABLE IF NOT EXISTS \"rors_data_migrations\" (\"version\" BIGINT PRIMARY KEY, \
                 \"name\" TEXT NOT NULL, \"cursor\" BIGINT, \"finished_at\" TIMESTAMPTZ)"
            }
            _ => {
                "CREATE TABLE IF NOT EXISTS \"rors_data_migrations\" (\"version\" BIGINT PRIMARY KEY, \
                 \"name\" TEXT NOT NULL, \"cursor\" BIGINT, \"finished_at\" TIMESTAMP)"
            }
        };
        let mut tx = self.db.begin().await?;
        tx.execute_script(ddl).await.map_err(|e| DbError::driver("criação de rors_data_migrations", e))?;
        tx.commit().await
    }
}

fn info(def: &DataMigrationDef, cursor: Option<i64>, done: bool, batches: u64) -> DataMigrationInfo {
    DataMigrationInfo::new(def.version, def.name, cursor, done, batches)
}

/// Se o erro (ou um de seus motivos) é o PostgreSQL desistindo de esperar um lock (`55P03`,
/// `lock_not_available`): o lote devolve um `DbError` que embrulha o erro do driver.
fn waited_for_lock(error: &DbError) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(e) = current {
        let code = e.downcast_ref::<sqlx::Error>().and_then(|e| e.as_database_error()).and_then(|e| e.code());
        if code.is_some_and(|code| code == "55P03") {
            return true;
        }
        current = e.source();
    }
    false
}

fn read_failed(def: &DataMigrationDef, source: sqlx::Error) -> DbError {
    DbError::driver(format!("progresso da migration de dados {}", def.id()), source)
}

/// `(cursor, terminou)` da migration; `(None, false)` se ela nunca rodou. Com `lock`, trava a
/// linha no PostgreSQL até o fim da transação (dois processos não rodam o mesmo lote).
async fn progress(tx: &mut Tx, version: i64, lock: bool) -> Result<(Option<i64>, bool), sqlx::Error> {
    let row: Option<(Option<i64>, bool)> = match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => {
            sqlx::query_as(
                "SELECT \"cursor\", \"finished_at\" IS NOT NULL FROM \"rors_data_migrations\" WHERE \"version\" = ?",
            )
            .bind(version)
            .fetch_optional(&mut **t)
            .await?
        }
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => {
            let sql = if lock {
                "SELECT \"cursor\", \"finished_at\" IS NOT NULL FROM \"rors_data_migrations\" WHERE \"version\" = $1 \
                 FOR UPDATE"
            } else {
                "SELECT \"cursor\", \"finished_at\" IS NOT NULL FROM \"rors_data_migrations\" WHERE \"version\" = $1"
            };
            sqlx::query_as(sql).bind(version).fetch_optional(&mut **t).await?
        }
    };
    let _ = lock; // o SQLite serializa as escritas no banco inteiro
    Ok(row.unwrap_or((None, false)))
}

async fn insert(tx: &mut Tx, def: &DataMigrationDef) -> Result<(), sqlx::Error> {
    match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => sqlx::query(
            "INSERT INTO \"rors_data_migrations\" (\"version\", \"name\") VALUES (?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(def.version)
        .bind(def.name)
        .execute(&mut **t)
        .await
        .map(drop),
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => sqlx::query(
            "INSERT INTO \"rors_data_migrations\" (\"version\", \"name\") VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(def.version)
        .bind(def.name)
        .execute(&mut **t)
        .await
        .map(drop),
    }
}

async fn save(tx: &mut Tx, version: i64, cursor: Option<i64>, done: bool) -> Result<(), sqlx::Error> {
    match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => sqlx::query(
            "UPDATE \"rors_data_migrations\" SET \"cursor\" = ?, \
             \"finished_at\" = CASE WHEN ? THEN CURRENT_TIMESTAMP ELSE NULL END WHERE \"version\" = ?",
        )
        .bind(cursor)
        .bind(done)
        .bind(version)
        .execute(&mut **t)
        .await
        .map(drop),
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => sqlx::query(
            "UPDATE \"rors_data_migrations\" SET \"cursor\" = $1, \
             \"finished_at\" = CASE WHEN $2 THEN CURRENT_TIMESTAMP ELSE NULL END WHERE \"version\" = $3",
        )
        .bind(cursor)
        .bind(done)
        .bind(version)
        .execute(&mut **t)
        .await
        .map(drop),
    }
}
