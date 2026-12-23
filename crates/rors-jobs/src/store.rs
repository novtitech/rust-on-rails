//! A tabela `rors_jobs` e as consultas, com SQL fixo e parâmetros nos dois dialetos.

use std::time::Duration;

use rors_core::{FailedJob, QueueStatus};
use rors_record::__private::sql::{Sql, param};
use rors_record::__private::{Param, Row};
use rors_record::{Db, DbError, Executor, FromRow, Migration};

/// Tabela dos jobs.
pub const JOBS_TABLE: &str = "rors_jobs";

/// Tabela do agendador: o último horário enfileirado de cada job com `cron` (ADR 0046).
pub const SCHEDULES_TABLE: &str = "rors_job_schedules";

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

/// Acrescenta à tabela `rors_jobs` as colunas da unicidade (`#[job(unique_for = "…")]`,
/// ADR 0045), numa migration nova da aplicação:
///
/// ```ignore
/// #[migration("20261208090000_add_job_uniqueness")]
/// fn add_job_uniqueness(m: &mut Migration) {
///     rors::jobs::add_job_uniqueness(m);
/// }
/// ```
///
/// Fica separado de [`create_jobs_table`] para que uma aplicação com a tabela já criada só
/// precise de uma migration a mais; uma aplicação nova chama os dois na mesma migration.
pub fn add_job_uniqueness(m: &mut Migration) {
    m.alter_table(JOBS_TABLE, |t| {
        // SHA-256 do nome e do payload, em hexadecimal; `NULL` nos jobs sem unicidade.
        t.string("unique_key").nullable();
        // Até quando (milissegundos desde 1970) a chave bloqueia uma cópia nova.
        t.big_integer("unique_until").nullable();
    });
    m.allow(
        rors_record::Lint::IndexOnExistingTable,
        "`rors_jobs` guarda só os jobs pendentes e os falhos, e a coluna nova está vazia",
    );
    m.add_unique_index(JOBS_TABLE, &["unique_key"]);
}

/// Acrescenta à tabela `rors_jobs` a coluna `priority` (`#[job(priority = N)]`, ADR 0080), numa
/// migration nova da aplicação:
///
/// ```ignore
/// #[migration("20261208110000_add_job_priority")]
/// fn add_job_priority(m: &mut Migration) {
///     rors::jobs::add_job_priority(m);
/// }
/// ```
///
/// Com a coluna, o worker reserva primeiro os jobs de maior prioridade de cada fila; sem ela,
/// na ordem de chegada, e um job com prioridade diferente de zero não é gravado.
pub fn add_job_priority(m: &mut Migration) {
    m.alter_table(JOBS_TABLE, |t| {
        t.big_integer("priority").default(0);
    });
}

/// Acrescenta à tabela `rors_jobs` a coluna `tenant_id` (ADR 0390), numa migration nova da
/// aplicação:
///
/// ```ignore
/// #[migration("20261212090000_add_job_tenant")]
/// fn add_job_tenant(m: &mut Migration) {
///     rors::jobs::add_job_tenant(m);
/// }
/// ```
///
/// Com a coluna, o job enfileirado dentro de `rors::record::tenant::with_tenant` (uma
/// requisição com tenant, ADR 0389) grava o tenant, e o worker o executa no mesmo escopo. Sem
/// ela, enfileirar dentro de um escopo de tenant falha (`RORS-JOB-010`), em vez de rodar o job
/// sem tenant.
pub fn add_job_tenant(m: &mut Migration) {
    m.alter_table(JOBS_TABLE, |t| {
        t.big_integer("tenant_id").nullable();
    });
}

/// Cria a tabela `rors_job_schedules` do agendador (`#[job(cron = "…")]`, ADR 0046), numa
/// migration da aplicação:
///
/// ```ignore
/// #[migration("20261208100000_create_rors_job_schedules")]
/// fn create_rors_job_schedules(m: &mut Migration) {
///     rors::jobs::create_job_schedules_table(m);
/// }
/// ```
pub fn create_job_schedules_table(m: &mut Migration) {
    m.create_table(SCHEDULES_TABLE, |t| {
        // O nome do job (`#[job(name = …)]` ou o nome do tipo).
        t.string("name").unique();
        // O último horário enfileirado, em milissegundos desde 1970.
        t.big_integer("last_run_at");
    });
}

/// Chave de unicidade: o mesmo job (nome) com os mesmos dados (payload) e do mesmo tenant
/// (ADR 0390): o job igual de outro tenant não é cópia.
pub(crate) fn unique_key(name: &str, payload: &str, tenant: Option<i64>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(name.as_bytes());
    hasher.update([0]);
    hasher.update(payload.as_bytes());
    // Sem tenant, a mesma chave de antes: os jobs já na fila continuam únicos.
    if let Some(tenant) = tenant {
        hasher.update([0]);
        hasher.update(tenant.to_be_bytes());
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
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

/// O que todo job grava: fila, nome, dados, tentativas, espera e prioridade.
pub(crate) struct NewJob<'a> {
    /// Estáticos: viram rótulos das métricas de jobs (ADR 0112).
    pub(crate) queue: &'static str,
    pub(crate) name: &'static str,
    pub(crate) payload: &'a str,
    pub(crate) max_attempts: u32,
    pub(crate) delay: Duration,
    /// `0` não toca a coluna `priority`: funciona sem a migration de [`add_job_priority`].
    pub(crate) priority: i16,
    /// O tenant do escopo em que o job foi enfileirado (ADR 0390); `None` não toca a coluna
    /// `tenant_id`: funciona sem a migration de [`add_job_tenant`].
    pub(crate) tenant: Option<i64>,
}

/// O tenant que o job leva: o de `with_tenant`. Fora de um escopo, ou em `across_tenants`,
/// nenhum.
pub(crate) fn scope_tenant() -> Option<i64> {
    match rors_core::tenant::current() {
        rors_core::tenant::TenantScope::One(id) => Some(id),
        rors_core::tenant::TenantScope::Missing | rors_core::tenant::TenantScope::All => None,
    }
}

impl NewJob<'_> {
    fn params(&self, now: i64) -> Vec<Param> {
        let mut params = vec![
            param(self.queue),
            param(self.name),
            param(self.payload),
            param(&i64::from(self.max_attempts)),
            param(&now.saturating_add(ms(self.delay))),
            param(&(now / 1000)),
        ];
        if self.priority != 0 {
            params.push(param(&i64::from(self.priority)));
        }
        if let Some(tenant) = self.tenant {
            params.push(param(&tenant));
        }
        params
    }
}

pub(crate) async fn insert<'e>(exec: impl Executor<'e>, job: &NewJob<'_>) -> Result<i64, DbError> {
    let now = now_ms();
    // As colunas opcionais só entram quando usadas: a tabela sem elas continua funcionando.
    let sql = match (job.priority != 0, job.tenant.is_some()) {
        (false, false) => query(
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at) VALUES (?, ?, ?, 0, ?, ?, ?) RETURNING id",
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at) VALUES ($1, $2, $3, 0, $4, $5, $6) RETURNING id",
            job.params(now),
        ),
        (true, false) => query(
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority) VALUES (?, ?, ?, 0, ?, ?, ?, ?) RETURNING id",
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority) VALUES ($1, $2, $3, 0, $4, $5, $6, $7) RETURNING id",
            job.params(now),
        ),
        (false, true) => query(
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, tenant_id) VALUES (?, ?, ?, 0, ?, ?, ?, ?) RETURNING id",
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, tenant_id) VALUES ($1, $2, $3, 0, $4, $5, $6, $7) RETURNING id",
            job.params(now),
        ),
        (true, true) => query(
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, tenant_id) VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?) RETURNING id",
            "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, tenant_id) VALUES ($1, $2, $3, 0, $4, $5, $6, $7, $8) RETURNING id",
            job.params(now),
        ),
    };
    let id = sql.fetch_scalar::<i64>(exec).await?;
    rors_core::job_metrics::enqueued(job.queue, job.name);
    Ok(id)
}

struct JobId(i64);

impl FromRow for JobId {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(row.get(JOBS_TABLE, "id")?))
    }
}

/// Como [`insert`], mas sem criar uma cópia de um job igual ainda na fila: devolve o id do job
/// que já está lá (`None` se a disputa com outras cópias não acabou em três voltas). A chave vale por `unique_for` a partir do enfileiramento e é liberada antes
/// disso quando o job termina (a linha sai da tabela) ou é dado como falho.
pub(crate) async fn insert_unique<'e>(
    exec: impl Executor<'e>,
    job: &NewJob<'_>,
    unique_for: Duration,
) -> Result<Option<i64>, DbError> {
    let name = job.name;
    let key = unique_key(name, job.payload, job.tenant);
    let mut conn = exec.conn();
    // Em algumas voltas: a cópia que bloqueou a inserção pode terminar (e sair da tabela)
    // antes da consulta do id.
    for _ in 0..3 {
        let now = now_ms();
        query(
            "UPDATE rors_jobs SET unique_key = NULL WHERE unique_key = ? AND (unique_until <= ? OR failed_at IS NOT NULL)",
            "UPDATE rors_jobs SET unique_key = NULL WHERE unique_key = $1 AND (unique_until <= $2 OR failed_at IS NOT NULL)",
            vec![param(key.as_str()), param(&now)],
        )
        .execute(conn.__reborrow())
        .await?;
        let mut params = job.params(now);
        params.push(param(key.as_str()));
        params.push(param(&now.saturating_add(ms(unique_for))));
        let sql = match (job.priority != 0, job.tenant.is_some()) {
            (false, false) => query(
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, unique_key, unique_until) VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, unique_key, unique_until) VALUES ($1, $2, $3, 0, $4, $5, $6, $7, $8) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                params,
            ),
            (true, false) => query(
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, unique_key, unique_until) VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?, ?) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, unique_key, unique_until) VALUES ($1, $2, $3, 0, $4, $5, $6, $7, $8, $9) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                params,
            ),
            (false, true) => query(
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, tenant_id, unique_key, unique_until) VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?, ?) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, tenant_id, unique_key, unique_until) VALUES ($1, $2, $3, 0, $4, $5, $6, $7, $8, $9) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                params,
            ),
            (true, true) => query(
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, tenant_id, unique_key, unique_until) VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                "INSERT INTO rors_jobs (queue, name, payload, attempts, max_attempts, run_at, created_at, priority, tenant_id, unique_key, unique_until) VALUES ($1, $2, $3, 0, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT (unique_key) DO NOTHING RETURNING id",
                params,
            ),
        };
        let inserted: Option<JobId> = sql.fetch_optional(conn.__reborrow()).await?;
        if let Some(JobId(id)) = inserted {
            rors_core::job_metrics::enqueued(job.queue, job.name);
            return Ok(Some(id));
        }
        let existing: Option<JobId> = query(
            "SELECT id FROM rors_jobs WHERE unique_key = ?",
            "SELECT id FROM rors_jobs WHERE unique_key = $1",
            vec![param(key.as_str())],
        )
        .fetch_optional(conn.__reborrow())
        .await?;
        if let Some(JobId(id)) = existing {
            tracing::debug!(job = name, id, "job igual já na fila; nenhuma cópia criada");
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Primeira passada do agendador por um job: registra `slot_ms` sem enfileirar (um job novo
/// espera o próximo horário). Devolve se registrou agora.
pub(crate) async fn register_schedule<'e>(exec: impl Executor<'e>, name: &str, slot_ms: i64) -> Result<bool, DbError> {
    let inserted: Option<JobId> = query(
        "INSERT INTO rors_job_schedules (name, last_run_at) VALUES (?, ?) ON CONFLICT (name) DO NOTHING RETURNING id",
        "INSERT INTO rors_job_schedules (name, last_run_at) VALUES ($1, $2) ON CONFLICT (name) DO NOTHING RETURNING id",
        vec![param(name), param(&slot_ms)],
    )
    .fetch_optional(exec)
    .await?;
    Ok(inserted.is_some())
}

/// Avança o último horário de `name` para `slot_ms` se ele ainda não foi enfileirado. Só um
/// processo consegue: os outros encontram o horário já gravado. Devolve se avançou.
pub(crate) async fn advance_schedule<'e>(exec: impl Executor<'e>, name: &str, slot_ms: i64) -> Result<bool, DbError> {
    let changed = query(
        "UPDATE rors_job_schedules SET last_run_at = ? WHERE name = ? AND last_run_at < ?",
        "UPDATE rors_job_schedules SET last_run_at = $1 WHERE name = $2 AND last_run_at < $3",
        vec![param(&slot_ms), param(name), param(&slot_ms)],
    )
    .execute(exec)
    .await?;
    Ok(changed == 1)
}

struct ScheduleRow(String, i64);

impl FromRow for ScheduleRow {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(row.get(SCHEDULES_TABLE, "name")?, row.get(SCHEDULES_TABLE, "last_run_at")?))
    }
}

/// O último horário enfileirado de cada job agendado.
pub(crate) async fn schedule_runs(db: &Db) -> Result<Vec<(String, i64)>, DbError> {
    let rows: Vec<ScheduleRow> = query(
        "SELECT name, last_run_at FROM rors_job_schedules",
        "SELECT name, last_run_at FROM rors_job_schedules",
        vec![],
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.0, r.1)).collect())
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
    /// O tenant gravado com o job (ADR 0390), lido depois da reserva com [`tenant_of`].
    pub tenant: Option<i64>,
}

impl FromRow for Claimed {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self {
            id: row.get(JOBS_TABLE, "id")?,
            name: row.get(JOBS_TABLE, "name")?,
            payload: row.get(JOBS_TABLE, "payload")?,
            attempts: row.get(JOBS_TABLE, "attempts")?,
            max_attempts: row.get(JOBS_TABLE, "max_attempts")?,
            tenant: None,
        })
    }
}

struct JobTenant(Option<i64>);

impl FromRow for JobTenant {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        Ok(Self(row.get(JOBS_TABLE, "tenant_id")?))
    }
}

/// O tenant gravado com o job `id` (só numa tabela com a coluna de [`add_job_tenant`]).
pub(crate) async fn tenant_of(db: &Db, id: i64) -> Result<Option<i64>, DbError> {
    let row: Option<JobTenant> = query(
        "SELECT tenant_id FROM rors_jobs WHERE id = ?",
        "SELECT tenant_id FROM rors_jobs WHERE id = $1",
        vec![param(&id)],
    )
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(|JobTenant(tenant)| tenant))
}

/// A tabela tem a coluna `tenant_id`? Como [`has_priority_column`]: a falha do banco é erro.
pub(crate) async fn has_tenant_column(db: &Db) -> Result<bool, DbError> {
    let probe =
        query("SELECT tenant_id FROM rors_jobs WHERE 1 = 0", "SELECT tenant_id FROM rors_jobs WHERE 1 = 0", vec![]);
    if probe.execute(db).await.is_ok() {
        return Ok(true);
    }
    query("SELECT id FROM rors_jobs WHERE 1 = 0", "SELECT id FROM rors_jobs WHERE 1 = 0", vec![]).execute(db).await?;
    Ok(false)
}

/// Ordem em que o worker reserva os jobs prontos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// Maior `priority` primeiro, depois a ordem de chegada (com [`add_job_priority`]).
    Priority,
    /// Só a ordem de chegada (tabela sem a coluna `priority`).
    Arrival,
}

/// A tabela tem a coluna `priority`? Uma falha do banco, ou a tabela ausente, é erro (e não
/// "sem coluna"), para não ser guardada como resposta.
pub(crate) async fn has_priority_column(db: &Db) -> Result<bool, DbError> {
    let probe =
        query("SELECT priority FROM rors_jobs WHERE 1 = 0", "SELECT priority FROM rors_jobs WHERE 1 = 0", vec![]);
    if probe.execute(db).await.is_ok() {
        return Ok(true);
    }
    // Sem a coluna, a tabela ainda responde; uma falha aqui é do banco ou da tabela.
    query("SELECT id FROM rors_jobs WHERE 1 = 0", "SELECT id FROM rors_jobs WHERE 1 = 0", vec![]).execute(db).await?;
    Ok(false)
}

/// Reserva o próximo job pronto da fila `queue` (ou de qualquer fila, com `None`). Um job
/// reservado há mais de `lock_timeout` é de um worker que caiu e pode ser reservado de novo.
pub(crate) async fn claim(
    db: &Db,
    queue: Option<&str>,
    worker: &str,
    lock_timeout: Duration,
    order: Order,
) -> Result<Option<Claimed>, DbError> {
    let now = now_ms();
    let stale = now.saturating_sub(ms(lock_timeout));
    let sql = match (queue, order) {
        (Some(queue), Order::Priority) => query(
            "UPDATE rors_jobs SET locked_at = ?, locked_by = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = ? AND failed_at IS NULL AND run_at <= ? AND (locked_at IS NULL OR locked_at < ?) ORDER BY priority DESC, run_at, id LIMIT 1) RETURNING id, name, payload, attempts, max_attempts",
            "UPDATE rors_jobs SET locked_at = $1, locked_by = $2, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = $3 AND failed_at IS NULL AND run_at <= $4 AND (locked_at IS NULL OR locked_at < $5) ORDER BY priority DESC, run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id, name, payload, attempts, max_attempts",
            vec![param(&now), param(worker), param(queue), param(&now), param(&stale)],
        ),
        (None, Order::Priority) => query(
            "UPDATE rors_jobs SET locked_at = ?, locked_by = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE failed_at IS NULL AND run_at <= ? AND (locked_at IS NULL OR locked_at < ?) ORDER BY priority DESC, run_at, id LIMIT 1) RETURNING id, name, payload, attempts, max_attempts",
            "UPDATE rors_jobs SET locked_at = $1, locked_by = $2, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE failed_at IS NULL AND run_at <= $3 AND (locked_at IS NULL OR locked_at < $4) ORDER BY priority DESC, run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id, name, payload, attempts, max_attempts",
            vec![param(&now), param(worker), param(&now), param(&stale)],
        ),
        (Some(queue), Order::Arrival) => query(
            "UPDATE rors_jobs SET locked_at = ?, locked_by = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = ? AND failed_at IS NULL AND run_at <= ? AND (locked_at IS NULL OR locked_at < ?) ORDER BY run_at, id LIMIT 1) RETURNING id, name, payload, attempts, max_attempts",
            "UPDATE rors_jobs SET locked_at = $1, locked_by = $2, attempts = attempts + 1 WHERE id = (SELECT id FROM rors_jobs WHERE queue = $3 AND failed_at IS NULL AND run_at <= $4 AND (locked_at IS NULL OR locked_at < $5) ORDER BY run_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id, name, payload, attempts, max_attempts",
            vec![param(&now), param(worker), param(queue), param(&now), param(&stale)],
        ),
        (None, Order::Arrival) => query(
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

/// A contagem por fila só dos jobs de um tenant (ADR 0400). Só numa tabela com a coluna
/// `tenant_id`.
pub(crate) async fn status_of_tenant(db: &Db, tenant: i64) -> Result<Vec<QueueStatus>, DbError> {
    let now = now_ms();
    let rows: Vec<StatusRow> = query(
        "SELECT queue, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= ? THEN 1 ELSE 0 END) AS ready, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at > ? THEN 1 ELSE 0 END) AS scheduled, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NOT NULL THEN 1 ELSE 0 END) AS running, \
         SUM(CASE WHEN failed_at IS NOT NULL THEN 1 ELSE 0 END) AS failed, \
         MIN(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= ? THEN run_at END) AS oldest_ready \
         FROM rors_jobs WHERE tenant_id = ? GROUP BY queue ORDER BY queue",
        "SELECT queue, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= $1 THEN 1 ELSE 0 END)::BIGINT AS ready, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at > $2 THEN 1 ELSE 0 END)::BIGINT AS scheduled, \
         SUM(CASE WHEN failed_at IS NULL AND locked_at IS NOT NULL THEN 1 ELSE 0 END)::BIGINT AS running, \
         SUM(CASE WHEN failed_at IS NOT NULL THEN 1 ELSE 0 END)::BIGINT AS failed, \
         MIN(CASE WHEN failed_at IS NULL AND locked_at IS NULL AND run_at <= $3 THEN run_at END) AS oldest_ready \
         FROM rors_jobs WHERE tenant_id = $4 GROUP BY queue ORDER BY queue",
        vec![param(&now), param(&now), param(&now), param(&tenant)],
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

/// Um job falho com o `tenant_id`, numa tabela com a coluna (ADR 0392).
struct FailedTenantRow(FailedJob);

impl FromRow for FailedTenantRow {
    fn __from_row(row: &Row) -> Result<Self, DbError> {
        let FailedRow(job) = FailedRow::__from_row(row)?;
        Ok(Self(job.with_tenant(row.get::<Option<i64>>(JOBS_TABLE, "tenant_id")?)))
    }
}

/// Os jobs falhos, do mais recente ao mais antigo. Com `tenant_column`, cada um leva o tenant
/// gravado (ADR 0392).
pub(crate) async fn failed(db: &Db, limit: u32, tenant_column: bool) -> Result<Vec<FailedJob>, DbError> {
    if tenant_column {
        let rows: Vec<FailedTenantRow> = query(
            "SELECT id, queue, name, attempts, last_error, failed_at, tenant_id FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT ?",
            "SELECT id, queue, name, attempts, last_error, failed_at, tenant_id FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT $1",
            vec![param(&i64::from(limit))],
        )
        .fetch_all(db)
        .await?;
        return Ok(rows.into_iter().map(|r| r.0).collect());
    }
    let rows: Vec<FailedRow> = query(
        "SELECT id, queue, name, attempts, last_error, failed_at FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT ?",
        "SELECT id, queue, name, attempts, last_error, failed_at FROM rors_jobs WHERE failed_at IS NOT NULL ORDER BY failed_at DESC, id DESC LIMIT $1",
        vec![param(&i64::from(limit))],
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Os jobs falhos de um tenant, do mais recente ao mais antigo (ADR 0398). Só numa tabela com a
/// coluna `tenant_id`.
pub(crate) async fn failed_of_tenant(db: &Db, tenant: i64, limit: u32) -> Result<Vec<FailedJob>, DbError> {
    let rows: Vec<FailedTenantRow> = query(
        "SELECT id, queue, name, attempts, last_error, failed_at, tenant_id FROM rors_jobs WHERE failed_at IS NOT NULL AND tenant_id = ? ORDER BY failed_at DESC, id DESC LIMIT ?",
        "SELECT id, queue, name, attempts, last_error, failed_at, tenant_id FROM rors_jobs WHERE failed_at IS NOT NULL AND tenant_id = $1 ORDER BY failed_at DESC, id DESC LIMIT $2",
        vec![param(&tenant), param(&i64::from(limit))],
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Devolve à fila, com as tentativas zeradas, os jobs falhos de um tenant (ADR 0399). Devolve
/// quantos. Só numa tabela com a coluna `tenant_id`.
pub(crate) async fn retry_tenant(db: &Db, tenant: i64) -> Result<u64, DbError> {
    query(
        "UPDATE rors_jobs SET failed_at = NULL, attempts = 0, run_at = ?, last_error = NULL, locked_at = NULL, locked_by = NULL WHERE tenant_id = ? AND failed_at IS NOT NULL",
        "UPDATE rors_jobs SET failed_at = NULL, attempts = 0, run_at = $1, last_error = NULL, locked_at = NULL, locked_by = NULL WHERE tenant_id = $2 AND failed_at IS NOT NULL",
        vec![param(&now_ms()), param(&tenant)],
    )
    .execute(db)
    .await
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

/// Apaga todos os jobs gravados com `tenant` (ADR 0396): pendentes, agendados, falhos e em
/// execução. Devolve quantos.
pub(crate) async fn discard_tenant<'e>(exec: impl Executor<'e>, tenant: i64) -> Result<u64, DbError> {
    query(
        "DELETE FROM rors_jobs WHERE tenant_id = ?",
        "DELETE FROM rors_jobs WHERE tenant_id = $1",
        vec![param(&tenant)],
    )
    .execute(exec)
    .await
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
