//! Adaptadores para ferramentas de IA além das que leem o `AGENTS.md` (docs/14 §14.4): arquivos
//! curtos que apontam para o `AGENTS.md`, sem duplicar o conteúdo. `[ai] adapters` no
//! `rors.toml` escolhe quais o `rors ai sync` instala.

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

/// Adaptadores de `ai.adapters` no `rors.toml` (só dele, como as demais chaves de `[ai]`).
/// Sem a chave, nenhum além dos sempre ativos; nome desconhecido gera aviso `RORS-AI-003`.
pub(crate) fn enabled(root: &std::path::Path, warnings: &mut Vec<String>) -> Vec<&'static str> {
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
    let mut out = Vec::new();
    for item in items {
        let name = item.as_str();
        if let Some(adapter) = ADAPTERS.iter().find(|a| Some(a.name) == name) {
            if !out.contains(&adapter.name) {
                out.push(adapter.name);
            }
        } else if !name.is_some_and(|n| ALWAYS.contains(&n)) {
            warnings.push(format!(
                "[RORS-AI-003] `ai.adapters` cita {item}, que não é um adaptador conhecido; use agents-md, claude, \
                 copilot ou cursor"
            ));
        }
    }
    out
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
}
