//! As crates de `[workspace] members` do projeto (ADR 0257), lidas sem rodar o Cargo e sem
//! sair da raiz: usadas pelos checks estáticos (`rors check crypto` e `rors check security`).

use std::path::{Path, PathBuf};

use crate::security_check::read_small;

/// Máximo de crates do workspace lidas: um `members` maior fica cortado.
const MAX_MEMBERS: usize = 256;

/// As pastas das crates de `[workspace] members` do `Cargo.toml` da raiz, sem as de `exclude`
/// (ADR 0257). Aceita caminhos relativos e o glob de um nível `pasta/*`; um caminho absoluto,
/// com `..` ou com outro glob fica de fora, e nenhum link simbólico é seguido: a leitura não
/// sai da raiz do projeto.
pub(crate) fn members(root: &Path) -> Vec<PathBuf> {
    let Some(text) = read_small(&root.join("Cargo.toml")) else { return Vec::new() };
    let Ok(manifest) = text.parse::<toml::Table>() else { return Vec::new() };
    let Some(workspace) = manifest.get("workspace").and_then(toml::Value::as_table) else { return Vec::new() };
    let list = |key: &str| -> Vec<&str> {
        workspace
            .get(key)
            .and_then(toml::Value::as_array)
            .map(|items| items.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default()
    };
    let exclude: Vec<PathBuf> = list("exclude").into_iter().filter_map(|e| inside(root, e)).collect();
    let mut members = Vec::new();
    for pattern in list("members") {
        match pattern.strip_suffix("/*") {
            Some(parent) => {
                let Some(parent) = inside(root, parent) else { continue };
                let Ok(entries) = std::fs::read_dir(&parent) else { continue };
                let mut found: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                found.sort();
                members.extend(found.into_iter().filter(|p| is_package(p)));
            }
            None => members.extend(inside(root, pattern).filter(|p| is_package(p))),
        }
    }
    members.retain(|m| m != root && !exclude.contains(m));
    members.truncate(MAX_MEMBERS);
    members
}

/// `rel` dentro de `root`: relativo, sem `..` nem glob, e sem link simbólico no caminho.
fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_end_matches('/');
    if rel.is_empty() || rel.contains(['*', '?', '[', '\\']) {
        return None;
    }
    let mut path = root.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            std::path::Component::Normal(name) => {
                path.push(name);
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                    return None;
                }
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(path)
}

/// Uma pasta de verdade (não um link) com `Cargo.toml`.
fn is_package(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) && dir.join("Cargo.toml").is_file()
}
