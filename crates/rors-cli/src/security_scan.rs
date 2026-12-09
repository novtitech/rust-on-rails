//! `rors security scan` (ADR 0223): a varredura de segurança do projeto num comando só
//! (docs/09 §9.10). Reúne as checagens do próprio RoRs (`security`, `crypto` e `authz`, as
//! mesmas etapas do `rors verify`) e as ferramentas da cadeia de suprimentos:
//!
//! - `cargo deny`: vulnerabilidades do RustSec, crates banidas e fontes; com o `deny.toml` do
//!   projeto, também as licenças;
//! - `cargo audit`: o RustSec de novo, opcional (o `cargo deny` já o cobre);
//! - `npm audit`: as dependências de `web/`, quando há `web/package.json`.
//!
//! Uma ferramenta obrigatória ausente é aviso localmente e falha no CI (`CI` definida): sem ela,
//! a varredura não viu a cadeia de suprimentos. Com `--offline`, o `cargo deny` usa o banco
//! local do RustSec e o `npm audit`, que exige rede, fica de fora, com o motivo.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;

use crate::verify::{Outcome, Ran, Step, in_ci, print_step, rounded, run_step, tail};

/// Opções da varredura.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Options {
    /// Sem rede: banco local do RustSec e sem `npm audit`.
    pub(crate) offline: bool,
    /// Pula o `check authz`, que compila o app.
    pub(crate) no_authz: bool,
}

/// Uma ferramenta externa da varredura.
#[derive(Debug, PartialEq, Eq)]
struct Tool {
    name: &'static str,
    program: &'static str,
    args: Vec<&'static str>,
    /// Relativo à raiz do projeto.
    dir: &'static str,
    /// Como instalar, quando falta.
    install: &'static str,
    /// Obrigatória: a ausência é aviso localmente e falha no CI; opcional, é `skipped`.
    required: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    tool: &'static str,
    /// `passed`, `warning` ou `failed`.
    status: &'static str,
    steps: Vec<Step>,
}

/// As ferramentas externas para este projeto.
fn tools(root: &Path, opts: Options) -> Vec<Tool> {
    // Sem `deny.toml`, as licenças ficam de fora: o padrão do `cargo deny` recusaria todas.
    let mut deny = vec!["deny"];
    if opts.offline {
        deny.push("--offline");
    }
    deny.push("check");
    if !root.join("deny.toml").is_file() {
        deny.extend(["advisories", "bans", "sources"]);
    }
    let mut audit = vec!["audit"];
    if opts.offline {
        audit.extend(["--no-fetch", "--stale"]);
    }
    let mut out = vec![
        Tool {
            name: "deny",
            program: "cargo",
            args: deny,
            dir: ".",
            install: "cargo install --locked cargo-deny",
            required: true,
        },
        Tool {
            name: "audit",
            program: "cargo",
            args: audit,
            dir: ".",
            install: "cargo install --locked cargo-audit",
            required: false,
        },
    ];
    if root.join("web/package.json").is_file() && !opts.offline {
        out.push(Tool {
            name: "npm-audit",
            program: "npm",
            args: vec!["audit", "--audit-level=high"],
            dir: "web",
            install: "instale o Node.js com o npm",
            required: true,
        });
    }
    out
}

/// O resultado de uma ferramenta externa.
fn classify(tool: &Tool, ran: Ran, ci: bool) -> Outcome {
    let missing = |detail: &str| {
        let sub = tool.args.first().copied().unwrap_or_default();
        let reason = format!("`{} {sub}` não encontrado ({detail}): {}", tool.program, tool.install);
        match (tool.required, ci) {
            (false, _) => ("skipped", Some(reason), None),
            (true, false) => ("warning", Some(reason), None),
            (true, true) => ("failed", Some(reason), None),
        }
    };
    match ran {
        Ran::NotStarted(detail) => missing(&detail),
        Ran::TimedOut(reason) => ("failed", Some(reason), None),
        Ran::Done(true, _, _) => ("passed", None, None),
        // `cargo <sub>` sem o subcomando instalado.
        Ran::Done(false, _, stderr) if stderr.contains("no such command") => missing("subcomando ausente"),
        Ran::Done(false, stdout, stderr) => (
            "failed",
            Some(format!("rode `{} {}` para ver os achados", tool.program, tool.args.join(" "))),
            Some(tail(&format!("{stdout}{stderr}"), 60)),
        ),
    }
}

fn external(root: &Path, tool: &Tool) -> Step {
    let start = Instant::now();
    let mut cmd = Command::new(tool.program);
    cmd.current_dir(root.join(tool.dir)).args(&tool.args);
    let (status, reason, output) = classify(tool, run_step(cmd), in_ci());
    Step { name: tool.name, status, seconds: rounded(start), reason, output }
}

/// As etapas puladas pelas opções, com o motivo: o relatório mostra o que não foi visto.
fn skipped(root: &Path, opts: Options) -> Vec<Step> {
    let step =
        |name, reason: &str| Step { name, status: "skipped", seconds: 0.0, reason: Some(reason.into()), output: None };
    let mut out = Vec::new();
    if opts.no_authz {
        out.push(step("authz", "pulada com --no-authz"));
    }
    if opts.offline && root.join("web/package.json").is_file() {
        out.push(step("npm-audit", "--offline: o `npm audit` precisa de rede"));
    }
    out
}

/// O status da varredura: `failed` se alguma etapa falhou, `warning` se alguma avisou.
fn overall(steps: &[Step]) -> &'static str {
    if steps.iter().any(|s| s.status == "failed") {
        "failed"
    } else if steps.iter().any(|s| s.status == "warning") {
        "warning"
    } else {
        "passed"
    }
}

/// `rors security scan [--json] [--offline] [--no-authz]`.
///
/// # Errors
///
/// Só a escrita do JSON; cada etapa que falha vira `failed` no relatório.
pub(crate) fn run(root: &Path, json: bool, opts: Options) -> Result<ExitCode> {
    let mut steps = Vec::new();
    let mut push = |step: Step| {
        if !json {
            print_step(&step);
        }
        steps.push(step);
    };
    push(crate::verify::security_step(root));
    push(crate::verify::crypto_step(root));
    if !opts.no_authz {
        push(crate::verify::authz_step(root));
    }
    for tool in tools(root, opts) {
        push(external(root, &tool));
    }
    for step in skipped(root, opts) {
        push(step);
    }
    let report = Report { tool: "rors security scan", status: overall(&steps), steps };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        match report.status {
            "failed" => println!("✗ a varredura encontrou problemas: veja as etapas acima"),
            "warning" => println!("⚠ varredura incompleta ou com avisos: veja as etapas acima"),
            _ => println!("✔ varredura de segurança limpa"),
        }
    }
    Ok(if report.status == "failed" { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deny() -> Tool {
        Tool {
            name: "deny",
            program: "cargo",
            args: vec!["deny", "check"],
            dir: ".",
            install: "cargo install --locked cargo-deny",
            required: true,
        }
    }

    #[test]
    fn the_tools_follow_the_project_and_the_offline_flag() {
        let dir = tempfile::tempdir().unwrap();
        let args = |opts| tools(dir.path(), opts).into_iter().map(|t| (t.name, t.args)).collect::<Vec<_>>();
        assert_eq!(
            args(Options::default()),
            [("deny", vec!["deny", "check", "advisories", "bans", "sources"]), ("audit", vec!["audit"])],
            "sem deny.toml, as licenças ficam de fora"
        );
        std::fs::write(dir.path().join("deny.toml"), "").unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/package.json"), "{}").unwrap();
        let online = tools(dir.path(), Options::default());
        assert_eq!(online[0].args, ["deny", "check"], "com deny.toml, tudo, inclusive as licenças");
        assert_eq!(online[2].name, "npm-audit");
        assert_eq!((online[2].program, online[2].dir), ("npm", "web"));
        let offline = args(Options { offline: true, no_authz: false });
        assert_eq!(
            offline,
            [("deny", vec!["deny", "--offline", "check"]), ("audit", vec!["audit", "--no-fetch", "--stale"])],
            "sem rede: banco local e sem npm audit"
        );
    }

    #[test]
    fn a_missing_required_tool_warns_locally_and_fails_in_ci() {
        let tool = deny();
        let gone = || Ran::Done(false, String::new(), "error: no such command: `deny`".into());
        let (status, reason, _) = classify(&tool, gone(), false);
        assert_eq!(status, "warning");
        assert!(reason.unwrap().contains("cargo install --locked cargo-deny"));
        assert_eq!(classify(&tool, gone(), true).0, "failed");
        assert_eq!(classify(&tool, Ran::NotStarted("No such file".into()), true).0, "failed");
        let optional = Tool { required: false, ..deny() };
        assert_eq!(classify(&optional, gone(), true).0, "skipped", "o cargo audit é opcional");
    }

    #[test]
    fn findings_fail_with_the_output_and_a_clean_run_passes() {
        let tool = deny();
        let (status, reason, output) =
            classify(&tool, Ran::Done(false, String::new(), "error[vulnerability]: RUSTSEC-2099-0001".into()), false);
        assert_eq!(status, "failed", "achado falha também fora do CI");
        assert!(reason.unwrap().contains("cargo deny check"));
        assert!(output.unwrap().contains("RUSTSEC-2099-0001"));
        assert_eq!(classify(&tool, Ran::Done(true, String::new(), String::new()), false).0, "passed");
        assert_eq!(classify(&tool, Ran::TimedOut("passou do prazo".into()), false).0, "failed");
    }

    #[test]
    fn the_overall_status_is_the_worst_step() {
        let step = |status| Step { name: "x", status, seconds: 0.0, reason: None, output: None };
        assert_eq!(overall(&[step("passed"), step("skipped")]), "passed");
        assert_eq!(overall(&[step("passed"), step("warning")]), "warning");
        assert_eq!(overall(&[step("warning"), step("failed")]), "failed");
    }

    #[test]
    fn what_the_options_skip_is_reported_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        assert!(skipped(dir.path(), Options::default()).is_empty());
        let names = |opts| skipped(dir.path(), opts).into_iter().map(|s| (s.name, s.status)).collect::<Vec<_>>();
        assert_eq!(names(Options { offline: true, no_authz: true }), [("authz", "skipped")], "sem web/, nada de npm");
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/package.json"), "{}").unwrap();
        assert_eq!(names(Options { offline: true, no_authz: false }), [("npm-audit", "skipped")]);
    }
}
