//! Zonas protegidas (`[ai.protected]`, docs/14 §14.7): alterações em caminhos ou com trechos
//! sensíveis só passam no `rors verify` com aprovação humana registrada no commit
//! (`Approved-By:`). Sem aprovação, a etapa `protected` falha com `RORS-AI-001`.

use std::path::Path;

use anyhow::{Result, bail};

use crate::impact::git;

/// Mais caminhos e trechos em `[ai.protected]`.
const MAX_RULES: usize = 200;
/// Mais linhas de diff examinadas por arquivo em busca dos trechos.
const MAX_DIFF_LINES: usize = 50_000;
/// Mais arquivos novos (fora do Git) lidos em busca dos trechos.
const MAX_UNTRACKED_BYTES: u64 = 1024 * 1024;

/// `[ai.protected]` do `rors.toml` (só dele: o agente alcança as outras camadas).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Config {
    /// Globs relativos à raiz (`**` atravessa pastas, `*` e `?` ficam num segmento).
    pub(crate) paths: Vec<String>,
    /// Trechos que, numa linha acrescentada, tornam a alteração protegida.
    pub(crate) patterns: Vec<String>,
}

/// `None` sem a seção `[ai.protected]`. Valor inválido vira aviso `RORS-AI-003` e a lista fica
/// vazia (o `rors.toml`, sempre protegido com a seção presente, continua valendo).
pub(crate) fn config(root: &Path, warnings: &mut Vec<String>) -> Option<Config> {
    let text = std::fs::read_to_string(root.join("rors.toml")).ok()?;
    let table = text.parse::<toml::Table>().ok()?;
    let section = table.get("ai")?.get("protected")?;
    let mut list = |key: &str| -> Vec<String> {
        let Some(value) = section.get(key) else { return Vec::new() };
        let items: Option<Vec<String>> =
            value.as_array().and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect());
        match items {
            Some(items) if items.len() <= MAX_RULES && items.iter().all(|i| !i.is_empty()) => items,
            _ => {
                warnings.push(format!(
                    "[RORS-AI-003] `ai.protected.{key}` inválido; use uma lista de até {MAX_RULES} textos não vazios"
                ));
                Vec::new()
            }
        }
    };
    Some(Config { paths: list("paths"), patterns: list("patterns") })
}

/// `path` casa com `glob`: `**` é qualquer sequência de pastas (inclusive nenhuma), `*` é
/// qualquer texto dentro de um segmento e `?` é um caractere.
pub(crate) fn glob_match(glob: &str, path: &str) -> bool {
    let globs: Vec<&str> = glob.split('/').filter(|s| !s.is_empty()).collect();
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match_segments(&globs, &parts)
}

fn match_segments(globs: &[&str], parts: &[&str]) -> bool {
    match globs.split_first() {
        None => parts.is_empty(),
        Some((&"**", rest)) => (0..=parts.len()).any(|i| parts.get(i..).is_some_and(|tail| match_segments(rest, tail))),
        Some((glob, rest)) => parts
            .split_first()
            .is_some_and(|(part, tail)| match_segment(glob.as_bytes(), part.as_bytes()) && match_segments(rest, tail)),
    }
}

fn match_segment(glob: &[u8], text: &[u8]) -> bool {
    match glob.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| text.get(i..).is_some_and(|t| match_segment(rest, t))),
        Some((b'?', rest)) => text.split_first().is_some_and(|(_, t)| match_segment(rest, t)),
        Some((c, rest)) => text.split_first().is_some_and(|(t, tail)| t == c && match_segment(rest, tail)),
    }
}

/// Uma alteração em zona protegida.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) path: String,
    /// Por que é protegida: o glob ou o trecho.
    pub(crate) reason: String,
    /// Todos os commits que a trazem têm `Approved-By:` e não há mudança fora de commit.
    pub(crate) approved: bool,
}

/// Linhas acrescentadas em `path` desde `base` (ou o arquivo todo, se ainda fora do Git).
fn added_lines(root: &Path, base: &str, path: &str, untracked: bool) -> Result<Vec<String>> {
    if untracked {
        let full = crate::mcp::confined(root, path)?;
        let meta = std::fs::metadata(&full)?;
        if meta.len() > MAX_UNTRACKED_BYTES {
            return Ok(Vec::new());
        }
        let text = std::fs::read_to_string(full).unwrap_or_default();
        return Ok(text.lines().map(str::to_owned).collect());
    }
    let diff = git(root, &["diff", "-U0", "--no-color", base, "--", path])?;
    Ok(diff
        .into_iter()
        .take(MAX_DIFF_LINES)
        .filter_map(|l| l.strip_prefix('+').filter(|_| !l.starts_with("+++")).map(str::to_owned))
        .collect())
}

/// Os commits de `base..HEAD` que mudam `path` têm todos `Approved-By:` (e há pelo menos um).
fn approved_in_commits(root: &Path, base: &str, path: &str) -> Result<bool> {
    let range = format!("{base}..HEAD");
    // O `x` inicial garante uma linha por commit, mesmo sem o trailer.
    let lines =
        git(root, &["log", "--format=x%(trailers:key=Approved-By,valueonly,separator=%x2C)", &range, "--", path])?;
    Ok(!lines.is_empty() && lines.iter().all(|l| l.trim() != "x"))
}

/// Alterações protegidas desde `base` (commit, branch ou tag), com a situação da aprovação.
///
/// # Errors
///
/// Referência inválida ou `git` indisponível.
pub(crate) fn check(root: &Path, config: &Config, base: &str) -> Result<Vec<Finding>> {
    if base.is_empty() || base.starts_with('-') {
        bail!("referência Git inválida: `{base}`");
    }
    let changed = git(root, &["diff", "--name-only", "--relative", base, "--"])?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard"])?;
    let uncommitted: Vec<String> = git(root, &["diff", "--name-only", "--relative", "HEAD", "--"])?;
    let mut findings = Vec::new();
    for (path, is_new) in changed.iter().map(|p| (p, false)).chain(untracked.iter().map(|p| (p, true))) {
        let reason = if path == "rors.toml" {
            Some("o rors.toml (decide as zonas protegidas)".to_owned())
        } else if let Some(glob) = config.paths.iter().find(|g| glob_match(g, path)) {
            Some(format!("caminho `{glob}`"))
        } else if config.patterns.is_empty() {
            None
        } else {
            let lines = added_lines(root, base, path, is_new)?;
            config
                .patterns
                .iter()
                .find(|p| lines.iter().any(|l| l.contains(p.as_str())))
                .map(|p| format!("trecho `{p}`"))
        };
        let Some(reason) = reason else { continue };
        let pending = is_new || uncommitted.contains(path);
        let approved = !pending && approved_in_commits(root, base, path)?;
        findings.push(Finding { path: path.clone(), reason, approved });
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn globs_cross_folders_only_with_double_star() {
        assert!(glob_match("**/policies.rs", "src/features/orders/policies.rs"));
        assert!(glob_match("**/policies.rs", "policies.rs"));
        assert!(glob_match("src/features/accounts/**", "src/features/accounts/actions/login.rs"));
        assert!(!glob_match("src/features/accounts/**", "src/features/accountsx/a.rs"));
        assert!(glob_match("config/*.toml", "config/production.toml"));
        assert!(!glob_match("config/*.toml", "config/credentials/production.toml"));
        assert!(glob_match("src/?.rs", "src/a.rs") && !glob_match("src/?.rs", "src/ab.rs"));
    }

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

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn protected_changes_need_approved_by_in_every_commit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "rors.toml", "[ai.protected]\npaths = [\"**/policies.rs\"]\npatterns = [\"skip_authz =\"]\n");
        write(root, "src/features/orders/policies.rs", "// v1\n");
        write(root, "src/features/orders/actions.rs", "// v1\n");
        git_ok(root, &["init", "-q"]);
        git_ok(root, &["add", "."]);
        git_ok(root, &["commit", "-q", "-m", "base"]);
        git_ok(root, &["tag", "base"]);
        let config = config(root, &mut Vec::new()).unwrap();

        // Fora de commit: nunca aprovado.
        write(root, "src/features/orders/policies.rs", "// v2\n");
        write(root, "src/features/orders/actions.rs", "// v1\n#[action(POST \"/x\", skip_authz = \"teste\")]\n");
        write(root, "src/features/orders/notes.rs", "// nada sensível\n");
        let findings = check(root, &config, "base").unwrap();
        let summary: Vec<(&str, bool)> = findings.iter().map(|f| (f.path.as_str(), f.approved)).collect();
        assert_eq!(summary, [("src/features/orders/actions.rs", false), ("src/features/orders/policies.rs", false)]);
        assert!(findings[0].reason.contains("skip_authz ="), "{findings:?}");

        // Commit sem trailer: continua sem aprovação; com o trailer, aprovado.
        git_ok(root, &["add", "."]);
        git_ok(root, &["commit", "-q", "-m", "muda a policy"]);
        assert!(check(root, &config, "base").unwrap().iter().all(|f| !f.approved));
        git_ok(root, &["reset", "-q", "--soft", "base"]);
        git_ok(root, &["commit", "-q", "-m", "muda a policy\n\nApproved-By: Revisora <revisora@exemplo.invalid>"]);
        assert!(check(root, &config, "base").unwrap().iter().all(|f| f.approved));

        // O rors.toml é sempre protegido com a seção presente.
        write(root, "rors.toml", "[ai.protected]\npaths = []\n");
        let findings = check(root, &config, "HEAD").unwrap();
        assert_eq!(findings.len(), 1);
        assert!(findings[0].path == "rors.toml" && !findings[0].approved, "{findings:?}");
        assert!(check(root, &config, "--output=x").is_err());
    }

    #[test]
    fn without_the_section_nothing_is_protected() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "rors.toml", "[app]\nname = \"x\"\n");
        assert_eq!(config(dir.path(), &mut Vec::new()), None);
        write(dir.path(), "rors.toml", "[ai.protected]\npaths = \"tudo\"\n");
        let mut warnings = Vec::new();
        assert_eq!(config(dir.path(), &mut warnings), Some(Config::default()));
        assert!(warnings[0].contains("RORS-AI-003"), "{warnings:?}");
    }
}
