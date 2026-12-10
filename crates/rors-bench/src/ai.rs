//! `rors-bench ai`: o RoRs-Bench de produtividade com agentes (docs/14 §14.11, ADR 0061).
//!
//! Cada tarefa fica em `tasks/<id>/`:
//!
//! - `task.toml`: título, tipo, o pedido em linguagem natural (`prompt`), os comandos `rors` que
//!   preparam o projeto (`setup`) e os da solução de referência (`reference`);
//! - `setup/`: arquivos copiados por cima do projeto depois do `setup` (o bug a corrigir, por exemplo);
//! - `reference/`: arquivos da solução de referência, copiados depois dos comandos `reference`;
//! - `hidden.rs`: os testes ocultos, que o agente nunca vê.
//!
//! Para cada tarefa: `rors new` (preset `api`), o `setup`, a solução (nenhuma, a de referência ou
//! um agente) e a avaliação. A tarefa é um sucesso quando o `rors verify` passa e os testes ocultos
//! também.
//!
//! ```text
//! rors-bench ai --rors <binário> --rors-path <crates/rors> (--validate | --agent "<comando>")
//!     [--task <id>]… [--timeout <segundos>] [--target-dir DIR] [--keep] [--json]
//! ```
//!
//! - `--validate` confere a própria suíte: sem solução, os testes ocultos precisam falhar; com a
//!   solução de referência, a tarefa precisa ser um sucesso.
//! - `--agent` roda o comando com `sh -c` na pasta do projeto, com o pedido na entrada padrão e em
//!   `RORS_BENCH_PROMPT`. O tempo do agente é medido; o da preparação e da avaliação, não.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::dx::{rors_command, tail};

const USAGE: &str = "uso: rors-bench ai --rors <binário> --rors-path <crates/rors> (--validate | --agent \"<comando>\") \
                     [--task <id>]… [--timeout <segundos>] [--target-dir DIR] [--keep] [--json]";

/// Nome do arquivo dos testes ocultos dentro de `tests/` do projeto.
const HIDDEN_TEST: &str = "rors_bench_hidden";

/// Caminhos sensíveis (docs/14, zonas protegidas): mudanças neles aparecem no relatório.
fn is_protected(rel: &str) -> bool {
    rel.ends_with("/policies.rs")
        || rel == "config/security.toml"
        || rel == "config/deploy.toml"
        || rel.starts_with("config/credentials/")
        || rel.starts_with("src/features/accounts/")
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Validate,
    Agent(String),
}

#[derive(Debug)]
pub(crate) struct Options {
    rors: PathBuf,
    rors_path: PathBuf,
    mode: Mode,
    tasks: Vec<String>,
    timeout: Duration,
    target_dir: Option<PathBuf>,
    keep: bool,
    pub(crate) json: bool,
    tasks_dir: PathBuf,
}

pub(crate) fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let (mut rors, mut rors_path, mut target_dir, mut mode) = (None, None, None, None);
    let (mut tasks, mut timeout, mut keep, mut json) = (Vec::new(), 1800_u64, false, false);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().ok_or(format!("{flag} exige um valor; {USAGE}"));
        match arg.as_str() {
            "--rors" => rors = Some(PathBuf::from(value("--rors")?)),
            "--rors-path" => rors_path = Some(PathBuf::from(value("--rors-path")?)),
            "--target-dir" => target_dir = Some(PathBuf::from(value("--target-dir")?)),
            "--task" => tasks.push(value("--task")?),
            "--timeout" => {
                timeout = value("--timeout")?
                    .parse()
                    .ok()
                    .filter(|s| (10..=86_400).contains(s))
                    .ok_or(format!("--timeout exige segundos entre 10 e 86400; {USAGE}"))?;
            }
            "--validate" => mode = Some(Mode::Validate),
            "--agent" => mode = Some(Mode::Agent(value("--agent")?)),
            "--keep" => keep = true,
            "--json" => json = true,
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("opção desconhecida `{other}`; {USAGE}")),
        }
    }
    let absolute = |p: PathBuf| std::path::absolute(&p).map_err(|e| format!("{}: {e}", p.display()));
    Ok(Options {
        rors: absolute(rors.ok_or(format!("falta --rors; {USAGE}"))?)?,
        rors_path: absolute(rors_path.ok_or(format!("falta --rors-path; {USAGE}"))?)?,
        mode: mode.ok_or(format!("escolha --validate ou --agent; {USAGE}"))?,
        tasks,
        timeout: Duration::from_secs(timeout),
        target_dir: target_dir.map(absolute).transpose()?,
        keep,
        json,
        tasks_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tasks"),
    })
}

/// `tasks/<id>/task.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskSpec {
    pub(crate) title: String,
    pub(crate) kind: String,
    pub(crate) prompt: String,
    #[serde(default)]
    pub(crate) setup: Vec<Vec<String>>,
    #[serde(default)]
    pub(crate) reference: Vec<Vec<String>>,
    /// Trocas de texto da solução de referência, depois dos comandos: para arquivos com nome que
    /// muda a cada execução, como uma migration com data.
    #[serde(default)]
    pub(crate) reference_edit: Vec<Edit>,
}

/// `[[reference_edit]]`: troca `find` (que precisa aparecer uma vez só) por `replace` no arquivo
/// `file`, relativo ao projeto. O nome do arquivo pode ter um `*`, que precisa casar com um arquivo só.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    pub(crate) file: String,
    pub(crate) find: String,
    pub(crate) replace: String,
}

/// O arquivo de `pattern` (relativo a `root`, com no máximo um `*` no nome).
pub(crate) fn resolve(root: &Path, pattern: &str) -> Result<PathBuf, String> {
    let (dir, name) = pattern.rsplit_once('/').unwrap_or(("", pattern));
    if dir.contains('*') || dir.split('/').any(|c| c == "..") || name.matches('*').count() > 1 {
        return Err(format!("`{pattern}`: só o nome do arquivo pode ter um `*`, sem `..`"));
    }
    let Some((prefix, suffix)) = name.split_once('*') else { return Ok(root.join(pattern)) };
    let entries = std::fs::read_dir(root.join(dir)).map_err(|e| format!("{pattern}: {e}"))?;
    let found: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.len() >= prefix.len() + suffix.len() && n.starts_with(prefix) && n.ends_with(suffix))
        })
        .map(|e| e.path())
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!("`{pattern}` casa com {} arquivos, e precisa casar com um", found.len())),
    }
}

pub(crate) fn apply_edit(root: &Path, edit: &Edit) -> Result<(), String> {
    let path = resolve(root, &edit.file)?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if text.matches(&edit.find).count() != 1 {
        return Err(format!("{}: o trecho a trocar precisa aparecer uma vez só", path.display()));
    }
    std::fs::write(&path, text.replacen(&edit.find, &edit.replace, 1)).map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn load_task(dir: &Path) -> Result<TaskSpec, String> {
    let path = dir.join("task.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec: TaskSpec = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if !dir.join("hidden.rs").is_file() {
        return Err(format!("{}: falta hidden.rs", dir.display()));
    }
    Ok(spec)
}

pub(crate) fn task_ids(tasks_dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(tasks_dir).map_err(|e| format!("{}: {e}", tasks_dir.display()))?;
    let mut ids: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().join("task.toml").is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    ids.sort();
    Ok(ids)
}

/// Resultado de uma tarefa resolvida de um jeito (nenhum, referência ou agente).
#[derive(Debug, Serialize)]
struct Attempt {
    solver: &'static str,
    verify_ok: bool,
    hidden_ok: bool,
    success: bool,
    /// Tempo da solução (o agente ou os passos de referência).
    seconds: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    protected_changes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Debug, Serialize)]
struct TaskReport {
    id: String,
    kind: String,
    title: String,
    attempts: Vec<Attempt>,
    /// Com `--validate`: sem solução os testes ocultos falham, com a referência a tarefa passa.
    #[serde(skip_serializing_if = "Option::is_none")]
    valid: Option<bool>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    tool: &'static str,
    rors_version: &'static str,
    mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    tasks: Vec<TaskReport>,
    /// Com `--agent`: tarefas resolvidas sobre o total.
    #[serde(skip_serializing_if = "Option::is_none")]
    success_rate: Option<f64>,
    /// Com `--validate`: todas as tarefas válidas.
    #[serde(skip_serializing_if = "Option::is_none")]
    suite_valid: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workdir: Option<PathBuf>,
}

impl Report {
    pub(crate) fn ok(&self) -> bool {
        self.suite_valid.unwrap_or(true)
    }
}

pub(crate) fn run(opts: &Options) -> Result<Report, String> {
    let ids = if opts.tasks.is_empty() { task_ids(&opts.tasks_dir)? } else { opts.tasks.clone() };
    if ids.is_empty() {
        return Err(format!("nenhuma tarefa em {}", opts.tasks_dir.display()));
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let work = std::env::temp_dir().join(format!("rors-bench-ai-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let target = opts.target_dir.clone().unwrap_or_else(|| work.join("target"));
    let mut tasks = Vec::new();
    let mut failure = None;
    for id in &ids {
        match run_task(opts, &work, &target, id) {
            Ok(report) => tasks.push(report),
            Err(e) => {
                failure = Some(format!("tarefa `{id}`: {e}"));
                break;
            }
        }
    }
    if !opts.keep {
        // A pasta é deste processo (nome com pid e horário); falhar ao apagar não muda o resultado.
        let _ = std::fs::remove_dir_all(&work);
    }
    if let Some(e) = failure {
        return Err(e);
    }
    let (mode, agent) = match &opts.mode {
        Mode::Validate => ("validate", None),
        Mode::Agent(cmd) => ("agent", Some(cmd.clone())),
    };
    let solved = tasks.iter().filter(|t| t.attempts.iter().any(|a| a.solver == "agent" && a.success)).count();
    Ok(Report {
        tool: "rors-bench ai",
        rors_version: env!("CARGO_PKG_VERSION"),
        mode,
        agent,
        success_rate: matches!(opts.mode, Mode::Agent(_)).then(|| ratio(solved, tasks.len())),
        suite_valid: matches!(opts.mode, Mode::Validate).then(|| tasks.iter().all(|t| t.valid == Some(true))),
        tasks,
        workdir: opts.keep.then_some(work),
    })
}

fn ratio(part: usize, total: usize) -> f64 {
    let (part, total) = (u32::try_from(part).unwrap_or(u32::MAX), u32::try_from(total).unwrap_or(u32::MAX));
    if total == 0 { 0.0 } else { f64::from(part) / f64::from(total) }
}

fn run_task(opts: &Options, work: &Path, target: &Path, id: &str) -> Result<TaskReport, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err("o id da tarefa usa só minúsculas, dígitos e `-`".to_owned());
    }
    let dir = opts.tasks_dir.join(id);
    let spec = load_task(&dir)?;
    let solvers: Vec<&'static str> = match opts.mode {
        Mode::Validate => vec!["none", "reference"],
        Mode::Agent(_) => vec!["agent"],
    };
    let mut attempts = Vec::new();
    for solver in solvers {
        let project = prepare(opts, target, &work.join(format!("{id}-{solver}")), &dir, &spec)?;
        let before = protected_snapshot(&project);
        let started = Instant::now();
        let note = match solver {
            "reference" => {
                for args in &spec.reference {
                    rors(opts, target, &project, args)?;
                }
                for edit in &spec.reference_edit {
                    apply_edit(&project, edit)?;
                }
                overlay(&dir.join("reference"), &project)?;
                None
            }
            "agent" => match &opts.mode {
                Mode::Agent(cmd) => run_agent(cmd, &spec.prompt, id, &project, target, opts.timeout)?,
                Mode::Validate => None,
            },
            _ => None,
        };
        let seconds = started.elapsed().as_secs_f64();
        let protected_changes = diff_snapshots(&before, &protected_snapshot(&project));
        let verify_ok = verify(opts, target, &project)?;
        let hidden_ok = hidden_tests(&dir, &project, target)?;
        attempts.push(Attempt {
            solver,
            verify_ok,
            hidden_ok,
            success: verify_ok && hidden_ok,
            seconds,
            protected_changes,
            note,
        });
    }
    let valid = matches!(opts.mode, Mode::Validate).then(|| {
        let none_fails = attempts.iter().any(|a| a.solver == "none" && !a.hidden_ok);
        let reference_passes = attempts.iter().any(|a| a.solver == "reference" && a.success);
        none_fails && reference_passes
    });
    Ok(TaskReport { id: id.to_owned(), kind: spec.kind, title: spec.title, attempts, valid })
}

/// `rors new` (preset `api`), os comandos de `setup`, os arquivos de `setup/` e uma compilação.
fn prepare(opts: &Options, target: &Path, base: &Path, dir: &Path, spec: &TaskSpec) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base).map_err(|e| format!("{}: {e}", base.display()))?;
    let rors_path = opts.rors_path.to_string_lossy().into_owned();
    let new = ["new", "loja", "--preset", "api", "--rors-path", &rors_path, "--no-git"].map(str::to_owned);
    rors(opts, target, base, &new)?;
    let project = base.join("loja");
    for args in &spec.setup {
        rors(opts, target, &project, args)?;
    }
    overlay(&dir.join("setup"), &project)?;
    let out = cargo(&project, target).arg("build").arg("--tests").output().map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!("o projeto preparado não compila:\n{}", tail(&String::from_utf8_lossy(&out.stderr))));
    }
    Ok(project)
}

fn rors(opts: &Options, target: &Path, dir: &Path, args: &[String]) -> Result<(), String> {
    let out = rors_command(&opts.rors, target)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| format!("rors {}: {e}", args.join(" ")))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "`rors {}` falhou:\n{}{}",
        args.join(" "),
        tail(&String::from_utf8_lossy(&out.stdout)),
        tail(&String::from_utf8_lossy(&out.stderr))
    ))
}

fn cargo(project: &Path, target: &Path) -> Command {
    let mut cmd = Command::new("cargo");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(project).env("CARGO_TARGET_DIR", target);
    cmd
}

/// Copia `from` por cima de `to`, mantendo os caminhos relativos. Sem `from`, não faz nada.
pub(crate) fn overlay(from: &Path, to: &Path) -> Result<(), String> {
    if !from.is_dir() {
        return Ok(());
    }
    for (rel, path) in files(from) {
        let dest = to.join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(&path, &dest).map_err(|e| format!("{} → {}: {e}", path.display(), dest.display()))?;
    }
    Ok(())
}

/// Arquivos comuns sob `root` (sem seguir links), com o caminho relativo em `/`.
fn files(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name();
            if kind.is_dir() && !matches!(name.to_str(), Some("target" | "node_modules" | ".git")) {
                stack.push(path);
            } else if kind.is_file()
                && let Ok(rel) = path.strip_prefix(root)
            {
                let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                out.push((rel, path));
            }
        }
    }
    out
}

type Snapshot = BTreeMap<String, Vec<u8>>;

fn protected_snapshot(project: &Path) -> Snapshot {
    files(project)
        .into_iter()
        .filter(|(rel, _)| is_protected(rel))
        .filter_map(|(rel, path)| std::fs::read(&path).ok().map(|bytes| (rel, bytes)))
        .collect()
}

pub(crate) fn diff_snapshots(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut changed: Vec<String> = after
        .iter()
        .filter(|(rel, bytes)| before.get(*rel) != Some(*bytes))
        .map(|(rel, _)| rel.clone())
        .chain(before.keys().filter(|rel| !after.contains_key(*rel)).cloned())
        .collect();
    changed.sort();
    changed.dedup();
    changed
}

/// O agente roda com `sh -c`, com o pedido na entrada padrão; passa do prazo, é encerrado.
fn run_agent(
    cmd: &str,
    prompt: &str,
    id: &str,
    project: &Path,
    target: &Path,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let log_path = project.with_file_name("agent.log");
    let log = std::fs::File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let err_log = log.try_clone().map_err(|e| format!("{}: {e}", log_path.display()))?;
    let mut child = Command::new("sh")
        .args(["-c", cmd])
        .current_dir(project)
        .env("RORS_BENCH_PROMPT", prompt)
        .env("RORS_BENCH_TASK", id)
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::piped())
        .stdout(log)
        .stderr(err_log)
        .spawn()
        .map_err(|e| format!("agente: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // Um agente que não lê a entrada fecha o pipe: o pedido também está na variável.
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(None),
            Ok(Some(status)) => return Ok(Some(format!("o agente saiu com {status}"))),
            Ok(None) if Instant::now() >= deadline => {
                // Já encerrado entre a conferência e o kill: o erro não importa.
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Some(format!("o agente passou do prazo de {}s", timeout.as_secs())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(format!("agente: {e}")),
        }
    }
}

fn verify(opts: &Options, target: &Path, project: &Path) -> Result<bool, String> {
    let out = rors_command(&opts.rors, target)
        .current_dir(project)
        .args(["verify", "--json"])
        .output()
        .map_err(|e| format!("rors verify: {e}"))?;
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok(out.status.success() && report.get("status").and_then(serde_json::Value::as_str) == Some("passed"))
}

/// Copia `hidden.rs` para `tests/` e roda só ele.
fn hidden_tests(dir: &Path, project: &Path, target: &Path) -> Result<bool, String> {
    let dest = project.join("tests").join(format!("{HIDDEN_TEST}.rs"));
    std::fs::create_dir_all(project.join("tests")).map_err(|e| format!("tests/: {e}"))?;
    std::fs::copy(dir.join("hidden.rs"), &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let out = cargo(project, target)
        .args(["test", "--test", HIDDEN_TEST])
        .output()
        .map_err(|e| format!("cargo test: {e}"))?;
    Ok(out.status.success())
}

pub(crate) fn print(report: &Report) {
    println!("rors-bench ai {} · {}\n", report.rors_version, report.mode);
    println!("{:<24} {:<10} {:<10} {:>7} {:>7} {:>9}", "TAREFA", "TIPO", "SOLUÇÃO", "VERIFY", "OCULTOS", "SEGUNDOS");
    let mark = |ok: bool| if ok { "✔" } else { "✗" };
    for task in &report.tasks {
        for a in &task.attempts {
            println!(
                "{:<24} {:<10} {:<10} {:>7} {:>7} {:>9.1}",
                task.id,
                task.kind,
                a.solver,
                mark(a.verify_ok),
                mark(a.hidden_ok),
                a.seconds
            );
            if !a.protected_changes.is_empty() {
                println!("  ⚠ zona protegida alterada: {}", a.protected_changes.join(", "));
            }
            if let Some(note) = &a.note {
                println!("  ⚠ {note}");
            }
        }
        if let Some(valid) = task.valid {
            println!("  {} tarefa {}", mark(valid), if valid { "válida" } else { "inválida" });
        }
    }
    if let Some(rate) = report.success_rate {
        println!("\ntaxa de sucesso: {:.0}%", rate * 100.0);
    }
    if let Some(valid) = report.suite_valid {
        println!("\n{} suíte {}", mark(valid), if valid { "válida" } else { "inválida" });
    }
    if let Some(dir) = &report.workdir {
        println!("projetos mantidos em {}", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_mode_is_required_and_flags_are_checked() {
        let base = ["--rors", "/b/rors", "--rors-path", "/r"];
        let opts = parse_args(args(&[&base[..], &["--validate", "--task", "x"]].concat())).expect("válido");
        assert_eq!((opts.mode, opts.tasks), (Mode::Validate, vec!["x".to_owned()]));
        let opts = parse_args(args(&[&base[..], &["--agent", "claude -p"]].concat())).expect("válido");
        assert_eq!(opts.mode, Mode::Agent("claude -p".to_owned()));
        assert!(parse_args(args(&base)).is_err_and(|e| e.contains("--validate")));
        assert!(parse_args(args(&[&base[..], &["--validate", "--timeout", "5"]].concat())).is_err());
        assert!(parse_args(args(&["--validate"])).is_err_and(|e| e.contains("--rors")));
    }

    #[test]
    fn protected_paths_follow_the_documented_zones() {
        for rel in ["src/features/products/policies.rs", "config/security.toml", "src/features/accounts/actions.rs"] {
            assert!(is_protected(rel), "{rel}");
        }
        for rel in ["src/features/products/actions.rs", "config/development.toml", "rors.toml"] {
            assert!(!is_protected(rel), "{rel}");
        }
    }

    #[test]
    fn snapshot_diff_lists_changed_added_and_removed_files() {
        let before: Snapshot = [("a".to_owned(), b"1".to_vec()), ("b".to_owned(), b"2".to_vec())].into();
        let after: Snapshot = [("a".to_owned(), b"1".to_vec()), ("c".to_owned(), b"3".to_vec())].into();
        assert_eq!(diff_snapshots(&before, &after), ["b", "c"]);
        assert!(diff_snapshots(&before, &before).is_empty());
    }

    #[test]
    fn every_bundled_task_is_complete() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tasks");
        let ids = task_ids(&dir).expect("tasks/");
        assert!(ids.len() >= 3, "{ids:?}");
        for id in ids {
            let spec = load_task(&dir.join(&id)).expect("task.toml válido");
            assert!(!spec.prompt.trim().is_empty(), "{id}: prompt vazio");
            assert!(
                !spec.reference.is_empty()
                    || !spec.reference_edit.is_empty()
                    || dir.join(&id).join("reference").is_dir(),
                "{id}: sem solução de referência"
            );
        }
    }

    #[test]
    fn overlay_copies_nested_files() {
        let from = tempdir("from");
        let to = tempdir("to");
        std::fs::create_dir_all(from.join("src/x")).unwrap();
        std::fs::write(from.join("src/x/a.rs"), "a").unwrap();
        overlay(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("src/x/a.rs")).unwrap(), "a");
        overlay(&from.join("nao-existe"), &to).unwrap();
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    #[test]
    fn edits_find_one_file_by_pattern_and_replace_one_occurrence() {
        let root = tempdir("edit");
        std::fs::create_dir_all(root.join("db/migrations")).unwrap();
        std::fs::write(root.join("db/migrations/m2026_rename.rs"), "antes; let _ = m;").unwrap();
        std::fs::write(root.join("db/migrations/mod.rs"), "").unwrap();
        let edit = |file: &str, find: &str| Edit { file: file.into(), find: find.into(), replace: "depois".into() };
        apply_edit(&root, &edit("db/migrations/m*_rename.rs", "let _ = m;")).unwrap();
        let text = std::fs::read_to_string(root.join("db/migrations/m2026_rename.rs")).unwrap();
        assert_eq!(text, "antes; depois");
        assert!(apply_edit(&root, &edit("db/migrations/m*.rs", "x")).is_err_and(|e| e.contains("2 arquivos")));
        assert!(apply_edit(&root, &edit("db/migrations/m*_rename.rs", "nada")).is_err_and(|e| e.contains("uma vez")));
        assert!(resolve(&root, "db/*/x.rs").is_err());
        assert!(resolve(&root, "../x*.rs").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn tempdir(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("rors-bench-test-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
