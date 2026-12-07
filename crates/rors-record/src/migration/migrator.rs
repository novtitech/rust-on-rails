//! Execução das migrations e tabela de controle `rors_schema_migrations`.

use std::collections::BTreeMap;

use rors_core::admin::{MigrationInfo, MigrationState};

use super::{MIGRATIONS, MigrationDef, parse_id, sql};
use crate::db::{Db, Dialect, Pool, Tx, TxInner};
use crate::error::DbError;

/// Chave do *advisory lock* do PostgreSQL que serializa migrations concorrentes.
#[cfg(feature = "postgres")]
const PG_LOCK_KEY: i64 = 0x0072_6f72_736d_6967; // "rorsmig" em ASCII

/// Aplica e desfaz migrations, uma transação por migration.
///
/// Antes de alterar o banco, todo o SQL do lote é gerado e validado: uma definição inválida
/// (`RORS-DB-009`) ou irreversível (`RORS-DB-006`) não deixa o banco pela metade.
#[derive(Debug, Clone)]
pub struct Migrator {
    db: Db,
    migrations: Vec<MigrationDef>,
}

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
        Ok(Self { db, migrations: by_version.into_values().collect() })
    }

    /// Riscos das migrations declaradas, na ordem das versões, sem consultar o banco (ADR 0043).
    #[must_use]
    pub fn lint(&self) -> Vec<rors_core::admin::MigrationLint> {
        super::lint::lint(&self.migrations, self.db.dialect())
    }

    /// Banco usado por este migrator.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Estado de cada migration conhecida pelo código ou registrada no banco, por versão.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco estiver inacessível.
    pub async fn status(&self) -> Result<Vec<MigrationInfo>, DbError> {
        self.ensure_table().await?;
        let mut applied: BTreeMap<i64, AppliedRow> =
            self.applied().await?.into_iter().map(|row| (row.version, row)).collect();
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
            let statements = sql::up(&def.build(), dialect).map_err(|message| invalid(def, message))?;
            plan.push((def, statements));
        }

        let mut done = Vec::with_capacity(plan.len());
        for (def, statements) in plan {
            let mut tx = self.begin_locked().await?;
            if is_applied(&mut tx, def.version).await.map_err(|e| failed(def, e))? {
                continue; // outro processo aplicou enquanto esperávamos o lock
            }
            for statement in &statements {
                tx.execute_script(statement).await.map_err(|e| failed(def, e))?;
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
            let statements = match sql::down(&def.build(), dialect) {
                Ok(rendered) => rendered.map_err(|message| invalid(def, message))?,
                Err(operation) => {
                    return Err(DbError::Irreversible { version: def.version, name: def.name.to_owned(), operation });
                }
            };
            plan.push((def, statements));
        }

        let mut done = Vec::with_capacity(plan.len());
        for (def, statements) in plan {
            let mut tx = self.begin_locked().await?;
            if !is_applied(&mut tx, def.version).await.map_err(|e| failed(def, e))? {
                continue; // outro processo já desfez
            }
            for statement in &statements {
                tx.execute_script(statement).await.map_err(|e| failed(def, e))?;
            }
            unrecord(&mut tx, def.version).await.map_err(|e| failed(def, e))?;
            tx.commit().await.map_err(|e| failed(def, e))?;
            tracing::info!(version = def.version, name = def.name, "migration desfeita");
            done.push(info(def, MigrationState::Pending));
        }
        Ok(done)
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
    /// `pg_advisory_xact_lock` no PostgreSQL (liberado no commit ou rollback).
    async fn begin_locked(&self) -> Result<Tx, DbError> {
        let inner = match &self.db.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.begin_with("BEGIN IMMEDIATE").await.map(TxInner::Sqlite),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => match p.begin().await {
                Ok(mut tx) => sqlx::query("SELECT pg_advisory_xact_lock($1)")
                    .bind(PG_LOCK_KEY)
                    .execute(&mut *tx)
                    .await
                    .map(|_| TxInner::Postgres(tx)),
                Err(e) => Err(e),
            },
        }
        .map_err(|e| DbError::driver(format!("transação de migration em {}", self.db.masked_url()), e))?;
        Ok(Tx { inner })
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

fn info(def: &MigrationDef, state: MigrationState) -> MigrationInfo {
    MigrationInfo::new(def.version, def.name, state)
}

fn invalid(def: &MigrationDef, message: String) -> DbError {
    DbError::InvalidDefinition { version: def.version, name: def.name.to_owned(), message }
}

fn failed(def: &MigrationDef, source: impl Into<crate::error::Source>) -> DbError {
    DbError::MigrationFailed { version: def.version, name: def.name.to_owned(), source: source.into() }
}
