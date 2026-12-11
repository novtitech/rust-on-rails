//! Ids das entregas de webhook no banco (`web.webhook_deliveries = "database"`, ADR 0362):
//! tabela `rors_webhook_deliveries`, compartilhada entre instâncias.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rors_record::__private::Param;
use rors_record::__private::sql::{Sql, param};
use rors_record::{Db, DbError, Migration};
use rors_web::webhook::{DeliveriesFuture, WebhookDeliveries, WebhookDeliveriesError};

/// Tabela dos ids das entregas de webhook.
pub const WEBHOOK_DELIVERIES_TABLE: &str = "rors_webhook_deliveries";

/// A cada quantas entregas os ids vencidos são apagados.
const PURGE_EVERY: u64 = 100;

/// Cria a tabela `rors_webhook_deliveries` numa migration da aplicação:
///
/// ```ignore
/// #[migration("20261211150000_create_rors_webhook_deliveries")]
/// fn create_rors_webhook_deliveries(m: &mut Migration) {
///     rors::webhook::create_webhook_deliveries_table(m);
/// }
/// ```
pub fn create_webhook_deliveries_table(m: &mut Migration) {
    m.create_table(WEBHOOK_DELIVERIES_TABLE, |t| {
        // O `WebhookSource::NAME` da fonte.
        t.string("source").limit(64);
        // O id do evento, como quem envia o mandou (até 255 bytes).
        t.string("event_id").limit(255);
        // Segundos desde a época: até quando o id é lembrado.
        t.big_integer("expires_at");
    });
    m.add_unique_index(WEBHOOK_DELIVERIES_TABLE, &["source", "event_id"]);
    m.add_index(WEBHOOK_DELIVERIES_TABLE, &["expires_at"]);
}

/// Os ids na tabela `rors_webhook_deliveries`. A primeira entrega é um `INSERT … ON CONFLICT`
/// que só reaproveita a linha vencida: entre instâncias, só uma recebe `true`.
#[derive(Debug)]
pub struct DbWebhookDeliveries {
    db: Db,
    seen: AtomicU64,
}

impl DbWebhookDeliveries {
    /// Armazenamento no banco `db`.
    pub fn new(db: Db) -> Self {
        Self { db, seen: AtomicU64::new(0) }
    }

    /// Apaga os ids vencidos e devolve quantos eram.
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
        "DELETE FROM rors_webhook_deliveries WHERE expires_at <= ?",
        "DELETE FROM rors_webhook_deliveries WHERE expires_at <= $1",
        vec![param(&now_secs())],
    )
    .execute(db)
    .await
}

fn query(sqlite: &'static str, postgres: &'static str, params: Vec<Param>) -> Sql {
    Sql::__new(sqlite, postgres, params)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl WebhookDeliveries for DbWebhookDeliveries {
    fn first<'a>(&'a self, source: &'a str, event: &'a str, remember: Duration) -> DeliveriesFuture<'a> {
        Box::pin(async move {
            let now = now_secs();
            let until = now.saturating_add(i64::try_from(remember.as_secs()).unwrap_or(i64::MAX));
            // A linha vencida é reaproveitada (o id volta a ser novo); a viva não muda, e
            // nenhuma linha é afetada.
            let affected = query(
                "INSERT INTO rors_webhook_deliveries (source, event_id, expires_at) VALUES (?, ?, ?) \
                 ON CONFLICT (source, event_id) DO UPDATE SET expires_at = excluded.expires_at \
                 WHERE rors_webhook_deliveries.expires_at <= ?",
                "INSERT INTO rors_webhook_deliveries (source, event_id, expires_at) VALUES ($1, $2, $3) \
                 ON CONFLICT (source, event_id) DO UPDATE SET expires_at = excluded.expires_at \
                 WHERE rors_webhook_deliveries.expires_at <= $4",
                vec![param(source), param(event), param(&until), param(&now)],
            )
            .execute(&self.db)
            .await
            .map_err(|e| {
                WebhookDeliveriesError::new(format!(
                    "rors_webhook_deliveries: {e} (a tabela existe? crie-a com `rors::webhook::create_webhook_deliveries_table` numa migration e rode `rors db migrate`)"
                ))
            })?;
            if self.seen.fetch_add(1, Ordering::Relaxed).is_multiple_of(PURGE_EVERY) {
                let db = self.db.clone();
                tokio::spawn(async move {
                    if let Err(e) = purge(&db).await {
                        tracing::warn!(target: "rors.webhook", error = %e, "não foi possível apagar os ids vencidos");
                    }
                });
            }
            Ok(affected > 0)
        })
    }
}
