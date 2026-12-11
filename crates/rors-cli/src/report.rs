//! `rors ai report` (docs/14 §14.7, proveniência): resume, pelos trailers dos commits, o que foi
//! feito com agentes de IA e o que foi revisado e aprovado por humanos.
//!
//! Um commit conta como feito com IA quando tem `AI-Session:` ou um `Co-Authored-By:` de um
//! agente conhecido. `Reviewed-By:` ou `Approved-By:` contam como revisão; só `Approved-By:`,
//! como aprovação. Os trailers são texto: a garantia vem da revisão do PR.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};
use serde::Serialize;

use crate::impact::git;

/// Trechos (em minúsculas) que identificam um agente no `Co-Authored-By:`.
const AGENT_MARKERS: &[&str] =
    &["claude", "anthropic.com", "copilot", "cursor", "codex", "openai.com", "gemini", "aider", "devin"];
/// Mais commits sem revisão listados (a contagem continua completa).
const MAX_LISTED: usize = 50;
/// Separador de campos no `git log`.
const FIELD: char = '\u{1f}';
/// Separador de valores de um mesmo trailer.
const VALUE: char = '\u{1e}';

/// O resumo de proveniência de um intervalo de commits.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Report {
    /// O intervalo examinado (`<ref>..HEAD` ou `HEAD`).
    pub(crate) range: String,
    /// Commits examinados (sem merges).
    pub(crate) commits: usize,
    /// Commits feitos com IA.
    pub(crate) ai: usize,
    /// Commits com IA que têm `Reviewed-By:` ou `Approved-By:`.
    pub(crate) ai_reviewed: usize,
    /// Commits com IA que têm `Approved-By:`.
    pub(crate) ai_approved: usize,
    /// Commits por agente (pelo nome do `Co-Authored-By:`; `AI-Session` sem coautor vira "não identificado").
    pub(crate) agents: BTreeMap<String, usize>,
    /// Os commits com IA sem revisão, do mais novo ao mais antigo (no máximo 50).
    pub(crate) unreviewed: Vec<Unreviewed>,
    /// Etapas do `rors verify` desligadas em `[verify] skip` no `rors.toml` (docs/17 §17.6).
    pub(crate) verify_skip: Vec<&'static str>,
}

/// Um commit feito com IA sem `Reviewed-By:` nem `Approved-By:`.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Unreviewed {
    pub(crate) sha: String,
    pub(crate) subject: String,
    pub(crate) agents: Vec<String>,
}

/// O resumo de `since..HEAD` (ou de todo o histórico de `HEAD`).
pub(crate) fn report(root: &Path, since: Option<&str>) -> Result<Report> {
    let range = match since {
        Some(r) if r.is_empty() || r.starts_with('-') || r.contains("..") => {
            bail!("referência inválida `{r}`: use um commit, branch ou tag (ex.: --since origin/develop)")
        }
        Some(r) => format!("{r}..HEAD"),
        None => "HEAD".to_owned(),
    };
    let format = format!(
        "--format=%h{f}%s{f}{}{f}{}{f}{}{f}{}",
        trailer("Co-Authored-By"),
        trailer("AI-Session"),
        trailer("Reviewed-By"),
        trailer("Approved-By"),
        f = "%x1f",
    );
    // Só os commits que mudam o projeto (num monorepo, a pasta dele).
    let lines = git(root, &["log", "--no-merges", &format, &range, "--", "."])?;
    let mut report = summarize(range, &lines);
    // Os avisos sobre a lista saem no próprio `rors verify`.
    report.verify_skip = crate::verify::skipped_steps(root, &mut Vec::new());
    Ok(report)
}

fn trailer(key: &str) -> String {
    format!("%(trailers:key={key},valueonly,unfold,separator=%x1e)")
}

fn summarize(range: String, lines: &[String]) -> Report {
    let mut report = Report {
        range,
        commits: 0,
        ai: 0,
        ai_reviewed: 0,
        ai_approved: 0,
        agents: BTreeMap::new(),
        unreviewed: Vec::new(),
        verify_skip: Vec::new(),
    };
    for line in lines {
        let fields: Vec<&str> = line.split(FIELD).collect();
        let [sha, subject, coauthors, session, reviewed, approved] = fields.as_slice() else {
            continue;
        };
        report.commits += 1;
        let mut agents: Vec<String> = values(coauthors).filter(|v| is_agent(v)).map(agent_name).collect();
        agents.dedup();
        if agents.is_empty() && values(session).next().is_none() {
            continue;
        }
        if agents.is_empty() {
            agents.push("não identificado".to_owned());
        }
        report.ai += 1;
        for agent in &agents {
            *report.agents.entry(agent.clone()).or_default() += 1;
        }
        let is_approved = values(approved).next().is_some();
        if is_approved {
            report.ai_approved += 1;
        }
        if is_approved || values(reviewed).next().is_some() {
            report.ai_reviewed += 1;
        } else if report.unreviewed.len() < MAX_LISTED {
            report.unreviewed.push(Unreviewed { sha: (*sha).to_owned(), subject: (*subject).to_owned(), agents });
        }
    }
    report
}

fn values(field: &str) -> impl Iterator<Item = &str> {
    field.split(VALUE).map(str::trim).filter(|v| !v.is_empty())
}

fn is_agent(coauthor: &str) -> bool {
    let lower = coauthor.to_lowercase();
    AGENT_MARKERS.iter().any(|m| lower.contains(m))
}

/// O nome antes do e-mail (`Claude Opus 5.5 <noreply@…>` → `Claude Opus 5.5`).
fn agent_name(coauthor: &str) -> String {
    let name = coauthor.split('<').next().unwrap_or(coauthor).trim();
    if name.is_empty() { coauthor.trim().to_owned() } else { name.to_owned() }
}

/// O resumo em texto, para quem lê no terminal.
pub(crate) fn text(report: &Report) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let pct = |n: usize| n.saturating_mul(100).checked_div(report.ai).unwrap_or(0);
    // `write!` numa `String` não falha.
    let _ = writeln!(out, "Proveniência de {} ({} commits, sem merges)\n", report.range, report.commits);
    let _ = writeln!(out, "  com IA:     {}", report.ai);
    let _ = writeln!(out, "  revisados:  {} ({}%)", report.ai_reviewed, pct(report.ai_reviewed));
    let _ = writeln!(out, "  aprovados:  {} ({}%)", report.ai_approved, pct(report.ai_approved));
    if !report.agents.is_empty() {
        let _ = writeln!(out, "\nPor agente:");
        for (agent, n) in &report.agents {
            let _ = writeln!(out, "  {agent:<28} {n}");
        }
    }
    if !report.unreviewed.is_empty() {
        let _ = writeln!(out, "\nCom IA e sem Reviewed-By/Approved-By:");
        for c in &report.unreviewed {
            let _ = writeln!(out, "  {} {}", c.sha, c.subject);
        }
        let missing = report.ai - report.ai_reviewed;
        if missing > report.unreviewed.len() {
            let _ = writeln!(out, "  … e mais {}", missing - report.unreviewed.len());
        }
    }
    if !report.verify_skip.is_empty() {
        let _ = writeln!(out, "\nEtapas do rors verify desligadas em [verify] skip: {}", report.verify_skip.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn git_ok(root: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    fn commit(root: &Path, file: &str, message: &str) {
        std::fs::write(root.join(file), message).unwrap();
        git_ok(root, &["add", "."]);
        git_ok(root, &["commit", "-q", "-m", message]);
    }

    #[test]
    fn report_counts_ai_commits_reviews_and_approvals_from_trailers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git_ok(root, &["init", "-q"]);
        commit(root, "a", "base");
        git_ok(root, &["tag", "base"]);
        commit(root, "b", "feat: humano\n\nCo-Authored-By: Colega <colega@exemplo.invalid>");
        commit(root, "c", "feat: agente sem revisão\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>");
        commit(
            root,
            "d",
            "feat: agente revisado\n\nCo-Authored-By: GitHub Copilot <copilot@exemplo.invalid>\nReviewed-By: Revisora <r@exemplo.invalid>",
        );
        commit(
            root,
            "e",
            "fix: agente aprovado\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\nApproved-By: Revisora <r@exemplo.invalid>",
        );
        commit(root, "f", "chore: sessão\n\nAI-Session: 1234");

        let r = report(root, Some("base")).unwrap();
        assert_eq!(r.range, "base..HEAD");
        assert_eq!((r.commits, r.ai, r.ai_reviewed, r.ai_approved), (5, 4, 2, 1));
        let agents: Vec<(&str, usize)> = r.agents.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(agents, [("Claude Opus 5.5", 2), ("GitHub Copilot", 1), ("não identificado", 1)]);
        let subjects: Vec<&str> = r.unreviewed.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["chore: sessão", "feat: agente sem revisão"]);

        let all = report(root, None).unwrap();
        assert_eq!((all.range.as_str(), all.commits), ("HEAD", 6));
        let shown = text(&r);
        assert!(shown.contains("revisados:  2 (50%)"), "{shown}");
        assert!(shown.contains("feat: agente sem revisão"), "{shown}");
        assert!(r.verify_skip.is_empty() && !shown.contains("[verify] skip"));

        std::fs::write(root.join("rors.toml"), "[verify]\nskip = [\"budgets\", \"protected\"]\n").unwrap();
        let r = report(root, Some("base")).unwrap();
        assert_eq!(r.verify_skip, ["budgets"], "protected nunca é pulada");
        assert!(text(&r).contains("desligadas em [verify] skip: budgets"), "{}", text(&r));
    }

    #[test]
    fn report_rejects_refs_that_look_like_options_or_ranges() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["--output=/tmp/x", "a..b", ""] {
            let err = report(dir.path(), Some(bad)).unwrap_err().to_string();
            assert!(err.contains("referência inválida"), "{bad}: {err}");
        }
    }

    #[test]
    fn unreviewed_list_is_capped_but_counts_stay_complete() {
        let lines: Vec<String> = (0..60)
            .map(|i| format!("{i:07}\u{1f}s{i}\u{1f}Claude <noreply@anthropic.com>\u{1f}\u{1f}\u{1f}"))
            .collect();
        let r = summarize("HEAD".into(), &lines);
        assert_eq!((r.ai, r.unreviewed.len()), (60, MAX_LISTED));
        assert!(text(&r).contains("… e mais 10"));
    }
}
