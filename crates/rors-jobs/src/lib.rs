//! Jobs em segundo plano do Rust on Rails (ADR 0022): fila na tabela `rors_jobs` do próprio
//! banco, sem Redis.
//!
//! ```ignore
//! #[derive(Job, Serialize, Deserialize)]
//! #[job(queue = "mailers", max_attempts = 5)]
//! pub struct SendWelcome {
//!     pub user_id: i64,
//! }
//!
//! impl Perform for SendWelcome {
//!     async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
//!         // …
//!         Ok(())
//!     }
//! }
//!
//! // Numa action: com `&mut tx`, o job só existe se a transação fizer commit.
//! SendWelcome { user_id: 1 }.enqueue(&ctx.db()).await?;
//! ```

mod events;
mod scheduler;
mod store;
mod worker;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use rors_core::config::JobsSection;
use rors_core::{Config, Ctx, JobsAdmin, Services};
use rors_record::Executor;
use rors_record::{Db, DbError};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use events::{__DELIVER_EVENT, __deliver, DeliverEvent, DeliverFuture, Event, SUBSCRIBERS, SubscriberDef, emit};
pub use store::{
    JOBS_TABLE, SCHEDULES_TABLE, add_job_priority, add_job_tenant, add_job_uniqueness, create_job_schedules_table,
    create_jobs_table,
};

/// Maior payload de um job em JSON. Jobs carregam identificadores, não documentos inteiros.
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

/// Um tipo que pode ser enfileirado. Implementado por `#[derive(Job)]`, que também o registra
/// para o worker.
pub trait Job: Serialize + DeserializeOwned + Send + 'static {
    /// Nome gravado na tabela (padrão: o nome do tipo). Mudar o nome com jobs pendentes os
    /// deixa sem dono (`RORS-JOB-004`).
    const NAME: &'static str;
    /// Fila (padrão `default`).
    const QUEUE: &'static str;
    /// Tentativas antes de o job ser dado como falho (padrão `5`).
    const MAX_ATTEMPTS: u32;
    /// Unicidade (`#[job(unique_for = "10m")]`, ADR 0045): por quanto tempo, a partir do
    /// enfileiramento, um job com o mesmo nome e os mesmos dados não ganha cópia na fila.
    /// `None` (padrão): toda chamada a `enqueue` cria um job.
    const UNIQUE_FOR: Option<Duration> = None;
    /// Prioridade dentro da fila (`#[job(priority = 10)]`, ADR 0080), de -100 a 100: o worker
    /// reserva primeiro os jobs de maior prioridade entre os prontos. `0` (padrão) dispensa a
    /// coluna de [`add_job_priority`]; outro valor precisa dela.
    const PRIORITY: i16 = 0;

    /// Enfileira o job para rodar assim que um worker estiver livre. Com `&mut tx`, o job só
    /// fica visível se a transação fizer commit. Devolve o id do job.
    ///
    /// Com [`Job::UNIQUE_FOR`], um job igual (mesmo nome e mesmo JSON) ainda na fila, pendente
    /// ou rodando, dentro do prazo, não ganha cópia: o id devolvido é o dele. A tabela precisa
    /// das colunas de [`add_job_uniqueness`].
    ///
    /// # Errors
    ///
    /// `RORS-JOB-005`: dados que não viram JSON, acima de [`MAX_PAYLOAD_BYTES`], ou falha do
    /// banco.
    fn enqueue<'e>(&self, exec: impl Executor<'e>) -> impl Future<Output = Result<i64, EnqueueError>> + Send {
        self.enqueue_in(Duration::ZERO, exec)
    }

    /// Enfileira o job para rodar daqui a `delay`.
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Job::enqueue`].
    fn enqueue_in<'e>(
        &self,
        delay: Duration,
        exec: impl Executor<'e>,
    ) -> impl Future<Output = Result<i64, EnqueueError>> + Send {
        let payload = encode(self);
        async move {
            // O tenant é lido quando o futuro roda, no escopo em que é aguardado (ADR 0390):
            // `with_tenant(7, job.enqueue(&db))` cria o futuro antes de abrir o escopo.
            let tenant = store::scope_tenant();
            let payload = payload?;
            let job = store::NewJob {
                queue: Self::QUEUE,
                name: Self::NAME,
                payload: &payload,
                max_attempts: Self::MAX_ATTEMPTS,
                delay,
                priority: Self::PRIORITY,
                tenant,
            };
            let Some(unique_for) = Self::UNIQUE_FOR else {
                return store::insert(exec, &job).await.map_err(|e| match (tenant, Self::PRIORITY) {
                    (Some(_), _) => EnqueueError::Tenant(e),
                    (None, 0) => EnqueueError::Db(e),
                    (None, _) => EnqueueError::Priority(e),
                });
            };
            store::insert_unique(exec, &job, unique_for)
                .await
                .map_err(|e| if tenant.is_some() { EnqueueError::Tenant(e) } else { EnqueueError::Unique(e) })?
                .ok_or(EnqueueError::Contended)
        }
    }
}

/// O trabalho de um job, executado pelo worker com o contexto da aplicação.
pub trait Perform: Job {
    /// Executa o job. Um erro, um pânico ou o prazo `jobs.timeout` estourado contam como
    /// tentativa falha: o job volta à fila com espera crescente até `MAX_ATTEMPTS`.
    ///
    /// Código bloqueante (I/O síncrono, `std::thread::sleep`, CPU pesada) vai em
    /// `tokio::task::spawn_blocking`: sem pontos de `.await`, o job não para quando o prazo
    /// estoura e segura um lugar do worker até terminar.
    fn perform(self, ctx: Ctx) -> impl Future<Output = Result<(), JobError>> + Send;
}

/// Erro de um job. Qualquer erro que implemente `Display` vira `JobError` com `?`; a mensagem
/// (até 2000 caracteres) vai para o log, para a coluna `last_error` e para `jobs failed`. Não
/// ponha segredos nem dados pessoais nela, e lembre que o `?` sobre um erro do banco grava a
/// mensagem do banco.
pub struct JobError {
    message: String,
}

impl JobError {
    /// Erro com a mensagem dada.
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }

    /// A mensagem.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Debug for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JobError({:?})", self.message)
    }
}

impl<E: fmt::Display> From<E> for JobError {
    fn from(error: E) -> Self {
        Self::new(error.to_string())
    }
}

/// Falha ao enfileirar (`RORS-JOB-005`).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EnqueueError {
    /// Os dados do job não viraram JSON, ou passaram de [`MAX_PAYLOAD_BYTES`].
    #[error("[RORS-JOB-005] o job não pôde ser convertido em JSON: {0}")]
    Encode(String),
    /// Falha do banco (a tabela `rors_jobs` existe?).
    #[error("[RORS-JOB-005] não foi possível gravar o job: {0}")]
    Db(#[from] DbError),
    /// Falha do banco ao gravar um job com `unique_for`.
    #[error(
        "[RORS-JOB-005] não foi possível gravar o job único: {0}. Se a tabela `rors_jobs` ainda não tem as \
         colunas de unicidade, crie uma migration com `rors::jobs::add_job_uniqueness(m)` e rode `db migrate`"
    )]
    Unique(DbError),
    /// Falha do banco ao gravar um job com `priority`.
    #[error(
        "[RORS-JOB-005] não foi possível gravar o job com prioridade: {0}. Se a tabela `rors_jobs` ainda não tem \
         a coluna `priority`, crie uma migration com `rors::jobs::add_job_priority(m)` e rode `db migrate`"
    )]
    Priority(DbError),
    /// Falha do banco ao gravar um job enfileirado dentro de um escopo de tenant (ADR 0390).
    #[error(
        "[RORS-JOB-010] não foi possível gravar o job com o tenant do escopo: {0}. Se a tabela `rors_jobs` ainda \
         não tem a coluna `tenant_id`, crie uma migration com `rors::jobs::add_job_tenant(m)` e rode `db migrate`"
    )]
    Tenant(DbError),
    /// Cópias iguais enfileiradas e concluídas ao mesmo tempo, sem uma decisão em três voltas.
    #[error("[RORS-JOB-005] o job único disputou a fila com cópias iguais e não foi gravado; tente de novo")]
    Contended,
}

/// Falha ao apagar os jobs de um tenant (`RORS-JOB-011`, ADR 0396).
#[derive(Debug, thiserror::Error)]
#[error(
    "[RORS-JOB-011] não foi possível apagar os jobs do tenant: {0}. Se a tabela `rors_jobs` ainda não tem a coluna \
     `tenant_id`, crie uma migration com `rors::jobs::add_job_tenant(m)` e rode `db migrate`"
)]
pub struct DiscardTenantError(#[from] DbError);

/// Apaga da fila todos os jobs gravados com o tenant `tenant` (ADR 0396), para chamar quando o
/// tenant é removido. Sem isso, os jobs pendentes dele rodariam depois, no escopo de um tenant
/// que não existe mais. Devolve quantos apagou.
///
/// Recebe o executor, como o [`Job::enqueue`]: dentro da transação que apaga o tenant, os jobs
/// só somem se ela for confirmada.
///
/// - Apaga os pendentes, os agendados, os falhos e os que estão rodando. Um job em execução
///   termina a tentativa atual (não há como interrompê-lo), mas não volta à fila nem fica como
///   falho, porque o worker só atualiza a linha que ainda existe.
/// - Os jobs sem tenant e os de outros tenants ficam.
///
/// ```ignore
/// let mut tx = db.begin().await?;
/// Account::delete(account.id, &mut tx).await?;
/// rors::jobs::discard_tenant_jobs(account.id.get(), &mut tx).await?;
/// tx.commit().await?;
/// ```
///
/// # Errors
///
/// `RORS-JOB-011`: falha do banco, inclusive a tabela `rors_jobs` sem a coluna `tenant_id`
/// (crie-a com [`add_job_tenant`]).
pub async fn discard_tenant_jobs<'e>(tenant: i64, exec: impl Executor<'e>) -> Result<u64, DiscardTenantError> {
    Ok(store::discard_tenant(exec, tenant).await?)
}

fn encode<J: Serialize>(job: &J) -> Result<String, EnqueueError> {
    let payload = serde_json::to_string(job).map_err(|e| EnqueueError::Encode(e.to_string()))?;
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(EnqueueError::Encode(format!(
            "{} bytes, acima do limite de {MAX_PAYLOAD_BYTES}; guarde os dados no banco e passe o id",
            payload.len()
        )));
    }
    Ok(payload)
}

/// Future da execução de um job registrado.
pub type PerformFuture = Pin<Box<dyn Future<Output = Result<(), JobError>> + Send>>;

/// Registro de um job, gerado por `#[derive(Job)]`.
#[derive(Debug)]
pub struct JobDef {
    pub name: &'static str,
    pub queue: &'static str,
    /// Desserializa o payload e chama [`Perform::perform`].
    pub perform: fn(Ctx, String) -> PerformFuture,
    /// [`Job::PRIORITY`]: o worker recusa começar com um job de prioridade diferente de zero
    /// numa tabela sem a coluna `priority` (`RORS-JOB-008`).
    pub priority: i16,
    /// `#[job(cron = "…")]`: o agendador enfileira o job no horário (ADR 0046).
    pub recurring: Option<Recurring>,
}

/// Future do enfileiramento de um job agendado.
pub type EnqueueFuture<'e> = Pin<Box<dyn Future<Output = Result<i64, EnqueueError>> + Send + 'e>>;

/// O agendamento de um job com `#[job(cron = "…")]`.
#[derive(Debug, Clone, Copy)]
pub struct Recurring {
    /// A expressão cron, em UTC (conferida na compilação e de novo no boot).
    pub cron: &'static str,
    /// Enfileira `Default::default()` do job na conexão ou transação dada.
    pub enqueue: for<'e> fn(rors_record::__private::Conn<'e>) -> EnqueueFuture<'e>,
}

/// Usado por `#[job(cron = "…")]`: enfileira o valor padrão do job.
#[doc(hidden)]
pub fn __enqueue_default<J: Job + Default>(conn: rors_record::__private::Conn<'_>) -> EnqueueFuture<'_> {
    Box::pin(async move { J::default().enqueue(conn).await })
}

/// Todos os jobs declarados com `#[derive(Job)]` no binário (preenchido no link).
#[linkme::distributed_slice]
pub static JOBS: [JobDef];

/// Usado por `#[derive(Job)]`: desserializa e executa.
#[doc(hidden)]
pub fn __perform<J: Perform>(ctx: Ctx, payload: String) -> PerformFuture {
    Box::pin(async move {
        // Só a categoria e a posição: o texto do serde repete trechos do payload.
        let job: J = serde_json::from_str(&payload).map_err(|e| {
            JobError::new(format!(
                "dados do job `{}` ilegíveis ({:?} na linha {}, coluna {})",
                J::NAME,
                e.classify(),
                e.line(),
                e.column()
            ))
        })?;
        job.perform(ctx).await
    })
}

/// Erro de boot de `.jobs()`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum JobsConfigError {
    /// `[jobs]` inválida (`RORS-JOB-001`).
    #[error("[RORS-JOB-001] {0}")]
    Config(String),
    /// Dois jobs com o mesmo nome (`RORS-JOB-002`).
    #[error("[RORS-JOB-002] {0}")]
    DuplicateName(String),
    /// Expressão `cron` inválida num job registrado à mão (`RORS-JOB-006`).
    #[error("[RORS-JOB-006] {0}")]
    InvalidCron(String),
    /// `.jobs()` sem `.database()` (`RORS-JOB-003`).
    #[error("[RORS-JOB-003] {0}")]
    MissingDatabase(String),
    /// Dois assinantes de eventos com o mesmo nome (`RORS-JOB-009`, ADR 0346).
    #[error("[RORS-JOB-009] {0}")]
    DuplicateSubscriber(String),
}

fn validate(section: &JobsSection) -> Result<(), JobsConfigError> {
    let invalid = |msg: String| Err(JobsConfigError::Config(msg));
    if section.queues.is_empty() {
        return invalid("`jobs.queues` está vazia; declare ao menos uma fila (ex.: `[\"default\"]`)".into());
    }
    for queue in &section.queues {
        let ok = !queue.is_empty()
            && queue.len() <= 64
            && queue.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !ok {
            return invalid(format!(
                "fila `{queue}` em `jobs.queues`: use de 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`"
            ));
        }
    }
    if !(1..=256).contains(&section.concurrency) {
        return invalid(format!("`jobs.concurrency = {}`: use de 1 a 256", section.concurrency));
    }
    let poll = section.poll_interval.as_duration();
    if poll < Duration::from_millis(10) || poll > Duration::from_secs(60) {
        return invalid("`jobs.poll_interval` precisa estar entre `10ms` e `1m`".into());
    }
    if section.timeout.as_duration().is_zero() {
        return invalid("`jobs.timeout` precisa ser maior que zero".into());
    }
    if section.shutdown_timeout.as_duration() > Duration::from_secs(3600) {
        return invalid("`jobs.shutdown_timeout` vai de `0s` a `1h`".into());
    }
    if section.lock_timeout.as_duration() <= section.timeout.as_duration() {
        return invalid(
            "`jobs.lock_timeout` precisa ser maior que `jobs.timeout`: senão, um job ainda rodando voltaria à fila e rodaria duas vezes"
                .into(),
        );
    }
    Ok(())
}

fn check_names(defs: &[JobDef]) -> Result<(), JobsConfigError> {
    let mut names: Vec<&str> = defs.iter().map(|d| d.name).collect();
    names.sort_unstable();
    if let Some(pair) = names.windows(2).find(|w| w.first() == w.get(1)) {
        let name = pair.first().copied().unwrap_or_default();
        return Err(JobsConfigError::DuplicateName(format!(
            "dois jobs se chamam `{name}`; dê um nome único a um deles com `#[job(name = \"…\")]`"
        )));
    }
    Ok(())
}

/// Gancho de boot de `.jobs()`: valida `[jobs]` e os nomes dos jobs e registra o
/// `dyn JobsAdmin` (comandos `worker` e `jobs …`). Precisa do `Db` de `.database()`.
///
/// # Errors
///
/// `RORS-JOB-001` a `RORS-JOB-003` e `RORS-JOB-009`; o boot falha.
pub fn install(config: &Config, services: &mut Services) -> Result<(), JobsConfigError> {
    let section = config.framework().jobs.clone();
    validate(&section)?;
    check_names(&JOBS)?;
    events::check_subscribers(&SUBSCRIBERS)?;
    let Some(db) = services.get::<Db>() else {
        return Err(JobsConfigError::MissingDatabase(
            "`.jobs()` precisa do banco: chame `.database()` antes, em `App::builder()`".into(),
        ));
    };
    let plans = scheduler::plans(&JOBS)?;
    let pool_size = config.framework().database.pool.max_connections;
    let admin = worker::Admin::new((*db).clone(), section, &JOBS, plans, pool_size);
    services.insert::<dyn JobsAdmin>(Arc::new(admin));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_is_validated() {
        assert!(validate(&JobsSection::default()).is_ok());
        let mut s = JobsSection::default();
        s.queues = vec!["Default".into()];
        assert!(validate(&s).unwrap_err().to_string().contains("RORS-JOB-001"));
        let mut s = JobsSection::default();
        s.lock_timeout = s.timeout;
        assert!(validate(&s).unwrap_err().to_string().contains("lock_timeout"));
        let mut s = JobsSection::default();
        s.concurrency = 0;
        assert!(validate(&s).is_err());
        let mut s = JobsSection::default();
        s.queues.clear();
        assert!(validate(&s).is_err());
    }

    #[test]
    fn duplicate_names_are_refused() {
        fn noop(_: Ctx, _: String) -> PerformFuture {
            Box::pin(async { Ok(()) })
        }
        let defs = [
            JobDef { name: "A", queue: "default", perform: noop, priority: 0, recurring: None },
            JobDef { name: "B", queue: "default", perform: noop, priority: 0, recurring: None },
            JobDef { name: "A", queue: "other", perform: noop, priority: 0, recurring: None },
        ];
        assert!(check_names(&defs).unwrap_err().to_string().contains("RORS-JOB-002"));
        assert!(check_names(defs.get(..2).unwrap()).is_ok());
    }

    #[test]
    fn payloads_are_limited() {
        assert_eq!(encode(&1_i32).unwrap(), "1");
        let big = "x".repeat(MAX_PAYLOAD_BYTES);
        assert!(encode(&big).unwrap_err().to_string().contains("RORS-JOB-005"));
    }
}
