//! `rors fix` e a ferramenta MCP `fix` (docs/14 §14.5 e §14.7): aplica as correções que a
//! própria ferramenta marca como seguras para máquina. Hoje, o `rustfmt` (`cargo fmt`) e as
//! sugestões do clippy com `MachineApplicable` (`cargo clippy --fix`). Diz quais arquivos mudaram,
//! para que o diff seja revisado como qualquer outro.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;

/// Prazo do `cargo fmt`.
const FMT_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// Prazo do `cargo clippy --fix` (compila o projeto).
const CLIPPY_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Mais arquivos `.rs` comparados antes e depois.
const MAX_FILES: usize = 20_000;
/// Maior arquivo comparado; acima disso ele fica fora da lista de alterados.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Pastas que não são código do projeto.
const SKIPPED_DIRS: [&str; 4] = ["target", "node_modules", "web", "vendor"];

/// Uma correção automática.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Step {
    /// `cargo fmt --all`.
    Fmt,
    /// `cargo clippy --fix --all-targets` (só sugestões `MachineApplicable`).
    Clippy,
}

impl Step {
    pub(crate) const ALL: [Step; 2] = [Step::Fmt, Step::Clippy];

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "fmt" => Some(Self::Fmt),
            "clippy" => Some(Self::Clippy),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Fmt => "fmt",
            Self::Clippy => "clippy",
        }
    }
}

/// O resultado de uma correção.
#[derive(Debug, Serialize)]
pub(crate) struct StepReport {
    pub(crate) step: Step,
    /// `ok` ou `failed` (o comando falhou ou passou do prazo).
    pub(crate) status: &'static str,
    pub(crate) ms: u128,
    /// O fim da saída de erro, quando falhou.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

/// O resultado do `rors fix`.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) tool: &'static str,
    /// `ok` quando todas as correções rodaram; `failed` se alguma falhou.
    pub(crate) status: &'static str,
    pub(crate) steps: Vec<StepReport>,
    /// Arquivos `.rs` alterados pelas correções, relativos à raiz.
    pub(crate) changed: Vec<String>,
    pub(crate) next: &'static str,
}

/// Aplica `steps`, em ordem, em `root`.
///
/// # Errors
///
/// Lista de correções vazia ou `cargo` indisponível.
pub(crate) fn collect(root: &Path, steps: &[Step]) -> Result<Report> {
    if steps.is_empty() {
        bail!("nenhuma correção pedida; use fmt ou clippy");
    }
    let before = snapshot(root);
    let mut reports = Vec::new();
    for &step in steps {
        reports.push(run_step(root, step)?);
    }
    let after = snapshot(root);
    let mut changed: Vec<String> =
        after.iter().filter(|(p, h)| before.get(*p) != Some(h)).map(|(p, _)| p.clone()).collect();
    changed.extend(before.keys().filter(|p| !after.contains_key(*p)).cloned());
    changed.sort();
    changed.dedup();
    let failed = reports.iter().any(|r| r.status == "failed");
    Ok(Report {
        tool: "fix",
        status: if failed { "failed" } else { "ok" },
        steps: reports,
        changed,
        next: "revise o diff dos arquivos alterados e rode `rors verify --impact`",
    })
}

fn run_step(root: &Path, step: Step) -> Result<StepReport> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root);
    let timeout = match step {
        Step::Fmt => {
            cmd.args(["fmt", "--all"]);
            FMT_TIMEOUT
        }
        Step::Clippy => {
            // `--allow-dirty`/`--allow-staged`: quem chama já está no meio de uma mudança; o
            // `changed` do relatório diz o que o clippy tocou.
            cmd.args(["clippy", "--fix", "--allow-dirty", "--allow-staged", "--all-targets", "--quiet"]);
            CLIPPY_TIMEOUT
        }
    };
    let started = Instant::now();
    let out = crate::process::output_with_timeout(cmd, timeout).context("não foi possível executar `cargo`")?;
    let ms = started.elapsed().as_millis();
    let error = match out {
        Some(out) if out.status.success() => None,
        Some(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let lines: Vec<&str> = stderr.lines().collect();
            Some(lines.iter().skip(lines.len().saturating_sub(40)).copied().collect::<Vec<_>>().join("\n"))
        }
        None => Some(format!("`cargo {}` passou de {} s e foi interrompido", step.name(), timeout.as_secs())),
    };
    Ok(StepReport { step, status: if error.is_some() { "failed" } else { "ok" }, ms, error })
}

/// Resumo do conteúdo de cada `.rs` do projeto (fora de `target/`, pastas ocultas e do frontend).
fn snapshot(root: &Path) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            if out.len() >= MAX_FILES {
                return out;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                }
            } else if kind.is_file()
                && name.ends_with(".rs")
                && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE_BYTES)
                && let Ok(bytes) = std::fs::read(&path)
                && let Ok(rel) = path.strip_prefix(root)
            {
                let mut hasher = DefaultHasher::new();
                bytes.hash(&mut hasher);
                out.insert(rel.to_string_lossy().replace('\\', "/"), hasher.finish());
            }
        }
    }
    out
}

/// `rors fix [--only fmt|clippy] [--json]`.
pub(crate) fn run(root: &Path, only: Option<&str>, json: bool) -> Result<ExitCode> {
    let steps = match only {
        None => Step::ALL.to_vec(),
        Some(name) => {
            vec![Step::parse(name).with_context(|| format!("correção desconhecida `{name}`; use fmt ou clippy"))?]
        }
    };
    let report = collect(root, &steps)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for s in &report.steps {
            let mark = if s.status == "ok" { '✔' } else { '✗' };
            println!("  ▸ {:<7} {mark} {:.1}s", s.step.name(), s.ms as f64 / 1000.0);
            if let Some(err) = &s.error {
                println!("{err}");
            }
        }
        if report.changed.is_empty() {
            println!("\n  nada a corrigir");
        } else {
            println!("\n  alterados:");
            for path in &report.changed {
                println!("    {path}");
            }
            println!("\n  {}", report.next);
        }
    }
    Ok(if report.status == "ok" { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crate_at(root: &Path, main: &str) {
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fixdemo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), main).unwrap();
    }

    #[test]
    fn steps_are_parsed_by_name() {
        assert_eq!(Step::parse("fmt"), Some(Step::Fmt));
        assert_eq!(Step::parse("clippy"), Some(Step::Clippy));
        assert_eq!(Step::parse("prettier"), None);
        assert!(collect(Path::new("."), &[]).is_err(), "sem correção não roda nada");
    }

    #[test]
    fn fmt_rewrites_and_reports_the_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        crate_at(dir.path(), "fn main(){let x=1;println!(\"{}\",x);}\n");
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("target/gerado.rs"), "fn  x(){}\n").unwrap();
        let report = collect(dir.path(), &[Step::Fmt]).unwrap();
        assert_eq!(report.status, "ok", "{report:?}");
        assert_eq!(report.changed, ["src/main.rs"]);
        let text = std::fs::read_to_string(dir.path().join("src/main.rs")).unwrap();
        assert!(text.contains("let x = 1;"), "{text}");

        let again = collect(dir.path(), &[Step::Fmt]).unwrap();
        assert!(again.changed.is_empty(), "idempotente: {again:?}");
    }

    #[test]
    fn clippy_applies_machine_applicable_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        crate_at(dir.path(), "fn one() -> i32 {\n    return 1;\n}\n\nfn main() {\n    println!(\"{}\", one());\n}\n");
        // Sem controle de versão o `cargo fix` recusa: não haveria diff para revisar.
        let refused = collect(dir.path(), &[Step::Clippy]).unwrap();
        assert_eq!(refused.status, "failed");
        assert!(refused.steps[0].error.as_deref().is_some_and(|e| e.contains("VCS")), "{refused:?}");
        let git = std::process::Command::new("git").current_dir(dir.path()).args(["init", "-q"]).status();
        assert!(git.expect("git instalado").success());
        let report = collect(dir.path(), &[Step::Clippy]).unwrap();
        assert_eq!(report.status, "ok", "{report:?}");
        assert_eq!(report.changed, ["src/main.rs"]);
        let text = std::fs::read_to_string(dir.path().join("src/main.rs")).unwrap();
        assert!(!text.contains("return 1;"), "{text}");
    }

    #[test]
    fn a_failing_step_is_reported_without_hiding_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        crate_at(dir.path(), "fn main() {\n");
        let report = collect(dir.path(), &[Step::Fmt]).unwrap();
        assert_eq!(report.status, "failed");
        assert!(report.steps.first().is_some_and(|s| s.error.is_some()), "{report:?}");
        assert!(report.changed.is_empty());
    }
}
