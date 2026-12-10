//! `[ai.quality] require_tests_for` (docs/14 §14.7, ADR 0135): mudanças em ações de comando,
//! policies e domínio de uma fatia chegam com teste. A etapa `quality` do `rors verify` compara
//! com a base e avisa (`RORS-AI-020`) quando o diff toca um desses tipos numa fatia sem tocar
//! nenhum teste dela. É uma heurística: só avisa, nunca falha.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

/// Tipos de código que exigem teste por padrão.
const DEFAULT_KINDS: [Kind; 3] = [Kind::Command, Kind::Policy, Kind::Domain];

/// O que mudou numa fatia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// Arquivo com uma action que não é `GET`.
    Command,
    /// `policies.rs`, `policy.rs` ou `policies/`.
    Policy,
    /// `domain.rs` ou `domain/`.
    Domain,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "command" => Some(Self::Command),
            "policy" => Some(Self::Policy),
            "domain" => Some(Self::Domain),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Policy => "policy",
            Self::Domain => "domain",
        }
    }
}

/// `ai.quality.require_tests_for` do `rors.toml`. Ausente, os três tipos; `[]` desliga. Um item
/// desconhecido vira aviso `RORS-AI-003` e é ignorado; um valor que não é lista usa o padrão.
pub(crate) fn kinds(root: &Path, warnings: &mut Vec<String>) -> Vec<Kind> {
    // `rors.toml` inválido ou ausente: vale o padrão (a etapa `config` do verify aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    let value = table
        .as_ref()
        .and_then(|t| t.get("ai"))
        .and_then(|v| v.get("quality"))
        .and_then(|v| v.get("require_tests_for"));
    let Some(value) = value else { return DEFAULT_KINDS.to_vec() };
    let Some(list) = value.as_array() else {
        warnings.push(
            "[RORS-AI-003] `ai.quality.require_tests_for` inválido; use uma lista com command, policy e domain. \
             Usando o padrão"
                .to_owned(),
        );
        return DEFAULT_KINDS.to_vec();
    };
    let mut kinds = Vec::new();
    for item in list {
        match item.as_str().and_then(Kind::parse) {
            Some(kind) if !kinds.contains(&kind) => kinds.push(kind),
            Some(_) => {}
            None => warnings.push(format!(
                "[RORS-AI-003] `{item}` em `ai.quality.require_tests_for` ignorado; use command, policy ou domain"
            )),
        }
    }
    kinds
}

/// Uma fatia com mudança que exige teste e nenhum teste dela no diff.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Untested {
    pub(crate) slice: String,
    pub(crate) kinds: Vec<Kind>,
    /// Os arquivos que pedem o teste.
    pub(crate) files: Vec<String>,
}

/// A fatia e o arquivo relativo dentro de `src/features/<fatia>/`.
fn slice_of(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("src/features/")?;
    match rest.split_once('/') {
        Some((slice, inner)) => Some((slice, inner)),
        // `src/features/<fatia>.rs`: fatia de um arquivo só.
        None => Some((rest.strip_suffix(".rs")?, "")),
    }
}

fn kind_of(inner: &str, path: &str, commands: &BTreeSet<&str>) -> Option<Kind> {
    let file = inner.rsplit('/').next().unwrap_or(inner);
    if matches!(file, "policies.rs" | "policy.rs") || inner.starts_with("policies/") {
        return Some(Kind::Policy);
    }
    if file == "domain.rs" || inner.starts_with("domain/") {
        return Some(Kind::Domain);
    }
    commands.contains(path).then_some(Kind::Command)
}

/// Linhas acrescentadas com um teste (`#[test]`, `#[tokio::test]`, `#[rstest]`…).
fn adds_a_test(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        let l = l.trim();
        l.starts_with("#[") && l.contains("test")
    })
}

/// Fatias cuja mudança de um tipo em `kinds` veio sem teste dela, desde `base`.
///
/// Conta como teste da fatia: um arquivo de `tests/` alterado que é dela pelo nome
/// (`<fatia>.rs`, `<fatia>_*.rs`) ou que cita `features::<fatia>` ou um caminho de rota dela; ou
/// um teste acrescentado (`#[test]`) em qualquer arquivo da fatia.
///
/// # Errors
///
/// Referência inválida ou `git` indisponível.
pub(crate) fn untested(root: &Path, kinds: &[Kind], base: &str) -> Result<Vec<Untested>> {
    if kinds.is_empty() {
        return Ok(Vec::new());
    }
    let changed = crate::impact::changed_files(root, &crate::impact::Source::Diff(base.to_owned()))?;
    let untracked: BTreeSet<String> =
        crate::impact::git(root, &["ls-files", "--others", "--exclude-standard"])?.into_iter().collect();
    let routes = crate::impact::routes(root);
    let commands: BTreeSet<&str> =
        routes.values().flatten().filter(|r| r.method != "GET").map(|r| r.file.as_str()).collect();

    let mut needs: BTreeMap<String, (BTreeSet<Kind>, Vec<String>)> = BTreeMap::new();
    let mut tested: BTreeSet<String> = BTreeSet::new();
    let mut test_files = Vec::new();
    for path in &changed {
        if !root.join(path).is_file() {
            continue; // apagado: não há o que testar
        }
        if path.starts_with("tests/") && path.ends_with(".rs") {
            test_files.push(path.clone());
            continue;
        }
        let Some((slice, inner)) = slice_of(path) else { continue };
        let added = crate::protected::added_lines(root, base, path, untracked.contains(path))?;
        if adds_a_test(&added) {
            tested.insert(slice.to_owned());
        }
        if let Some(kind) = kind_of(inner, path, &commands).filter(|k| kinds.contains(k)) {
            let entry = needs.entry(slice.to_owned()).or_default();
            entry.0.insert(kind);
            entry.1.push(path.clone());
        }
    }
    for test in &test_files {
        let stem = test.trim_start_matches("tests/").trim_end_matches(".rs");
        let text = std::fs::read_to_string(root.join(test)).unwrap_or_default();
        for slice in needs.keys() {
            let by_name = stem == slice || stem.starts_with(&format!("{slice}_"));
            let by_import = text.contains(&format!("features::{slice}"));
            let by_route = routes
                .get(slice)
                .into_iter()
                .flatten()
                .any(|r| r.path != "/" && text.contains(&format!("\"{}", r.path)));
            if by_name || by_import || by_route {
                tested.insert(slice.clone());
            }
        }
    }
    Ok(needs
        .into_iter()
        .filter(|(slice, _)| !tested.contains(slice))
        .map(|(slice, (kinds, files))| Untested { slice, kinds: kinds.into_iter().collect(), files })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn git(root: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("git instalado");
        assert!(status.success(), "git {args:?}");
    }

    /// Projeto com a fatia `orders` (uma action POST e uma GET) já commitado.
    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/features/orders/mod.rs", "pub mod actions;\npub mod policies;\n");
        write(root, "src/features/orders/actions.rs", "#[action(POST \"/orders\")]\npub async fn create() {}\n");
        write(root, "src/features/orders/reads.rs", "#[action(GET \"/orders\")]\npub async fn index() {}\n");
        write(root, "src/features/orders/policies.rs", "pub fn manage() -> bool { true }\n");
        write(root, "src/features/orders/view.rs", "pub fn label() {}\n");
        git(root, &["init", "-q"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "base"]);
        dir
    }

    #[test]
    fn a_policy_change_without_a_test_is_reported() {
        let dir = project();
        let root = dir.path();
        write(root, "src/features/orders/policies.rs", "pub fn manage() -> bool { false }\n");
        write(root, "src/features/orders/view.rs", "pub fn label() { }\n");
        let found = untested(root, &DEFAULT_KINDS, "HEAD").unwrap();
        assert_eq!(
            found,
            [Untested {
                slice: "orders".into(),
                kinds: vec![Kind::Policy],
                files: vec!["src/features/orders/policies.rs".into()]
            }]
        );
    }

    #[test]
    fn commands_are_files_with_a_non_get_action() {
        let dir = project();
        let root = dir.path();
        write(root, "src/features/orders/reads.rs", "#[action(GET \"/orders\")]\npub async fn index() { }\n");
        assert!(untested(root, &DEFAULT_KINDS, "HEAD").unwrap().is_empty(), "leitura não exige");
        write(root, "src/features/orders/actions.rs", "#[action(POST \"/orders\")]\npub async fn create() { }\n");
        let found = untested(root, &DEFAULT_KINDS, "HEAD").unwrap();
        assert_eq!(found.first().map(|u| u.kinds.clone()), Some(vec![Kind::Command]));
        assert!(untested(root, &[Kind::Policy], "HEAD").unwrap().is_empty(), "só os tipos pedidos");
    }

    #[test]
    fn a_test_of_the_slice_in_the_diff_satisfies_the_rule() {
        for (rel, text) in [
            ("tests/orders.rs", "#[test]\nfn x() {}\n"),
            ("tests/checkout.rs", "use app::features::orders::policies;\n"),
            ("tests/http.rs", "app.post(\"/orders\").send().await;\n"),
            (
                "src/features/orders/policies.rs",
                "pub fn manage() -> bool { false }\n#[cfg(test)]\nmod t { #[test]\nfn nega() {} }\n",
            ),
        ] {
            let dir = project();
            let root = dir.path();
            write(root, "src/features/orders/policies.rs", "pub fn manage() -> bool { false }\n");
            write(root, rel, text);
            assert!(untested(root, &DEFAULT_KINDS, "HEAD").unwrap().is_empty(), "{rel}");
        }
        // Um teste de outra fatia não conta.
        let dir = project();
        write(dir.path(), "src/features/orders/policies.rs", "pub fn manage() -> bool { false }\n");
        write(dir.path(), "tests/billing.rs", "#[test]\nfn x() {}\n");
        assert_eq!(untested(dir.path(), &DEFAULT_KINDS, "HEAD").unwrap().len(), 1);
    }

    #[test]
    fn kinds_come_from_rors_toml() {
        let dir = tempfile::tempdir().unwrap();
        let mut warnings = Vec::new();
        assert_eq!(kinds(dir.path(), &mut warnings), DEFAULT_KINDS);
        write(dir.path(), "rors.toml", "[ai.quality]\nrequire_tests_for = []\n");
        assert!(kinds(dir.path(), &mut warnings).is_empty(), "lista vazia desliga");
        write(dir.path(), "rors.toml", "[ai.quality]\nrequire_tests_for = [\"policy\", \"jobs\", \"policy\"]\n");
        assert_eq!(kinds(dir.path(), &mut warnings), [Kind::Policy]);
        assert!(warnings.len() == 1 && warnings[0].contains("RORS-AI-003"), "{warnings:?}");
        write(dir.path(), "rors.toml", "[ai.quality]\nrequire_tests_for = \"policy\"\n");
        assert_eq!(kinds(dir.path(), &mut warnings), DEFAULT_KINDS);
        assert_eq!(warnings.len(), 2);
    }
}
