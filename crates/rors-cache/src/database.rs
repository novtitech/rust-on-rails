//! O serviço `database` (ADR 0463): os valores na tabela `rors_cache` do banco da aplicação,
//! compartilhados entre as instâncias, com SQL fixo e parâmetros nos dois dialetos.

use std::sync::atomic::{AtomicU64, Ordering};

use rors_record::__private::Row;
use rors_record::__private::sql::{Sql, param};
use rors_record::{Db, DbError, FromRow, Migration};

/// Tabela dos valores do serviço `database`.
pub const CACHE_TABLE: &str = "rors_cache";

/// A cada quantas gravações deste processo os valores vencidos e os que passam de
/// `cache.max_entries` saem da tabela.
pub(crate) const PURGE_EVERY: u64 = 256;

/// Cria a tabela `rors_cache` numa migration da aplicação, para `cache.store = "database"`:
///
/// ```ignore
/// #[migration("20261224120000_create_rors_cache")]
/// fn create_rors_cache(m: &mut Migration) {
///     rors::cache::create_cache_table(m);
/// }
/// ```
pub fn create_cache_table(m: &mut Migration) {
    m.create_table(CACHE_TABLE, |t| {
        t.string("cache_key").unique();
        // O valor em JSON.
        t.text("value");
        // Milissegundos desde 1970.
        t.big_integer("expires_at");
    });
    m.add_index(CACHE_TABLE, &["expires_at"]);
}

/// Os valores na tabela `rors_cache`.
pub(crate) struct Database {
    db: Db,
    /// `cache.max_entries`: na purga, ficam só os que vencem por último.
    max_entries: i64,
    writes: AtomicU64,
}

impl Database {
    pub(crate) fn new(db: Db, max_entries: usize) -> Self {
        Self { db, max_entries: i64::try_from(max_entries).unwrap_or(i64::MAX), writes: AtomicU64::new(0) }
    }

    /// O JSON guardado em `key`, se não venceu em `now_ms`.
    pub(crate) async fn get(&self, key: &str, now_ms: i64) -> Result<Option<String>, DbError> {
        let row: Option<Value> = query(
            "SELECT value FROM rors_cache WHERE cache_key = ? AND expires_at > ?",
            "SELECT value FROM rors_cache WHERE cache_key = $1 AND expires_at > $2",
            vec![param(key), param(&now_ms)],
        )
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(|Value(json)| json))
    }

    /// Guarda `json` em `key` até `expires_ms`. A cada [`PURGE_EVERY`] gravações, os vencidos
    /// em `now_ms` e os que passam de `max_entries` saem da tabela; uma falha nisso não desfaz
    /// a gravação.
    pub(crate) async fn put(&self, key: &str, json: &str, now_ms: i64, expires_ms: i64) -> Result<(), DbError> {
        query(
            "INSERT INTO rors_cache (cache_key, value, expires_at) VALUES (?, ?, ?) \
             ON CONFLICT (cache_key) DO UPDATE SET value = excluded.value, expires_at = excluded.expires_at",
            "INSERT INTO rors_cache (cache_key, value, expires_at) VALUES ($1, $2, $3) \
             ON CONFLICT (cache_key) DO UPDATE SET value = excluded.value, expires_at = excluded.expires_at",
            vec![param(key), param(json), param(&expires_ms)],
        )
        .execute(&self.db)
        .await?;
        if self.writes.fetch_add(1, Ordering::Relaxed) % PURGE_EVERY == PURGE_EVERY - 1
            && let Err(error) = self.purge(now_ms).await
        {
            tracing::warn!(%error, "o cache não conseguiu tirar os valores vencidos da tabela `rors_cache`");
        }
        Ok(())
    }

    /// Tira `key`; devolve se o valor ainda não tinha vencido em `now_ms`.
    pub(crate) async fn delete(&self, key: &str, now_ms: i64) -> Result<bool, DbError> {
        let removed: Option<Expires> = query(
            "DELETE FROM rors_cache WHERE cache_key = ? RETURNING expires_at",
            "DELETE FROM rors_cache WHERE cache_key = $1 RETURNING expires_at",
            vec![param(key)],
        )
        .fetch_optional(&self.db)
        .await?;
        Ok(removed.is_some_and(|Expires(at)| at > now_ms))
    }

    /// Tira os vencidos e, se ainda passa de `max_entries`, os que venceriam antes, como o
    /// `memory` faz quando enche. Roda só a cada [`PURGE_EVERY`] gravações: entre uma e outra,
    /// a tabela pode passar do limite por algumas linhas.
    async fn purge(&self, now_ms: i64) -> Result<(), DbError> {
        query(
            "DELETE FROM rors_cache WHERE expires_at <= ?",
            "DELETE FROM rors_cache WHERE expires_at <= $1",
            vec![param(&now_ms)],
        )
        .execute(&self.db)
        .await?;
        query(
            "DELETE FROM rors_cache WHERE id IN \
             (SELECT id FROM rors_cache ORDER BY expires_at DESC, id DESC LIMIT -1 OFFSET ?)",
            "DELETE FROM rors_cache WHERE id IN \
             (SELECT id FROM rors_cache ORDER BY expires_at DESC, id DESC OFFSET $1)",
            vec![param(&self.max_entries)],
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }
}

fn query(sqlite: &'static str, postgres: &'static str, params: Vec<rors_record::__private::Param>) -> Sql {
    Sql::__new(sqlite, postgres, params)
}

struct Value(String);

impl FromRow for Value {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(row.get(CACHE_TABLE, "value")?))
    }
}

struct Expires(i64);

impl FromRow for Expires {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(row.get(CACHE_TABLE, "expires_at")?))
    }
}
