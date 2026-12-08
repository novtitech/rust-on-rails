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
    /// Revisores obrigatórios (`@pessoa`, `@org/time` ou e-mail) gravados no `.github/CODEOWNERS`.
    pub(crate) owners: Vec<String>,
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
    let (paths, patterns) = (list("paths"), list("patterns"));
    let mut owners = list("owners");
    if owners.iter().any(|o| !o.contains('@') || o.chars().any(|c| c.is_whitespace() || c == '#')) {
        warnings.push(
            "[RORS-AI-003] `ai.protected.owners` inválido; use `@pessoa`, `@org/time` ou e-mails, sem espaços"
                .to_owned(),
        );
        owners.clear();
    }
    Some(Config { paths, patterns, owners })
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
pub(crate) fn added_lines(root: &Path, base: &str, path: &str, untracked: bool) -> Result<Vec<String>> {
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

/// Por que mudar `path` é protegido, ou `None`. `added` (as linhas acrescentadas) só é chamada
/// quando há `patterns` e o caminho não é protegido por si.
fn reason(config: &Config, path: &str, added: impl FnOnce() -> Result<Vec<String>>) -> Result<Option<String>> {
    if path == "rors.toml" {
        return Ok(Some("o rors.toml (decide as zonas protegidas)".to_owned()));
    }
    if let Some(glob) = config.paths.iter().find(|g| glob_match(g, path)) {
        return Ok(Some(format!("caminho `{glob}`")));
    }
    if config.patterns.is_empty() {
        return Ok(None);
    }
    let lines = added()?;
    Ok(config.patterns.iter().find(|p| lines.iter().any(|l| l.contains(p.as_str()))).map(|p| format!("trecho `{p}`")))
}

/// Arquivos que um gerador gravaria (`(caminho, conteúdo novo)`) em zona protegida, com o motivo.
/// As linhas acrescentadas são as do conteúdo novo que não existem no arquivo atual.
pub(crate) fn planned(root: &Path, config: &Config, files: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (path, content) in files {
        let added = || -> Result<Vec<String>> {
            // Arquivo atual ilegível ou grande demais conta como vazio: tudo é acrescentado
            // (falha fechado).
            let current = crate::mcp::confined(root, path)
                .ok()
                .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= MAX_UNTRACKED_BYTES))
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            let old: std::collections::BTreeSet<&str> = current.lines().collect();
            Ok(content.lines().filter(|l| !old.contains(l)).map(str::to_owned).collect())
        };
        if let Ok(Some(why)) = reason(config, path, added) {
            out.push((path.clone(), why));
        }
    }
    out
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
        let reason = match reason(config, path, || added_lines(root, base, path, is_new))? {
            Some(reason) => reason,
            None if exemption_changed(root, base, path, is_new)? => EXEMPTION_REASON.to_owned(),
            None => continue,
        };
        let pending = is_new || uncommitted.contains(path);
        let approved = !pending && approved_in_commits(root, base, path)?;
        findings.push(Finding { path: path.clone(), reason, approved });
    }
    Ok(findings)
}

/// Motivo das mudanças nas isenções de segurança.
const EXEMPTION_REASON: &str = "isenção de segurança (`[security.allow_insecure]` ou `[[security.csrf.skip]]`)";

/// As isenções de segurança de um TOML de configuração (docs/17 §17.6): `allow_insecure` e as
/// isenções de CSRF por caminho. `None` se o texto não é TOML válido.
fn exemptions(text: &str) -> Option<(Option<toml::Value>, Option<toml::Value>)> {
    let table = text.parse::<toml::Table>().ok()?;
    let security = table.get("security");
    let allow = security.and_then(|s| s.get("allow_insecure")).cloned();
    let skip = security.and_then(|s| s.get("csrf")).and_then(|c| c.get("skip")).cloned();
    Some((allow, skip))
}

/// Um `config/*.toml` cujas isenções de segurança mudaram desde `base`. Desativar uma proteção
/// exige aprovação humana quando as zonas protegidas estão ativas, mesmo fora de `paths`.
fn exemption_changed(root: &Path, base: &str, path: &str, untracked: bool) -> Result<bool> {
    let is_config = path.strip_prefix("config/").is_some_and(|f| !f.contains('/') && f.ends_with(".toml"));
    if !is_config {
        return Ok(false);
    }
    let current = crate::mcp::confined(root, path)
        .ok()
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= MAX_UNTRACKED_BYTES))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let before = if untracked {
        String::new()
    } else {
        // Arquivo novo desde a base: antes não havia isenção.
        git(root, &["show", &format!("{base}:{path}")]).map(|l| l.join("\n")).unwrap_or_default()
    };
    Ok(match (exemptions(&current), exemptions(&before)) {
        (Some(now), Some(then)) => now != then,
        (Some(now), None) => now != (None, None),
        // TOML inválido agora: falha fechado se o texto fala de isenções.
        (None, _) => current.contains("allow_insecure") || current.contains("csrf"),
    })
}

const BEGIN: &str = "# rors:begin protected";
const END: &str = "# rors:end protected";
/// Onde fica o `CODEOWNERS` gerado (o GitHub também lê da raiz e de `docs/`).
pub(crate) const CODEOWNERS: &str = ".github/CODEOWNERS";

/// O bloco do `CODEOWNERS` para as zonas, ou `None` sem `owners`. Vai ao fim do arquivo: no
/// `CODEOWNERS` vale a última regra que casa, então as zonas prevalecem sobre as do time.
pub(crate) fn codeowners_block(config: &Config) -> Option<String> {
    if config.owners.is_empty() {
        return None;
    }
    let owners = config.owners.join(" ");
    let mut out = format!(
        "{BEGIN}\n# Gerado de [ai.protected] no rors.toml por `rors ai sync`: mude o rors.toml, não este bloco.\n"
    );
    for path in std::iter::once("rors.toml").chain(config.paths.iter().map(String::as_str)) {
        // Sem `/` inicial, o padrão casaria em qualquer pasta; o glob do rors.toml é da raiz.
        let anchored = if path.starts_with("**/") { path.to_owned() } else { format!("/{path}") };
        out.push_str(&format!("{anchored} {owners}\n"));
    }
    out.push_str(END);
    out.push('\n');
    Some(out)
}

/// `text` com o bloco trocado por `block` (ou retirado, com `None`); sem os marcadores, o
/// bloco vai ao fim.
fn with_block(text: &str, block: Option<&str>) -> String {
    let block = block.unwrap_or_default();
    if let Some(start) = text.find(BEGIN)
        && let Some(end_at) = text.get(start..).and_then(|t| t.find(END)).map(|i| start + i)
    {
        let mut end = end_at + END.len();
        if text.get(end..end + 1) == Some("\n") {
            end += 1;
        }
        return format!("{}{block}{}", text.get(..start).unwrap_or_default(), text.get(end..).unwrap_or_default());
    }
    if block.is_empty() {
        return text.to_owned();
    }
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{sep}{block}")
}

/// O `CODEOWNERS` desejado, ou `None` se já está em dia (ou não há o que gravar).
fn wanted_codeowners(root: &Path) -> Option<(String, bool)> {
    let config = config(root, &mut Vec::new());
    let block = config.as_ref().and_then(codeowners_block);
    let current = std::fs::read_to_string(root.join(CODEOWNERS)).ok();
    let exists = current.is_some();
    let current = current.unwrap_or_default().replace("\r\n", "\n");
    let wanted = with_block(&current, block.as_deref());
    (wanted != current).then_some((wanted, exists))
}

/// O `CODEOWNERS` está fora de sincronia com `[ai.protected] owners`.
pub(crate) fn codeowners_drift(root: &Path) -> bool {
    wanted_codeowners(root).is_some()
}

/// Grava o bloco das zonas no `.github/CODEOWNERS` (cria o arquivo, troca o bloco ou o
/// acrescenta ao fim); sem `owners`, retira o bloco. O resto do arquivo não é tocado.
///
/// # Errors
///
/// Falha de escrita ou caminho com link simbólico.
pub(crate) fn sync_codeowners(root: &Path) -> Result<Option<crate::skills::Synced>> {
    let Some((text, exists)) = wanted_codeowners(root) else { return Ok(None) };
    let path = crate::mcp::confined(root, CODEOWNERS)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let path = crate::mcp::confined(root, CODEOWNERS)?;
    std::fs::write(path, text)?;
    Ok(Some(crate::skills::Synced {
        path: CODEOWNERS.to_owned(),
        action: if exists { "update" } else { "create" },
        origin: crate::skills::Origin::Project,
    }))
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
    fn security_exemptions_in_config_need_approval_even_outside_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "rors.toml", "[ai.protected]\npaths = []\n");
        write(root, "config/production.toml", "[server]\nport = 8080\n");
        git_ok(root, &["init", "-q"]);
        git_ok(root, &["add", "."]);
        git_ok(root, &["commit", "-q", "-m", "base"]);
        let config = config(root, &mut Vec::new()).unwrap();

        // Mudança comum na configuração: livre.
        write(root, "config/production.toml", "[server]\nport = 9090\n");
        assert!(check(root, &config, "HEAD").unwrap().is_empty());

        // Desligar uma proteção em produção pede aprovação.
        write(root, "config/production.toml", "[server]\nport = 9090\n[security.allow_insecure]\ncsp = \"motivo\"\n");
        let findings = check(root, &config, "HEAD").unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].path == "config/production.toml" && !findings[0].approved);
        assert!(findings[0].reason.contains("allow_insecure"), "{findings:?}");

        // Isenção de CSRF por caminho num arquivo novo também.
        write(root, "config/staging.toml", "[[security.csrf.skip]]\npath = \"/hooks\"\nreason = \"HMAC\"\n");
        assert!(check(root, &config, "HEAD").unwrap().iter().any(|f| f.path == "config/staging.toml"));

        // Aprovada no commit: passa; mexer de novo sem aprovação volta a pedir.
        git_ok(root, &["add", "."]);
        git_ok(root, &["commit", "-q", "-m", "isenções\n\nApproved-By: Revisora <revisora@exemplo.invalid>"]);
        assert!(check(root, &config, "HEAD~1").unwrap().iter().all(|f| f.approved));
        write(root, "config/production.toml", "[server]\nport = 9090\n[security.allow_insecure]\ncsp = \"outro\"\n");
        assert_eq!(check(root, &config, "HEAD").unwrap().len(), 1);

        // TOML inválido que fala de isenção: falha fechado.
        write(root, "config/production.toml", "[security.allow_insecure\ncsp = \"x\"\n");
        assert_eq!(check(root, &config, "HEAD").unwrap().len(), 1);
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
    fn codeowners_gets_a_block_for_the_zones_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "rors.toml",
            "[ai.protected]\npaths = [\"**/policies.rs\", \"src/features/accounts/**\"]\nowners = [\"@acme/seguranca\"]\n",
        );
        write(root, ".github/CODEOWNERS", "* @acme/dev");
        assert!(codeowners_drift(root));
        let synced = sync_codeowners(root).unwrap().unwrap();
        assert_eq!(synced.action, "update");
        let text = std::fs::read_to_string(root.join(CODEOWNERS)).unwrap();
        assert!(text.starts_with("* @acme/dev\n# rors:begin protected\n"), "{text}");
        assert!(text.contains("/rors.toml @acme/seguranca\n"), "{text}");
        assert!(text.contains("**/policies.rs @acme/seguranca\n"), "{text}");
        assert!(text.contains("/src/features/accounts/** @acme/seguranca\n"), "{text}");
        assert!(!codeowners_drift(root));
        assert!(sync_codeowners(root).unwrap().is_none());

        // Sem `owners`, o bloco sai e o resto fica.
        write(root, "rors.toml", "[ai.protected]\npaths = [\"**/policies.rs\"]\n");
        sync_codeowners(root).unwrap();
        assert_eq!(std::fs::read_to_string(root.join(CODEOWNERS)).unwrap(), "* @acme/dev\n");

        let mut warnings = Vec::new();
        write(root, "rors.toml", "[ai.protected]\nowners = [\"time seguranca\"]\n");
        assert!(config(root, &mut warnings).unwrap().owners.is_empty());
        assert!(warnings[0].contains("RORS-AI-003"), "{warnings:?}");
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
