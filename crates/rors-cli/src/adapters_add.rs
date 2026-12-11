//! `rors ai adapters add <nome>` (ADR 0211): liga um adaptador em `ai.adapters` e, se ele for
//! novo, cria a definição em `.rors/ai/adapters/<nome>.toml`. Nunca sobrescreve uma definição,
//! e só toca o `rors.toml` na linha `adapters` (ou acrescentando-a), conferindo que o resto não
//! mudou.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::adapters::{ADAPTERS, Definition, PROJECT_DIR, check_path, valid_name};

/// Sempre ativos: não entram em `ai.adapters` pelo `add`.
const ALWAYS: &[&str] = &["agents-md", "claude"];

/// O que o `add` fez.
#[derive(Debug, Serialize)]
pub(crate) struct Added {
    pub(crate) name: String,
    /// Arquivos criados (a definição de um adaptador novo).
    pub(crate) created: Vec<String>,
    /// Arquivos alterados (o `rors.toml`, se o nome ainda não estava na lista).
    pub(crate) updated: Vec<String>,
}

/// Liga o adaptador `name`. Um do framework só entra na lista (`path` não se aplica); um do
/// projeto que ainda não existe precisa de `path` e ganha a definição com um texto que aponta
/// para o `AGENTS.md`.
///
/// # Errors
///
/// Nome ou caminho inválidos, definição já existente com `path`, `rors.toml` que não dá para
/// alterar com segurança, ou falha de escrita. Em erro, nada é gravado.
pub(crate) fn add(root: &Path, name: &str, path: Option<&str>) -> Result<Added> {
    if ALWAYS.contains(&name) {
        bail!("`{name}` está sempre ativo; nada foi alterado");
    }
    let builtin = ADAPTERS.iter().any(|a| a.name == name);
    let definition_rel = format!("{PROJECT_DIR}/{name}.toml");
    let mut created = Vec::new();
    let new_definition = if builtin {
        if path.is_some() {
            bail!("o caminho do adaptador `{name}` é fixo; rode sem `--path`. Nada foi alterado");
        }
        None
    } else {
        if !valid_name(name) {
            bail!("nome de adaptador inválido `{name}`: use minúsculas, dígitos e `-`, até 32. Nada foi alterado");
        }
        let exists =
            crate::mcp::confined(root, &definition_rel).with_context(|| format!("lendo {definition_rel}"))?.exists();
        match (exists, path) {
            (true, Some(_)) => bail!(
                "{definition_rel} já existe; edite-o ou rode sem `--path` para só ligar o adaptador. Nada foi alterado"
            ),
            (true, None) => None,
            (false, None) => bail!(
                "`{name}` não é um adaptador do framework (copilot, cursor) nem de {PROJECT_DIR}/; diga onde a \
                 ferramenta lê as instruções com `--path` (ex.: `--path .windsurf/rules/rors.md`). Nada foi alterado"
            ),
            (false, Some(path)) => {
                check_path(path)
                    .map_err(|why| anyhow::anyhow!("caminho inválido `{path}`: {why}. Nada foi alterado"))?;
                Some(definition_text(name, path)?)
            }
        }
    };
    let rors_toml = match std::fs::read_to_string(root.join("rors.toml")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("rors.toml não encontrado: rode dentro de um projeto RoRs")
        }
        Err(e) => return Err(e).context("lendo rors.toml"),
    };
    let updated_toml = with_adapter(&rors_toml, name)?;
    // Tudo conferido: só agora grava.
    if let Some(text) = new_definition {
        write_new(root, &definition_rel, &text)?;
        created.push(definition_rel);
    }
    let mut updated = Vec::new();
    if let Some(text) = updated_toml {
        std::fs::write(root.join("rors.toml"), text).context("gravando rors.toml")?;
        updated.push("rors.toml".to_owned());
    }
    Ok(Added { name: name.to_owned(), created, updated })
}

/// A definição de um adaptador novo: o texto aponta para o `AGENTS.md` da raiz, com o caminho
/// relativo à pasta do arquivo.
fn definition_text(name: &str, path: &str) -> Result<String> {
    let depth = path.split('/').count().saturating_sub(1);
    let agents = format!("{}AGENTS.md", "../".repeat(depth));
    let text = format!(
        "<!-- Gerado por `rors ai sync` (adaptador `{name}`); as instruções ficam no AGENTS.md. -->\n\
         Este projeto usa Rust on Rails. Siga o [AGENTS.md]({agents}) da raiz e o `AGENTS.md` da fatia em que \
         estiver trabalhando (`src/features/<fatia>/AGENTS.md`).\n\n\
         - Antes de concluir, rode `rors verify`.\n\
         - Um erro `RORS-*` se explica com `rors explain <código>`.\n"
    );
    let body = toml::to_string(&Definition { path: path.to_owned(), text }).context("montando a definição")?;
    Ok(format!(
        "# Adaptador `{name}` (criado por `rors ai adapters add`, ADR 0211): o `rors ai sync` grava `text` em\n\
         # `path` quando `{name}` está em `ai.adapters` no rors.toml. Ajuste o texto ao formato da ferramenta.\n{body}"
    ))
}

/// Grava `text` em `rel`, que não pode existir, sem seguir links.
fn write_new(root: &Path, rel: &str, text: &str) -> Result<()> {
    let path = crate::mcp::confined(root, rel).with_context(|| format!("gravando {rel}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
    }
    let path = crate::mcp::confined(root, rel).with_context(|| format!("gravando {rel}"))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("criando {rel}"))?;
    std::io::Write::write_all(&mut file, text.as_bytes()).with_context(|| format!("escrevendo {rel}"))
}

/// O `rors.toml` com `name` em `ai.adapters`; `None` se já está. Só troca a linha
/// `adapters = [..]` da tabela `[ai]`, ou a acrescenta, e confere que o resto não mudou.
pub(crate) fn with_adapter(text: &str, name: &str) -> Result<Option<String>> {
    let before: toml::Table = text.parse().context("rors.toml inválido; corrija-o antes")?;
    let ai = before.get("ai");
    let current = match ai.and_then(|a| a.get("adapters")) {
        None => Vec::new(),
        Some(value) => {
            let names: Option<Vec<String>> =
                value.as_array().and_then(|items| items.iter().map(|i| i.as_str().map(str::to_owned)).collect());
            let Some(names) = names else {
                bail!("`ai.adapters` no rors.toml não é uma lista de nomes; corrija-o antes");
            };
            names
        }
    };
    if current.iter().any(|n| n == name) {
        return Ok(None);
    }
    let mut wanted = current.clone();
    wanted.push(name.to_owned());
    let line = format!("adapters = {}", toml::Value::from(wanted.clone()));
    let manual = || {
        anyhow::anyhow!(
            "não foi possível alterar `ai.adapters` no rors.toml com segurança (lista em várias linhas ou `[ai]` \
             escrito de outro jeito); acrescente \"{name}\" à lista à mão. Nada foi alterado"
        )
    };
    let updated = if ai.and_then(|a| a.get("adapters")).is_some() {
        replace_in_ai(text, |l| is_adapters_line(l).then(|| line.clone())).ok_or_else(manual)?
    } else if ai.is_some() {
        insert_after_ai_header(text, &line).ok_or_else(manual)?
    } else {
        format!("{}\n\n[ai]\n{line}\n", text.trim_end()).trim_start().to_owned()
    };
    // A conferência: a lista é a esperada, e o resto do arquivo diz o mesmo de antes.
    let mut after: toml::Table = updated.parse().map_err(|_| manual())?;
    let listed = after.get("ai").and_then(|a| a.get("adapters")).cloned();
    if listed != Some(toml::Value::from(wanted)) {
        return Err(manual());
    }
    let mut before = before;
    for table in [&mut before, &mut after] {
        if let Some(ai) = table.get_mut("ai").and_then(toml::Value::as_table_mut) {
            ai.remove("adapters");
            if ai.is_empty() {
                table.remove("ai");
            }
        }
    }
    if before != after {
        return Err(manual());
    }
    Ok(Some(updated))
}

/// `adapters = [..]` numa linha só (com comentário depois, se houver).
fn is_adapters_line(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("adapters") else { return false };
    let Some(value) = rest.trim_start().strip_prefix('=') else { return false };
    let value = value.split('#').next().unwrap_or_default().trim();
    value.starts_with('[') && value.ends_with(']')
}

/// O texto com a primeira linha da tabela `[ai]` que `pick` aceita trocada pelo que ele devolve.
fn replace_in_ai(text: &str, pick: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut in_ai = false;
    let mut done = false;
    let mut out = String::with_capacity(text.len() + 32);
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_ai = trimmed.split('#').next().is_some_and(|h| h.trim() == "[ai]");
        }
        match (in_ai && !done).then(|| pick(line)).flatten() {
            Some(new) => {
                let indent: String = line.chars().take_while(|c| c.is_whitespace() && *c != '\n').collect();
                out.push_str(&indent);
                out.push_str(&new);
                out.push_str(if line.ends_with('\n') { "\n" } else { "" });
                done = true;
            }
            None => out.push_str(line),
        }
    }
    done.then_some(out)
}

/// O texto com `line` logo depois do cabeçalho `[ai]`.
fn insert_after_ai_header(text: &str, line: &str) -> Option<String> {
    let mut done = false;
    let mut out = String::with_capacity(text.len() + line.len() + 2);
    for current in text.split_inclusive('\n') {
        out.push_str(current);
        if !done && current.split('#').next().is_some_and(|h| h.trim() == "[ai]") {
            if !current.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
            done = true;
        }
    }
    done.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_line_is_changed_or_added_and_nothing_else_moves() {
        // Sem `[ai]`: a seção entra no fim.
        let out = with_adapter("[app]\nname = \"loja\"\n", "copilot").unwrap().unwrap();
        assert_eq!(out, "[app]\nname = \"loja\"\n\n[ai]\nadapters = [\"copilot\"]\n");
        // Com `[ai]` sem a lista: a linha entra logo depois do cabeçalho.
        let out = with_adapter("[ai]\nenabled = true\n\n[app]\nname = \"x\"\n", "cursor").unwrap().unwrap();
        assert_eq!(out, "[ai]\nadapters = [\"cursor\"]\nenabled = true\n\n[app]\nname = \"x\"\n");
        // Com a lista: só ela muda, e o comentário da linha some com ela.
        let text = "# projeto\n[ai]\n  adapters = [\"copilot\"] # ferramentas\n[ai.budgets]\nmax_fn_lines = 80\n";
        let out = with_adapter(text, "windsurf").unwrap().unwrap();
        assert_eq!(out, "# projeto\n[ai]\n  adapters = [\"copilot\", \"windsurf\"]\n[ai.budgets]\nmax_fn_lines = 80\n");
        // Já na lista: nada a fazer.
        assert_eq!(with_adapter(text, "copilot").unwrap(), None);
        // A linha `adapters` de outra tabela não é a do `[ai]`.
        let other = "[tools]\nadapters = [\"x\"]\n[ai]\nadapters = []\n";
        let out = with_adapter(other, "cursor").unwrap().unwrap();
        assert_eq!(out, "[tools]\nadapters = [\"x\"]\n[ai]\nadapters = [\"cursor\"]\n");
    }

    #[test]
    fn a_list_that_is_not_safe_to_change_is_left_for_a_person() {
        for text in [
            "[ai]\nadapters = [\n  \"copilot\",\n]\n",
            "ai = { adapters = [\"copilot\"] }\n",
            "ai.adapters = [\"copilot\"]\n",
            "ai.enabled = true\n",
        ] {
            let err = with_adapter(text, "cursor").unwrap_err().to_string();
            assert!(err.contains("à mão") && err.contains("Nada foi alterado"), "{text}: {err}");
        }
        let err = with_adapter("[ai]\nadapters = \"copilot\"\n", "cursor").unwrap_err().to_string();
        assert!(err.contains("não é uma lista"), "{err}");
    }

    #[test]
    fn add_creates_the_definition_once_and_enables_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("rors.toml"), "[app]\nname = \"loja\"\n").unwrap();

        let added = add(root, "windsurf", Some(".windsurf/rules/rors.md")).unwrap();
        assert_eq!(added.created, [".rors/ai/adapters/windsurf.toml"]);
        assert_eq!(added.updated, ["rors.toml"]);
        let definition = std::fs::read_to_string(root.join(".rors/ai/adapters/windsurf.toml")).unwrap();
        let parsed: Definition = toml::from_str(&definition).unwrap();
        assert_eq!(parsed.path, ".windsurf/rules/rors.md");
        assert!(parsed.text.contains("[AGENTS.md](../../AGENTS.md)"), "{}", parsed.text);

        // Já existe: com `--path`, recusa sem tocar em nada; sem ele, só liga (já ligado: nada).
        let err = add(root, "windsurf", Some("OUTRO.md")).unwrap_err().to_string();
        assert!(err.contains("já existe"), "{err}");
        assert_eq!(std::fs::read_to_string(root.join(".rors/ai/adapters/windsurf.toml")).unwrap(), definition);
        let again = add(root, "windsurf", None).unwrap();
        assert!(again.created.is_empty() && again.updated.is_empty());

        // Os do framework só entram na lista.
        assert_eq!(add(root, "copilot", None).unwrap().updated, ["rors.toml"]);
        let toml = std::fs::read_to_string(root.join("rors.toml")).unwrap();
        assert!(toml.ends_with("[ai]\nadapters = [\"windsurf\", \"copilot\"]\n"), "{toml}");
        assert!(add(root, "copilot", Some("x.md")).unwrap_err().to_string().contains("é fixo"));
        assert!(add(root, "claude", None).unwrap_err().to_string().contains("sempre ativo"));
    }

    #[test]
    fn add_refuses_bad_names_and_paths_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("rors.toml"), "").unwrap();
        assert!(add(root, "Wind_Surf", Some("x.md")).unwrap_err().to_string().contains("nome de adaptador inválido"));
        assert!(add(root, "gemini", None).unwrap_err().to_string().contains("--path"));
        for path in [
            "../fora.md",
            "/etc/passwd",
            "AGENTS.md",
            "rors.toml",
            ".git/hooks/pre-commit",
            ".github/workflows/ci.yml",
            ".claude/settings.json",
            ".rors/ai/skills.lock",
            "config/.env.local",
            "",
        ] {
            let err = add(root, "gemini", Some(path)).unwrap_err().to_string();
            assert!(err.contains("caminho inválido"), "{path}: {err}");
        }
        assert!(!root.join(".rors").exists(), "nada foi gravado");
        assert_eq!(std::fs::read_to_string(root.join("rors.toml")).unwrap(), "");
    }
}
