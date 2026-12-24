//! O worker: reserva jobs prontos, executa com prazo e grava o resultado.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rors_core::admin::{AdminError, AdminFuture, Shutdown};
use rors_core::config::JobsSection;
use rors_core::job_metrics;
use rors_core::{Ctx, FailedJob, JobSchedule, JobsAdmin, JobsRun, QueueStatus};
use rors_record::Db;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::JobDef;
use crate::scheduler::{self, Plan};
use crate::store::{self, Claimed, Order};

/// Maior espera entre tentativas.
const MAX_BACKOFF: Duration = Duration::from_secs(3600);

/// Quanto a tarefa de um job tem para parar depois de cancelada pelo prazo.
const ABORT_GRACE: Duration = Duration::from_secs(1);

/// Cancela a tarefa do job quando a execução que a acompanha é descartada (desligamento).
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Espera antes da tentativa seguinte à `attempts`ª: 2^attempts segundos (até 1 h), mais até
/// 25% de variação, para que jobs que falharam juntos não voltem todos ao mesmo tempo.
pub(crate) fn backoff(attempts: i64, jitter: u64) -> Duration {
    let exp = u32::try_from(attempts.clamp(0, 12)).unwrap_or(12);
    let base = Duration::from_secs(1_u64 << exp).min(MAX_BACKOFF);
    let quarter = base.as_millis() / 4;
    let extra = if quarter == 0 { 0 } else { u128::from(jitter) % quarter };
    base + Duration::from_millis(u64::try_from(extra).unwrap_or(0))
}

/// Valor pseudoaleatório (não criptográfico) para a variação da espera.
fn jitter() -> u64 {
    let id = uuid::Uuid::now_v7().as_u128();
    u64::try_from(id & u128::from(u64::MAX)).unwrap_or(0)
}

/// Resultado de uma tentativa.
enum Outcome {
    Done,
    Failed(String),
}

pub(crate) struct Admin {
    db: Db,
    section: JobsSection,
    defs: Arc<HashMap<&'static str, &'static JobDef>>,
    /// Os jobs com `cron`.
    plans: Vec<Plan>,
    /// `database.pool.max_connections`, para avisar de concorrência que esgota o pool.
    pool_size: u32,
    /// A ordem de reserva, conferida na primeira reserva (a tabela tem `priority`?).
    order: tokio::sync::OnceCell<Order>,
    /// A tabela tem `tenant_id` (ADR 0390)? Conferido na primeira reserva.
    tenant_column: tokio::sync::OnceCell<bool>,
}

impl Admin {
    pub(crate) fn new(db: Db, section: JobsSection, defs: &'static [JobDef], plans: Vec<Plan>, pool_size: u32) -> Self {
        let defs = defs.iter().map(|d| (d.name, d)).collect();
        Self {
            db,
            section,
            defs: Arc::new(defs),
            plans,
            pool_size,
            order: tokio::sync::OnceCell::new(),
            tenant_column: tokio::sync::OnceCell::new(),
        }
    }

    /// Com a coluna `priority`, os jobs de maior prioridade saem primeiro; sem ela, a ordem de
    /// chegada, desde que nenhum job registrado peça prioridade (`RORS-JOB-008`).
    async fn order(&self) -> Result<Order, AdminError> {
        let order = self
            .order
            .get_or_try_init(|| async {
                Ok::<_, AdminError>(if store::has_priority_column(&self.db).await? {
                    Order::Priority
                } else {
                    Order::Arrival
                })
            })
            .await?;
        if *order == Order::Arrival {
            let mut prioritized: Vec<&str> = self.defs.values().filter(|d| d.priority != 0).map(|d| d.name).collect();
            if !prioritized.is_empty() {
                prioritized.sort_unstable();
                return Err(format!(
                    "[RORS-JOB-008] {} pede(m) `priority`, mas a tabela `rors_jobs` não tem a coluna: crie uma migration com `rors::jobs::add_job_priority(m)` e rode `db migrate`",
                    prioritized.join(", ")
                )
                .into());
            }
        }
        Ok(*order)
    }

    /// Reserva o próximo job das filas configuradas, na ordem de `jobs.queues`.
    async fn claim_next(&self, worker: &str, order: Order) -> Result<Option<Claimed>, AdminError> {
        for queue in &self.section.queues {
            if let Some(job) =
                store::claim(&self.db, Some(queue), worker, self.section.lock_timeout.as_duration(), order).await?
            {
                return Ok(Some(self.with_tenant(job).await?));
            }
        }
        Ok(None)
    }

    /// A `rors_jobs` tem a coluna `tenant_id`? Conferido uma vez (ADR 0390).
    async fn has_tenant_column(&self) -> Result<bool, AdminError> {
        Ok(*self.tenant_column.get_or_try_init(|| async { store::has_tenant_column(&self.db).await }).await?)
    }

    /// O job com o tenant gravado com ele (ADR 0390), numa tabela com a coluna `tenant_id`.
    async fn with_tenant(&self, mut job: Claimed) -> Result<Claimed, AdminError> {
        if self.has_tenant_column().await? {
            job.tenant = store::tenant_of(&self.db, job.id).await?;
        }
        Ok(job)
    }
}

/// Executa um job reservado e grava o resultado. Devolve se deu certo.
async fn execute(
    db: Db,
    defs: Arc<HashMap<&'static str, &'static JobDef>>,
    ctx: Ctx,
    job: Claimed,
    worker: String,
    timeout: Duration,
) -> bool {
    let def = defs.get(job.name.as_str()).copied();
    let started = std::time::Instant::now();
    let outcome = if job.attempts > job.max_attempts {
        // Reservado de novo depois de um worker cair no meio da última tentativa.
        Outcome::Failed("tentativas esgotadas: o worker parou durante a última execução".into())
    } else {
        match def {
            None => Outcome::Failed(format!(
                "nenhum job registrado com o nome `{}` neste binário (renomeado ou removido?)",
                job.name
            )),
            Some(def) => {
                // Numa tarefa própria: um pânico vira falha da tentativa, não do worker. O
                // escopo de tenant vai junto, porque a tarefa nova não herda o desta (ADR 0390).
                let perform = (def.perform)(ctx, job.payload.clone());
                let mut task = match job.tenant {
                    Some(tenant) => tokio::spawn(rors_core::tenant::with_tenant(tenant, perform)),
                    None => tokio::spawn(perform),
                };
                let _cancel_with_execution = AbortOnDrop(task.abort_handle());
                match tokio::time::timeout(timeout, &mut task).await {
                    Ok(Ok(Ok(()))) => Outcome::Done,
                    Ok(Ok(Err(e))) => Outcome::Failed(e.message().to_owned()),
                    Ok(Err(join)) if join.is_panic() => Outcome::Failed("o job entrou em pânico".into()),
                    Ok(Err(_)) => Outcome::Failed("a execução foi cancelada".into()),
                    Err(_) => {
                        let expired = format!("prazo de {} (`jobs.timeout`) estourado", humantime(timeout));
                        task.abort();
                        if tokio::time::timeout(ABORT_GRACE, &mut task).await.is_ok() {
                            Outcome::Failed(expired)
                        } else {
                            // Código bloqueante ignora o `abort`. Liberar a reserva agora poria
                            // uma segunda cópia para rodar junto com esta; o job fica com a
                            // reserva e com o lugar na concorrência até parar de fato.
                            tracing::error!(
                                job_id = job.id,
                                job = %job.name,
                                "[RORS-JOB-004] o job estourou o prazo e não parou ao ser cancelado: há código bloqueante nele? Use `tokio::task::spawn_blocking`"
                            );
                            // O resultado não importa mais: a tentativa já falhou pelo prazo.
                            let _ = (&mut task).await;
                            Outcome::Failed(format!(
                                "{expired} e o job não parou ao ser cancelado (código bloqueante? use `tokio::task::spawn_blocking`)"
                            ))
                        }
                    }
                }
            }
        }
    };
    let (queue, name) = def.map_or((job_metrics::OTHER, job_metrics::OTHER), |d| (d.queue, d.name));
    let result =
        if matches!(outcome, Outcome::Done) { job_metrics::Outcome::Done } else { job_metrics::Outcome::Failed };
    job_metrics::performed(queue, name, result, started.elapsed());
    match outcome {
        Outcome::Done => {
            if let Err(e) = store::complete(&db, job.id, &worker).await {
                tracing::error!(job_id = job.id, job = %job.name, error = %e, "o job terminou, mas não foi possível apagá-lo");
            }
            tracing::info!(job_id = job.id, job = %job.name, attempt = job.attempts, "job concluído");
            true
        }
        Outcome::Failed(error) => {
            let error = store::truncate(&error);
            let retry_at = (job.attempts < job.max_attempts)
                .then(|| store::now_ms().saturating_add(store::ms(backoff(job.attempts, jitter()))));
            tracing::warn!(
                job_id = job.id,
                job = %job.name,
                attempt = job.attempts,
                max_attempts = job.max_attempts,
                will_retry = retry_at.is_some(),
                error = %error,
                "[RORS-JOB-004] tentativa de job falhou"
            );
            if let Err(e) = store::fail(&db, &job, &worker, &error, retry_at).await {
                tracing::error!(job_id = job.id, error = %e, "não foi possível gravar a falha do job");
            }
            false
        }
    }
}

fn humantime(d: Duration) -> String {
    let secs = d.as_secs();
    if d.subsec_millis() != 0 || secs == 0 {
        format!("{}ms", d.as_millis())
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

/// Jobs e assinantes de eventos registrados cuja fila não está em `jobs.queues`: este worker
/// nunca os executa. O `rors.DeliverEvent` não entra: a fila de cada entrega é a do assinante.
fn unserved<'a>(
    defs: impl Iterator<Item = &'a JobDef>,
    subscribers: &[crate::SubscriberDef],
    queues: &[String],
) -> Vec<String> {
    let served = |queue: &str| queues.iter().any(|q| q == queue);
    let mut out: Vec<String> = defs
        .filter(|d| d.name != <crate::DeliverEvent as crate::Job>::NAME && !served(d.queue))
        .map(|d| format!("{} (fila `{}`)", d.name, d.queue))
        .chain(
            subscribers
                .iter()
                .filter(|s| !served(s.queue))
                .map(|s| format!("assinante {} (fila `{}`)", s.name, s.queue)),
        )
        .collect();
    out.sort();
    out
}

fn worker_id() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::now_v7().simple())
}

impl JobsAdmin for Admin {
    fn work(&self, ctx: Ctx, shutdown: Shutdown) -> AdminFuture<'_, ()> {
        Box::pin(async move {
            let worker = worker_id();
            let concurrency = usize::try_from(self.section.concurrency).unwrap_or(1).max(1);
            let slots = Arc::new(Semaphore::new(concurrency));
            let poll = self.section.poll_interval.as_duration();
            let timeout = self.section.timeout.as_duration();
            let mut running = JoinSet::new();
            let mut shutdown = shutdown;
            // Antes de reservar qualquer job: um job com prioridade numa tabela sem a coluna para
            // o worker aqui, com a migration que falta.
            let order = self.order().await?;
            tracing::info!(worker = %worker, queues = ?self.section.queues, concurrency, ?order, "worker de jobs iniciado");
            // O agendador para junto com o worker: a tarefa é cancelada quando `work` volta, e
            // uma transação aberta é desfeita.
            let _scheduler = self.section.scheduler_in_worker.then(|| {
                let task =
                    tokio::spawn(scheduler::run(self.db.clone(), self.plans.clone(), Box::pin(std::future::pending())));
                AbortOnDrop(task.abort_handle())
            });
            let unserved = unserved(self.defs.values().copied(), &crate::SUBSCRIBERS, &self.section.queues);
            if usize::try_from(self.pool_size).is_ok_and(|pool| concurrency >= pool) {
                tracing::warn!(
                    concurrency,
                    pool = self.pool_size,
                    "`jobs.concurrency` não é menor que `database.pool.max_connections`: jobs que usam o banco podem esgotar as conexões (e as requisições, com `jobs.worker_in_server`)"
                );
            }
            if !unserved.is_empty() {
                // Aviso, não erro: um deploy pode ter workers dedicados a filas diferentes.
                tracing::warn!(
                    jobs = ?unserved,
                    "jobs em filas fora de `jobs.queues`: este worker não os executa; inclua a fila ou rode outro worker para ela"
                );
            }
            loop {
                while running.try_join_next().is_some() {}
                let permit = tokio::select! {
                    () = &mut shutdown => break,
                    permit = Arc::clone(&slots).acquire_owned() => permit,
                };
                let Ok(permit) = permit else { break };
                // A reserva não é cancelada pelo desligamento: gravada no banco, ela precisa chegar
                // ao `running`, senão o job fica preso como em execução até `jobs.lock_timeout`.
                // É uma consulta curta; o desligamento é visto na volta do laço.
                let claimed = self.claim_next(&worker, order).await;
                match claimed {
                    Ok(Some(job)) => {
                        let (db, defs, ctx, worker) =
                            (self.db.clone(), Arc::clone(&self.defs), ctx.clone(), worker.clone());
                        running.spawn(async move {
                            execute(db, defs, ctx, job, worker, timeout).await;
                            drop(permit);
                        });
                    }
                    Ok(None) => {
                        drop(permit);
                        tokio::select! {
                            () = &mut shutdown => break,
                            () = tokio::time::sleep(poll) => {}
                        }
                    }
                    Err(e) => {
                        drop(permit);
                        tracing::error!(error = %e, "não foi possível consultar a fila de jobs (a tabela rors_jobs existe?)");
                        tokio::select! {
                            () = &mut shutdown => break,
                            () = tokio::time::sleep(poll.max(Duration::from_secs(5))) => {}
                        }
                    }
                }
            }
            let drain = self.section.shutdown_timeout.as_duration();
            tracing::info!(worker = %worker, running = running.len(), "worker de jobs parando; esperando os jobs em execução");
            let drained = tokio::time::timeout(drain, async { while running.join_next().await.is_some() {} }).await;
            if drained.is_err() {
                // Cancela as execuções (e, com elas, os jobs).
                running.abort_all();
                while running.join_next().await.is_some() {}
            }
            // Devolve à fila agora, sem esperar `jobs.lock_timeout`, todo job que ainda esteja
            // reservado por este worker: os interrompidos e qualquer reserva que não chegou a
            // executar. Os concluídos já saíram da tabela.
            match store::release(&self.db, &worker).await {
                Ok(0) => {}
                Ok(released) => tracing::warn!(
                    worker = %worker,
                    released,
                    "worker parado: jobs interrompidos ou não iniciados devolvidos à fila"
                ),
                Err(e) => {
                    tracing::error!(worker = %worker, error = %e, "não foi possível devolver à fila os jobs interrompidos; eles voltam depois de `jobs.lock_timeout`")
                }
            }
            Ok(())
        })
    }

    fn run_due(&self, ctx: Ctx, limit: usize) -> AdminFuture<'_, JobsRun> {
        Box::pin(async move {
            let worker = worker_id();
            let timeout = self.section.timeout.as_duration();
            let (mut performed, mut failed) = (0, 0);
            let order = self.order().await?;
            while performed + failed < limit {
                let Some(job) =
                    store::claim(&self.db, None, &worker, self.section.lock_timeout.as_duration(), order).await?
                else {
                    break;
                };
                let job = self.with_tenant(job).await?;
                if execute(self.db.clone(), Arc::clone(&self.defs), ctx.clone(), job, worker.clone(), timeout).await {
                    performed += 1;
                } else {
                    failed += 1;
                }
            }
            Ok(JobsRun::new(performed, failed))
        })
    }

    fn status(&self) -> AdminFuture<'_, Vec<QueueStatus>> {
        Box::pin(async move { Ok(store::status(&self.db).await?) })
    }

    fn failed(&self, limit: u32) -> AdminFuture<'_, Vec<FailedJob>> {
        Box::pin(async move { Ok(store::failed(&self.db, limit, self.has_tenant_column().await?).await?) })
    }

    fn status_for_tenant(&self, tenant: i64) -> AdminFuture<'_, Vec<QueueStatus>> {
        Box::pin(async move {
            // Sem a coluna, nenhum job foi gravado com tenant: nenhuma fila tem jobs dele.
            if !self.has_tenant_column().await? {
                return Ok(Vec::new());
            }
            Ok(store::status_of_tenant(&self.db, tenant).await?)
        })
    }

    fn failed_for_tenant(&self, tenant: i64, limit: u32) -> AdminFuture<'_, Vec<FailedJob>> {
        Box::pin(async move {
            // Sem a coluna, nenhum job foi gravado com tenant: a lista vazia é a resposta certa.
            if !self.has_tenant_column().await? {
                return Ok(Vec::new());
            }
            Ok(store::failed_of_tenant(&self.db, tenant, limit).await?)
        })
    }

    fn retry(&self, id: i64) -> AdminFuture<'_, bool> {
        Box::pin(async move { Ok(store::retry(&self.db, id).await?) })
    }

    fn retry_tenant(&self, tenant: i64) -> AdminFuture<'_, u64> {
        Box::pin(async move {
            // Sem a coluna, nenhum job foi gravado com tenant: não há o que devolver.
            if !self.has_tenant_column().await? {
                return Ok(0);
            }
            Ok(store::retry_tenant(&self.db, tenant).await?)
        })
    }

    fn discard_tenant(&self, tenant: i64) -> AdminFuture<'_, u64> {
        Box::pin(async move { Ok(crate::discard_tenant_jobs(tenant, &self.db).await?) })
    }

    fn discard(&self, id: i64) -> AdminFuture<'_, bool> {
        Box::pin(async move { Ok(store::discard(&self.db, id).await?) })
    }

    fn schedule(&self, shutdown: Shutdown) -> AdminFuture<'_, ()> {
        Box::pin(async move {
            scheduler::run(self.db.clone(), self.plans.clone(), shutdown).await;
            Ok(())
        })
    }

    fn enqueue_scheduled_at(&self, now_ms: i64) -> AdminFuture<'_, usize> {
        Box::pin(async move {
            let (enqueued, failures) = scheduler::tick(&self.db, &self.plans, now_ms, &mut HashMap::new()).await;
            if failures.is_empty() {
                Ok(enqueued)
            } else {
                Err(format!("[RORS-JOB-007] o agendador falhou: {}", failures.join("; ")).into())
            }
        })
    }

    fn schedules(&self) -> AdminFuture<'_, Vec<JobSchedule>> {
        Box::pin(async move {
            if self.plans.is_empty() {
                return Ok(Vec::new());
            }
            let runs: HashMap<String, i64> = store::schedule_runs(&self.db)
                .await
                .map_err(|e| {
                    format!(
                        "[RORS-JOB-007] não foi possível ler `rors_job_schedules` (crie-a com `rors::jobs::create_job_schedules_table`): {e}"
                    )
                })?
                .into_iter()
                .collect();
            let now = store::now_ms();
            Ok(self
                .plans
                .iter()
                .map(|p| {
                    JobSchedule::new(
                        p.def.name,
                        p.def.queue,
                        p.recurring.cron,
                        runs.get(p.def.name).copied(),
                        scheduler::next(p, now),
                    )
                })
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_exponentially_with_bounded_jitter() {
        assert_eq!(backoff(0, 0), Duration::from_secs(1));
        assert_eq!(backoff(3, 0), Duration::from_secs(8));
        let jittered = backoff(3, u64::MAX);
        assert!(jittered >= Duration::from_secs(8) && jittered < Duration::from_secs(10), "{jittered:?}");
        assert_eq!(backoff(100, 0), MAX_BACKOFF, "limitada a 1 h");
        assert_eq!(backoff(-5, 0), Duration::from_secs(1));
    }

    #[test]
    fn jobs_on_queues_outside_the_config_are_reported() {
        fn noop(_: Ctx, _: String) -> crate::PerformFuture {
            Box::pin(async { Ok(()) })
        }
        let defs = [
            JobDef { name: "A", queue: "default", perform: noop, priority: 0, recurring: None },
            JobDef { name: "B", queue: "mailers", perform: noop, priority: 0, recurring: None },
        ];
        assert_eq!(unserved(defs.iter(), &[], &["default".into()]), ["B (fila `mailers`)"]);
        assert!(unserved(defs.iter(), &[], &["mailers".into(), "default".into()]).is_empty());
    }

    #[test]
    fn subscribers_on_queues_outside_the_config_are_reported_instead_of_the_delivery_job() {
        fn noop(_: Ctx, _: String) -> crate::PerformFuture {
            Box::pin(async { Ok(()) })
        }
        fn handle(_: Ctx, _: serde_json::Value) -> crate::DeliverFuture {
            Box::pin(async { Ok(()) })
        }
        let defs = [
            crate::__DELIVER_EVENT,
            JobDef { name: "A", queue: "default", perform: noop, priority: 0, recurring: None },
        ];
        let subscribers = [
            crate::SubscriberDef { name: "billing::on_paid", event: "orders.Paid", queue: "billing", handle },
            crate::SubscriberDef { name: "audit::on_paid", event: "orders.Paid", queue: "default", handle },
        ];
        assert_eq!(
            unserved(defs.iter(), &subscribers, &["billing".into()]),
            ["A (fila `default`)", "assinante audit::on_paid (fila `default`)"],
            "a entrega embutida não aparece; o assinante, sim"
        );
        assert!(unserved(defs.iter(), &subscribers, &["billing".into(), "default".into()]).is_empty());
    }

    #[test]
    fn durations_are_shown_like_the_config_values() {
        assert_eq!(humantime(Duration::from_millis(300)), "300ms");
        assert_eq!(humantime(Duration::from_millis(1500)), "1500ms");
        assert_eq!(humantime(Duration::from_secs(45)), "45s");
        assert_eq!(humantime(Duration::from_secs(300)), "5m");
    }
}
