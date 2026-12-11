//! Sessões no banco (`security.session.store = "database"`, ADR 0019): tabela `rors_sessions`,
//! indexada pelo SHA-256 do token.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rors_record::__private::sql::{Sql, param};
use rors_record::__private::{Param, Row};
use rors_record::{Db, DbError, FromRow, Migration};
use rors_web::{SessionData, SessionStore, SessionStoreError, StoreFuture};

/// Tabela das sessões.
pub const SESSIONS_TABLE: &str = "rors_sessions";

/// A cada quantas sessões criadas as expiradas são apagadas.
const PURGE_EVERY: u64 = 100;

/// Cria a tabela `rors_sessions` numa migration da aplicação:
///
/// ```ignore
/// #[migration("20261207120000_create_rors_sessions")]
/// fn create_rors_sessions(m: &mut Migration) {
///     rors::auth::create_sessions_table(m);
/// }
/// ```
pub fn create_sessions_table(m: &mut Migration) {
    m.create_table(SESSIONS_TABLE, |t| {
        // SHA-256 do token em hexadecimal: o banco nunca vê o token.
        t.string("token_hash").unique();
        // `text`: o `subject` aceita até 256 bytes, mais que o `VARCHAR(255)` de `string`.
        t.text("subject").nullable();
        t.text("data");
        t.big_integer("created_at");
        t.big_integer("last_seen_at");
    });
    m.add_index(SESSIONS_TABLE, &["subject"]);
    m.add_index(SESSIONS_TABLE, &["last_seen_at"]);
    m.add_index(SESSIONS_TABLE, &["created_at"]);
}

/// Sessões na tabela `rors_sessions`. As expiradas são apagadas de tempos em tempos, quando
/// sessões novas são criadas.
#[derive(Debug)]
pub struct DbSessionStore {
    db: Db,
    idle: i64,
    max_age: i64,
    created: AtomicU64,
}

impl DbSessionStore {
    /// Armazenamento no banco `db`, com os prazos da aplicação (para apagar as expiradas).
    ///
    /// Use os mesmos `security.session.idle_timeout` e `max_age` da configuração: prazos menores
    /// apagariam sessões que o middleware ainda aceita. Um prazo zero desliga a limpeza.
    pub fn new(db: Db, idle: Duration, max_age: Duration) -> Self {
        let secs = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
        Self { db, idle: secs(idle), max_age: secs(max_age), created: AtomicU64::new(0) }
    }

    /// Apaga as sessões expiradas e devolve quantas eram.
    ///
    /// # Errors
    ///
    /// Falha do banco.
    pub async fn purge_expired(&self) -> Result<u64, DbError> {
        purge(&self.db, self.idle, self.max_age).await
    }
}

/// Dois `DELETE`, cada um sobre uma coluna indexada (um `OR` varreria a tabela).
async fn purge(db: &Db, idle: i64, max_age: i64) -> Result<u64, DbError> {
    if idle <= 0 || max_age <= 0 {
        return Ok(0);
    }
    let now = now_secs();
    let idle = query(
        "DELETE FROM rors_sessions WHERE last_seen_at < ?",
        "DELETE FROM rors_sessions WHERE last_seen_at < $1",
        vec![param(&now.saturating_sub(idle))],
    )
    .execute(db)
    .await?;
    let old = query(
        "DELETE FROM rors_sessions WHERE created_at < ?",
        "DELETE FROM rors_sessions WHERE created_at < $1",
        vec![param(&now.saturating_sub(max_age))],
    )
    .execute(db)
    .await?;
    Ok(idle.saturating_add(old))
}

fn query(sqlite: &'static str, postgres: &'static str, params: Vec<Param>) -> Sql {
    Sql::__new(sqlite, postgres, params)
}

fn store_error(e: DbError) -> SessionStoreError {
    SessionStoreError::new(format!(
        "rors_sessions: {e} (a tabela existe? crie-a com `rors::auth::create_sessions_table` numa migration e rode `rors db migrate`)"
    ))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Linha de `rors_sessions`; `None` quando `data` é ilegível.
struct StoredSession(Option<SessionData>);

impl FromRow for StoredSession {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        let values: String = row.get(SESSIONS_TABLE, "data")?;
        // Dados ilegíveis (gravados por outra versão, editados à mão) invalidam a sessão inteira:
        // um valor perdido pode ser estado de segurança (falha fechada).
        let Ok(values) = serde_json::from_str(&values) else {
            return Ok(Self(None));
        };
        let mut data = SessionData::default();
        data.values = values;
        data.subject = row.get(SESSIONS_TABLE, "subject")?;
        data.created_at = row.get(SESSIONS_TABLE, "created_at")?;
        data.last_seen_at = row.get(SESSIONS_TABLE, "last_seen_at")?;
        Ok(Self(Some(data)))
    }
}

fn encode(data: &SessionData) -> Result<String, SessionStoreError> {
    serde_json::to_string(&data.values).map_err(|e| SessionStoreError::new(format!("valores da sessão: {e}")))
}

impl SessionStore for DbSessionStore {
    fn load<'a>(&'a self, id: &'a str) -> StoreFuture<'a, Option<SessionData>> {
        Box::pin(async move {
            let row: Option<StoredSession> = query(
                "SELECT subject, data, created_at, last_seen_at FROM rors_sessions WHERE token_hash = ?",
                "SELECT subject, data, created_at, last_seen_at FROM rors_sessions WHERE token_hash = $1",
                vec![param(id)],
            )
            .fetch_optional(&self.db)
            .await
            .map_err(store_error)?;
            match row {
                None => Ok(None),
                Some(StoredSession(Some(data))) => Ok(Some(data)),
                Some(StoredSession(None)) => {
                    tracing::warn!("sessão com dados ilegíveis em rors_sessions; tratada como inexistente");
                    Ok(None)
                }
            }
        })
    }

    fn create<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            let values = encode(data)?;
            query(
                "INSERT INTO rors_sessions (token_hash, subject, data, created_at, last_seen_at) VALUES (?, ?, ?, ?, ?)",
                "INSERT INTO rors_sessions (token_hash, subject, data, created_at, last_seen_at) VALUES ($1, $2, $3, $4, $5)",
                vec![
                    param(id),
                    param(&data.subject.as_deref()),
                    param(values.as_str()),
                    param(&data.created_at),
                    param(&data.last_seen_at),
                ],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            // Na primeira criação depois do boot e a cada `PURGE_EVERY`, fora da requisição: o
            // login não espera, e uma falha só gera aviso.
            if self.created.fetch_add(1, Ordering::Relaxed).is_multiple_of(PURGE_EVERY) {
                let (db, idle, max_age) = (self.db.clone(), self.idle, self.max_age);
                tokio::spawn(async move {
                    if let Err(e) = purge(&db, idle, max_age).await {
                        tracing::warn!(error = %e, "não foi possível apagar as sessões expiradas");
                    }
                });
            }
            Ok(())
        })
    }

    fn update<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, bool> {
        Box::pin(async move {
            let values = encode(data)?;
            let changed = query(
                "UPDATE rors_sessions SET subject = ?, data = ?, created_at = ?, last_seen_at = ? WHERE token_hash = ?",
                "UPDATE rors_sessions SET subject = $1, data = $2, created_at = $3, last_seen_at = $4 WHERE token_hash = $5",
                vec![
                    param(&data.subject.as_deref()),
                    param(values.as_str()),
                    param(&data.created_at),
                    param(&data.last_seen_at),
                    param(id),
                ],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            Ok(changed > 0)
        })
    }

    fn delete<'a>(&'a self, id: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            query(
                "DELETE FROM rors_sessions WHERE token_hash = ?",
                "DELETE FROM rors_sessions WHERE token_hash = $1",
                vec![param(id)],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }

    fn delete_subject<'a>(&'a self, subject: &'a str) -> StoreFuture<'a, u64> {
        Box::pin(async move {
            query(
                "DELETE FROM rors_sessions WHERE subject = ?",
                "DELETE FROM rors_sessions WHERE subject = $1",
                vec![param(subject)],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)
        })
    }
}
