//! As crates de `[workspace] members` do projeto (ADR 0257), lidas sem rodar o Cargo e sem
//! sair da raiz: usadas pelos checks estáticos (`rors check crypto` e `rors check security`).

use std::path::{Path, PathBuf};

use crate::security_check::read_small;

/// Máximo de crates do workspace lidas: um `members` maior fica cortado.
const MAX_MEMBERS: usize = 256;
/// Máximo de `*` num padrão de `members` (ADR 0319).
const MAX_STARS: usize = 4;
/// Máximo de pastas por nível ao expandir um padrão: um `*` sobre `target/` não varre o disco.
const MAX_SCANNED: usize = 4096;

/// As pastas das crates de `[workspace] members` do `Cargo.toml` da raiz, sem as de `exclude`
/// (ADR 0257). Aceita caminhos relativos e padrões com `*` no lugar de pastas inteiras, em
/// qualquer nível (`pasta/*`, `crates/*/*`, ADR 0319); um caminho absoluto, com `..`, com `**`
/// ou com outro glob fica de fora, e nenhum link simbólico é seguido: a leitura não sai da raiz
/// do projeto.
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
        if pattern.split('/').any(|part| part == "*") {
            members.extend(expand(root, pattern));
        } else {
            members.extend(inside(root, pattern).filter(|p| is_package(p)));
        }
    }
    members.retain(|m| m != root && !exclude.contains(m));
    members.truncate(MAX_MEMBERS);
    members
}

/// As crates de um padrão com `*` (ADR 0319): cada `*` é uma pasta de verdade (sem link
/// simbólico) do nível, em ordem alfabética; as outras partes são nomes literais. Até
/// [`MAX_STARS`] `*` e [`MAX_SCANNED`] pastas por nível; fora disso, nada.
fn expand(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let parts: Vec<&str> = pattern.trim_end_matches('/').split('/').filter(|p| *p != ".").collect();
    let literal_ok = |part: &&str| !part.is_empty() && *part != ".." && !part.contains(['*', '?', '[', '\\']);
    let stars = parts.iter().filter(|p| **p == "*").count();
    if stars > MAX_STARS || !parts.iter().filter(|p| **p != "*").all(literal_ok) {
        return Vec::new();
    }
    let mut dirs = vec![root.to_path_buf()];
    for part in parts {
        let mut next = Vec::new();
        for dir in &dirs {
            if part == "*" {
                let Ok(entries) = std::fs::read_dir(dir) else { continue };
                let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_dir(p)).collect();
                found.sort();
                next.extend(found);
            } else if is_dir(&dir.join(part)) {
                next.push(dir.join(part));
            }
        }
        if next.len() > MAX_SCANNED {
            return Vec::new();
        }
        dirs = next;
    }
    dirs.into_iter().filter(|p| is_package(p)).collect()
}

/// Uma pasta de verdade, não um link simbólico.
fn is_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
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
    is_dir(dir) && dir.join("Cargo.toml").is_file()
}
