//! `rors impact`: fatias, rotas e testes afetados por uma mudança (ADR 0083).
//!
//! Os arquivos vêm da linha de comando ou do Git (`--diff [ref]`: o que mudou desde `ref`, `HEAD`
//! por padrão, mais os arquivos novos ainda não rastreados). Cada arquivo cai em uma classe:
//!
//! - `src/features/<fatia>/…` ou `src/features/<fatia>.rs`: a fatia muda;
//! - `tests/<nome>.rs`: esse teste de integração muda;
//! - `web/…`: os testes de `web/` rodam;
//! - documentação (`docs/`, `*.md`, `LICENSE*`, `.github/`): sem impacto no código;
//! - o resto (`src/lib.rs`, `src/features/mod.rs`, `config/`, `db/`, `Cargo.toml`, …): afeta
//!   todas as fatias, porque o app inteiro depende dele.
//!
//! As fatias que usam uma fatia alterada (o grafo do `rors check boundaries`) também entram.
//! A análise é conservadora: na dúvida, o arquivo afeta tudo.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use syn::visit::Visit;

/// Tamanho máximo de um arquivo lido para achar rotas.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Uma rota declarada com `#[action(MÉTODO "/caminho", …)]`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct Route {
    pub method: String,
    pub path: String,
    pub file: String,
}

/// Uma fatia afetada e o motivo.
#[derive(Debug, Serialize)]
pub(crate) struct SliceImpact {
    pub name: String,
    /// `changed` (um arquivo dela mudou), `dependent` (usa uma fatia afetada) ou `global`.
    pub reason: &'static str,
    /// Fatias afetadas que ela usa, quando `reason` é `dependent`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<String>,
    pub routes: Vec<Route>,
    /// Testes de integração da fatia (`tests/<fatia>.rs`, `tests/<fatia>_*.rs`).
    pub tests: Vec<String>,
}

/// O resultado de `rors impact`.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub tool: &'static str,
    pub changed: Vec<String>,
    /// Algum arquivo afeta o app inteiro.
    pub all: bool,
    /// Arquivos que levaram a `all`.
    pub global: Vec<String>,
    pub slices: Vec<SliceImpact>,
    /// Testes de integração que mudaram ou cobrem uma fatia afetada.
    pub tests: Vec<String>,
    /// Os testes de `web/` precisam rodar.
    pub web: bool,
    /// Arquivos sem impacto no código (documentação).
    pub ignored: Vec<String>,
    /// Comandos que rodam os testes afetados.
    pub commands: Vec<String>,
}

/// De onde vêm os arquivos alterados.
#[derive(Debug)]
pub(crate) enum Source {
    Files(Vec<String>),
    /// `git diff <ref>` mais os arquivos não rastreados.
    Diff(String),
}

enum Class {
    Slice(String),
    Test(String),
    Web,
    Docs,
    Global,
}

fn classify(path: &str, slices: &BTreeSet<String>) -> Class {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["src", "features", "mod.rs"] => Class::Global,
        ["src", "features", file] if file.ends_with(".rs") => {
            let name = file.trim_end_matches(".rs");
            if slices.contains(name) { Class::Slice(name.to_owned()) } else { Class::Global }
        }
        ["src", "features", dir, _, ..] if slices.contains(*dir) => Class::Slice((*dir).to_owned()),
        ["tests", file] if file.ends_with(".rs") => Class::Test(file.trim_end_matches(".rs").to_owned()),
        ["web", ..] => Class::Web,
        ["docs", ..] | [".github", ..] => Class::Docs,
        [file] if file.ends_with(".md") || file.starts_with("LICENSE") => Class::Docs,
        _ if path.ends_with(".md") => Class::Docs,
        _ => Class::Global,
    }
}

/// Caminho relativo à raiz, com `/`, sem `.` nem `..`; `None` se sair da raiz.
fn normalize(root: &Path, cwd: &Path, raw: &str) -> Option<String> {
    let given = Path::new(raw);
    let full = if given.is_absolute() { given.to_path_buf() } else { cwd.join(given) };
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => {
                if !clean.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
    }
    let rel = clean.strip_prefix(root).ok()?;
    let text = rel.to_str()?.replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .context("não foi possível executar `git` (está no PATH?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("`git {}` falhou: {}", args.join(" "), err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

/// Os arquivos alterados, relativos à raiz do projeto.
pub(crate) fn changed_files(root: &Path, source: &Source) -> Result<Vec<String>> {
    match source {
        Source::Files(files) => {
            let cwd = std::env::current_dir()?;
            let mut out = Vec::new();
            for raw in files {
                match normalize(root, &cwd, raw) {
                    Some(path) => out.push(path),
                    None => bail!("`{raw}` está fora do projeto ({})", root.display()),
                }
            }
            Ok(out)
        }
        Source::Diff(reference) => {
            if reference.starts_with('-') || reference.is_empty() {
                bail!(
                    "referência Git inválida: `{reference}` (use um commit, branch ou tag, como `HEAD` ou `develop`)"
                );
            }
            let mut out = git(root, &["diff", "--name-only", "--relative", reference, "--"])?;
            out.extend(git(root, &["ls-files", "--others", "--exclude-standard"])?);
            Ok(out)
        }
    }
}

/// Analisa o impacto de `changed` no projeto em `root`.
pub(crate) fn analyze(root: &Path, changed: Vec<String>) -> Result<Report> {
    let graph: BTreeMap<String, BTreeSet<String>> = if root.join("src/features").is_dir() {
        crate::boundaries::check(root)?.slices.into_iter().map(|s| (s.name, s.uses.into_iter().collect())).collect()
    } else {
        BTreeMap::new()
    };
    let names: BTreeSet<String> = graph.keys().cloned().collect();

    let mut changed: Vec<String> = changed;
    changed.sort();
    changed.dedup();
    let (mut direct, mut tests, mut global, mut ignored) = (BTreeSet::new(), BTreeSet::new(), Vec::new(), Vec::new());
    let mut web = false;
    for path in &changed {
        match classify(path, &names) {
            Class::Slice(name) => {
                direct.insert(name);
            }
            Class::Test(name) => {
                tests.insert(name);
            }
            Class::Web => web = true,
            Class::Docs => ignored.push(path.clone()),
            Class::Global => global.push(path.clone()),
        }
    }
    let all = !global.is_empty();

    let mut affected: BTreeMap<String, (&'static str, Vec<String>)> = BTreeMap::new();
    if all {
        for name in &names {
            affected.insert(name.clone(), ("global", Vec::new()));
        }
    } else {
        for name in &direct {
            affected.insert(name.clone(), ("changed", Vec::new()));
        }
        // Fecho reverso: quem usa uma fatia afetada também é afetado.
        loop {
            let mut grew = false;
            for (name, uses) in &graph {
                if affected.get(name).is_some_and(|(reason, _)| *reason == "changed") {
                    continue;
                }
                let via: Vec<String> = uses.iter().filter(|u| affected.contains_key(*u)).cloned().collect();
                let known = affected.get(name).map_or(0, |(_, v)| v.len());
                if via.len() > known {
                    affected.insert(name.clone(), ("dependent", via));
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
    }

    let routes = routes(root);
    let slices: Vec<SliceImpact> = affected
        .into_iter()
        .map(|(name, (reason, via))| {
            let slice_tests = crate::testcmd::integration_tests(root, &name);
            tests.extend(slice_tests.iter().cloned());
            SliceImpact {
                routes: routes.get(&name).cloned().unwrap_or_default(),
                tests: slice_tests,
                name,
                reason,
                via,
            }
        })
        .collect();
    web = web || (all && root.join("web").is_dir());

    let mut commands = Vec::new();
    if all {
        commands.push("rors test".to_owned());
    } else {
        commands.extend(slices.iter().map(|s| format!("rors test --slice {}", s.name)));
        let covered: BTreeSet<&String> = slices.iter().flat_map(|s| &s.tests).collect();
        let loose: Vec<&String> = tests.iter().filter(|t| !covered.contains(t)).collect();
        if !loose.is_empty() {
            let args: Vec<String> = loose.iter().map(|t| format!("--test {t}")).collect();
            commands.push(format!("cargo test {}", args.join(" ")));
        }
        if web {
            commands.push("npm test (em web/)".to_owned());
        }
    }
    Ok(Report {
        tool: "impact",
        changed,
        all,
        global,
        slices,
        tests: tests.into_iter().collect(),
        web,
        ignored,
        commands,
    })
}

/// As rotas de cada fatia, de `#[action(MÉTODO "/caminho", …)]`.
pub(crate) fn routes(root: &Path) -> BTreeMap<String, Vec<Route>> {
    let features = root.join("src/features");
    let mut files = Vec::new();
    collect(&features, &mut files);
    let mut out: BTreeMap<String, Vec<Route>> = BTreeMap::new();
    for file in files {
        let Ok(rel) = file.strip_prefix(&features) else { continue };
        let Some(first) = rel.components().next().and_then(|c| c.as_os_str().to_str()) else { continue };
        let slice = first.trim_end_matches(".rs").to_owned();
        let ast = std::fs::metadata(&file)
            .ok()
            .filter(|m| m.len() <= MAX_FILE_BYTES)
            .and_then(|_| std::fs::read_to_string(&file).ok())
            .and_then(|text| syn::parse_file(&text).ok());
        let Some(ast) = ast else { continue };
        let shown = file.strip_prefix(root).unwrap_or(&file).display().to_string().replace('\\', "/");
        let mut finder = Finder { file: shown, found: Vec::new() };
        finder.visit_file(&ast);
        out.entry(slice).or_default().extend(finder.found);
    }
    for list in out.values_mut() {
        list.sort();
    }
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            collect(&path, out);
        } else if meta.is_file() && path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

struct Finder {
    file: String,
    found: Vec<Route>,
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        for attr in &node.attrs {
            if !attr.path().segments.last().is_some_and(|s| s.ident == "action") {
                continue;
            }
            let parsed = attr.parse_args_with(|input: syn::parse::ParseStream<'_>| {
                let method: syn::Ident = input.parse()?;
                let path: syn::LitStr = input.parse()?;
                let _rest: proc_macro2::TokenStream = input.parse()?;
                Ok((method.to_string(), path.value()))
            });
            if let Ok((method, path)) = parsed {
                self.found.push(Route { method, path, file: self.file.clone() });
            }
        }
        syn::visit::visit_item_fn(self, node);
    }
}

/// `rors impact [arquivos…] [--diff [ref]] [--json]`.
pub(crate) fn run(root: &Path, source: &Source, json: bool) -> Result<ExitCode> {
    let changed = changed_files(root, source)?;
    let report = analyze(root, changed)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    if report.changed.is_empty() {
        println!("nenhum arquivo alterado");
        return Ok(ExitCode::SUCCESS);
    }
    println!("{} arquivo(s) alterado(s)", report.changed.len());
    if report.all {
        println!("⚠ afeta o app inteiro: {}", report.global.join(", "));
    }
    for slice in &report.slices {
        let why = match slice.reason {
            "changed" => "alterada".to_owned(),
            "dependent" => format!("usa {}", slice.via.join(", ")),
            _ => "global".to_owned(),
        };
        println!("▸ fatia {} ({why})", slice.name);
        for route in &slice.routes {
            println!("    {} {}", route.method, route.path);
        }
    }
    if !report.tests.is_empty() {
        println!("testes de integração: {}", report.tests.join(", "));
    }
    if report.web {
        println!("testes de web/ afetados");
    }
    if !report.ignored.is_empty() {
        println!("sem impacto no código: {}", report.ignored.join(", "));
    }
    for command in &report.commands {
        println!("$ {command}");
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
        for (path, text) in files {
            let full = tmp.path().join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }
        tmp
    }

    fn shop() -> tempfile::TempDir {
        project(&[
            ("src/features/mod.rs", "pub mod catalog;\npub mod orders;\npub mod home;\n"),
            ("src/features/catalog/mod.rs", "mod actions;\npub fn price() -> i64 { 1 }\n"),
            (
                "src/features/catalog/actions.rs",
                "#[action(GET \"/produtos\", name = \"catalog.index\")]\nasync fn index() {}\n\n#[rors::action(POST \"/produtos\")]\nasync fn create() {}\n",
            ),
            (
                "src/features/orders/mod.rs",
                "#[action(POST \"/pedidos\")]\nasync fn create() -> i64 { crate::features::catalog::price() }\n",
            ),
            ("src/features/home.rs", "#[action(GET \"/\")]\nasync fn index() {}\n"),
            ("tests/catalog.rs", ""),
            ("tests/catalog_search.rs", ""),
            ("tests/orders.rs", ""),
            ("tests/security.rs", ""),
        ])
    }

    fn names(report: &Report) -> Vec<(String, &'static str)> {
        report.slices.iter().map(|s| (s.name.clone(), s.reason)).collect()
    }

    #[test]
    fn a_change_in_a_slice_reaches_the_slices_that_use_it() {
        let tmp = shop();
        let report = analyze(tmp.path(), vec!["src/features/catalog/actions.rs".into()]).unwrap();
        assert!(!report.all);
        assert_eq!(names(&report), [("catalog".into(), "changed"), ("orders".into(), "dependent")]);
        assert_eq!(report.slices[1].via, ["catalog"]);
        let catalog: Vec<String> = report.slices[0].routes.iter().map(|r| format!("{} {}", r.method, r.path)).collect();
        assert_eq!(catalog, ["GET /produtos", "POST /produtos"]);
        assert_eq!(report.tests, ["catalog", "catalog_search", "orders"]);
        assert_eq!(report.commands, ["rors test --slice catalog", "rors test --slice orders"]);
    }

    #[test]
    fn a_leaf_slice_affects_only_itself() {
        let tmp = shop();
        let report = analyze(tmp.path(), vec!["src/features/orders/mod.rs".into()]).unwrap();
        assert_eq!(names(&report), [("orders".into(), "changed")]);
        let report = analyze(tmp.path(), vec!["src/features/home.rs".into()]).unwrap();
        assert_eq!(names(&report), [("home".into(), "changed")]);
        assert_eq!(report.slices[0].routes[0].path, "/");
        assert!(report.tests.is_empty());
    }

    #[test]
    fn shared_files_affect_every_slice() {
        let tmp = shop();
        for shared in ["src/lib.rs", "src/features/mod.rs", "config/default.toml", "Cargo.toml", "db/schema.rs"] {
            let report = analyze(tmp.path(), vec![shared.into()]).unwrap();
            assert!(report.all, "{shared}");
            assert_eq!(report.slices.len(), 3, "{shared}");
            assert_eq!(report.commands, ["rors test"], "{shared}");
        }
    }

    #[test]
    fn tests_web_and_docs_are_classified_on_their_own() {
        let tmp = shop();
        let changed =
            vec!["tests/security.rs".into(), "web/src/App.tsx".into(), "docs/x.md".into(), "README.md".into()];
        let report = analyze(tmp.path(), changed).unwrap();
        assert!(!report.all);
        assert!(report.slices.is_empty());
        assert_eq!(report.tests, ["security"]);
        assert!(report.web);
        assert_eq!(report.ignored, ["README.md", "docs/x.md"]);
        assert_eq!(report.commands, ["cargo test --test security", "npm test (em web/)"]);
    }

    #[test]
    fn paths_are_normalized_and_cannot_leave_the_project() {
        let root = Path::new("/p/loja");
        assert_eq!(normalize(root, root, "./src/../src/lib.rs").as_deref(), Some("src/lib.rs"));
        assert_eq!(
            normalize(root, Path::new("/p/loja/src"), "features/home.rs").as_deref(),
            Some("src/features/home.rs")
        );
        assert_eq!(normalize(root, root, "/p/loja/tests/a.rs").as_deref(), Some("tests/a.rs"));
        assert_eq!(normalize(root, root, "../outro/src/lib.rs"), None);
        assert_eq!(normalize(root, root, "/etc/passwd"), None);
    }

    #[test]
    fn a_git_reference_cannot_be_an_option() {
        let tmp = shop();
        let err = changed_files(tmp.path(), &Source::Diff("--output=/tmp/x".into())).unwrap_err();
        assert!(err.to_string().contains("referência Git inválida"), "{err}");
    }

    #[test]
    fn the_diff_lists_changed_and_untracked_files() {
        let tmp = shop();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .current_dir(tmp.path())
                .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        std::fs::write(tmp.path().join("src/features/home.rs"), "// mudou\n").unwrap();
        std::fs::write(tmp.path().join("tests/home.rs"), "").unwrap();
        let mut files = changed_files(tmp.path(), &Source::Diff("HEAD".into())).unwrap();
        files.sort();
        assert_eq!(files, ["src/features/home.rs", "tests/home.rs"]);
    }
}
