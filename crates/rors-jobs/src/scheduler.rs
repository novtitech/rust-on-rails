//! O agendador dos jobs com `#[job(cron = "…")]` (ADR 0046).
//!
//! A cada minuto, para cada job agendado, calcula o último horário da expressão até agora. Se
//! esse horário ainda não foi enfileirado, avança `rors_job_schedules.last_run_at` e enfileira o
//! job na mesma transação. O `UPDATE … WHERE last_run_at < horário` só dá certo num processo:
//! vários agendadores (um por worker) enfileiram cada horário uma vez só.

use std::collections::HashMap;
use std::time::Duration;

use rors_core::admin::Shutdown;
use rors_cron::Schedule;
use rors_record::{Db, Executor as _};

use crate::store;
use crate::{JobDef, JobsConfigError, Recurring};

/// Um job agendado, com a expressão já lida.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plan {
    pub def: &'static JobDef,
    pub recurring: Recurring,
    pub schedule: Schedule,
}

/// Os jobs com `cron`. Uma expressão inválida (só possível num `JobDef` escrito à mão: a macro
/// confere na compilação) impede o boot.
pub(crate) fn plans(defs: &'static [JobDef]) -> Result<Vec<Plan>, JobsConfigError> {
    let mut plans = Vec::new();
    for def in defs {
        let Some(recurring) = def.recurring else { continue };
        let schedule = Schedule::parse(recurring.cron).map_err(|e| {
            JobsConfigError::InvalidCron(format!("job `{}`, `cron = \"{}\"`: {e}", def.name, recurring.cron))
        })?;
        plans.push(Plan { def, recurring, schedule });
    }
    plans.sort_by_key(|p| p.def.name);
    Ok(plans)
}

/// O último horário de `plan` até `now_ms`, em milissegundos.
fn slot(plan: &Plan, now_ms: i64) -> Option<i64> {
    plan.schedule.latest_at_or_before(now_ms.div_euclid(1000))?.checked_mul(1000)
}

/// O próximo horário de `plan` depois de `now_ms`, em milissegundos.
pub(crate) fn next(plan: &Plan, now_ms: i64) -> Option<i64> {
    plan.schedule.next_after(now_ms.div_euclid(1000))?.checked_mul(1000)
}

/// O que aconteceu com um job numa passada.
enum Step {
    /// Primeira vez: o horário foi registrado, o job espera o próximo.
    Registered,
    Enqueued(i64),
    /// Outro processo já enfileirou este horário.
    AlreadyDone,
}

async fn step(db: &Db, plan: &Plan, slot_ms: i64) -> Result<Step, String> {
    let name = plan.def.name;
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let result = {
        let mut conn = (&mut tx).conn();
        if store::register_schedule(conn.__reborrow(), name, slot_ms).await.map_err(|e| e.to_string())? {
            Step::Registered
        } else if store::advance_schedule(conn.__reborrow(), name, slot_ms).await.map_err(|e| e.to_string())? {
            Step::Enqueued((plan.recurring.enqueue)(conn.__reborrow()).await.map_err(|e| e.to_string())?)
        } else {
            Step::AlreadyDone
        }
    };
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(result)
}

/// Uma passada: enfileira os jobs cujo último horário até `now_ms` ainda não foi enfileirado.
/// `seen` guarda o horário já tratado por job, para não consultar o banco a cada passada.
/// Devolve quantos jobs enfileirou e as falhas (já registradas no log).
pub(crate) async fn tick(
    db: &Db,
    plans: &[Plan],
    now_ms: i64,
    seen: &mut HashMap<&'static str, i64>,
) -> (usize, Vec<String>) {
    let (mut enqueued, mut failures) = (0, Vec::new());
    for plan in plans {
        let Some(slot_ms) = slot(plan, now_ms) else { continue };
        if seen.get(plan.def.name) == Some(&slot_ms) {
            continue;
        }
        match step(db, plan, slot_ms).await {
            Ok(Step::Registered) => {
                tracing::info!(job = plan.def.name, cron = plan.recurring.cron, next_ms = ?next(plan, now_ms), "job agendado registrado; roda no próximo horário");
            }
            Ok(Step::Enqueued(id)) => {
                enqueued += 1;
                tracing::info!(job = plan.def.name, job_id = id, slot_ms, "job agendado enfileirado");
            }
            Ok(Step::AlreadyDone) => {}
            Err(error) => {
                tracing::error!(
                    job = plan.def.name,
                    %error,
                    "[RORS-JOB-007] o agendador não conseguiu enfileirar o job; a tabela `rors_job_schedules` existe (`rors::jobs::create_job_schedules_table`)? Tenta de novo no próximo minuto"
                );
                failures.push(format!("{}: {error}", plan.def.name));
                continue;
            }
        }
        seen.insert(plan.def.name, slot_ms);
    }
    (enqueued, failures)
}

/// Quanto esperar até o início do próximo minuto (mais uma folga).
fn until_next_minute(now_ms: i64) -> Duration {
    let rest = 60_000 - now_ms.rem_euclid(60_000);
    Duration::from_millis(u64::try_from(rest).unwrap_or(60_000) + 50)
}

/// Roda o agendador até `shutdown`. Volta na hora sem jobs agendados.
pub(crate) async fn run(db: Db, plans: Vec<Plan>, mut shutdown: Shutdown) {
    if plans.is_empty() {
        tracing::debug!("nenhum job com `cron`; agendador parado");
        return;
    }
    let names: Vec<&str> = plans.iter().map(|p| p.def.name).collect();
    tracing::info!(jobs = ?names, "agendador de jobs iniciado (horários em UTC)");
    let mut seen = HashMap::new();
    loop {
        let now = store::now_ms();
        tick(&db, &plans, now, &mut seen).await;
        tokio::select! {
            () = &mut shutdown => break,
            () = tokio::time::sleep(until_next_minute(store::now_ms())) => {}
        }
    }
    tracing::info!("agendador de jobs parado");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeps_until_the_next_minute() {
        assert_eq!(until_next_minute(0), Duration::from_millis(60_050));
        assert_eq!(until_next_minute(59_999), Duration::from_millis(51));
        assert_eq!(until_next_minute(-1), Duration::from_millis(51));
    }

    #[test]
    fn invalid_cron_in_a_hand_written_def_stops_the_boot() {
        fn noop(_: rors_core::Ctx, _: String) -> crate::PerformFuture {
            Box::pin(async { Ok(()) })
        }
        fn never(_: rors_record::__private::Conn<'_>) -> crate::EnqueueFuture<'_> {
            Box::pin(async { Ok(0) })
        }
        static DEFS: [JobDef; 2] = [
            JobDef {
                name: "B",
                queue: "default",
                perform: noop,
                priority: 0,
                recurring: Some(Recurring { cron: "@daily", enqueue: never }),
            },
            JobDef { name: "A", queue: "default", perform: noop, priority: 0, recurring: None },
        ];
        let plans = plans(&DEFS).unwrap();
        assert_eq!(plans.iter().map(|p| p.def.name).collect::<Vec<_>>(), ["B"]);
        let first = plans.first().unwrap();
        assert_eq!(next(first, 1_000), Some(86_400_000));
        assert_eq!(slot(first, 86_400_000 + 5), Some(86_400_000));

        static BAD: [JobDef; 1] = [JobDef {
            name: "Ruim",
            queue: "default",
            perform: noop,
            priority: 0,
            recurring: Some(Recurring { cron: "* * *", enqueue: never }),
        }];
        let err = plans_err(&BAD);
        assert!(err.contains("RORS-JOB-006") && err.contains("job `Ruim`") && err.contains("use cinco"), "{err}");
    }

    fn plans_err(defs: &'static [JobDef]) -> String {
        plans(defs).map(|_| ()).unwrap_err().to_string()
    }
}
