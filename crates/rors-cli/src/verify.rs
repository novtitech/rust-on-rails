//! `rors verify`: a definição de pronto usada por humanos, agentes e CI.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Serialize)]
struct Step {
    name: &'static str,
    status: &'static str,
    seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
}

#[derive(Debug, Serialize)]
struct Report {
    tool: &'static str,
    status: &'static str,
    steps: Vec<Step>,
}

struct Spec {
    name: &'static str,
    args: &'static [&'static str],
    /// Comando que indica se a ferramenta está instalada (etapa pulada se falhar).
    probe: Option<&'static [&'static str]>,
}

const STEPS: &[Spec] = &[
    Spec { name: "fmt", args: &["fmt", "--", "--check"], probe: Some(&["fmt", "--version"]) },
    Spec {
        name: "clippy",
        args: &["clippy", "--all-targets", "--quiet", "--", "-D", "warnings"],
        probe: Some(&["clippy", "--version"]),
    },
    Spec { name: "test", args: &["test", "--quiet"], probe: None },
    Spec { name: "config", args: &["run", "--quiet", "--", "config", "check"], probe: None },
];

fn tail(text: &str, lines: usize) -> String {
    let total = text.lines().count();
    text.lines().skip(total.saturating_sub(lines)).collect::<Vec<_>>().join("\n")
}

pub fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let mut steps = Vec::new();
    let mut failed = false;

    for spec in STEPS {
        if !json {
            print!("  ▸ {:<8}", spec.name);
            use std::io::Write as _;
            let _ = std::io::stdout().flush();
        }
        if let Some(probe) = spec.probe {
            let installed = Command::new("cargo").args(probe).output().is_ok_and(|o| o.status.success());
            if !installed {
                if !json {
                    println!("⚠ pulado (componente não instalado: rustup component add {})", spec.name);
                }
                steps.push(Step {
                    name: spec.name,
                    status: "skipped",
                    seconds: 0.0,
                    reason: Some(format!("instale com `rustup component add {}`", spec.name)),
                    output: None,
                });
                continue;
            }
        }
        let start = Instant::now();
        let out = Command::new("cargo").current_dir(root).args(spec.args).output()?;
        let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let ok = out.status.success();
        failed |= !ok;
        let combined = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if !json {
            if ok {
                println!("✔ {seconds}s");
            } else {
                println!("✗ {seconds}s\n{}\n", tail(&combined, 40));
            }
        }
        steps.push(Step {
            name: spec.name,
            status: if ok { "passed" } else { "failed" },
            seconds,
            reason: None,
            output: (!ok).then(|| tail(&combined, 60)),
        });
    }

    let status = if failed { "failed" } else { "passed" };
    if json {
        println!("{}", serde_json::to_string_pretty(&Report { tool: "verify", status, steps })?);
    } else if failed {
        println!("\n  ✗ verify falhou");
    } else {
        println!("\n  ✔ verify passou");
    }
    Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}
