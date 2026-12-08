//! `rors check i18n`: as traduções dos `.ftl` sem compilar (ADR 0078).
//!
//! O `t!` já recusa, na compilação, uma chave que falte em algum idioma. Este comando cobre o
//! que a compilação não vê:
//!
//! - `RORS-I18N-002`: `.ftl` com erro de sintaxe ou pasta que não é um idioma (erro);
//! - `RORS-I18N-006`: chave que existe num idioma e falta em outro, usada por `Locale::text`
//!   ou pelo `i18n.ts` do React, que caem no idioma padrão (erro);
//! - `RORS-I18N-007`: chave que não aparece entre aspas em `src/` nem em `web/src/`, nem é
//!   citada por outra mensagem (aviso: uma chave montada em tempo de execução não é vista).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use serde::Serialize;

/// Pasta dos idiomas, relativa à raiz do projeto.
const LOCALES_DIR: &str = "config/locales";
/// Limites contra árvores enormes ou arquivos gerados gigantes.
const MAX_FILES: usize = 5_000;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Pastas de código onde as chaves são procuradas, e as extensões lidas em cada uma.
const SOURCES: &[(&str, &[&str])] = &[("src", &["rs"]), ("web/src", &["ts", "tsx", "js", "jsx", "vue", "svelte"])];
/// Arquivos gerados pelo `rors contracts`: o `i18n.ts` cita todas as chaves.
const GENERATED: &str = "// GERADO por `rors contracts`";

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    /// `ok`, `warning` (só chaves sem uso) ou `error`.
    pub(crate) status: &'static str,
    pub(crate) locales: Vec<String>,
    pub(crate) keys: usize,
    pub(crate) errors: Vec<String>,
    pub(crate) missing: Vec<Missing>,
    pub(crate) unused: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Missing {
    pub(crate) key: String,
    pub(crate) missing_in: Vec<String>,
}

pub(crate) fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let report = check(root);
    let code = if report.status == "error" { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(code);
    }
    for e in &report.errors {
        println!("  ✗ [RORS-I18N-002] {e}");
    }
    for m in &report.missing {
        println!("  ✗ [RORS-I18N-006] `{}` falta em {}", m.key, m.missing_in.join(", "));
    }
    for key in &report.unused {
        println!("  ⚠ [RORS-I18N-007] `{key}` não aparece em src/ nem em web/src/");
    }
    if report.locales.is_empty() && report.errors.is_empty() {
        println!("  nenhum `.ftl` em {LOCALES_DIR}/<idioma>/");
    } else {
        println!("  {} chave(s) em {}", report.keys, report.locales.join(", "));
    }
    match report.status {
        "error" => println!("✗ traduções incompletas: acrescente as chaves que faltam em {LOCALES_DIR}/<idioma>/*.ftl"),
        "warning" => println!(
            "✔ traduções completas; remova as chaves sem uso ou ignore o aviso se a chave é montada em tempo de execução"
        ),
        _ => println!("✔ traduções completas"),
    }
    Ok(code)
}

pub(crate) fn check(root: &Path) -> Report {
    let mut errors = Vec::new();
    let sources = read_locales(&root.join(LOCALES_DIR), &mut errors);
    let files: Vec<rors_contract::FtlSource<'_>> =
        sources.iter().map(|(locale, path, source)| rors_contract::FtlSource { locale, path, source }).collect();
    let mut catalog = rors_contract::FtlCatalog::default();
    // Arquivo por arquivo, para relatar todos os que têm erro.
    for file in &files {
        match rors_contract::ftl_catalog(std::slice::from_ref(file)) {
            Ok(one) => {
                for (locale, keys) in one.keys {
                    catalog.keys.entry(locale).or_default().extend(keys);
                }
                catalog.referenced.extend(one.referenced);
            }
            Err(e) => errors.push(e),
        }
    }
    let all: BTreeSet<&String> = catalog.keys.values().flatten().collect();
    let missing: Vec<Missing> = all
        .iter()
        .filter_map(|key| {
            let missing_in: Vec<String> =
                catalog.keys.iter().filter(|(_, keys)| !keys.contains(*key)).map(|(l, _)| l.clone()).collect();
            (!missing_in.is_empty()).then(|| Missing { key: (*key).clone(), missing_in })
        })
        .collect();
    let code = read_sources(root);
    let unused: Vec<String> = all
        .iter()
        .filter(|key| !catalog.referenced.contains(**key) && !code.iter().any(|text| quoted(text, key)))
        .map(|key| (*key).clone())
        .collect();
    let status = if !errors.is_empty() || !missing.is_empty() {
        "error"
    } else if !unused.is_empty() {
        "warning"
    } else {
        "ok"
    };
    Report { status, locales: catalog.keys.keys().cloned().collect(), keys: all.len(), errors, missing, unused }
}

/// A chave entre aspas duplas, simples ou crases, como num literal de Rust ou de TypeScript.
fn quoted(text: &str, key: &str) -> bool {
    ['"', '\'', '`'].iter().any(|q| text.contains(&format!("{q}{key}{q}")))
}

/// `(pasta do idioma, caminho relativo, conteúdo)` de cada `config/locales/<idioma>/*.ftl`.
fn read_locales(dir: &Path, errors: &mut Vec<String>) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut locales: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect();
    locales.sort();
    for locale_dir in locales {
        let Some(locale) = locale_dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&locale_dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ftl"))
            .collect();
        paths.sort();
        for path in paths.into_iter().take(MAX_FILES) {
            let shown = format!("{LOCALES_DIR}/{locale}/{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("?"));
            match read_bounded(&path) {
                Some(source) => out.push((locale.clone(), shown, source)),
                None => errors.push(format!("{shown} não pôde ser lido (ou passa de 1 MiB)")),
            }
        }
    }
    out
}

/// O conteúdo dos arquivos de código, sem os gerados, pastas ocultas, `target` e `node_modules`.
fn read_sources(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for (dir, extensions) in SOURCES {
        let mut stack = vec![root.join(dir)];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
                if out.len() >= MAX_FILES {
                    return out;
                }
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if path.is_dir() {
                    if !name.starts_with('.') && name != "target" && name != "node_modules" {
                        stack.push(path);
                    }
                } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| extensions.contains(&x))
                    && let Some(text) = read_bounded(&path)
                    && !text.starts_with(GENERATED)
                {
                    out.push(text);
                }
            }
        }
    }
    out
}

fn read_bounded(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn reports_missing_translations_unused_keys_and_syntax_errors() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "config/locales/pt-BR/app.ftl", "home = Início { menu }\nmenu = Menu\nonly-pt = só\nold = velho\n");
        write(root, "config/locales/en/app.ftl", "home = Home { menu }\nmenu = Menu\nold = old\n");
        write(root, "src/features/home.rs", "t!(locale, \"home\"); locale.text(\"only-pt\", &[]);\n");
        write(root, "web/src/generated/i18n.ts", "// GERADO por `rors contracts`\nm[\"old\"] = 1;\n");
        let report = check(root);
        assert_eq!(report.status, "error");
        assert_eq!(report.locales, ["en", "pt-BR"]);
        assert_eq!(report.keys, 4);
        assert_eq!(report.missing, [Missing { key: "only-pt".into(), missing_in: vec!["en".into()] }]);
        assert_eq!(report.unused, ["old"], "o `i18n.ts` gerado não conta; `menu` é citada por `home`");

        write(root, "config/locales/en/app.ftl", "home = Home { menu }\nmenu = Menu\nold = old\nonly-pt = only\n");
        write(root, "web/src/pages/Old.tsx", "t('old')\n");
        assert_eq!(check(root).status, "ok");

        write(root, "web/src/pages/Old.tsx", "");
        assert_eq!(check(root).status, "warning", "chave sem uso é só aviso");

        write(root, "config/locales/en/broken.ftl", "x = {\n");
        let report = check(root);
        assert_eq!(report.status, "error");
        assert!(report.errors[0].contains("config/locales/en/broken.ftl"), "{:?}", report.errors);
    }

    #[test]
    fn a_project_without_locales_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let report = check(dir.path());
        assert_eq!((report.status, report.keys), ("ok", 0));
    }
}
