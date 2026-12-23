//! `worker` e `jobs …` na linha de comando da aplicação, pela porta [`JobsAdmin`] que
//! `.jobs()` registra (ADR 0022).

use std::process::ExitCode;
use std::sync::Arc;

use rors_core::JobsAdmin;

use crate::app::{App, Cli};

/// Quantos jobs falhos `jobs failed` lista.
const FAILED_LIMIT: u32 = 50;

pub(crate) const MISSING: &str = "[RORS-JOB-003] esta aplicação não tem jobs. Chame `.jobs()` depois de `.database()` em \
     `App::builder()` (feature `sqlite` ou `postgres` do crate `rors`) e crie a tabela com \
     `rors::jobs::create_jobs_table` numa migration";

pub(crate) const MISSING_IN_SERVER: &str = "[RORS-JOB-003] `jobs.worker_in_server = true`, mas a aplicação não tem jobs. Chame `.jobs()` depois de `.database()` em `App::builder()` ou desligue a chave";

fn admin(app: &App) -> Option<Arc<dyn JobsAdmin>> {
    app.ctx().try_get::<dyn JobsAdmin>()
}

/// `worker`: processa as filas até Ctrl+C / SIGTERM.
pub(crate) async fn run_worker(app: &App) -> ExitCode {
    let Some(admin) = admin(app) else {
        eprintln!("✗ {MISSING}");
        return ExitCode::FAILURE;
    };
    let fw = app.ctx().config().framework();
    crate::app::init_tracing_with(&fw.log, crate::log_redaction::Stamp::of_process(app.ctx(), "worker", app.version()));
    println!(
        "  RoRs {} · worker · {} · filas {} · {} por vez",
        env!("CARGO_PKG_VERSION"),
        app.ctx().env(),
        fw.jobs.queues.join(", "),
        fw.jobs.concurrency
    );
    crate::app::log_process_started(
        "worker",
        app.ctx().env(),
        app.version(),
        crate::metrics::build_commit(),
        crate::metrics::build_dirty(),
    );
    match admin.work(app.ctx().clone(), Box::pin(crate::app::shutdown_signal())).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

/// `scheduler`: só o agendador dos jobs com `cron`, até Ctrl+C / SIGTERM.
pub(crate) async fn run_scheduler(app: &App) -> ExitCode {
    let Some(admin) = admin(app) else {
        eprintln!("✗ {MISSING}");
        return ExitCode::FAILURE;
    };
    let fw = app.ctx().config().framework();
    crate::app::init_tracing_with(
        &fw.log,
        crate::log_redaction::Stamp::of_process(app.ctx(), "scheduler", app.version()),
    );
    println!("  RoRs {} · scheduler · {}", env!("CARGO_PKG_VERSION"), app.ctx().env());
    crate::app::log_process_started(
        "scheduler",
        app.ctx().env(),
        app.version(),
        crate::metrics::build_commit(),
        crate::metrics::build_dirty(),
    );
    let schedules = match admin.schedules().await {
        Ok(schedules) => schedules,
        Err(e) => return fail(&e),
    };
    if schedules.is_empty() {
        println!("nenhum job com `cron` (`#[job(cron = \"…\")]`); nada a agendar");
        return ExitCode::SUCCESS;
    }
    if fw.jobs.scheduler_in_worker {
        println!(
            "  aviso: `jobs.scheduler_in_worker = true`: os workers também agendam (cada horário é enfileirado uma vez só)"
        );
    }
    match admin.schedule(Box::pin(crate::app::shutdown_signal())).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

/// Instante em ms como `AAAA-MM-DDThh:mm:ssZ`, ou `-`.
fn utc(ms: Option<i64>) -> String {
    ms.map_or_else(|| "-".to_owned(), |ms| rors_cron::format_utc(ms.div_euclid(1000)))
}

fn parse_id(raw: &str) -> Option<i64> {
    raw.parse().ok().filter(|id| *id > 0)
}

/// `jobs status | failed | retry <id> | discard <id>`.
pub(crate) async fn run_jobs(app: &App, args: &[&str], cli: &Cli) -> ExitCode {
    let Some(admin) = admin(app) else {
        eprintln!("✗ {MISSING}");
        return ExitCode::FAILURE;
    };
    match args {
        ["status"] => match queue_status(admin.as_ref(), cli.tenant).await {
            Ok(queues) if cli.json => {
                println!("{}", serde_json::to_string_pretty(&queues).unwrap_or_default());
                ExitCode::SUCCESS
            }
            Ok(queues) if queues.is_empty() => {
                match cli.tenant {
                    Some(tenant) => println!("nenhum job do tenant {tenant} na fila"),
                    None => println!("nenhum job na fila"),
                }
                ExitCode::SUCCESS
            }
            Ok(queues) => {
                let w = queues.iter().map(|q| q.queue.len()).max().unwrap_or(0).max("FILA".len());
                println!("{:<w$}  {:>8}  {:>9}  {:>8}  {:>6}", "FILA", "PRONTOS", "AGENDADOS", "RODANDO", "FALHOS");
                for q in queues {
                    println!("{:<w$}  {:>8}  {:>9}  {:>8}  {:>6}", q.queue, q.ready, q.scheduled, q.running, q.failed);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["failed"] => match failed_jobs(admin.as_ref(), cli.tenant).await {
            Ok(jobs) if cli.json => {
                println!("{}", serde_json::to_string_pretty(&jobs).unwrap_or_default());
                ExitCode::SUCCESS
            }
            Ok(jobs) if jobs.is_empty() => {
                match cli.tenant {
                    Some(tenant) => println!("nenhum job falho do tenant {tenant}"),
                    None => println!("nenhum job falho"),
                }
                ExitCode::SUCCESS
            }
            Ok(jobs) => {
                for j in &jobs {
                    println!("{}", failed_line(j));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["schedules"] => match admin.schedules().await {
            Ok(schedules) if cli.json => {
                println!("{}", serde_json::to_string_pretty(&schedules).unwrap_or_default());
                ExitCode::SUCCESS
            }
            Ok(schedules) if schedules.is_empty() => {
                println!("nenhum job com `cron`");
                ExitCode::SUCCESS
            }
            Ok(schedules) => {
                let w = schedules.iter().map(|s| s.name.len()).max().unwrap_or(0).max("JOB".len());
                let c = schedules.iter().map(|s| s.cron.len()).max().unwrap_or(0).max("CRON (UTC)".len());
                println!("{:<w$}  {:<c$}  {:<20}  {:<20}", "JOB", "CRON (UTC)", "ÚLTIMO", "PRÓXIMO");
                for s in schedules {
                    println!(
                        "{:<w$}  {:<c$}  {:<20}  {:<20}",
                        printable(&s.name),
                        printable(&s.cron),
                        utc(s.last_run_at_ms),
                        utc(s.next_run_at_ms)
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        [action @ ("retry" | "discard")] => {
            // O parser só deixa `jobs retry` e `jobs discard` sozinhos com `--tenant`.
            let Some(tenant) = cli.tenant else {
                eprintln!("`jobs {action}` espera o id de um job falho, ou `--tenant <id>`");
                return ExitCode::from(2);
            };
            let (result, line): (_, fn(i64, u64) -> String) = if *action == "retry" {
                (admin.retry_tenant(tenant).await, retried_line)
            } else {
                (admin.discard_tenant(tenant).await, discarded_line)
            };
            match result {
                Ok(n) => {
                    println!("{}", line(tenant, n));
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        [action @ ("retry" | "discard"), raw] => {
            let Some(id) = parse_id(raw) else {
                eprintln!("`jobs {action}` espera o id numérico de um job falho (veja `jobs failed`)");
                return ExitCode::from(2);
            };
            let result = if *action == "retry" { admin.retry(id).await } else { admin.discard(id).await };
            match result {
                Ok(true) if *action == "retry" => {
                    println!("✔ job #{id} de volta à fila");
                    ExitCode::SUCCESS
                }
                Ok(true) => {
                    println!("✔ job #{id} apagado");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    eprintln!("✗ não há job falho com id {id} (veja `jobs failed`)");
                    ExitCode::FAILURE
                }
                Err(e) => fail(&e),
            }
        }
        _ => {
            eprintln!(
                "uso: jobs status [--json] | jobs failed [--json] | jobs schedules [--json] | jobs retry <id> | jobs discard <id> | \
                 jobs discard --tenant <id>"
            );
            ExitCode::from(2)
        }
    }
}

/// Texto vindo do banco pronto para o terminal: caracteres de controle (sequências ANSI e OSC
/// numa mensagem de erro) aparecem escapados em vez de serem interpretados.
fn printable(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

/// A contagem de `jobs status`: só os jobs de um tenant com `--tenant` (ADR 0400), ou todos.
async fn queue_status(
    admin: &dyn JobsAdmin,
    tenant: Option<i64>,
) -> Result<Vec<rors_core::QueueStatus>, rors_core::admin::AdminError> {
    match tenant {
        Some(tenant) => admin.status_for_tenant(tenant).await,
        None => admin.status().await,
    }
}

/// Os jobs falhos de `jobs failed`: os de um tenant com `--tenant` (ADR 0398), ou todos.
async fn failed_jobs(
    admin: &dyn JobsAdmin,
    tenant: Option<i64>,
) -> Result<Vec<rors_core::FailedJob>, rors_core::admin::AdminError> {
    match tenant {
        Some(tenant) => admin.failed_for_tenant(tenant, FAILED_LIMIT).await,
        None => admin.failed(FAILED_LIMIT).await,
    }
}

/// O resultado de `jobs retry --tenant N` (ADR 0399).
fn retried_line(tenant: i64, n: u64) -> String {
    match n {
        0 => format!("✔ nenhum job falho do tenant {tenant}"),
        1 => format!("✔ 1 job falho do tenant {tenant} de volta à fila"),
        n => format!("✔ {n} jobs falhos do tenant {tenant} de volta à fila"),
    }
}

/// O resultado de `jobs discard --tenant N` (ADR 0397).
fn discarded_line(tenant: i64, n: u64) -> String {
    match n {
        0 => format!("✔ nenhum job do tenant {tenant} na fila"),
        1 => format!("✔ 1 job do tenant {tenant} apagado"),
        n => format!("✔ {n} jobs do tenant {tenant} apagados"),
    }
}

/// A linha de um job falho no `jobs failed`. O tenant só aparece em quem o tem (ADR 0392).
fn failed_line(job: &rors_core::FailedJob) -> String {
    let tenant = job.tenant.map(|t| format!(", tenant {t}")).unwrap_or_default();
    format!(
        "#{} {} (fila {}{tenant}, {} tentativas)\n  {}",
        job.id,
        printable(&job.name),
        printable(&job.queue),
        job.attempts,
        printable(&job.error)
    )
}

fn fail(e: &impl std::fmt::Display) -> ExitCode {
    eprintln!("✗ {e}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_missing_jobs_message_reads_as_one_sentence() {
        assert!(MISSING_IN_SERVER.contains("a aplicação não tem jobs"), "{MISSING_IN_SERVER}");
        assert!(!MISSING_IN_SERVER.contains("  "), "sem espaços de quebra de linha: {MISSING_IN_SERVER}");
    }

    #[test]
    fn control_characters_are_escaped_for_the_terminal() {
        assert_eq!(printable("erro \u{1b}]8;;http://x\u{7}link\nfim"), "erro \\u{1b}]8;;http://x\\u{7}link\\nfim");
        assert_eq!(printable("ação válida"), "ação válida");
    }

    #[test]
    fn a_failed_job_shows_the_tenant_only_when_it_has_one() {
        let job = rors_core::FailedJob::new(7, "audit", "RecordAudit", 3, "falha simulada", 0);
        assert_eq!(failed_line(&job), "#7 RecordAudit (fila audit, 3 tentativas)\n  falha simulada");
        assert_eq!(
            failed_line(&job.with_tenant(Some(4))),
            "#7 RecordAudit (fila audit, tenant 4, 3 tentativas)\n  falha simulada"
        );
    }

    #[test]
    fn retrying_a_tenant_says_how_many_jobs_went_back() {
        assert_eq!(retried_line(4, 0), "✔ nenhum job falho do tenant 4");
        assert_eq!(retried_line(4, 1), "✔ 1 job falho do tenant 4 de volta à fila");
        assert_eq!(retried_line(4, 2), "✔ 2 jobs falhos do tenant 4 de volta à fila");
    }

    #[test]
    fn discarding_a_tenant_says_how_many_jobs_left() {
        assert_eq!(discarded_line(4, 0), "✔ nenhum job do tenant 4 na fila");
        assert_eq!(discarded_line(4, 1), "✔ 1 job do tenant 4 apagado");
        assert_eq!(discarded_line(4, 3), "✔ 3 jobs do tenant 4 apagados");
    }

    #[test]
    fn ids_must_be_positive_integers() {
        assert_eq!(parse_id("42"), Some(42));
        assert_eq!(parse_id("0"), None);
        assert_eq!(parse_id("-1"), None);
        assert_eq!(parse_id("abc"), None);
    }
}
