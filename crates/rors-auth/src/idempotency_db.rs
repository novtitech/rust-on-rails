//! `Idempotency-Key` no banco (`web.idempotency.store = "database"`, ADR 0202): tabela
//! `rors_idempotency`, compartilhada entre instâncias e indexada pelo SHA-256 do escopo.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rors_record::__private::sql::{Sql, param};
use rors_record::__private::{Param, Row};
use rors_record::{Db, DbError, FromRow, Migration};
use rors_web::{Claim, IdempotencyFuture, IdempotencyStore, IdempotencyStoreError, StoredResponse};

/// Tabela das chaves de idempotência.
pub const IDEMPOTENCY_TABLE: &str = "rors_idempotency";

/// A cada quantas reservas as chaves vencidas são apagadas.
const PURGE_EVERY: u64 = 100;

const RUNNING: &str = "running";
const DONE: &str = "done";

/// Cria a tabela `rors_idempotency` numa migration da aplicação:
///
/// ```ignore
/// #[migration("20261209120000_create_rors_idempotency")]
/// fn create_rors_idempotency(m: &mut Migration) {
///     rors::idempotency::create_idempotency_table(m);
/// }
/// ```
pub fn create_idempotency_table(m: &mut Migration) {
    m.create_table(IDEMPOTENCY_TABLE, |t| {
        // SHA-256 (hexadecimal) de método, caminho, chave e credenciais: o banco não vê nenhum deles.
        t.string("scope").unique();
        // SHA-256 (hexadecimal) do corpo da requisição.
        t.string("request_hash");
        // `running` (em execução) ou `done` (resposta guardada).
        t.string("state");
        t.integer("status").nullable();
        t.text("headers").nullable();
        t.binary("body").nullable();
        // Segundos desde a época: fim da reserva (`running`) ou da resposta guardada (`done`).
        t.big_integer("expires_at");
    });
    m.add_index(IDEMPOTENCY_TABLE, &["expires_at"]);
}

/// Chaves e respostas na tabela `rors_idempotency`. A reserva é um `INSERT … ON CONFLICT DO
/// NOTHING`: entre instâncias, só uma executa a mesma chave. As vencidas são apagadas de tempos
/// em tempos, fora da requisição.
#[derive(Debug)]
pub struct DbIdempotencyStore {
    db: Db,
    claims: AtomicU64,
}

impl DbIdempotencyStore {
    /// Armazenamento no banco `db`.
    pub fn new(db: Db) -> Self {
        Self { db, claims: AtomicU64::new(0) }
    }

    /// Apaga as chaves vencidas e devolve quantas eram.
    ///
    /// # Errors
    ///
    /// Falha do banco.
    pub async fn purge_expired(&self) -> Result<u64, DbError> {
        purge(&self.db).await
    }
}

async fn purge(db: &Db) -> Result<u64, DbError> {
    query(
        "DELETE FROM rors_idempotency WHERE expires_at <= ?",
        "DELETE FROM rors_idempotency WHERE expires_at <= $1",
        vec![param(&now_secs())],
    )
    .execute(db)
    .await
}

fn query(sqlite: &'static str, postgres: &'static str, params: Vec<Param>) -> Sql {
    Sql::__new(sqlite, postgres, params)
}

fn store_error(e: DbError) -> IdempotencyStoreError {
    IdempotencyStoreError::new(format!(
        "rors_idempotency: {e} (a tabela existe? crie-a com `rors::idempotency::create_idempotency_table` numa migration e rode `rors db migrate`)"
    ))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn deadline(after: Duration) -> i64 {
    now_secs().saturating_add(i64::try_from(after.as_secs()).unwrap_or(i64::MAX))
}

/// Linha de `rors_idempotency`.
struct Stored {
    request_hash: String,
    state: String,
    status: Option<i32>,
    headers: Option<String>,
    body: Option<Vec<u8>>,
}

impl FromRow for Stored {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self {
            request_hash: row.get(IDEMPOTENCY_TABLE, "request_hash")?,
            state: row.get(IDEMPOTENCY_TABLE, "state")?,
            status: row.get(IDEMPOTENCY_TABLE, "status")?,
            headers: row.get(IDEMPOTENCY_TABLE, "headers")?,
            body: row.get(IDEMPOTENCY_TABLE, "body")?,
        })
    }
}

impl Stored {
    /// O que a linha diz para uma requisição com o corpo `request`.
    fn claim(self, request: &str) -> Claim {
        if self.request_hash != request {
            return Claim::Mismatch;
        }
        if self.state != DONE {
            return Claim::Running;
        }
        let response = self.status.and_then(|s| u16::try_from(s).ok()).and_then(|status| {
            let headers = serde_json::from_str(self.headers.as_deref()?).ok()?;
            Some(StoredResponse { status, headers, body: self.body.unwrap_or_default() })
        });
        // Uma resposta ilegível (gravada à mão, por outra versão) não é repetida nem libera a
        // chave: a operação já executou, e executar de novo é o que a chave existe para evitar.
        response.map_or_else(
            || {
                tracing::warn!(target: "rors.idempotency", "resposta ilegível em rors_idempotency; tratada como em andamento até vencer");
                Claim::Running
            },
            Claim::Done,
        )
    }
}

impl IdempotencyStore for DbIdempotencyStore {
    fn claim<'a>(&'a self, scope: &'a str, request: &'a str, lease: Duration) -> IdempotencyFuture<'a, Claim> {
        Box::pin(async move {
            let now = now_secs();
            // Uma linha vencida (reserva abandonada, resposta antiga) não segura a chave.
            query(
                "DELETE FROM rors_idempotency WHERE scope = ? AND expires_at <= ?",
                "DELETE FROM rors_idempotency WHERE scope = $1 AND expires_at <= $2",
                vec![param(scope), param(&now)],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            let inserted = query(
                "INSERT INTO rors_idempotency (scope, request_hash, state, expires_at) VALUES (?, ?, ?, ?) ON CONFLICT (scope) DO NOTHING",
                "INSERT INTO rors_idempotency (scope, request_hash, state, expires_at) VALUES ($1, $2, $3, $4) ON CONFLICT (scope) DO NOTHING",
                vec![param(scope), param(request), param(RUNNING), param(&deadline(lease))],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            if self.claims.fetch_add(1, Ordering::Relaxed).is_multiple_of(PURGE_EVERY) {
                let db = self.db.clone();
                tokio::spawn(async move {
                    if let Err(e) = purge(&db).await {
                        tracing::warn!(target: "rors.idempotency", error = %e, "não foi possível apagar as chaves vencidas");
                    }
                });
            }
            if inserted > 0 {
                return Ok(Claim::Claimed);
            }
            let row: Option<Stored> = query(
                "SELECT request_hash, state, status, headers, body FROM rors_idempotency WHERE scope = ?",
                "SELECT request_hash, state, status, headers, body FROM rors_idempotency WHERE scope = $1",
                vec![param(scope)],
            )
            .fetch_optional(&self.db)
            .await
            .map_err(store_error)?;
            // Sem linha, a outra requisição acabou de liberar a chave: `409`, e a nova tentativa
            // do cliente reserva.
            Ok(row.map_or(Claim::Running, |row| row.claim(request)))
        })
    }

    fn complete<'a>(
        &'a self,
        scope: &'a str,
        response: &'a StoredResponse,
        ttl: Duration,
    ) -> IdempotencyFuture<'a, ()> {
        Box::pin(async move {
            let headers = serde_json::to_string(&response.headers)
                .map_err(|e| IdempotencyStoreError::new(format!("cabeçalhos da resposta: {e}")))?;
            query(
                "UPDATE rors_idempotency SET state = ?, status = ?, headers = ?, body = ?, expires_at = ? WHERE scope = ? AND state = ?",
                "UPDATE rors_idempotency SET state = $1, status = $2, headers = $3, body = $4, expires_at = $5 WHERE scope = $6 AND state = $7",
                vec![
                    param(DONE),
                    param(&i32::from(response.status)),
                    param(headers.as_str()),
                    param(response.body.as_slice()),
                    param(&deadline(ttl)),
                    param(scope),
                    param(RUNNING),
                ],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }

    fn release<'a>(&'a self, scope: &'a str) -> IdempotencyFuture<'a, ()> {
        Box::pin(async move {
            query(
                "DELETE FROM rors_idempotency WHERE scope = ? AND state = ?",
                "DELETE FROM rors_idempotency WHERE scope = $1 AND state = $2",
                vec![param(scope), param(RUNNING)],
            )
            .execute(&self.db)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }
}
