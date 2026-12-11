//! `rors lint` e a ferramenta MCP `lint` (docs/07 e docs/14 §14.5): os avisos do clippy e as
//! regras do RoRs (fronteiras entre fatias) como diagnósticos estruturados, com arquivo e linha.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

/// Mais diagnósticos devolvidos (a contagem continua completa).
const MAX_DIAGNOSTICS: usize = 200;
/// Prazo do clippy: um build travado não prende quem chamou.
const TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// Um aviso ou erro com lugar no código.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Diagnostic {
    /// `clippy` ou `rors`.
    pub(crate) source: &'static str,
    /// O lint (`clippy::needless_return`) ou o código `RORS-*`.
    pub(crate) code: String,
    /// `error` ou `warning`.
    pub(crate) level: String,
    pub(crate) message: String,
    pub(crate) file: String,
    pub(crate) line: u64,
}

/// O resultado do lint.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) tool: &'static str,
    /// `passed` sem diagnósticos; `failed` com algum.
    pub(crate) status: &'static str,
    pub(crate) total: usize,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// O clippy não compilou (erro de build, prazo): o fim da saída dele.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) build_error: Option<String>,
}

/// Roda o clippy e as regras do RoRs em `root`.
pub(crate) fn collect(root: &Path) -> Result<Report> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["clippy", "--all-targets", "--message-format=json", "--quiet"]);
    let out = crate::process::output_with_timeout(cmd, TIMEOUT).context("não foi possível executar `cargo clippy`")?;
    let mut diagnostics = Vec::new();
    let mut build_error = None;
    match out {
        Some(out) => {
            diagnostics.extend(String::from_utf8_lossy(&out.stdout).lines().filter_map(parse_line));
            let compile_failed = !out.status.success() && diagnostics.iter().all(|d| d.level != "error");
            if compile_failed {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let lines: Vec<&str> = stderr.lines().collect();
                build_error =
                    Some(lines.iter().skip(lines.len().saturating_sub(40)).copied().collect::<Vec<_>>().join("\n"));
            }
        }
        None => build_error = Some(format!("o clippy passou de {} min e foi interrompido", TIMEOUT.as_secs() / 60)),
    }
    if root.join("src/features").is_dir() {
        let boundaries = crate::boundaries::check(root)?;
        diagnostics.extend(boundaries.violations.into_iter().map(|v| Diagnostic {
            source: "rors",
            code: v.code.to_owned(),
            level: "error".to_owned(),
            message: v.message,
            file: v.file,
            line: u64::try_from(v.line).unwrap_or(0),
        }));
    }
    diagnostics.dedup();
    let total = diagnostics.len();
    diagnostics.truncate(MAX_DIAGNOSTICS);
    let failed = total > 0 || build_error.is_some();
    Ok(Report { tool: "lint", status: if failed { "failed" } else { "passed" }, total, diagnostics, build_error })
}

/// Uma linha `compiler-message` do `--message-format=json` com lugar no código.
fn parse_line(line: &str) -> Option<Diagnostic> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("reason")?.as_str()? != "compiler-message" {
        return None;
    }
    let message = value.get("message")?;
    let level = message.get("level")?.as_str()?;
    if level != "warning" && level != "error" {
        return None;
    }
    let spans = message.get("spans")?.as_array()?;
    let span = spans.iter().find(|s| s.get("is_primary").and_then(Value::as_bool) == Some(true))?;
    let code = message.pointer("/code/code").and_then(Value::as_str).unwrap_or("rustc").to_owned();
    Some(Diagnostic {
        source: if code.starts_with("clippy::") { "clippy" } else { "rustc" },
        code,
        level: level.to_owned(),
        message: message.get("message")?.as_str()?.to_owned(),
        file: span.get("file_name")?.as_str()?.replace('\\', "/"),
        line: span.get("line_start")?.as_u64()?,
    })
}

/// `rors lint [--json]`.
pub(crate) fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let report = collect(root)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for d in &report.diagnostics {
            let mark = if d.level == "error" { '✗' } else { '⚠' };
            println!("  {mark} {}:{} [{}] {}", d.file, d.line, d.code, d.message);
        }
        if report.total > report.diagnostics.len() {
            println!("  … e mais {}", report.total - report.diagnostics.len());
        }
        if let Some(err) = &report.build_error {
            println!("✗ o projeto não compilou:\n{err}");
        } else if report.total == 0 {
            println!("✔ lint sem avisos (clippy e fronteiras entre fatias)");
        } else {
            println!("✗ {} diagnóstico(s); corrija ou rode `rors explain <código>` nos RORS-*", report.total);
        }
    }
    Ok(if report.status == "passed" { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_messages_become_diagnostics_with_file_and_line() {
        let clippy = r#"{"reason":"compiler-message","message":{"level":"warning","message":"unneeded `return` statement","code":{"code":"clippy::needless_return"},"spans":[{"file_name":"src\\lib.rs","line_start":7,"is_primary":true}]}}"#;
        assert_eq!(
            parse_line(clippy),
            Some(Diagnostic {
                source: "clippy",
                code: "clippy::needless_return".into(),
                level: "warning".into(),
                message: "unneeded `return` statement".into(),
                file: "src/lib.rs".into(),
                line: 7,
            })
        );
        let rustc = r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatched types","code":{"code":"E0308"},"spans":[{"file_name":"src/a.rs","line_start":3,"is_primary":true}]}}"#;
        assert_eq!(parse_line(rustc).map(|d| (d.source, d.line)), Some(("rustc", 3)));
        // Resumos sem lugar no código, artefatos e notas ficam de fora.
        let summary = r#"{"reason":"compiler-message","message":{"level":"warning","message":"1 warning emitted","code":null,"spans":[]}}"#;
        assert_eq!(parse_line(summary), None);
        assert_eq!(parse_line(r#"{"reason":"compiler-artifact"}"#), None);
        let note = r#"{"reason":"compiler-message","message":{"level":"note","message":"x","code":null,"spans":[{"file_name":"a","line_start":1,"is_primary":true}]}}"#;
        assert_eq!(parse_line(note), None);
        assert_eq!(parse_line("não é json"), None);
    }
}
