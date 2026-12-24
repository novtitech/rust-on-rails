//! `rors generate job <fatia> <Nome>` (ADR 0050): um job com `#[derive(Job)]` e `Perform` em
//! `<fatia>/jobs.rs`, um teste que o enfileira e executa, e o que falta para a fila rodar
//! (`.jobs()` no `src/lib.rs` e a migration `create_rors_jobs`).

use std::path::Path;

use anyhow::{Result, bail};
use heck::ToSnakeCase as _;

use super::auth::{JOBS_MIGRATION, LIB_RS, with_builder_calls};
use super::fields::check_camel;
use super::{Plan, add_imports, append_line, existing_migrations, plan_migration, require_database};
use crate::generate::validate_ident;

/// O que o gerador recebe da linha de comando ou do MCP.
#[derive(Debug, Clone, Copy)]
pub struct JobOpts<'a> {
    pub slice: &'a str,
    /// Nome do struct em CamelCase, como `SendInvoice`.
    pub name: &'a str,
    pub queue: Option<&'a str>,
    /// Expressão cron (UTC): o job vira agendado e não tem campos.
    pub cron: Option<&'a str>,
    pub crate_name: &'a str,
}

/// O plano e os avisos.
#[derive(Debug)]
pub struct JobPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

pub(super) const HEADER: &str = r"//! Jobs da fatia (gerados por `rors generate job`). O worker (`<app> worker`, ou o `serve` em
//! desenvolvimento) executa os jobs enfileirados; veja docs/03 e o ADR 0022.

use rors::prelude::*;
use serde::{Deserialize, Serialize};
";

pub(super) const IMPORTS: [&str; 2] = ["use rors::prelude::*;", "use serde::{Deserialize, Serialize};"];

/// Planeja o job `opts.name` na fatia existente `opts.slice`.
///
/// # Errors
///
/// Projeto sem banco, fatia inexistente, nome, fila ou cron inválidos, job ou teste que já existe.
pub fn job(root: &Path, opts: &JobOpts<'_>, now: u64) -> Result<JobPlan> {
    require_database(root)?;
    validate_ident("nome de fatia", opts.slice)?;
    check_camel("nome de job", opts.name)?;
    let dir = format!("src/features/{}", opts.slice);
    if !root.join(&dir).join("mod.rs").is_file() {
        bail!("a fatia `{}` não existe ({dir}/mod.rs); crie com `rors generate slice {}`", opts.slice, opts.slice);
    }
    let queue = opts.queue.unwrap_or("default");
    let queue_ok = !queue.is_empty()
        && queue.len() <= 64
        && queue.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !queue_ok {
        bail!("fila inválida `{queue}`: use de 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`");
    }
    if let Some(cron) = opts.cron
        && let Err(err) = rors_cron::Schedule::parse(cron)
    {
        bail!("cron inválido `{cron}`: {err}");
    }

    let mut plan = Plan::default();
    let jobs = format!("{dir}/jobs.rs");
    let code = match plan.current(root, &jobs)? {
        Some(current) => add_imports(&current, &IMPORTS.map(str::to_owned)),
        None => HEADER.to_owned(),
    };
    if code.contains(&format!("pub struct {} ", opts.name)) || code.contains(&format!("pub struct {};", opts.name)) {
        bail!("`{}` já existe em {jobs}; nada foi alterado", opts.name);
    }
    let code = format!("{}\n{}", code.trim_end(), job_code(opts, queue)) + "\n";
    plan.put(root, &jobs, code);

    let slice_mod = format!("{dir}/mod.rs");
    let current = plan.current(root, &slice_mod)?.unwrap_or_default();
    if !current.lines().any(|l| l.trim() == "pub mod jobs;") {
        plan.put(root, &slice_mod, append_line(&current, "pub mod jobs;", "pub mod "));
    }
    plan.create(root, &format!("tests/job_{}.rs", opts.name.to_snake_case()), test_code(opts))?;

    let mut warnings = Vec::new();
    if plan_job_queue(&mut plan, root, now, "rors generate job")? {
        warnings.push("a fila precisa da tabela `rors_jobs`: rode `rors db migrate`".to_owned());
    }
    warnings.push(
        "em produção, rode o worker (`<app> worker`): o `serve` só executa jobs com `jobs.worker_in_server`".to_owned(),
    );
    Ok(JobPlan { plan, warnings })
}

/// A fila de jobs ligada num projeto com banco, sem job nenhum: a migration `create_rors_jobs`
/// e `.jobs()` no `src/lib.rs`. É o que o preset `microservice` do `rors new` traz (ADR 0446).
///
/// # Errors
///
/// Projeto sem banco ou `src/lib.rs` sem o `App::builder()`.
pub fn job_queue(root: &Path, now: u64) -> Result<Plan> {
    require_database(root)?;
    let mut plan = Plan::default();
    plan_job_queue(&mut plan, root, now, "rors new --preset microservice")?;
    Ok(plan)
}

/// Planeja a migration da fila, se falta, e `.jobs()` no `src/lib.rs`. Devolve se a migration
/// entrou no plano.
pub(super) fn plan_job_queue(plan: &mut Plan, root: &Path, now: u64, by: &str) -> Result<bool> {
    let missing = !existing_migrations(root)?.iter().any(|(_, label)| label == "create_rors_jobs");
    if missing {
        let doc = format!("Fila dos jobs em segundo plano (gerada por `{by}`).");
        plan_migration(plan, root, "create_rors_jobs", JOBS_MIGRATION, &doc, now)?;
    }
    let lib = plan.current(root, LIB_RS)?.unwrap_or_default();
    if let Some(updated) =
        with_builder_calls(&lib, &[(".jobs()", Some("use rors::jobs::JobsExt as _;"))], "a fila de jobs")?
    {
        plan.put(root, LIB_RS, updated);
    }
    Ok(missing)
}

fn job_code(opts: &JobOpts<'_>, queue: &str) -> String {
    let name = opts.name;
    let queue_attr = if queue == "default" { String::new() } else { format!("queue = {queue:?}") };
    match opts.cron {
        Some(cron) => {
            let attrs = [Some(format!("cron = {cron:?}")), (!queue_attr.is_empty()).then_some(queue_attr)];
            let attrs: Vec<String> = attrs.into_iter().flatten().collect();
            format!(
                r#"
/// Job agendado `{name}`: o agendador o enfileira em `{cron}` (UTC), uma vez por horário.
#[derive(Debug, Default, Serialize, Deserialize, Job)]
#[job({attrs})]
pub struct {name};

impl Perform for {name} {{
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {{
        // Escreva aqui o trabalho: `ctx.db()`, `ctx.mailer()`… Um erro devolve o job à fila,
        // com espera crescente entre as tentativas.
        let _ = ctx;
        Ok(())
    }}
}}
"#,
                attrs = attrs.join(", ")
            )
        }
        None => {
            let attr = if queue_attr.is_empty() { String::new() } else { format!("#[job({queue_attr})]\n") };
            format!(
                r#"
/// Job `{name}`: `{name} {{ id }}.enqueue(&mut tx).await?` dentro da transação da action; só
/// roda se ela fizer commit.
#[derive(Debug, Serialize, Deserialize, Job)]
#[serde(deny_unknown_fields)]
{attr}pub struct {name} {{
    /// Troque pelos dados do job. Guarde ids, não Records: o payload vai em JSON para a fila
    /// e o job busca o estado atual quando roda.
    pub id: i64,
}}

impl Perform for {name} {{
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {{
        // Escreva aqui o trabalho: `ctx.db()`, `ctx.mailer()`… Um erro devolve o job à fila,
        // com espera crescente entre as tentativas.
        let _ = (self.id, ctx);
        Ok(())
    }}
}}
"#
            )
        }
    }
}

fn test_code(opts: &JobOpts<'_>) -> String {
    let (name, krate, slice) = (opts.name, opts.crate_name, opts.slice);
    let value = if opts.cron.is_some() { name.to_owned() } else { format!("{name} {{ id: 1 }}") };
    let snake = name.to_snake_case();
    format!(
        r#"//! Job `{name}` (gerado por `rors generate job`).

use {krate}::features::{slice}::jobs::{name};
use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {{
    let app = TestApp::new({krate}::app());
    let admin = app
        .ctx()
        .try_get::<dyn DatabaseAdmin>()
        .expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}}

#[tokio::test]
async fn {snake}_runs_from_the_queue() {{
    let app = app().await;
    {value}.enqueue(&app.ctx().db()).await.expect("enfileira");
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0), "o job rodou sem erro");
}}
"#
    )
}
