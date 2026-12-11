//! Adaptadores para ferramentas de IA além das que leem o `AGENTS.md` (docs/14 §14.4): arquivos
//! curtos que apontam para o `AGENTS.md`, sem duplicar o conteúdo. `[ai] adapters` no
//! `rors.toml` escolhe quais o `rors ai sync` instala: os do framework (ADR 0127) e os do
//! projeto, um `<nome>.toml` em `.rors/ai/adapters/` (ADR 0211).

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::skills::Origin;

/// Um adaptador instalável.
pub(crate) struct Adapter {
    pub(crate) name: &'static str,
    /// Onde o arquivo fica, relativo à raiz do projeto.
    pub(crate) path: &'static str,
    pub(crate) text: &'static str,
}

/// Sempre ativos: o `AGENTS.md` é a fonte e o `CLAUDE.md`/`.claude/skills` vêm do `rors new`.
const ALWAYS: &[&str] = &["agents-md", "claude"];

pub(crate) const ADAPTERS: &[Adapter] = &[
    Adapter {
        name: "copilot",
        path: ".github/copilot-instructions.md",
        text: "<!-- Gerado por `rors ai sync` (adaptador `copilot`); as instruções ficam no AGENTS.md. -->\n\
# Instruções para o GitHub Copilot\n\n\
Este projeto usa Rust on Rails. Siga o [AGENTS.md](../AGENTS.md) da raiz e o `AGENTS.md` da fatia em que \
estiver trabalhando (`src/features/<fatia>/AGENTS.md`).\n\n\
- Antes de concluir, rode `rors verify`.\n\
- Um erro `RORS-*` se explica com `rors explain <código>`.\n",
    },
    Adapter {
        name: "cursor",
        path: ".cursor/rules/rors.mdc",
        text: "---\n\
description: Convenções do projeto Rust on Rails (geradas por `rors ai sync`)\n\
alwaysApply: true\n\
---\n\n\
Siga o @AGENTS.md da raiz e o `AGENTS.md` da fatia em que estiver trabalhando \
(`src/features/<fatia>/AGENTS.md`).\n\n\
- Antes de concluir, rode `rors verify`.\n\
- Um erro `RORS-*` se explica com `rors explain <código>`.\n",
    },
];

/// Pasta dos adaptadores do projeto: um `<nome>.toml` com `path` e `text` por ferramenta.
pub(crate) const PROJECT_DIR: &str = ".rors/ai/adapters";

/// Limites de um adaptador do projeto: o texto aponta para o `AGENTS.md`, não o repete.
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_PATH_CHARS: usize = 200;
const MAX_PROJECT_ADAPTERS: usize = 32;

/// Pastas onde um adaptador do projeto nunca grava: o Git, o estado do RoRs, as skills e
/// configuração do Claude e os workflows do CI (que executam código).
const RESERVED_DIRS: &[&str] = &[".git", ".rors", ".claude", ".github/workflows"];

/// Arquivos da raiz que um adaptador do projeto nunca substitui (nem com `sync --force`).
const RESERVED_FILES: &[&str] = &[
    "agents.md",
    "claude.md",
    "rors.toml",
    "cargo.toml",
    "cargo.lock",
    ".gitignore",
    ".github/codeowners",
    "codeowners",
];

/// A definição de um adaptador do projeto (`.rors/ai/adapters/<nome>.toml`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    /// Onde o `rors ai sync` grava o arquivo, relativo à raiz do projeto.
    pub(crate) path: String,
    /// O conteúdo do arquivo.
    pub(crate) text: String,
}

/// Um adaptador, do framework ou do projeto, e se `ai.adapters` o liga.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Resolved {
    pub(crate) name: String,
    pub(crate) path: String,
    #[serde(skip)]
    pub(crate) text: String,
    pub(crate) origin: Origin,
    pub(crate) enabled: bool,
}

/// Nome de adaptador: minúsculas, dígitos e `-`, até 32, começando por letra ou dígito.
pub(crate) fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Se um adaptador do projeto pode gravar em `path`: relativo, sem `..`, fora das pastas e dos
/// arquivos reservados e sem `.env`. `Err` diz o motivo.
pub(crate) fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.chars().count() > MAX_PATH_CHARS || path.contains('\\') {
        return Err(format!("use um caminho relativo com `/`, de 1 a {MAX_PATH_CHARS} caracteres"));
    }
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(p) => parts.push(p.to_string_lossy().to_lowercase()),
            _ => return Err("use um caminho relativo à raiz do projeto, sem `..`, `.` nem `/` no começo".to_owned()),
        }
    }
    let lower = parts.join("/");
    if let Some(dir) = RESERVED_DIRS.iter().find(|d| lower == **d || lower.starts_with(&format!("{d}/"))) {
        return Err(format!("`{dir}/` é reservada"));
    }
    if RESERVED_FILES.contains(&lower.as_str()) {
        return Err(format!("`{path}` é um arquivo do projeto que o adaptador não pode substituir"));
    }
    if parts.iter().any(|p| p.starts_with(".env")) {
        return Err("arquivos `.env` guardam segredos".to_owned());
    }
    Ok(())
}

/// Os nomes de `ai.adapters` no `rors.toml` (só dele, como as demais chaves de `[ai]`).
fn listed(root: &Path, warnings: &mut Vec<String>) -> Vec<String> {
    let Some(table) = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok())
    else {
        return Vec::new();
    };
    let Some(value) = table.get("ai").and_then(|v| v.get("adapters")) else { return Vec::new() };
    let Some(items) = value.as_array() else {
        warnings.push(format!(
            "[RORS-AI-003] `ai.adapters = {value}` inválido; use uma lista (ex.: [\"agents-md\", \"claude\", \"copilot\"]). \
             Nenhum adaptador extra foi instalado"
        ));
        return Vec::new();
    };
    items.iter().map(|item| item.as_str().map_or_else(|| item.to_string(), str::to_owned)).collect()
}

/// Os adaptadores do framework e os de `.rors/ai/adapters/`, com `enabled` conforme
/// `ai.adapters`. Definição inválida, nome repetido ou desconhecido geram aviso `RORS-AI-003`.
pub(crate) fn resolve(root: &Path, warnings: &mut Vec<String>) -> Vec<Resolved> {
    let names = listed(root, warnings);
    let mut out: Vec<Resolved> = ADAPTERS
        .iter()
        .map(|a| Resolved {
            name: a.name.to_owned(),
            path: a.path.to_owned(),
            text: a.text.to_owned(),
            origin: Origin::Framework,
            enabled: names.iter().any(|n| n == a.name),
        })
        .collect();
    for (name, definition) in project_definitions(root, warnings) {
        let clash = out.iter().find(|a| a.path.eq_ignore_ascii_case(&definition.path)).map(|a| a.name.clone());
        if let Some(other) = clash {
            warnings.push(format!(
                "[RORS-AI-003] o adaptador `{name}` grava em `{}`, como o `{other}`; ignorado",
                definition.path
            ));
            continue;
        }
        let enabled = names.contains(&name);
        out.push(Resolved { name, path: definition.path, text: definition.text, origin: Origin::Project, enabled });
    }
    for name in &names {
        if !ALWAYS.contains(&name.as_str()) && !out.iter().any(|a| a.name == *name) {
            warnings.push(format!(
                "[RORS-AI-003] `ai.adapters` cita `{name}`, que não é um adaptador conhecido; use agents-md, claude, \
                 copilot, cursor ou um de {PROJECT_DIR}/ (`rors ai adapters add`)"
            ));
        }
    }
    out
}

/// As definições válidas de `.rors/ai/adapters/`, em ordem de nome.
fn project_definitions(root: &Path, warnings: &mut Vec<String>) -> Vec<(String, Definition)> {
    let Ok(dir) = crate::mcp::confined(root, PROJECT_DIR) else {
        warnings.push(format!("[RORS-AI-003] {PROJECT_DIR} é um link simbólico; ignorada"));
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    if files.len() > MAX_PROJECT_ADAPTERS {
        warnings.push(format!(
            "[RORS-AI-003] {PROJECT_DIR} tem {} adaptadores; só os {MAX_PROJECT_ADAPTERS} primeiros valem",
            files.len()
        ));
        files.truncate(MAX_PROJECT_ADAPTERS);
    }
    let mut out = Vec::new();
    for file in files {
        let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match definition(&file, &name) {
            Ok(definition) => out.push((name, definition)),
            Err(why) => warnings.push(format!("[RORS-AI-003] {PROJECT_DIR}/{name}.toml ignorado: {why}")),
        }
    }
    out
}

/// Lê e confere a definição do adaptador `name`.
fn definition(file: &Path, name: &str) -> Result<Definition, String> {
    if !valid_name(name) {
        return Err("use um nome com minúsculas, dígitos e `-`, até 32".to_owned());
    }
    if ALWAYS.contains(&name) || ADAPTERS.iter().any(|a| a.name == name) {
        return Err(format!("`{name}` é um adaptador do framework"));
    }
    if std::fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("é um link simbólico".to_owned());
    }
    let text = std::fs::read_to_string(file).map_err(|e| format!("ilegível ({e})"))?;
    let definition: Definition =
        toml::from_str(&text).map_err(|e| format!("use só `path` e `text` ({})", e.message()))?;
    check_path(&definition.path)?;
    if definition.text.trim().is_empty() || definition.text.len() > MAX_TEXT_BYTES {
        return Err(format!("`text` precisa ter de 1 a {MAX_TEXT_BYTES} bytes"));
    }
    Ok(definition)
}

#[cfg(test)]
mod tests {
    use crate::skills::sync;

    #[test]
    fn adapters_follow_the_list_and_never_touch_files_they_did_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let action =
            |synced: &[crate::skills::Synced], path: &str| synced.iter().find(|s| s.path == path).map(|s| s.action);
        let (first, _) = sync(root, false).unwrap();
        assert_eq!(action(&first, ".github/copilot-instructions.md"), None, "sem a chave, nada extra");

        std::fs::write(
            root.join("rors.toml"),
            "[ai]\nadapters = [\"agents-md\", \"claude\", \"copilot\", \"cursor\", \"vim\"]\n",
        )
        .unwrap();
        let (second, warnings) = sync(root, false).unwrap();
        assert_eq!(action(&second, ".github/copilot-instructions.md"), Some("create"));
        assert_eq!(action(&second, ".cursor/rules/rors.mdc"), Some("create"));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("RORS-AI-003") && warnings[0].contains("vim"), "{warnings:?}");
        let mdc = std::fs::read_to_string(root.join(".cursor/rules/rors.mdc")).unwrap();
        assert!(mdc.starts_with("---\n") && mdc.contains("alwaysApply: true"), "{mdc}");

        // Desligar apaga a cópia nossa; um arquivo da pessoa no mesmo lugar fica.
        std::fs::write(root.join(".github/copilot-instructions.md"), "do time\n").unwrap();
        std::fs::write(root.join("rors.toml"), "[ai]\nadapters = [\"claude\"]\n").unwrap();
        let (third, _) = sync(root, false).unwrap();
        assert_eq!(action(&third, ".cursor/rules/rors.mdc"), Some("remove"));
        assert!(!root.join(".cursor/rules/rors.mdc").exists());
        assert_eq!(action(&third, ".github/copilot-instructions.md"), Some("skipped"));
        assert_eq!(std::fs::read_to_string(root.join(".github/copilot-instructions.md")).unwrap(), "do time\n");
    }

    #[test]
    fn project_adapters_are_installed_like_the_framework_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let action =
            |synced: &[crate::skills::Synced], path: &str| synced.iter().find(|s| s.path == path).map(|s| s.action);
        let adapters = root.join(".rors/ai/adapters");
        std::fs::create_dir_all(&adapters).unwrap();
        std::fs::write(
            adapters.join("windsurf.toml"),
            "path = \".windsurf/rules/rors.md\"\ntext = \"Siga o AGENTS.md\\n\"\n",
        )
        .unwrap();
        // Inválidos: caminho reservado, campo a mais, nome de um do framework, mesmo caminho de outro.
        std::fs::write(adapters.join("ci.toml"), "path = \".github/workflows/x.yml\"\ntext = \"x\"\n").unwrap();
        std::fs::write(adapters.join("extra.toml"), "path = \"E.md\"\ntext = \"x\"\nrun = \"sh\"\n").unwrap();
        std::fs::write(adapters.join("copilot.toml"), "path = \"C.md\"\ntext = \"x\"\n").unwrap();
        std::fs::write(adapters.join("dup.toml"), "path = \".cursor/rules/rors.mdc\"\ntext = \"x\"\n").unwrap();
        std::fs::write(root.join("rors.toml"), "[ai]\nadapters = [\"windsurf\", \"cursor\", \"ci\"]\n").unwrap();

        let (first, warnings) = sync(root, false).unwrap();
        assert_eq!(action(&first, ".windsurf/rules/rors.md"), Some("create"));
        assert_eq!(std::fs::read_to_string(root.join(".windsurf/rules/rors.md")).unwrap(), "Siga o AGENTS.md\n");
        assert!(!root.join(".github/workflows/x.yml").exists());
        let joined = warnings.join("\n");
        for expected in
            ["ci.toml ignorado", "extra.toml ignorado", "copilot.toml ignorado", "`dup` grava em", "cita `ci`"]
        {
            assert!(joined.contains(expected), "falta `{expected}`: {joined}");
        }
        let windsurf = crate::adapters::resolve(root, &mut Vec::new()).into_iter().find(|a| a.name == "windsurf");
        assert!(windsurf.is_some_and(|a| a.enabled && a.origin == crate::skills::Origin::Project));

        // Fora da lista, a cópia nossa sai.
        std::fs::write(root.join("rors.toml"), "[ai]\nadapters = []\n").unwrap();
        let (second, _) = sync(root, false).unwrap();
        assert_eq!(action(&second, ".windsurf/rules/rors.md"), Some("remove"));
        assert!(!root.join(".windsurf/rules/rors.md").exists());
    }
}
