//! `db create | drop | seed | setup | reset | redo` (ADR 0053): passos em sequência sobre a
//! porta [`DatabaseAdmin`], com o mesmo relatório em texto e em `--json`.

use std::process::ExitCode;

use rors_core::admin::{DatabaseAdmin, MigrationInfo};
use serde::Serialize;

use crate::app::{App, Cli, SCHEMA_PATH, SchemaFile, auto_dump_schema, schema_exit};
use crate::seeds::Seeds;

/// Um passo de um comando de ciclo de vida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Drop,
    Create,
    Rollback(u32),
    Migrate,
    Seed,
}

/// Os passos de cada subcomando, em ordem.
fn steps(action: &str, cli_steps: Option<u32>) -> Vec<Step> {
    match action {
        "create" => vec![Step::Create],
        "drop" => vec![Step::Drop],
        "seed" => vec![Step::Seed],
        "setup" => vec![Step::Create, Step::Migrate, Step::Seed],
        "reset" => vec![Step::Drop, Step::Create, Step::Migrate, Step::Seed],
        "redo" => vec![Step::Rollback(cli_steps.unwrap_or(1)), Step::Migrate],
        _ => Vec::new(),
    }
}

/// O que impede apagar o banco, ou `None` se pode (ADR 0053).
///
/// Sem `database.allow_drop` vindo de variável de ambiente, só apaga em `development` ou
/// `test`, num build de depuração e com o banco nesta máquina: sem `RORS_ENV`, o ambiente
/// cai em `development`, e o binário de release num servidor não pode apagar o banco por isso.
fn drop_refusal(env: &str, debug_build: bool, local: bool, allow_drop: AllowDrop) -> Option<String> {
    match allow_drop {
        AllowDrop::FromEnv => return None,
        AllowDrop::FromFile(source) => {
            return Some(format!(
                "`database.allow_drop = true` veio de {source}; essa chave só vale por variável de ambiente, numa \
                 execução pontual (`RORS__DATABASE__ALLOW_DROP=true`). Remova-a do arquivo"
            ));
        }
        AllowDrop::No => {}
    }
    if !matches!(env, "development" | "test") {
        return Some(format!("o ambiente é `{env}`, e só `development` e `test` apagam o banco"));
    }
    if !debug_build {
        return Some("este é um build de release, e só builds de depuração apagam o banco".to_owned());
    }
    if !local {
        return Some("o banco não está nesta máquina (só SQLite ou PostgreSQL por socket ou loopback)".to_owned());
    }
    None
}

/// De onde veio `database.allow_drop`.
#[derive(Debug, PartialEq, Eq)]
enum AllowDrop {
    No,
    FromEnv,
    FromFile(String),
}

fn allow_drop(config: &rors_core::Config) -> AllowDrop {
    if !config.framework().database.allow_drop {
        return AllowDrop::No;
    }
    match config.origins("database.allow_drop").last().map(|layer| &layer.source) {
        Some(rors_core::config::Source::Env(_)) => AllowDrop::FromEnv,
        Some(source) => AllowDrop::FromFile(source.to_string()),
        None => AllowDrop::FromFile("um arquivo de configuração".to_owned()),
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "step", rename_all = "lowercase")]
enum StepReport {
    Drop { dropped: bool },
    Create { created: bool },
    Rollback { migrations: Vec<MigrationInfo> },
    Migrate { migrations: Vec<MigrationInfo> },
    Seed { seeded: bool },
}

pub(crate) async fn run(app: &App, admin: &dyn DatabaseAdmin, action: &str, cli: &Cli) -> ExitCode {
    let plan = steps(action, cli.steps);
    let config = app.ctx().config();
    if plan.contains(&Step::Drop)
        && let Some(reason) = drop_refusal(config.env(), cfg!(debug_assertions), admin.is_local(), allow_drop(config))
    {
        eprintln!(
            "✗ [RORS-DB-022] `db {action}` apaga o banco inteiro e foi recusado: {reason}. Confira o `--env` e a URL; \
             para apagar este banco de propósito, rode uma vez com `RORS__DATABASE__ALLOW_DROP=true`"
        );
        return ExitCode::FAILURE;
    }
    if !cli.json {
        println!("  banco: {}", admin.describe());
    }
    let mut reports = Vec::new();
    let mut changed_schema = false;
    for step in plan {
        let report = match execute(app, admin, step).await {
            Ok(report) => report,
            Err(e) => {
                eprintln!("✗ {e}");
                if cli.json {
                    print_json(action, admin, &reports, None);
                }
                return ExitCode::FAILURE;
            }
        };
        if !cli.json {
            print_step(&report);
        }
        changed_schema |= matches!(&report, StepReport::Migrate { migrations } | StepReport::Rollback { migrations } if !migrations.is_empty());
        reports.push(report);
    }
    // Mudou o schema: `db/schema.rs` acompanha o banco (ADR 0008).
    let schema = if changed_schema { auto_dump_schema(app, admin).await } else { Ok(None) };
    let dumped = matches!(schema, Ok(Some(SchemaFile::Written))).then_some(SCHEMA_PATH);
    if cli.json {
        print_json(action, admin, &reports, dumped);
    } else {
        if dumped.is_some() {
            println!("  ▸ {SCHEMA_PATH} atualizado");
        }
        println!("✔ db {action} concluído");
    }
    schema_exit(schema)
}

async fn execute(app: &App, admin: &dyn DatabaseAdmin, step: Step) -> Result<StepReport, String> {
    Ok(match step {
        Step::Drop => StepReport::Drop { dropped: admin.drop_database().await.map_err(|e| e.to_string())? },
        Step::Create => StepReport::Create { created: admin.create().await.map_err(|e| e.to_string())? },
        Step::Rollback(n) => StepReport::Rollback { migrations: admin.rollback(n).await.map_err(|e| e.to_string())? },
        Step::Migrate => StepReport::Migrate { migrations: admin.migrate().await.map_err(|e| e.to_string())? },
        Step::Seed => match app.ctx().try_get::<Seeds>() {
            None => StepReport::Seed { seeded: false },
            Some(seeds) => {
                seeds.run(app.ctx().clone()).await.map_err(|e| {
                    format!("[RORS-DB-024] os seeds falharam: {e}. Corrija a função registrada em `.seeds(..)`; o que ela já gravou continua no banco")
                })?;
                StepReport::Seed { seeded: true }
            }
        },
    })
}

fn print_step(report: &StepReport) {
    match report {
        StepReport::Drop { dropped: true } => println!("  ▸ banco apagado"),
        StepReport::Drop { dropped: false } => println!("  · o banco não existia"),
        StepReport::Create { created: true } => println!("  ▸ banco criado"),
        StepReport::Create { created: false } => println!("  · o banco já existe"),
        StepReport::Rollback { migrations } | StepReport::Migrate { migrations } => {
            let verb = if matches!(report, StepReport::Rollback { .. }) { "desfeita" } else { "aplicada" };
            if migrations.is_empty() {
                println!("  · nenhuma migration {verb}");
            }
            for m in migrations {
                println!("  ▸ {verb} {}_{}", m.version, m.name);
            }
        }
        StepReport::Seed { seeded: true } => println!("  ▸ seeds gravados"),
        StepReport::Seed { seeded: false } => {
            println!("  · nenhum seed registrado (registre com `.seeds(..)` em `App::builder()`)");
        }
    }
}

fn print_json(action: &str, admin: &dyn DatabaseAdmin, steps: &[StepReport], schema: Option<&str>) {
    let report = serde_json::json!({
        "command": action,
        "database": admin.describe(),
        "steps": steps,
        "schema": schema,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_command_runs_its_steps_in_order() {
        assert_eq!(steps("setup", None), [Step::Create, Step::Migrate, Step::Seed]);
        assert_eq!(steps("reset", None), [Step::Drop, Step::Create, Step::Migrate, Step::Seed]);
        assert_eq!(steps("redo", None), [Step::Rollback(1), Step::Migrate]);
        assert_eq!(steps("redo", Some(3)), [Step::Rollback(3), Step::Migrate]);
        assert_eq!(steps("seed", Some(3)), [Step::Seed]);
    }

    #[test]
    fn dropping_needs_development_or_test_a_debug_build_and_a_local_database() {
        assert_eq!(drop_refusal("development", true, true, AllowDrop::No), None);
        assert_eq!(drop_refusal("test", true, true, AllowDrop::No), None);
        let refused = |env, debug, local| drop_refusal(env, debug, local, AllowDrop::No).unwrap();
        assert!(refused("production", true, true).contains("`production`"));
        assert!(refused("staging", true, true).contains("`staging`"));
        // Sem `RORS_ENV`, o binário de release em produção se vê em `development`.
        assert!(refused("development", false, true).contains("build de release"));
        assert!(refused("development", true, false).contains("não está nesta máquina"));
    }

    #[test]
    fn allow_drop_only_counts_from_an_environment_variable() {
        assert_eq!(drop_refusal("production", false, false, AllowDrop::FromEnv), None);
        let from_file = drop_refusal("development", true, true, AllowDrop::FromFile("rors.toml".into())).unwrap();
        assert!(from_file.contains("rors.toml") && from_file.contains("variável de ambiente"), "{from_file}");
    }
}
