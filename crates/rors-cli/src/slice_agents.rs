//! `AGENTS.md` de cada fatia e de `web/` (docs/14 §14.4): um bloco gerado (do `slice.toml`, ou
//! das páginas e componentes de `web/src`), entre marcadores, e o resto livre para o time.
//! `rors ai sync` atualiza o bloco, e a etapa `context` do `rors verify` avisa com
//! `RORS-AI-010` quando ele ficou para trás.

use std::path::Path;

use anyhow::{Context, Result};

use crate::mcp::confined;
use crate::skills::{Origin, Synced};

const BEGIN: &str = "<!-- rors:begin slice -->";
const END: &str = "<!-- rors:end slice -->";
const WEB_BEGIN: &str = "<!-- rors:begin web -->";
const WEB_END: &str = "<!-- rors:end web -->";
/// Mais páginas ou componentes listados no `web/AGENTS.md`.
const MAX_WEB_NAMES: usize = 200;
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

const WEB_NOTES: &str = "\n## Design system do time\n\n\
Tokens, componentes permitidos, regras de acessibilidade e referências de design. O `rors ai sync` só altera o bloco \
gerado acima.\n";

/// Um `AGENTS.md` com bloco gerado.
struct Target {
    rel: String,
    /// Bloco esperado, com os marcadores.
    block: String,
    begin: &'static str,
    end: &'static str,
    /// Seção livre de um arquivo novo.
    notes: &'static str,
}

/// `.tsx` de `dir` (sem seguir links), como `sub/Nome`, em ordem; no máximo `MAX_WEB_NAMES`.
fn tsx_names(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if meta.is_dir() && depth < 8 {
            tsx_names(&path, &format!("{prefix}{name}/"), depth + 1, out);
        } else if meta.is_file()
            && let Some(stem) = name.strip_suffix(".tsx")
            && out.len() < MAX_WEB_NAMES
        {
            out.push(format!("{prefix}{stem}"));
        }
    }
}

fn listed(names: &[String], empty: &str) -> String {
    if names.is_empty() {
        return empty.to_owned();
    }
    let mut text = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    if names.len() >= MAX_WEB_NAMES {
        text.push_str(" e outros");
    }
    text
}

/// O bloco gerado do `web/AGENTS.md`, a partir das páginas e componentes em `web/src`.
pub(crate) fn web_block(root: &Path) -> String {
    let (mut pages, mut components) = (Vec::new(), Vec::new());
    if let Ok(web) = confined(root, "web/src") {
        tsx_names(&web.join("pages"), "", 0, &mut pages);
        tsx_names(&web.join("components"), "", 0, &mut components);
    }
    // `pages/<pasta>/layout.tsx` não é página: é o layout da pasta (ADR 0447).
    let (layouts, pages): (Vec<String>, Vec<String>) =
        pages.into_iter().partition(|p| p == "layout" || p.ends_with("/layout"));
    let layouts: Vec<String> =
        layouts.into_iter().filter_map(|l| l.strip_suffix("/layout").map(str::to_owned)).collect();
    format!(
        "{WEB_BEGIN}\n<!-- Gerado de web/src por `rors ai sync`: não edite este bloco. -->\n\
         # Frontend (`web/`)\n\n\
         - **Páginas** (`web/src/pages/`, uma por `Page::new(\"Nome\", props)`): {}\n\
         - **Layouts por pasta** (`web/src/pages/<pasta>/layout.tsx`, dentro do `AppLayout`; só visuais, o acesso \
         é decidido pela action): {}\n\
         - **Componentes** (`web/src/components/`): {}\n\
         - **Tipos gerados** (não edite): `web/src/generated/contracts.ts`, `routes.ts` e `i18n.ts`; \
         atualize com `rors contracts`.\n\
         - **Formulários e app:** `useForm` e `createBridgeApp` de `@rors/react` (`web/src/rors/`).\n{WEB_END}\n",
        listed(&pages, "nenhuma ainda"),
        listed(&layouts, "nenhum ainda"),
        listed(&components, "nenhum ainda"),
    )
}

/// `web/AGENTS.md` novo: o bloco gerado e a seção livre do time de design.
pub(crate) fn new_web_file(root: &Path) -> String {
    web_block(root) + WEB_NOTES
}

/// Todos os `AGENTS.md` com bloco gerado: o de cada fatia e, com `web/package.json`, o de `web/`.
fn targets(root: &Path, warnings: &mut Vec<String>) -> Vec<Target> {
    let mut out: Vec<Target> = slices(root, warnings)
        .into_iter()
        .map(|(name, block)| Target {
            rel: format!("src/features/{name}/AGENTS.md"),
            block,
            begin: BEGIN,
            end: END,
            notes: NOTES,
        })
        .collect();
    if root.join("web/package.json").is_file() {
        out.push(Target {
            rel: "web/AGENTS.md".to_owned(),
            block: web_block(root),
            begin: WEB_BEGIN,
            end: WEB_END,
            notes: WEB_NOTES,
        });
    }
    out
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
fn replaced(text: &str, target: &Target) -> Option<String> {
    let wanted = &target.block;
    let start = text.find(target.begin)?;
    let end_at = start + text.get(start..)?.find(target.end)?;
    let mut end = end_at + target.end.len();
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

fn state(root: &Path, target: &Target) -> State {
    let Some(text) = read_small(&root.join(&target.rel)) else { return State::Missing };
    let text = text.replace("\r\n", "\n");
    match replaced(&text, target) {
        None => State::NoMarkers,
        Some(updated) if updated == text => State::Current,
        Some(_) => State::Stale,
    }
}

/// `AGENTS.md` (de fatia ou de `web/`) ausentes, desatualizados ou sem marcadores.
pub(crate) fn drift(root: &Path) -> (Vec<String>, Vec<String>) {
    let mut warnings = Vec::new();
    let stale =
        targets(root, &mut warnings).into_iter().filter(|t| state(root, t) != State::Current).map(|t| t.rel).collect();
    (stale, warnings)
}

/// Depois de um gerador criar páginas ou componentes, atualiza o bloco gerado do
/// `web/AGENTS.md`, para o `rors verify` não terminar com `RORS-AI-010`. Só toca um arquivo
/// que já tem os marcadores; em `dry_run`, só diz se tocaria. Devolve se o arquivo muda.
///
/// # Errors
///
/// Falha de escrita ou caminho com link simbólico.
pub(crate) fn refresh_web(root: &Path, dry_run: bool) -> Result<bool> {
    if !root.join("web/package.json").is_file() {
        return Ok(false);
    }
    let target = Target {
        rel: "web/AGENTS.md".to_owned(),
        block: web_block(root),
        begin: WEB_BEGIN,
        end: WEB_END,
        notes: WEB_NOTES,
    };
    let path = confined(root, &target.rel).with_context(|| format!("gravando {}", target.rel))?;
    match state(root, &target) {
        State::Stale if !dry_run => {
            let text = read_small(&path).unwrap_or_default().replace("\r\n", "\n");
            let updated = replaced(&text, &target).unwrap_or(text);
            std::fs::write(&path, updated).with_context(|| format!("escrevendo {}", target.rel))?;
            Ok(true)
        }
        State::Stale => Ok(true),
        // Em `dry_run`, as páginas novas ainda não estão no disco: o bloco ficaria velho.
        State::Current => Ok(dry_run),
        State::Missing | State::NoMarkers => Ok(false),
    }
}

/// Cria ou atualiza o bloco gerado do `AGENTS.md` de cada fatia com `slice.toml` e de `web/`.
/// Um `AGENTS.md` sem os marcadores fica como está (`skipped`, com aviso `RORS-AI-010`).
///
/// # Errors
///
/// Falha de escrita ou caminho com link simbólico.
pub(crate) fn sync(root: &Path) -> Result<(Vec<Synced>, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut out = Vec::new();
    for target in targets(root, &mut warnings) {
        let rel = target.rel.clone();
        let path = confined(root, &rel).with_context(|| format!("gravando {rel}"))?;
        let action = match state(root, &target) {
            State::Current => "unchanged",
            State::Missing => {
                if path.exists() {
                    warnings.push(format!("[RORS-AI-010] {rel} ilegível ou grande demais; mantido"));
                    "skipped"
                } else {
                    std::fs::write(&path, target.block.clone() + target.notes)
                        .with_context(|| format!("escrevendo {rel}"))?;
                    "create"
                }
            }
            State::Stale => {
                let text = read_small(&path).unwrap_or_default().replace("\r\n", "\n");
                let updated = replaced(&text, &target).unwrap_or(text);
                std::fs::write(&path, updated).with_context(|| format!("escrevendo {rel}"))?;
                "update"
            }
            State::NoMarkers => {
                warnings.push(format!(
                    "[RORS-AI-010] {rel} não tem os marcadores `{}`/`{}`; acrescente-os onde o bloco \
                     gerado deve ficar e rode `rors ai sync` de novo",
                    target.begin, target.end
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
    fn web_agents_md_lists_pages_and_components_and_follows_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/main.rs", "");
        let (none, _) = sync(root).unwrap();
        assert!(none.is_empty(), "sem web/package.json não há web/AGENTS.md");

        write(root, "web/package.json", "{}");
        write(root, "web/src/pages/Home.tsx", "");
        write(root, "web/src/pages/accounts/SignIn.tsx", "");
        write(root, "web/src/pages/accounts/layout.tsx", "");
        let (first, _) = sync(root).unwrap();
        assert_eq!((first[0].path.as_str(), first[0].action), ("web/AGENTS.md", "create"));
        let text = std::fs::read_to_string(root.join("web/AGENTS.md")).unwrap();
        assert!(text.contains("`Home`, `accounts/SignIn`") && text.contains("nenhum ainda"), "{text}");
        assert!(!text.contains("`accounts/layout`"), "o layout da pasta não é página: {text}");
        assert!(text.contains("só visuais, o acesso é decidido pela action): `accounts`"), "{text}");
        assert!(text.contains("## Design system do time"), "{text}");

        write(root, "web/src/components/Button.tsx", "");
        assert_eq!(drift(root).0, ["web/AGENTS.md"]);
        assert_eq!(sync(root).unwrap().0[0].action, "update");
        assert!(std::fs::read_to_string(root.join("web/AGENTS.md")).unwrap().contains("`Button`"));
        assert!(drift(root).0.is_empty());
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
