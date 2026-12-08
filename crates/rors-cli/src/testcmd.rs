//! `rors test`: os testes do projeto, de uma fatia ou de tudo, com `--watch` e `--json`
//! (ADR 0052).
//!
//! Sem `--slice`, roda `cargo test` e, se `web/package.json` tiver o script `test`, o `npm test`.
//! Com `--slice <fatia>`, roda os testes unitários de `features::<fatia>::` e os testes de
//! integração `tests/<fatia>.rs` e `tests/<fatia>_*.rs`.
//!
//! Com `src/features`, a etapa `boundaries` confere as fronteiras entre fatias sem compilar,
//! como o `rors check boundaries`, e segue `architecture.enforce_boundaries`.

use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use anyhow::{Result, bail};
use serde::Serialize;

use crate::generate::validate_ident;

/// Um comando de teste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    /// Pasta relativa à raiz do projeto.
    pub dir: String,
}

/// Opções de `rors test`.
#[derive(Debug, Default)]
pub(crate) struct Options {
    pub slice: Option<String>,
    /// Filtro de nome repassado ao `cargo test`.
    pub filter: Option<String>,
    pub watch: bool,
    pub json: bool,
    pub no_web: bool,
    /// Só os testes afetados pelo que mudou desde esta referência Git (ADR 0083).
    pub impact: Option<String>,
}

/// Os comandos que `opts` pede, sem executá-los.
pub(crate) fn plan(root: &Path, opts: &Options) -> Result<Vec<Run>> {
    let cargo = |name: &str, args: Vec<String>| Run {
        name: name.to_owned(),
        program: "cargo".to_owned(),
        args,
        dir: ".".to_owned(),
    };
    let mut runs = Vec::new();
    if let Some(reference) = &opts.impact {
        let changed = crate::impact::changed_files(root, &crate::impact::Source::Diff(reference.clone()))?;
        let report = crate::impact::analyze(root, changed)?;
        if !report.all {
            for slice in &report.slices {
                runs.push(cargo(&format!("unit {}", slice.name), unit_args(&slice.name, opts.filter.as_ref())));
            }
            if !report.tests.is_empty() {
                runs.push(cargo("integration", integration_args(&report.tests, opts.filter.as_ref())));
            }
            if report.web && !opts.no_web && has_web_tests(root) {
                runs.push(web());
            }
            return Ok(runs);
        }
    }
    match &opts.slice {
        None => {
            let mut args = vec!["test".to_owned()];
            args.extend(opts.filter.clone());
            runs.push(cargo("rust", args));
            if !opts.no_web && has_web_tests(root) {
                runs.push(web());
            }
        }
        Some(slice) => {
            validate_ident("nome de fatia", slice)?;
            if !root.join("src/features").join(slice).join("mod.rs").is_file() {
                bail!("a fatia `{slice}` não existe (src/features/{slice}/mod.rs)");
            }
            runs.push(cargo("unit", unit_args(slice, opts.filter.as_ref())));
            let files = integration_tests(root, slice);
            if !files.is_empty() {
                runs.push(cargo("integration", integration_args(&files, opts.filter.as_ref())));
            }
        }
    }
    Ok(runs)
}

/// `cargo test --lib features::<fatia>::[filtro]`.
fn unit_args(slice: &str, filter: Option<&String>) -> Vec<String> {
    let unit = filter.map_or_else(|| format!("features::{slice}::"), |filter| format!("features::{slice}::{filter}"));
    vec!["test".into(), "--lib".into(), unit]
}

/// `cargo test --test a --test b [filtro]`.
fn integration_args(files: &[String], filter: Option<&String>) -> Vec<String> {
    let mut args = vec!["test".to_owned()];
    for file in files {
        args.push("--test".to_owned());
        args.push(file.clone());
    }
    args.extend(filter.cloned());
    args
}

/// `npm test` em `web/`.
fn web() -> Run {
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    Run { name: "web".to_owned(), program: npm.to_owned(), args: vec!["test".to_owned()], dir: "web".to_owned() }
}

/// `tests/<fatia>.rs` e `tests/<fatia>_*.rs`, em ordem.
pub(crate) fn integration_tests(root: &Path, slice: &str) -> Vec<String> {
    let prefix = format!("{slice}_");
    let mut found: Vec<String> = std::fs::read_dir(root.join("tests"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "rs") || !path.is_file() {
                return None;
            }
            let stem = path.file_stem()?.to_str()?.to_owned();
            (stem == slice || stem.starts_with(&prefix)).then_some(stem)
        })
        .collect();
    found.sort();
    found
}

/// `web/package.json` com o script `test`.
fn has_web_tests(root: &Path) -> bool {
    std::fs::read_to_string(root.join("web/package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|pkg| pkg.get("scripts").and_then(|s| s.get("test")).is_some())
}

#[derive(Debug, Serialize)]
pub(crate) struct StepJson {
    name: String,
    command: String,
    status: &'static str,
    seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
}

/// O resultado de `rors test --json` e da ferramenta MCP `test_run`.
#[derive(Debug, Serialize)]
pub(crate) struct ReportJson {
    tool: &'static str,
    pub(crate) status: &'static str,
    steps: Vec<StepJson>,
}

/// Pastas observadas além das do `rors server`.
const WATCHED: [&str; 1] = ["tests"];

/// Aviso para quando `RORS__DATABASE__URL` está no ambiente. Variável de ambiente vale em todos
/// os ambientes, `test` inclusive: os testes deixam o banco isolado de `config/test.toml` e
/// rodam no banco da variável, em geral o de desenvolvimento (ADR 0066, lacuna 5).
pub(crate) fn database_url_warning(var: Option<&std::ffi::OsStr>) -> Option<&'static str> {
    var.map(|_| {
        "`RORS__DATABASE__URL` está definida e vale também nos testes, no lugar do banco de \
         `config/test.toml`. Para a senha do PostgreSQL de desenvolvimento, use `PGPASSWORD` ou \
         `~/.pgpass`, que só o PostgreSQL lê; para testar de propósito em outro banco, ignore o aviso"
    })
}

/// Roda o plano uma vez; com `--watch`, de novo a cada mudança.
pub(crate) fn run(root: &Path, opts: &Options) -> Result<ExitCode> {
    let runs = plan(root, opts)?;
    if runs.is_empty() {
        if opts.json {
            let report = ReportJson { tool: "test", status: "passed", steps: Vec::new() };
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("  ✔ nenhum teste afetado pelo que mudou (rors impact)");
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !opts.json
        && let Some(warning) = database_url_warning(std::env::var_os("RORS__DATABASE__URL").as_deref())
    {
        println!("  ⚠ {warning}\n");
    }
    if !opts.watch {
        return execute(root, &runs, opts.json);
    }
    let mut snapshot = crate::devserver::scan_with(root, &WATCHED);
    loop {
        // O resultado de cada rodada já foi mostrado; o modo watch só para no Ctrl-C.
        let _ = execute(root, &runs, false)?;
        println!("\n  ◷ esperando mudanças em src/, tests/ e config/ (Ctrl-C para sair)");
        let (path, next) = crate::devserver::wait_for_change(root, &snapshot, &WATCHED);
        snapshot = next;
        println!("\n  ✎ {} → rodando os testes de novo\n", path.display());
    }
}

fn run_all(root: &Path, runs: &[Run], mode: Output) -> Result<ReportJson> {
    let json = mode != Output::Terminal;
    let mut steps = Vec::new();
    for run in runs {
        let command = format!("{} {}", run.program, run.args.join(" "));
        let mut cmd = Command::new(&run.program);
        cmd.current_dir(root.join(&run.dir)).args(&run.args);
        if !json {
            println!("  ▸ {} ({command})", run.name);
        }
        let start = Instant::now();
        let (ok, output) = if json {
            cmd.stdin(Stdio::null());
            match crate::process::output_with_timeout(cmd, TIMEOUT) {
                Ok(Some(out)) => {
                    let text =
                        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                    (out.status.success(), Some(tail(&text, 80)))
                }
                Ok(None) => (false, Some(format!("passou de {} min e foi interrompido", TIMEOUT.as_secs() / 60))),
                Err(e) => (false, Some(format!("não executou: {e}"))),
            }
        } else {
            match cmd.status() {
                Ok(status) => (status.success(), None),
                Err(e) => (false, Some(format!("não executou: {e}"))),
            }
        };
        let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        if !json {
            match (&output, ok) {
                (_, true) => println!("  ✔ {} em {seconds}s", run.name),
                (Some(reason), false) => println!("  ✗ {}: {reason}", run.name),
                (None, false) => println!("  ✗ {} falhou", run.name),
            }
        }
        steps.push(StepJson {
            name: run.name.clone(),
            command,
            status: if ok { "passed" } else { "failed" },
            seconds,
            output: if ok { None } else { output },
        });
    }
    if let Some(step) = boundaries_step(root, crate::verify::in_ci()) {
        if !json {
            match (step.status, &step.output) {
                ("passed", _) => println!("  ✔ boundaries em {}s", step.seconds),
                ("warning", Some(reason)) => println!("  ⚠ boundaries: {reason}"),
                (_, Some(reason)) => println!("  ✗ boundaries: {reason}"),
                (_, None) => println!("  ✗ boundaries falhou"),
            }
        }
        steps.push(step);
    }
    let failed = steps.iter().any(|s| s.status == "failed");
    let report = ReportJson { tool: "test", status: if failed { "failed" } else { "passed" }, steps };
    if mode == Output::Json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    Ok(report)
}

/// Fronteiras entre fatias (ADR 0055), sem compilar: violação falha conforme
/// `architecture.enforce_boundaries` (no CI, por padrão) e, fora disso, é aviso. Sem
/// `src/features`, não há etapa.
fn boundaries_step(root: &Path, ci: bool) -> Option<StepJson> {
    use crate::boundaries::Enforce;
    if !root.join("src/features").is_dir() {
        return None;
    }
    let start = Instant::now();
    let (arch, _) = crate::boundaries::architecture(root);
    let fail = match arch.enforce {
        Enforce::Always => true,
        Enforce::InCi => ci,
        Enforce::Never => false,
    };
    let (status, output) = match crate::boundaries::check(root) {
        Ok(report) if report.violations.is_empty() => ("passed", None),
        Ok(report) => {
            let lines: Vec<String> =
                report.violations.iter().map(|v| format!("[{}] {}:{} {}", v.code, v.file, v.line, v.message)).collect();
            (if fail { "failed" } else { "warning" }, Some(lines.join("\n")))
        }
        Err(e) => ("failed", Some(format!("{e:#}"))),
    };
    let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    Some(StepJson {
        name: "boundaries".to_owned(),
        command: "rors check boundaries".to_owned(),
        status,
        seconds,
        output,
    })
}

/// Roda os testes de `opts` sem imprimir nada e devolve o relatório (ferramenta MCP `test_run`).
/// Cada comando tem o prazo de 30 minutos do modo `--json`.
pub(crate) fn collect(root: &Path, opts: &Options) -> Result<ReportJson> {
    let runs = plan(root, opts)?;
    run_all(root, &runs, Output::Collect)
}

/// Onde vai o resultado de cada comando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    /// Saída dos comandos no terminal, com resumo por linha.
    Terminal,
    /// Saída capturada e relatório JSON impresso no fim.
    Json,
    /// Saída capturada e relatório devolvido, sem imprimir.
    Collect,
}

fn execute(root: &Path, runs: &[Run], json: bool) -> Result<ExitCode> {
    let report = run_all(root, runs, if json { Output::Json } else { Output::Terminal })?;
    Ok(if report.status == "failed" { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// Prazo de cada comando no modo `--json` (agentes e CI): um teste travado não prende quem chamou.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

fn tail(text: &str, lines: usize) -> String {
    let total = text.lines().count();
    text.lines().skip(total.saturating_sub(lines)).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        std::fs::write(root.join("src/features/orders/mod.rs"), "").unwrap();
        std::fs::create_dir_all(root.join("tests")).unwrap();
        for file in ["orders.rs", "orders_api.rs", "ordersx.rs", "accounts.rs", "orders_notes.txt"] {
            std::fs::write(root.join("tests").join(file), "").unwrap();
        }
        tmp
    }

    fn args(runs: &[Run]) -> Vec<String> {
        runs.iter().map(|r| format!("{} [{}] {}", r.name, r.dir, r.args.join(" "))).collect()
    }

    #[test]
    fn boundaries_step_warns_locally_fails_in_ci_and_follows_enforce_boundaries() {
        let tmp = project();
        let root = tmp.path();
        assert_eq!(boundaries_step(root, true).unwrap().status, "passed");

        std::fs::write(root.join("src/features/orders/mod.rs"), "use crate::infra::smtp;\n").unwrap();
        let local = boundaries_step(root, false).unwrap();
        assert_eq!(local.status, "warning", "{local:?}");
        assert!(local.output.as_deref().unwrap().contains("[RORS-ARCH-004] src/features/orders/mod.rs:1"), "{local:?}");
        assert_eq!(local.command, "rors check boundaries");
        assert_eq!(boundaries_step(root, true).unwrap().status, "failed");

        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = true\n").unwrap();
        assert_eq!(boundaries_step(root, false).unwrap().status, "failed");
        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = false\n").unwrap();
        assert_eq!(boundaries_step(root, true).unwrap().status, "warning");

        let empty = tempfile::tempdir().unwrap();
        assert!(boundaries_step(empty.path(), true).is_none(), "sem src/features, sem etapa");
    }

    #[test]
    fn everything_runs_cargo_test_and_the_web_script_when_there_is_one() {
        let tmp = project();
        let root = tmp.path();
        assert_eq!(args(&plan(root, &Options::default()).unwrap()), ["rust [.] test"]);

        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web/package.json"), r#"{"scripts":{"typecheck":"tsc"}}"#).unwrap();
        assert_eq!(plan(root, &Options::default()).unwrap().len(), 1, "sem script `test`, sem web");

        std::fs::write(root.join("web/package.json"), r#"{"scripts":{"test":"vitest run"}}"#).unwrap();
        let opts = Options { filter: Some("checkout".into()), ..Options::default() };
        let runs = plan(root, &opts).unwrap();
        assert_eq!(args(&runs), ["rust [.] test checkout", "web [web] test"]);
        let no_web = Options { no_web: true, ..Options::default() };
        assert_eq!(plan(root, &no_web).unwrap().len(), 1);
    }

    #[test]
    fn a_slice_runs_its_unit_tests_and_its_integration_files() {
        let tmp = project();
        let opts = Options { slice: Some("orders".into()), ..Options::default() };
        assert_eq!(
            args(&plan(tmp.path(), &opts).unwrap()),
            ["unit [.] test --lib features::orders::", "integration [.] test --test orders --test orders_api"]
        );
        let opts = Options { slice: Some("orders".into()), filter: Some("cancel".into()), ..Options::default() };
        assert_eq!(
            args(&plan(tmp.path(), &opts).unwrap()),
            [
                "unit [.] test --lib features::orders::cancel",
                "integration [.] test --test orders --test orders_api cancel"
            ]
        );
    }

    #[test]
    fn a_slice_without_integration_files_runs_only_the_unit_tests() {
        let tmp = project();
        std::fs::create_dir_all(tmp.path().join("src/features/billing")).unwrap();
        std::fs::write(tmp.path().join("src/features/billing/mod.rs"), "").unwrap();
        let opts = Options { slice: Some("billing".into()), ..Options::default() };
        assert_eq!(args(&plan(tmp.path(), &opts).unwrap()), ["unit [.] test --lib features::billing::"]);
    }

    #[test]
    fn a_database_url_in_the_environment_is_flagged_because_it_reaches_the_tests() {
        assert_eq!(database_url_warning(None), None);
        let warning = database_url_warning(Some(std::ffi::OsStr::new("postgres://x/y"))).expect("avisa");
        assert!(warning.contains("RORS__DATABASE__URL") && warning.contains("PGPASSWORD"), "{warning}");
        assert!(!warning.contains("postgres://x/y"), "o aviso não repete a URL, que pode ter senha");
    }

    #[test]
    fn impact_runs_only_the_tests_of_the_slices_the_change_reaches() {
        let tmp = project();
        let root = tmp.path();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
        std::fs::write(root.join("src/features/mod.rs"), "pub mod orders;\npub mod billing;\n").unwrap();
        std::fs::create_dir_all(root.join("src/features/billing")).unwrap();
        std::fs::write(root.join("src/features/billing/mod.rs"), "").unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        let opts = Options { impact: Some("HEAD".into()), ..Options::default() };
        assert!(plan(root, &opts).unwrap().is_empty(), "nada mudou");

        std::fs::write(root.join("src/features/orders/mod.rs"), "// mudou\n").unwrap();
        std::fs::write(root.join("tests/accounts.rs"), "// mudou\n").unwrap();
        assert_eq!(
            args(&plan(root, &opts).unwrap()),
            [
                "unit orders [.] test --lib features::orders::",
                "integration [.] test --test accounts --test orders --test orders_api"
            ]
        );

        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.2.0\"\n").unwrap();
        assert_eq!(args(&plan(root, &opts).unwrap()), ["rust [.] test"], "arquivo compartilhado roda tudo");
    }

    #[test]
    fn unknown_or_invalid_slices_are_refused() {
        let tmp = project();
        let err = |slice: &str| {
            plan(tmp.path(), &Options { slice: Some(slice.into()), ..Options::default() }).unwrap_err().to_string()
        };
        assert!(err("billing").contains("não existe"));
        assert!(err("../x").contains("inválido"));
    }
}
