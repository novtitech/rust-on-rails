//! Execução das migrations e tabela de controle `rors_schema_migrations`.

use std::collections::BTreeMap;

use rors_core::admin::{MigrationInfo, MigrationState};

use super::{MIGRATIONS, MigrationDef, parse_id, sql};
use crate::db::{Db, Dialect, Pool, Tx, TxInner};
use crate::error::DbError;

/// Chave do *advisory lock* do PostgreSQL que serializa migrations concorrentes.
#[cfg(feature = "postgres")]
const PG_LOCK_KEY: i64 = 0x0072_6f72_736d_6967; // "rorsmig" em ASCII

/// Intervalo entre tentativas de pegar o lock de migrations no PostgreSQL.
#[cfg(feature = "postgres")]
const PG_LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(50);

/// Aplica e desfaz migrations, uma transação por migration.
///
/// Antes de alterar o banco, todo o SQL do lote é gerado e validado: uma definição inválida
/// (`RORS-DB-009`) ou irreversível (`RORS-DB-006`) não deixa o banco pela metade.
#[derive(Debug, Clone)]
pub struct Migrator {
    db: Db,
    migrations: Vec<MigrationDef>,
    /// O `lock_timeout` de cada migration no PostgreSQL (ADR 0339); zero desliga.
    lock_timeout: std::time::Duration,
}

/// A espera por lock padrão das migrations, a mesma de `database.migration_lock_timeout`.
const DEFAULT_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Linha da tabela de controle.
struct AppliedRow {
    version: i64,
    name: String,
    applied_at: String,
}

impl Migrator {
    /// Migrator com as migrations declaradas por `#[migration]` neste binário.
    ///
    /// # Errors
    ///
    /// Versão duplicada (`RORS-DB-004`) ou identificador inválido (`RORS-DB-005`).
    pub fn new(db: Db) -> Result<Self, DbError> {
        Self::with_migrations(db, MIGRATIONS.iter().copied())
    }

    /// Migrator com uma lista explícita de migrations (útil em testes e ferramentas).
    ///
    /// # Errors
    ///
    /// Versão duplicada (`RORS-DB-004`) ou identificador inválido (`RORS-DB-005`).
    pub fn with_migrations(db: Db, migrations: impl IntoIterator<Item = MigrationDef>) -> Result<Self, DbError> {
        let mut by_version: BTreeMap<i64, MigrationDef> = BTreeMap::new();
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

    /// Troca quanto cada migration espera por um lock de tabela no PostgreSQL antes de ser
    /// desfeita com `RORS-DB-040` (ADR 0339; padrão de 10 segundos). `Duration::ZERO` desliga a
    /// espera máxima. No SQLite, não se aplica: o `BEGIN IMMEDIATE` já pega a trava do banco.
    #[must_use]
    pub fn with_lock_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// Riscos das migrations declaradas, na ordem das versões, sem consultar o banco (ADR 0043).
    #[must_use]
    pub fn lint(&self) -> Vec<rors_core::admin::MigrationLint> {
        let records: Vec<&crate::registry::RecordDef> = crate::registry::RECORDS.iter().collect();
        let mut findings = super::lint::lint(&self.migrations, self.db.dialect(), &records);
        findings.extend(super::lint::records(&self.migrations, &records));
        findings.extend(super::lint::dual_writes(&self.migrations, &records));
        findings.extend(super::lint::tenants(&self.migrations, &records));
        findings.extend(super::lint::deprecated_columns(&self.migrations, &records));
        let queries = crate::registry::sql_queries();
        findings.extend(super::lint::queries(&self.migrations, &queries));
        findings.extend(super::lint::deprecated_in_queries(&self.migrations, &records, &queries));
        findings
    }

    /// Banco usado por este migrator.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Estado de cada migration conhecida pelo código ou registrada no banco, por versão.
    ///
    /// Só lê: sem a tabela de controle, todas as migrations do código estão pendentes. Não
    /// cria a tabela nem espera o lock de quem está migrando, porque o `/ready` chama isto a cada
    /// sonda, inclusive na versão antiga enquanto a nova migra.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco estiver inacessível.
    pub async fn status(&self) -> Result<Vec<MigrationInfo>, DbError> {
        let rows = if self.table_exists().await? { self.applied().await? } else { Vec::new() };
        let mut applied: BTreeMap<i64, AppliedRow> = rows.into_iter().map(|row| (row.version, row)).collect();
        let mut out: Vec<MigrationInfo> = self
            .migrations
            .iter()
            .map(|def| {
                let row = applied.remove(&def.version);
                match row {
                    Some(row) => MigrationInfo::new(def.version, def.name, MigrationState::Applied)
                        .with_applied_at(row.applied_at),
                    None => MigrationInfo::new(def.version, def.name, MigrationState::Pending),
                }
            })
            .collect();
        out.extend(applied.into_values().map(|row| {
            MigrationInfo::new(row.version, row.name, MigrationState::MissingFromCode).with_applied_at(row.applied_at)
        }));
        out.sort_by_key(|m| m.version);
        Ok(out)
    }

    /// Aplica as migrations pendentes em ordem de versão; devolve as aplicadas agora.
    ///
    /// # Errors
    ///
    /// Migrations aplicadas ausentes do código (`RORS-DB-008`), definição inválida
    /// (`RORS-DB-009`), falha de uma migration (`RORS-DB-007`, só ela é desfeita; as anteriores
    /// do lote ficam aplicadas) ou banco inacessível (`RORS-DB-003`).
    pub async fn migrate(&self) -> Result<Vec<MigrationInfo>, DbError> {
        self.ensure_table().await?;
        let status = self.status().await?;
        let missing: Vec<i64> =
            status.iter().filter(|m| m.state == MigrationState::MissingFromCode).map(|m| m.version).collect();
        if !missing.is_empty() {
            return Err(DbError::MissingMigrations { versions: missing });
        }

        let dialect = self.db.dialect();
        let mut plan = Vec::new();
        for def in &self.migrations {
            if status.iter().any(|m| m.version == def.version && m.state == MigrationState::Applied) {
                continue;
            }
            let migration = def.build();
            let statements = sql::up(&migration, dialect).map_err(|message| invalid(def, message))?;
            plan.push((def, statements, sql::concurrent_cleanup(&migration), migration.concurrent()));
        }

        let mut done = Vec::with_capacity(plan.len());
        for (def, statements, cleanup, concurrent) in plan {
            if let Some(ran) = self.outside_transaction(def, concurrent, &statements, &cleanup, Step::Up).await? {
                if ran {
                    tracing::info!(version = def.version, name = def.name, "migration aplicada fora de transação");
                    done.push(info(def, MigrationState::Applied));
                }
                continue;
            }
            let mut tx = self.begin_locked().await?;
            if is_applied(&mut tx, def.version).await.map_err(|e| failed(def, e))? {
                continue; // outro processo aplicou enquanto esperávamos o lock
            }
            self.limit_lock_wait(&mut tx).await.map_err(|e| failed(def, e))?;
            for statement in &statements {
                tx.execute_script(statement).await.map_err(|e| self.statement_failed(def, e))?;
            }
            record(&mut tx, def).await.map_err(|e| failed(def, e))?;
            tx.commit().await.map_err(|e| failed(def, e))?;
            tracing::info!(version = def.version, name = def.name, "migration aplicada");
            done.push(info(def, MigrationState::Applied));
        }
        Ok(done)
    }

    /// Desfaz as `steps` últimas migrations aplicadas, da mais recente para a mais antiga.
    ///
    /// # Errors
    ///
    /// Migration a desfazer ausente do código (`RORS-DB-008`), irreversível (`RORS-DB-006`),
    /// definição inválida (`RORS-DB-009`), falha ao desfazer (`RORS-DB-007`) ou banco
    /// inacessível (`RORS-DB-003`).
    pub async fn rollback(&self, steps: u32) -> Result<Vec<MigrationInfo>, DbError> {
        self.ensure_table().await?;
        let status = self.status().await?;
        let targets: Vec<&MigrationInfo> = status
            .iter()
            .rev()
            .filter(|m| m.state != MigrationState::Pending)
            .take(usize::try_from(steps).unwrap_or(usize::MAX))
            .collect();
        let missing: Vec<i64> =
            targets.iter().filter(|m| m.state == MigrationState::MissingFromCode).map(|m| m.version).collect();
        if !missing.is_empty() {
            return Err(DbError::MissingMigrations { versions: missing });
        }

        let dialect = self.db.dialect();
        let mut plan = Vec::new();
        for target in targets {
            let Some(def) = self.migrations.iter().find(|d| d.version == target.version) else {
                continue; // inalcançável: estados sem código já foram rejeitados acima
            };
            let migration = def.build();
            let statements = match sql::down(&migration, dialect) {
                Ok(rendered) => rendered.map_err(|message| invalid(def, message))?,
                Err(operation) => {
                    return Err(DbError::Irreversible { version: def.version, name: def.name.to_owned(), operation });
                }
            };
            plan.push((def, statements, migration.concurrent()));
        }

        let mut done = Vec::with_capacity(plan.len());
        for (def, statements, concurrent) in plan {
            if let Some(ran) = self.outside_transaction(def, concurrent, &statements, &[], Step::Down).await? {
                if ran {
                    tracing::info!(version = def.version, name = def.name, "migration desfeita fora de transação");
                    done.push(info(def, MigrationState::Pending));
                }
                continue;
            }
            let mut tx = self.begin_locked().await?;
            if !is_applied(&mut tx, def.version).await.map_err(|e| failed(def, e))? {
                continue; // outro processo já desfez
            }
            self.limit_lock_wait(&mut tx).await.map_err(|e| failed(def, e))?;
            for statement in &statements {
                tx.execute_script(statement).await.map_err(|e| self.statement_failed(def, e))?;
            }
            unrecord(&mut tx, def.version).await.map_err(|e| failed(def, e))?;
            tx.commit().await.map_err(|e| failed(def, e))?;
            tracing::info!(version = def.version, name = def.name, "migration desfeita");
            done.push(info(def, MigrationState::Pending));
        }
        Ok(done)
    }

    /// Roda fora de transação a migration com índices concorrentes, no PostgreSQL (ADR 0101).
    /// `None` quando ela roda numa transação, como as demais; `Some(false)` quando outro
    /// processo já a aplicou (ou desfez).
    async fn outside_transaction(
        &self,
        def: &MigrationDef,
        concurrent: bool,
        statements: &[String],
        cleanup: &[String],
        step: Step,
    ) -> Result<Option<bool>, DbError> {
        match &self.db.pool {
            #[cfg(feature = "postgres")]
            Pool::Postgres(pool) if concurrent => concurrent::run(pool, def, statements, cleanup, step).await.map(Some),
            _ => {
                let _ = (def, concurrent, statements, cleanup, step);
                Ok(None)
            }
        }
    }

    /// `SET LOCAL lock_timeout` na transação da migration, no PostgreSQL (ADR 0339): vale só até
    /// o commit ou rollback, e não muda a conexão devolvida ao pool.
    async fn limit_lock_wait(&self, tx: &mut Tx) -> Result<(), sqlx::Error> {
        let millis = self.lock_timeout.as_millis();
        if millis == 0 || self.db.dialect() != Dialect::Postgres {
            return Ok(());
        }
        // Um número formatado por nós, não entrada externa: o `SET` não aceita parâmetro.
        tx.execute_script(&format!("SET LOCAL lock_timeout = '{millis}ms'")).await
    }

    /// O erro de um comando da migration: `RORS-DB-040` se o PostgreSQL desistiu de esperar um
    /// lock (`55P03`, `lock_not_available`), senão `RORS-DB-007`.
    fn statement_failed(&self, def: &MigrationDef, error: sqlx::Error) -> DbError {
        let lock = error.as_database_error().and_then(|e| e.code()).is_some_and(|code| code == "55P03");
        if lock && !self.lock_timeout.is_zero() {
            return DbError::MigrationLockTimeout {
                version: def.version,
                name: def.name.to_owned(),
                timeout: rors_core::HumanDuration::from_millis(
                    u64::try_from(self.lock_timeout.as_millis()).unwrap_or(u64::MAX),
                )
                .to_string(),
            };
        }
        failed(def, error)
    }

    /// Cria a tabela de controle se ainda não existir.
    async fn ensure_table(&self) -> Result<(), DbError> {
        let ddl = match self.db.dialect() {
            Dialect::Sqlite => {
                "CREATE TABLE IF NOT EXISTS \"rors_schema_migrations\" (\"version\" BIGINT PRIMARY KEY, \
                 \"name\" TEXT NOT NULL, \"applied_at\" TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP)"
            }
            Dialect::Postgres => {
                "CREATE TABLE IF NOT EXISTS \"rors_schema_migrations\" (\"version\" BIGINT PRIMARY KEY, \
                 \"name\" TEXT NOT NULL, \"applied_at\" TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP)"
            }
        };
        let mut tx = self.begin_locked().await?;
        tx.execute_script(ddl).await.map_err(|e| DbError::driver("criação de rors_schema_migrations", e))?;
        tx.commit().await
    }

    /// Se a tabela de controle existe, sem transação nem lock (no PostgreSQL, no `search_path`,
    /// onde o `CREATE TABLE` a criaria).
    async fn table_exists(&self) -> Result<bool, DbError> {
        let found: Result<bool, sqlx::Error> = match &self.db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'rors_schema_migrations')",
            )
            .fetch_one(p)
            .await,
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => {
                sqlx::query_scalar("SELECT to_regclass('\"rors_schema_migrations\"') IS NOT NULL").fetch_one(p).await
            }
        };
        found.map_err(|e| DbError::driver("leitura de rors_schema_migrations", e))
    }

    async fn applied(&self) -> Result<Vec<AppliedRow>, DbError> {
        const SELECT: &str = "SELECT \"version\", \"name\", CAST(\"applied_at\" AS TEXT) \
                              FROM \"rors_schema_migrations\" ORDER BY \"version\"";
        let rows: Result<Vec<(i64, String, String)>, sqlx::Error> = match &self.db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => sqlx::query_as(SELECT).fetch_all(p).await,
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => sqlx::query_as(SELECT).fetch_all(p).await,
        };
        let rows = rows.map_err(|e| DbError::driver("leitura de rors_schema_migrations", e))?;
        Ok(rows.into_iter().map(|(version, name, applied_at)| AppliedRow { version, name, applied_at }).collect())
    }

    /// Transação que exclui outros migrators: `BEGIN IMMEDIATE` no SQLite e
    /// `pg_try_advisory_xact_lock` no PostgreSQL (liberado no commit ou rollback).
    ///
    /// No PostgreSQL, a espera não fica dentro de uma transação aberta: cada tentativa sem o lock
    /// é desfeita na hora. Um `CREATE INDEX CONCURRENTLY` de outro migrator espera as transações
    /// abertas terminarem, e esperar o lock dentro de uma seria um deadlock (ADR 0101).
    async fn begin_locked(&self) -> Result<Tx, DbError> {
        let inner = match &self.db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.begin_with("BEGIN IMMEDIATE").await.map(TxInner::Sqlite),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => pg_begin_locked(p).await.map(TxInner::Postgres),
        }
        .map_err(|e| DbError::driver(format!("transação de migration em {}", self.db.masked_url()), e))?;
        Ok(Tx { inner, savepoints: 0 })
    }
}

#[cfg(feature = "postgres")]
async fn pg_begin_locked(pool: &sqlx::PgPool) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    loop {
        let mut tx = pool.begin().await?;
        let locked: bool =
            sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)").bind(PG_LOCK_KEY).fetch_one(&mut *tx).await?;
        if locked {
            return Ok(tx);
        }
        tx.rollback().await?;
        tokio::time::sleep(PG_LOCK_RETRY).await;
    }
}

async fn is_applied(tx: &mut Tx, version: i64) -> Result<bool, sqlx::Error> {
    let count: i64 = match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM \"rors_schema_migrations\" WHERE \"version\" = ?")
                .bind(version)
                .fetch_one(&mut **t)
                .await?
        }
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM \"rors_schema_migrations\" WHERE \"version\" = $1")
                .bind(version)
                .fetch_one(&mut **t)
                .await?
        }
    };
    Ok(count > 0)
}

async fn record(tx: &mut Tx, def: &MigrationDef) -> Result<(), sqlx::Error> {
    match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => {
            sqlx::query("INSERT INTO \"rors_schema_migrations\" (\"version\", \"name\") VALUES (?, ?)")
                .bind(def.version)
                .bind(def.name)
                .execute(&mut **t)
                .await
                .map(drop)
        }
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => {
            sqlx::query("INSERT INTO \"rors_schema_migrations\" (\"version\", \"name\") VALUES ($1, $2)")
                .bind(def.version)
                .bind(def.name)
                .execute(&mut **t)
                .await
                .map(drop)
        }
    }
}

async fn unrecord(tx: &mut Tx, version: i64) -> Result<(), sqlx::Error> {
    match &mut tx.inner {
        #[cfg(feature = "sqlite")]
        TxInner::Sqlite(t) => sqlx::query("DELETE FROM \"rors_schema_migrations\" WHERE \"version\" = ?")
            .bind(version)
            .execute(&mut **t)
            .await
            .map(drop),
        #[cfg(feature = "postgres")]
        TxInner::Postgres(t) => sqlx::query("DELETE FROM \"rors_schema_migrations\" WHERE \"version\" = $1")
            .bind(version)
            .execute(&mut **t)
            .await
            .map(drop),
    }
}

/// Sentido da migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Up,
    Down,
}

/// Migrations fora de transação no PostgreSQL (`CREATE INDEX CONCURRENTLY`, ADR 0101).
#[cfg(feature = "postgres")]
mod concurrent {
    use sqlx::PgConnection;

    use super::{MigrationDef, PG_LOCK_KEY, PG_LOCK_RETRY, Step, failed};
    use crate::error::DbError;

    /// Com o *advisory lock* de sessão (o mesmo número do de transação, então exclui os outros
    /// migrators), roda cada instrução sozinha e registra a versão. Se uma instrução falha, roda
    /// a limpeza (`DROP INDEX CONCURRENTLY IF EXISTS`) antes de devolver o erro.
    pub(super) async fn run(
        pool: &sqlx::PgPool,
        def: &MigrationDef,
        statements: &[String],
        cleanup: &[String],
        step: Step,
    ) -> Result<bool, DbError> {
        let mut conn = pool.acquire().await.map_err(|e| failed(def, e))?;
        // Lock de sessão, fora de transação, pelo mesmo motivo do `begin_locked`.
        loop {
            let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
                .bind(PG_LOCK_KEY)
                .fetch_one(&mut *conn)
                .await
                .map_err(|e| failed(def, e))?;
            if locked {
                break;
            }
            tokio::time::sleep(PG_LOCK_RETRY).await;
        }
        let result = locked(&mut conn, def, statements, cleanup, step).await;
        let unlocked = sqlx::query("SELECT pg_advisory_unlock($1)").bind(PG_LOCK_KEY).execute(&mut *conn).await;
        if let Err(error) = unlocked {
            // A conexão volta ao pool com o lock: fechá-la o libera.
            tracing::warn!(%error, "não foi possível liberar o lock de migrations; a conexão será fechada");
            let _closed = conn.detach();
        }
        result
    }

    async fn locked(
        conn: &mut PgConnection,
        def: &MigrationDef,
        statements: &[String],
        cleanup: &[String],
        step: Step,
    ) -> Result<bool, DbError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM \"rors_schema_migrations\" WHERE \"version\" = $1")
            .bind(def.version)
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| failed(def, e))?;
        if (count > 0) == (step == Step::Up) {
            return Ok(false); // outro processo já fez
        }
        for statement in statements {
            let sql = sqlx::AssertSqlSafe(statement.clone());
            if let Err(error) = sqlx::raw_sql(sql).execute(&mut *conn).await {
                for drop in cleanup {
                    let sql = sqlx::AssertSqlSafe(drop.clone());
                    if let Err(cleanup_error) = sqlx::raw_sql(sql).execute(&mut *conn).await {
                        tracing::warn!(%cleanup_error, statement = %drop, "limpeza do índice concorrente falhou");
                    }
                }
                return Err(failed(def, error));
            }
        }
        let record = match step {
            Step::Up => sqlx::query("INSERT INTO \"rors_schema_migrations\" (\"version\", \"name\") VALUES ($1, $2)")
                .bind(def.version)
                .bind(def.name),
            Step::Down => {
                sqlx::query("DELETE FROM \"rors_schema_migrations\" WHERE \"version\" = $1").bind(def.version)
            }
        };
        record.execute(&mut *conn).await.map_err(|e| failed(def, e))?;
        Ok(true)
    }
}

fn info(def: &MigrationDef, state: MigrationState) -> MigrationInfo {
    MigrationInfo::new(def.version, def.name, state)
}

fn invalid(def: &MigrationDef, message: String) -> DbError {
    DbError::InvalidDefinition { version: def.version, name: def.name.to_owned(), message }
}

fn failed(def: &MigrationDef, source: impl Into<crate::error::Source>) -> DbError {
    DbError::MigrationFailed { version: def.version, name: def.name.to_owned(), source: source.into() }
}
