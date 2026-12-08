//! `AGENTS.md` de cada fatia (docs/14 §14.4): um bloco gerado do `slice.toml`, entre
//! marcadores, e o resto livre para o time. `rors ai sync` atualiza o bloco, e a etapa
//! `context` do `rors verify` avisa com `RORS-AI-010` quando ele ficou para trás.

use std::path::Path;

use anyhow::{Context, Result};

use crate::mcp::confined;
use crate::skills::{Origin, Synced};

const BEGIN: &str = "<!-- rors:begin slice -->";
const END: &str = "<!-- rors:end slice -->";
/// Mais fatias conferidas.
const MAX_SLICES: usize = 500;
/// Maior `AGENTS.md` ou `slice.toml` lido.
const MAX_FILE: u64 = 256 * 1024;

const NOTES: &str = "\n## Notas do time\n\n\
Propósito, invariantes de domínio, glossário e dono desta fatia. O `rors ai sync` só altera o bloco gerado acima.\n";

fn level_name(level: i64) -> Option<&'static str> {
    Some(match level {
        1 => "CRUD",
        2 => "Domínio",
        3 => "Portas",
        4 => "Eventos",
        5 => "Distribuição",
        _ => return None,
    })
}

/// Lista de nomes do `slice.toml` como texto: ausente, vazia ou com os nomes em código.
fn names(value: Option<&toml::Value>, absent: &str, empty: &str) -> Option<String> {
    let Some(value) = value else { return Some(absent.to_owned()) };
    let items = value.as_array()?;
    if items.is_empty() {
        return Some(empty.to_owned());
    }
    let names: Option<Vec<String>> = items.iter().map(|v| v.as_str().map(|s| format!("`{s}`"))).collect();
    Some(names?.join(", "))
}

/// O bloco gerado para a fatia `name` a partir do texto do `slice.toml`. `None` se o
/// `slice.toml` for inválido (o `rors check boundaries` aponta o erro).
pub(crate) fn block(name: &str, slice_toml: &str) -> Option<String> {
    let table = slice_toml.parse::<toml::Table>().ok()?;
    let slice = table.get("slice")?.as_table()?;
    let level = match slice.get("level") {
        None => "não declarado".to_owned(),
        Some(v) => {
            let n = v.as_integer()?;
            format!("{n} ({})", level_name(n)?)
        }
    };
    let depends =
        names(slice.get("depends_on"), "qualquer fatia, sempre pela API pública dela", "nenhuma outra fatia")?;
    let public = names(slice.get("public"), "tudo o que o `mod.rs` expõe", "nada")?;
    Some(format!(
        "{BEGIN}\n<!-- Gerado do slice.toml por `rors ai sync`: mude o slice.toml, não este bloco. -->\n\
         # Fatia `{name}`\n\n\
         - **Nível:** {level}; os níveis estão na docs/02 §2.3\n\
         - **Depende de:** {depends}\n\
         - **API pública:** {public}\n\n\
         As fronteiras são conferidas por `rors check boundaries` (docs/02 §2.4).\n{END}\n"
    ))
}

/// `AGENTS.md` novo da fatia: o bloco gerado e a seção livre do time.
pub(crate) fn new_file(name: &str, slice_toml: &str) -> Option<String> {
    Some(block(name, slice_toml)? + NOTES)
}

/// Situação do `AGENTS.md` de uma fatia.
#[derive(Debug, PartialEq, Eq)]
enum State {
    Current,
    Missing,
    Stale,
    /// Existe, mas sem os marcadores: é do time e não é tocado.
    NoMarkers,
}

/// `text` com o bloco trocado por `wanted`; `None` sem os marcadores.
fn replaced(text: &str, wanted: &str) -> Option<String> {
    let start = text.find(BEGIN)?;
    let end_at = start + text.get(start..)?.find(END)?;
    let mut end = end_at + END.len();
    if text.get(end..end + 1) == Some("\n") {
        end += 1;
    }
    Some(format!("{}{wanted}{}", text.get(..start)?, text.get(end..)?))
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Fatias com `slice.toml` válido: (nome, bloco esperado), em ordem de nome.
fn slices(root: &Path, warnings: &mut Vec<String>) -> Vec<(String, String)> {
    let Ok(features) = confined(root, "src/features") else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(features) else { return Vec::new() };
    let mut out = Vec::new();
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for dir in entries {
        // Links simbólicos não são seguidos.
        if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
        let Some(text) = read_small(&dir.join("slice.toml")) else { continue };
        if out.len() >= MAX_SLICES {
            warnings.push(format!("[RORS-AI-010] mais de {MAX_SLICES} fatias; só as primeiras foram conferidas"));
            break;
        }
        if let Some(block) = block(&name, &text.replace("\r\n", "\n")) {
            out.push((name, block));
        }
    }
    out
}

fn state(root: &Path, rel: &str, wanted: &str) -> State {
    let Some(text) = read_small(&root.join(rel)) else { return State::Missing };
    let text = text.replace("\r\n", "\n");
    match replaced(&text, wanted) {
        None => State::NoMarkers,
        Some(updated) if updated == text => State::Current,
        Some(_) => State::Stale,
    }
}

/// `AGENTS.md` de fatia ausentes, desatualizados ou sem marcadores (caminhos relativos).
pub(crate) fn drift(root: &Path) -> (Vec<String>, Vec<String>) {
    let mut warnings = Vec::new();
    let stale = slices(root, &mut warnings)
        .into_iter()
        .map(|(name, wanted)| (format!("src/features/{name}/AGENTS.md"), wanted))
        .filter(|(rel, wanted)| state(root, rel, wanted) != State::Current)
        .map(|(rel, _)| rel)
        .collect();
    (stale, warnings)
}

/// Cria ou atualiza o bloco gerado do `AGENTS.md` de cada fatia com `slice.toml`. Um
/// `AGENTS.md` sem os marcadores fica como está (`skipped`, com aviso `RORS-AI-010`).
///
/// # Errors
///
/// Falha de escrita ou caminho com link simbólico.
pub(crate) fn sync(root: &Path) -> Result<(Vec<Synced>, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut out = Vec::new();
    for (name, wanted) in slices(root, &mut warnings) {
        let rel = format!("src/features/{name}/AGENTS.md");
        let path = confined(root, &rel).with_context(|| format!("gravando {rel}"))?;
        let action = match state(root, &rel, &wanted) {
            State::Current => "unchanged",
            State::Missing => {
                if path.exists() {
                    warnings.push(format!("[RORS-AI-010] {rel} ilegível ou grande demais; mantido"));
                    "skipped"
                } else {
                    std::fs::write(&path, wanted.clone() + NOTES).with_context(|| format!("escrevendo {rel}"))?;
                    "create"
                }
            }
            State::Stale => {
                let text = read_small(&path).unwrap_or_default().replace("\r\n", "\n");
                let updated = replaced(&text, &wanted).unwrap_or(text);
                std::fs::write(&path, updated).with_context(|| format!("escrevendo {rel}"))?;
                "update"
            }
            State::NoMarkers => {
                warnings.push(format!(
                    "[RORS-AI-010] {rel} não tem os marcadores `{BEGIN}`/`{END}`; acrescente-os onde o bloco \
                     gerado deve ficar e rode `rors ai sync` de novo"
                ));
                "skipped"
            }
        };
        out.push(Synced { path: rel, action, origin: Origin::Project });
    }
    Ok((out, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_block_describes_the_slice_toml() {
        let full = block("orders", "[slice]\nlevel = 2\ndepends_on = [\"catalog\"]\npublic = []\n").unwrap();
        assert!(full.contains("# Fatia `orders`"), "{full}");
        assert!(full.contains("**Nível:** 2 (Domínio)"), "{full}");
        assert!(full.contains("**Depende de:** `catalog`"), "{full}");
        assert!(full.contains("**API pública:** nada"), "{full}");
        let open = block("home", "[slice]\nname = \"home\"\n").unwrap();
        assert!(open.contains("não declarado") && open.contains("qualquer fatia"), "{open}");
        assert!(block("x", "[slice]\nlevel = 9\n").is_none());
        assert!(block("x", "quebrado = [").is_none());
    }

    #[test]
    fn sync_creates_updates_and_keeps_the_team_notes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/features/orders/slice.toml", "[slice]\nlevel = 1\n");
        write(root, "src/features/loose/mod.rs", "");
        let (first, _) = sync(root).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].action, "create");
        assert!(drift(root).0.is_empty());

        let rel = "src/features/orders/AGENTS.md";
        let text = std::fs::read_to_string(root.join(rel)).unwrap() + "Invariante: total nunca negativo.\n";
        std::fs::write(root.join(rel), &text).unwrap();
        write(root, "src/features/orders/slice.toml", "[slice]\nlevel = 2\n");
        assert_eq!(drift(root).0, [rel]);

        let (second, _) = sync(root).unwrap();
        assert_eq!(second[0].action, "update");
        let updated = std::fs::read_to_string(root.join(rel)).unwrap();
        assert!(updated.contains("2 (Domínio)") && updated.contains("Invariante: total nunca negativo."), "{updated}");
        assert_eq!(sync(root).unwrap().0[0].action, "unchanged");

        std::fs::write(root.join(rel), "# Escrito à mão\n").unwrap();
        let (third, warnings) = sync(root).unwrap();
        assert_eq!(third[0].action, "skipped");
        assert!(warnings[0].contains("RORS-AI-010"), "{warnings:?}");
        assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), "# Escrito à mão\n");
        assert_eq!(drift(root).0, [rel]);
    }
}
