//! A tabela `rors_jobs` e as consultas, com SQL fixo e parâmetros nos dois dialetos.

use std::time::Duration;

use rors_core::{FailedJob, QueueStatus};
use rors_record::__private::sql::{Sql, param};
use rors_record::__private::{Param, Row};
use rors_record::{Db, DbError, Executor, FromRow, Migration};

use crate::EnqueueError;

/// Tabela dos jobs.
pub const JOBS_TABLE: &str = "rors_jobs";

/// Maior mensagem de erro guardada em `last_error`.
const MAX_ERROR_CHARS: usize = 2000;

/// Cria a tabela `rors_jobs` numa migration da aplicação:
///
/// ```ignore
/// #[migration("20261207140000_create_rors_jobs")]
/// fn create_rors_jobs(m: &mut Migration) {
///     rors::jobs::create_jobs_table(m);
/// }
/// ```
pub fn create_jobs_table(m: &mut Migration) {
    m.create_table(JOBS_TABLE, |t| {
        t.string("queue");
        t.string("name");
        t.text("payload");
        t.big_integer("attempts");
        t.big_integer("max_attempts");
        // Milissegundos desde 1970.
        t.big_integer("run_at");
        t.big_integer("locked_at").nullable();
        t.string("locked_by").nullable();
        t.text("last_error").nullable();
        t.big_integer("failed_at").nullable();
        t.big_integer("created_at");
    });
    m.add_index(JOBS_TABLE, &["queue", "run_at"]);
    m.add_index(JOBS_TABLE, &["failed_at"]);
}

fn query(sqlite: &'static str, postgres: &'static str, params: Vec<Param>) -> Sql {
    Sql::__new(sqlite, postgres, params)
}

/// Agora, em milissegundos desde 1970.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

pub(crate) async fn insert<'e>(
    exec: impl Executor<'e>,
    queue: &str,
    name: &str,
    payload: &str,
    max_attempts: u32,
    delay: Duration,
) -> Result<i64, EnqueueError> {
    let now = now_ms();
    let id = query(
        "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at) VALUES (?, ?, ?, 0, ?, ?, ?) RETURNING id",
        "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at) VALUES ($1, $2, $3, 0, $4, $5, $6) RETURNING id",
        vec![
            param(queue),
            param(name),
            param(payload),
            param(&i64::from(max_attempts)),
            param(&now.saturating_add(ms(delay))),
            param(&(now / 1000)),
        ],
    )
    .fetch_scalar::<i64>(exec)
    .await?;
    Ok(id)
}

/// Um job reservado por um worker.
#[derive(Debug)]
pub(crate) struct Claimed {
    pub id: i64,
    pub name: String,
    pub payload: String,
    /// Tentativas, contando a atual.
    pub attempts: i64,
    pub max_attempts: i64,
}

impl FromRow for Claimed {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self {
            id: row.get(JOBS_TABLE, "id")?,
            name: row.get(JOBS_TABLE, "name")?,
            payload: row.get(JOBS_TABLE, "payload")?,
            attempts: row.get(JOBS_TABLE, "attempts")?,
            max_attempts: row.get(JOBS_TABLE, "max_attempts")?,
        })
    }
}

/// Reserva o próximo job pronto da fila `queue` (ou de qualquer fila, com `None`). Um job
/// reservado há mais de `lock_timeout` é de um worker que caiu e pode ser reservado de novo.
pub(crate) async fn claim(
    db: &Db,
    queue: Option<&str>,
    worker: &str,
    lock_timeout: Duration,
) -> Result<Option<Claimed>, DbError> {
    let now = now_ms();
    let stale = now.saturating_sub(ms(lock_timeout));
    let sql = match queue {
        Some(queue) => query(
            "UPDATE rors_jobs SET locked_at = ?, locked_by = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = ? AND failed_at IS NULL AND run_at <= ? AND (locked_at IS NULL OR locked_at < ?) ORDER BY run_at, id LIMIT 1) RETURNING id, name, payload, attempts, max_attempts",
            "UPDATE rors_jobs SET locked_at = $1, locked_by = $2, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = $3 AND failed_at IS NULL AND run_at <= $4 AND (locked_at IS NULL OR locked_at < $5) ORDER BY run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id, name, payload, attempts, max_attempts",
            vec![param(&now), param(worker), param(queue), param(&now), param(&stale)],
        ),
        None => query(
            "UPDATE rors_jobs SET locked_at = ?, locked_by = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE failed_at IS NULL AND run_at <= ? AND (locked_at IS NULL OR locked_at < ?) ORDER BY run_at, id LIMIT 1) RETURNING id, name, payload, attempts, max_attempts",
            "UPDATE rors_jobs SET locked_at = $1, locked_by = $2, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE failed_at IS NULL AND run_at <= $3 AND (locked_at IS NULL OR locked_at < $4) ORDER BY run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id, name, payload, attempts, max_attempts",
            vec![param(&now), param(worker), param(&now), param(&stale)],
        ),
    };
    sql.fetch_optional(db).await
}

/// Sucesso: o job sai da tabela. Só o worker que o reservou o apaga.
pub(crate) async fn complete(db: &Db, id: i64, worker: &str) -> Result<(), DbError> {
    query(
        "DELETE FROM rors_jobs WHERE id = ? AND locked_by = ?",
        "DELETE FROM rors_jobs WHERE id = $1 AND locked_by = $2",
        vec![param(&id), param(worker)],
    )
    .execute(db)
    .await
    .map(|_| ())
}

/// Desligamento: devolve à fila, prontos e sem gastar a tentativa, os jobs que este worker
/// interrompeu. Devolve quantos.
pub(crate) async fn release(db: &Db, worker: &str) -> Result<u64, DbError> {
    query(
        "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END WHERE locked_by = ? AND failed_at IS NULL",
        "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END WHERE locked_by = $1 AND failed_at IS NULL",
        vec![param(worker)],
    )
    .execute(db)
    .await
}

/// Corta a mensagem de erro no tamanho guardado em `last_error` (e mostrado no log).
pub(crate) fn truncate(error: &str) -> String {
    error.chars().take(MAX_ERROR_CHARS).collect()
}

/// Falha: volta à fila em `retry_at`, ou, sem tentativas, fica como falho.
pub(crate) async fn fail(
    db: &Db,
    job: &Claimed,
    worker: &str,
    error: &str,
    retry_at: Option<i64>,
) -> Result<(), DbError> {
    let error = truncate(error);
    let sql = match retry_at {
        Some(at) => query(
            "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, run_at = ?, last_error = ? WHERE id = ? AND locked_by = ?",
            "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, run_at = $1, last_error = $2 WHERE id = $3 AND locked_by = $4",
            vec![param(&at), param(error.as_str()), param(&job.id), param(worker)],
        ),
        None => query(
            "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, failed_at = ?, last_error = ? WHERE id = ? AND locked_by = ?",
            "UPDATE rors_jobs SET locked_at = NULL, locked_by = NULL, failed_at = $1, last_error = $2 WHERE id = $3 AND locked_by = $4",
            vec![param(&(now_ms() / 1000)), param(error.as_str()), param(&job.id), param(worker)],
        ),
    };
    sql.execute(db).await.map(|_| ())
}

struct StatusRow(QueueStatus);

impl FromRow for StatusRow {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        let count = |column: &str| -> Result<u64, DbError> {
            let value: Option<i64> = row.get(JOBS_TABLE, column)?;
            Ok(u64::try_from(value.unwrap_or(0)).unwrap_or(0))
        };
        Ok(Self(
            QueueStatus::new(
                row.get::<String>(JOBS_TABLE, "queue")?,
                count("ready")?,
                count("scheduled")?,
                count("running")?,
                count("failed")?,
            )
            .with_oldest_ready_at_ms(row.get::<Option<i64>>(JOBS_TABLE, "oldest_ready")?),
        ))
    }
}

pub(crate) async fn status(db: &Db) -> Result<Vec<QueueStatus>, DbError> {
    let now = now_ms();
    let rows: Vec<StatusRow> = query(
        "SELECT queue, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= ? THEN 1 ELSE 0 END) AS ready, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at > ? THEN 1 ELSE 0 END) AS scheduled, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NOT NULL THEN 1 ELSE 0 END) AS running, \
         SUM(CASE WHEN failed_at IS NOT NULL THEN 1 ELSE 0 END) AS failed, \
         MIN(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= ? THEN run_at END) AS oldest_ready \
         FROM rors_jobs GROUP BY queue ORDER BY queue",
        "SELECT queue, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= $1 THEN 1 ELSE 0 END)::BIGINT AS ready, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at > $2 THEN 1 ELSE 0 END)::BIGINT AS scheduled, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NOT NULL THEN 1 ELSE 0 END)::BIGINT AS running, \
         SUM(CASE WHEN failed_at IS NOT NULL THEN 1 ELSE 0 END)::BIGINT AS failed, \
         MIN(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= $3 THEN run_at END) AS oldest_ready \
         FROM rors_jobs GROUP BY queue ORDER BY queue",
        vec![param(&now), param(&now), param(&now)],
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

struct FailedRow(FailedJob);

impl FromRow for FailedRow {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(FailedJob::new(
            row.get(JOBS_TABLE, "id")?,
            row.get::<String>(JOBS_TABLE, "queue")?,
            row.get::<String>(JOBS_TABLE, "name")?,
            row.get(JOBS_TABLE, "attempts")?,
            row.get::<Option<String>>(JOBS_TABLE, "last_error")?.unwrap_or_default(),
            row.get::<Option<i64>>(JOBS_TABLE, "failed_at")?.unwrap_or_default(),
        )))
    }
}

pub(crate) async fn failed(db: &Db, limit: u32) -> Result<Vec<FailedJob>, DbError> {
    let rows: Vec<FailedRow> = query(
        "SELECT id, queue, name, attempts, last_error, failed_at FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT ?",
        "SELECT id, queue, name, attempts, last_error, failed_at FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT $1",
        vec![param(&i64::from(limit))],
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

pub(crate) async fn retry(db: &Db, id: i64) -> Result<bool, DbError> {
    let changed = query(
        "UPDATE rors_jobs SET failed_at = NULL, attempts = 0, run_at = ?, last_error = NULL, locked_at = NULL, locked_by = NULL WHERE id = ? AND failed_at IS NOT NULL",
        "UPDATE rors_jobs SET failed_at = NULL, attempts = 0, run_at = $1, last_error = NULL, locked_at = NULL, locked_by = NULL WHERE id = $2 AND failed_at IS NOT NULL",
        vec![param(&now_ms()), param(&id)],
    )
    .execute(db)
    .await?;
    Ok(changed > 0)
}

pub(crate) async fn discard(db: &Db, id: i64) -> Result<bool, DbError> {
    let changed = query(
        "DELETE FROM rors_jobs WHERE id = ? AND failed_at IS NOT NULL",
        "DELETE FROM rors_jobs WHERE id = $1 AND failed_at IS NOT NULL",
        vec![param(&id)],
    )
    .execute(db)
    .await?;
    Ok(changed > 0)
}
