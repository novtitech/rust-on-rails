//! `rors check boundaries`: as regras de fronteira entre fatias (docs/02 §2.4, ADR 0055).
//!
//! Lê `src/features/**/*.rs` com `syn`, sem compilar, e resolve cada caminho de `use` e de
//! expressão (`crate::`, `super::`, `self::`, o nome do crate e os apelidos de `use`):
//!
//! - `RORS-ARCH-001`: uma fatia usa algo de outra fora da API pública (um submódulo, como
//!   `catalog::records::Product`, ou um nome fora de `public` no `slice.toml` da outra);
//! - `RORS-ARCH-002`: a fatia tem `slice.toml` e usa outra fora de `depends_on`;
//! - `RORS-ARCH-003`: `domain.rs` (ou `domain/`) usa banco, web ou I/O;
//! - `RORS-ARCH-004`: uma fatia usa `crate::infra` (adaptadores só na composição);
//! - `RORS-ARCH-005`: `slice.toml` inválido;
//! - `RORS-ARCH-006`: dependência cíclica entre fatias;
//! - `RORS-ARCH-007`: `[architecture]` inválido no `rors.toml` (ADR 0057).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use syn::visit::Visit;

/// Limites contra árvores enormes ou arquivos gerados gigantes.
const MAX_FILES: usize = 5_000;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Caminhos que um `domain` não usa: banco, web, fila, e-mail e I/O.
const DOMAIN_FORBIDDEN: &[&[&str]] = &[
    &["rors", "record"],
    &["rors", "axum"],
    &["rors", "tokio"],
    &["rors", "jobs"],
    &["rors", "mailer"],
    &["rors", "session"],
    &["rors", "testing"],
    &["rors", "prelude"],
    &["rors", "sql"],
    &["rors", "App"],
    &["rors", "Ctx"],
    &["rors", "Json"],
    &["rors", "Session"],
    &["rors", "Page"],
    &["sqlx"],
    &["axum"],
    &["tokio"],
    &["hyper"],
    &["reqwest"],
    &["std", "fs"],
    &["std", "net"],
    &["std", "process"],
    &["std", "env"],
];

/// Quando uma violação falha o `rors verify` (`architecture.enforce_boundaries`, ADR 0057).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Enforce {
    /// Chave ausente: aviso localmente, falha no CI (ADR 0055).
    InCi,
    /// `true`: falha sempre.
    Always,
    /// `false`: só aviso, inclusive no CI.
    Never,
}

/// `[architecture]` do `rors.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Architecture {
    pub(crate) enforce: Enforce,
    /// `level` do `slice.toml` criado por `rors generate slice` (1 a 5).
    pub(crate) default_slice_level: u8,
}

/// Lê `[architecture]` **só do `rors.toml`**, o arquivo revisado: afrouxar as fronteiras é
/// decisão humana, não de uma variável de ambiente nem de `config/*.toml`. Valor inválido
/// falha fechado (`enforce_boundaries` vira `true`; o nível vira 1) com aviso `RORS-ARCH-007`.
pub(crate) fn architecture(root: &Path) -> (Architecture, Vec<String>) {
    let mut out = Architecture { enforce: Enforce::InCi, default_slice_level: 1 };
    let mut warnings = Vec::new();
    let table = match std::fs::read_to_string(root.join("rors.toml")) {
        Ok(text) => match text.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                out.enforce = Enforce::Always;
                warnings
                    .push(format!("[RORS-ARCH-007] rors.toml inválido ({}); as fronteiras são exigidas", e.message()));
                return (out, warnings);
            }
        },
        Err(_) => return (out, warnings),
    };
    let Some(section) = table.get("architecture") else { return (out, warnings) };
    let Some(section) = section.as_table() else {
        out.enforce = Enforce::Always;
        warnings.push(
            "[RORS-ARCH-007] `architecture` precisa ser uma seção `[architecture]`; as fronteiras são exigidas"
                .to_owned(),
        );
        return (out, warnings);
    };
    for key in section.keys() {
        if key != "enforce_boundaries" && key != "default_slice_level" {
            warnings.push(format!(
                "[RORS-ARCH-007] chave desconhecida `architecture.{key}`; use `enforce_boundaries` ou `default_slice_level`"
            ));
        }
    }
    match section.get("enforce_boundaries").map(toml::Value::as_bool) {
        None => {}
        Some(Some(true)) => out.enforce = Enforce::Always,
        Some(Some(false)) => out.enforce = Enforce::Never,
        Some(None) => {
            out.enforce = Enforce::Always;
            warnings.push(
                "[RORS-ARCH-007] `architecture.enforce_boundaries` precisa ser true ou false; as fronteiras são exigidas"
                    .to_owned(),
            );
        }
    }
    if let Some(level) = section.get("default_slice_level") {
        match level.as_integer().and_then(|l| u8::try_from(l).ok()).filter(|l| (1..=5).contains(l)) {
            Some(l) => out.default_slice_level = l,
            None => warnings.push(format!(
                "[RORS-ARCH-007] `architecture.default_slice_level = {level}` inválido; use um nível de 1 a 5. Usando 1"
            )),
        }
    }
    (out, warnings)
}

/// `slice.toml` de uma fatia (docs/02 §2.4). Todos os campos são opcionais.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SliceToml {
    slice: SliceSection,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SliceSection {
    name: Option<String>,
    level: Option<u8>,
    depends_on: Option<Vec<String>>,
    public: Option<Vec<String>>,
}

/// Uma fatia: `src/features/<nome>.rs` ou `src/features/<nome>/mod.rs`.
#[derive(Debug, Default)]
struct Slice {
    manifest: Option<SliceSection>,
    /// Fatias que ela de fato usa.
    uses: BTreeSet<String>,
    /// Submódulos declarados no `mod.rs` (`records`, `actions`…): usá-los de fora é entrar na fatia.
    modules: BTreeSet<String>,
}

/// Nomes dos `mod x;` de um `mod.rs`.
fn submodules(mod_rs: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(mod_rs)
        .ok()
        .and_then(|text| syn::parse_file(&text).ok())
        .map(|ast| {
            ast.items
                .iter()
                .filter_map(|item| match item {
                    syn::Item::Mod(m) => Some(m.ident.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Violation {
    pub code: &'static str,
    /// Relativo à raiz do projeto.
    pub file: String,
    pub line: usize,
    pub message: String,
    pub fix: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct SliceReport {
    pub name: String,
    pub slice_toml: bool,
    /// Fatias que ela usa, pelo código.
    pub uses: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub tool: &'static str,
    pub status: &'static str,
    pub slices: Vec<SliceReport>,
    pub violations: Vec<Violation>,
    /// Arquivos que o `syn` não leu (o `cargo build` mostra o erro).
    pub skipped: Vec<String>,
}

/// Confere as fronteiras do projeto em `root`.
pub(crate) fn check(root: &Path) -> Result<Report> {
    let features = root.join("src/features");
    let crate_name = crate::generate::crate_name(root).unwrap_or_default().replace('-', "_");
    let mut slices: BTreeMap<String, Slice> = BTreeMap::new();
    let mut violations = Vec::new();
    for entry in std::fs::read_dir(&features).with_context(|| format!("{} não existe", features.display()))?.flatten()
    {
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        if meta.is_file() && path.extension().is_some_and(|e| e == "rs") && name != "mod" {
            slices.insert(name, Slice::default());
        } else if meta.is_dir() && path.join("mod.rs").is_file() {
            let manifest = read_manifest(root, &path, &name, &mut violations);
            let modules = submodules(&path.join("mod.rs"));
            slices.insert(name, Slice { manifest, uses: BTreeSet::new(), modules });
        }
    }
    check_manifests(root, &slices, &mut violations);

    let mut files = Vec::new();
    collect_rs(&features, &mut files)?;
    let mut skipped = Vec::new();
    for file in files {
        let rel = relative(root, &file);
        let Some(module) = module_path(&features, &file) else { continue };
        let Some(own) = module.get(1).cloned() else { continue };
        if !slices.contains_key(&own) {
            continue;
        }
        let parsed = std::fs::metadata(&file)
            .ok()
            .filter(|m| m.len() <= MAX_FILE_BYTES)
            .and_then(|_| std::fs::read_to_string(&file).ok())
            .and_then(|text| syn::parse_file(&text).ok());
        let Some(ast) = parsed else {
            skipped.push(rel);
            continue;
        };
        let mut visitor =
            Visitor { module: module.clone(), crate_name: &crate_name, aliases: BTreeMap::new(), found: Vec::new() };
        visitor.visit_file(&ast);
        let in_domain = module.iter().skip(2).any(|m| m == "domain");
        for (path, line) in visitor.found {
            judge(&path, line, &own, in_domain, &rel, &mut slices, &mut violations);
        }
    }
    violations.extend(cycles(&slices));
    violations.sort_by(|a, b| (&a.file, a.line, a.code).cmp(&(&b.file, b.line, b.code)));
    violations.dedup();

    let report_slices = slices
        .iter()
        .map(|(name, s)| SliceReport {
            name: name.clone(),
            slice_toml: s.manifest.is_some(),
            uses: s.uses.iter().cloned().collect(),
        })
        .collect();
    Ok(Report {
        tool: "check.boundaries",
        status: if violations.is_empty() { "passed" } else { "failed" },
        slices: report_slices,
        violations,
        skipped,
    })
}

fn relative(root: &Path, file: &Path) -> String {
    file.strip_prefix(root).unwrap_or(file).display().to_string().replace('\\', "/")
}

fn read_manifest(root: &Path, dir: &Path, name: &str, violations: &mut Vec<Violation>) -> Option<SliceSection> {
    let file = dir.join("slice.toml");
    let text = std::fs::read_to_string(&file).ok()?;
    let rel = relative(root, &file);
    match toml::from_str::<SliceToml>(&text) {
        Ok(manifest) => {
            if let Some(declared) = &manifest.slice.name
                && declared != name
            {
                violations.push(violation(
                    "RORS-ARCH-005",
                    &rel,
                    1,
                    format!("`name = \"{declared}\"`, mas a pasta é `{name}`"),
                    format!("use `name = \"{name}\"` ou remova a chave"),
                ));
            }
            if manifest.slice.level.is_some_and(|l| !(1..=5).contains(&l)) {
                violations.push(violation(
                    "RORS-ARCH-005",
                    &rel,
                    1,
                    "`level` fora de 1 a 5".to_owned(),
                    "use o nível da fatia, de 1 (CRUD) a 5 (serviço), como em docs/02".to_owned(),
                ));
            }
            Some(manifest.slice)
        }
        Err(e) => {
            violations.push(violation(
                "RORS-ARCH-005",
                &rel,
                1,
                format!("`slice.toml` inválido: {}", e.message()),
                "use `[slice]` com `name`, `level`, `depends_on` e `public` (docs/02 §2.4)".to_owned(),
            ));
            None
        }
    }
}

/// `depends_on` precisa citar fatias que existem, e não a própria.
fn check_manifests(root: &Path, slices: &BTreeMap<String, Slice>, violations: &mut Vec<Violation>) {
    for (name, slice) in slices {
        let Some(depends) = slice.manifest.as_ref().and_then(|m| m.depends_on.as_ref()) else { continue };
        let rel = relative(root, &root.join("src/features").join(name).join("slice.toml"));
        for dep in depends {
            if dep == name || !slices.contains_key(dep) {
                violations.push(violation(
                    "RORS-ARCH-005",
                    &rel,
                    1,
                    format!("`depends_on` cita `{dep}`, que não é outra fatia de src/features"),
                    "remova o nome ou corrija a grafia".to_owned(),
                ));
            }
        }
    }
}

fn violation(code: &'static str, file: &str, line: usize, message: String, fix: String) -> Violation {
    Violation { code, file: file.to_owned(), line, message, fix }
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        if out.len() >= MAX_FILES {
            anyhow::bail!("mais de {MAX_FILES} arquivos em src/features; o `check boundaries` parou");
        }
        let path = entry.path();
        // Links simbólicos podem sair do projeto ou formar ciclos: não são seguidos.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            collect_rs(&path, out)?;
        } else if meta.is_file() && path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// `src/features/orders/actions/create.rs` → `["features", "orders", "actions", "create"]`.
fn module_path(features: &Path, file: &Path) -> Option<Vec<String>> {
    let rel = file.strip_prefix(features).ok()?;
    let mut parts: Vec<String> = vec!["features".to_owned()];
    for c in rel.components() {
        parts.push(c.as_os_str().to_str()?.to_owned());
    }
    let last = parts.pop()?;
    let stem = last.strip_suffix(".rs")?;
    if stem != "mod" {
        parts.push(stem.to_owned());
    }
    Some(parts)
}

/// Resolve caminhos absolutos (a partir da raiz do crate) usados num arquivo.
struct Visitor<'a> {
    /// Módulo do arquivo.
    module: Vec<String>,
    crate_name: &'a str,
    /// Apelidos criados por `use` (`use crate::features::catalog;` → `catalog`).
    aliases: BTreeMap<String, Vec<String>>,
    found: Vec<(Vec<String>, usize)>,
}

impl Visitor<'_> {
    /// Caminho absoluto, ou `None` se for de crate externo ou de um item local desconhecido.
    fn resolve(&self, segments: &[String]) -> Option<Vec<String>> {
        let (first, rest) = segments.split_first()?;
        let mut base = match first.as_str() {
            "crate" => Vec::new(),
            name if !self.crate_name.is_empty() && name == self.crate_name => Vec::new(),
            "self" => self.module.clone(),
            "super" => {
                let mut m = self.module.clone();
                m.pop()?;
                m
            }
            alias => match self.aliases.get(alias) {
                Some(target) => target.clone(),
                // Crates externos (`rors`, `std`, `sqlx`…) contam como estão.
                None => return Some(segments.to_vec()),
            },
        };
        let mut iter = rest.iter().peekable();
        while let Some(seg) = iter.peek() {
            if *seg == "super" {
                base.pop()?;
                iter.next();
            } else {
                break;
            }
        }
        base.extend(iter.cloned());
        Some(base)
    }

    fn record(&mut self, segments: &[String], line: usize) {
        if let Some(abs) = self.resolve(segments) {
            self.found.push((abs, line));
        }
    }

    fn use_tree(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree, line: usize) {
        match tree {
            syn::UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.use_tree(prefix, &p.tree, line);
                prefix.pop();
            }
            syn::UseTree::Name(n) => {
                let name = n.ident.to_string();
                let mut full = prefix.clone();
                if name != "self" {
                    full.push(name.clone());
                }
                let alias = if name == "self" { prefix.last().cloned().unwrap_or_default() } else { name };
                self.found_use(&full, alias, line);
            }
            syn::UseTree::Rename(r) => {
                let mut full = prefix.clone();
                full.push(r.ident.to_string());
                self.found_use(&full, r.rename.to_string(), line);
            }
            syn::UseTree::Glob(_) => self.record(&prefix.clone(), line),
            syn::UseTree::Group(g) => {
                for item in &g.items {
                    self.use_tree(prefix, item, line);
                }
            }
        }
    }

    fn found_use(&mut self, full: &[String], alias: String, line: usize) {
        if let Some(abs) = self.resolve(full) {
            self.found.push((abs.clone(), line));
            if alias != "_" {
                self.aliases.insert(alias, abs);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Visitor<'_> {
    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        let line = node.use_token.span.start().line;
        let mut prefix = Vec::new();
        if node.leading_colon.is_some() {
            // `use ::x` é sempre um crate externo.
            prefix.push(String::new());
        }
        self.use_tree(&mut prefix, &node.tree, line);
    }

    fn visit_path(&mut self, node: &'ast syn::Path) {
        if node.leading_colon.is_none() && node.segments.len() > 1 {
            let segments: Vec<String> = node.segments.iter().map(|s| s.ident.to_string()).collect();
            let line = node.segments.first().map_or(0, |s| s.ident.span().start().line);
            self.record(&segments, line);
        }
        syn::visit::visit_path(self, node);
    }
}

/// Aplica as regras a um caminho absoluto usado pela fatia `own`.
fn judge(
    path: &[String],
    line: usize,
    own: &str,
    in_domain: bool,
    file: &str,
    slices: &mut BTreeMap<String, Slice>,
    violations: &mut Vec<Violation>,
) {
    let text = path.join("::");
    if path.first().is_some_and(|s| s == "infra") {
        violations.push(violation(
            "RORS-ARCH-004",
            file,
            line,
            format!("a fatia `{own}` usa `crate::{text}`: adaptadores só são ligados na composição"),
            "declare uma porta (trait) na fatia, use-a por `ctx.get::<dyn Porta>()` e registre o adaptador em `src/lib.rs` com `.provide::<dyn Porta>(..)`".to_owned(),
        ));
    }
    if in_domain
        && DOMAIN_FORBIDDEN.iter().any(|p| path.starts_with(&p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()))
    {
        violations.push(violation(
            "RORS-ARCH-003",
            file,
            line,
            format!("o domínio da fatia `{own}` usa `{text}` (banco, web ou I/O)"),
            "deixe o domínio puro: receba os dados como argumentos e devolva o resultado; o I/O fica na action ou num adaptador".to_owned(),
        ));
    }
    let (Some(first), Some(other)) = (path.first(), path.get(1)) else { return };
    if first != "features" || other == own || !slices.contains_key(other) {
        return;
    }
    if let Some(slice) = slices.get_mut(own) {
        slice.uses.insert(other.clone());
    }
    let own_manifest = slices.get(own).and_then(|s| s.manifest.as_ref());
    if let Some(depends) = own_manifest.and_then(|m| m.depends_on.as_ref())
        && !depends.contains(other)
    {
        violations.push(violation(
            "RORS-ARCH-002",
            file,
            line,
            format!("a fatia `{own}` usa `{other}`, que não está em `depends_on` do slice.toml"),
            format!("acrescente `\"{other}\"` a `depends_on` em src/features/{own}/slice.toml, ou reaja a um evento de `{other}`"),
        ));
    }
    let is_module = |item: &String| slices.get(other).is_some_and(|s| s.modules.contains(item));
    match path.get(2..) {
        // `features::catalog::records::Product`: um caminho para dentro de um submódulo da fatia.
        // `features::catalog::Product::find` é um item associado de um tipo reexportado, que é
        // API pública: vale a regra do próprio tipo, abaixo.
        Some([item, _, ..]) if is_module(item) => violations.push(violation(
            "RORS-ARCH-001",
            file,
            line,
            format!("a fatia `{own}` usa `crate::{text}`, que não é API pública de `{other}`"),
            format!("reexporte o item em src/features/{other}/mod.rs (`pub use …;`) e use `crate::features::{other}::<Item>`"),
        )),
        Some([item]) if is_module(item) => violations.push(violation(
            "RORS-ARCH-001",
            file,
            line,
            format!("a fatia `{own}` usa o módulo `crate::{text}`, que não é API pública de `{other}`"),
            format!("reexporte o que precisa em src/features/{other}/mod.rs (`pub use …;`) e use `crate::features::{other}::<Item>`"),
        )),
        Some([item, ..]) => {
            let public = slices.get(other).and_then(|s| s.manifest.as_ref()).and_then(|m| m.public.as_ref());
            if let Some(public) = public
                && !public.contains(item)
            {
                violations.push(violation(
                    "RORS-ARCH-001",
                    file,
                    line,
                    format!("a fatia `{own}` usa `{other}::{item}`, que não está em `public` do slice.toml de `{other}`"),
                    format!("acrescente `\"{item}\"` a `public` em src/features/{other}/slice.toml (decisão de quem mantém `{other}`)"),
                ));
            }
        }
        _ => {}
    }
}

/// Ciclos no grafo de uso entre fatias.
fn cycles(slices: &BTreeMap<String, Slice>) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut reported = BTreeSet::new();
    for start in slices.keys() {
        let mut stack = vec![(start.clone(), vec![start.clone()])];
        let mut seen = BTreeSet::new();
        while let Some((node, trail)) = stack.pop() {
            let Some(slice) = slices.get(&node) else { continue };
            for next in &slice.uses {
                if next == start {
                    let mut cycle = trail.clone();
                    let mut key = cycle.clone();
                    key.sort();
                    if reported.insert(key) {
                        cycle.push(start.clone());
                        out.push(violation(
                            "RORS-ARCH-006",
                            &format!("src/features/{start}"),
                            0,
                            format!("dependência cíclica entre fatias: {}", cycle.join(" → ")),
                            "uma das fatias deve reagir a um evento da outra em vez de chamá-la, ou o código comum vai para `shared/`".to_owned(),
                        ));
                    }
                } else if seen.insert(next.clone()) {
                    let mut t = trail.clone();
                    t.push(next.clone());
                    stack.push((next.clone(), t));
                }
            }
        }
    }
    out
}

/// `rors check boundaries [--json]`.
pub(crate) fn run(root: &Path, json: bool) -> Result<std::process::ExitCode> {
    let report = check(root)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for s in &report.skipped {
            eprintln!("⚠ {s}: não foi lido (erro de sintaxe?); rode `cargo build`");
        }
        if report.violations.is_empty() {
            println!("✔ fronteiras entre {} fatia(s) respeitadas", report.slices.len());
        }
        for v in &report.violations {
            let at = if v.line > 0 { format!("{}:{}", v.file, v.line) } else { v.file.clone() };
            println!("✗ [{}] {at}: {}\n    como corrigir: {}", v.code, v.message, v.fix);
        }
    }
    Ok(if report.violations.is_empty() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE })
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

    fn codes(tmp: &tempfile::TempDir) -> Vec<String> {
        check(tmp.path()).unwrap().violations.iter().map(|v| format!("{} {}:{}", v.code, v.file, v.line)).collect()
    }

    const CATALOG: (&str, &str) =
        ("src/features/catalog/mod.rs", "mod records;\npub use records::Product;\npub fn price() -> i64 { 1 }\n");

    #[test]
    fn the_public_api_of_another_slice_is_allowed() {
        let tmp = project(&[
            CATALOG,
            ("src/features/catalog/records.rs", "pub struct Product;\n"),
            ("src/features/orders/mod.rs", "mod actions;\n"),
            (
                "src/features/orders/actions.rs",
                "use crate::features::catalog::Product;\nuse loja::features::catalog;\nfn f() -> i64 { let _p: Option<Product> = None; catalog::price() }\n",
            ),
            ("src/features/home.rs", "use super::catalog::Product;\n"),
        ]);
        assert_eq!(codes(&tmp), Vec::<String>::new());
        let report = check(tmp.path()).unwrap();
        let orders = report.slices.iter().find(|s| s.name == "orders").unwrap();
        assert_eq!(orders.uses, ["catalog"]);
    }

    /// `Product::find` é um item associado de um tipo reexportado, não um caminho para dentro da
    /// fatia: o RoRs-Bench (ADR 0061) achou o falso positivo num `Category::find` gerado.
    #[test]
    fn associated_items_of_a_reexported_type_are_public_api() {
        let tmp = project(&[
            CATALOG,
            ("src/features/catalog/records.rs", "pub struct Product;\nimpl Product { pub fn find() {} }\n"),
            ("src/features/orders/mod.rs", "mod actions;\n"),
            (
                "src/features/orders/actions.rs",
                "use crate::features::catalog::Product;\nfn f() {\n    Product::find();\n    crate::features::catalog::Product::find();\n    let _ = crate::features::catalog::records::Product::find;\n}\n",
            ),
        ]);
        assert_eq!(codes(&tmp), ["RORS-ARCH-001 src/features/orders/actions.rs:5"]);
    }

    #[test]
    fn reaching_into_another_slice_is_arch_001_even_through_an_alias() {
        let tmp = project(&[
            CATALOG,
            ("src/features/catalog/records.rs", "pub struct Product;\n"),
            ("src/features/orders/mod.rs", "mod actions;\n"),
            (
                "src/features/orders/actions.rs",
                "use crate::features::catalog::records::Product;\nuse crate::features::catalog;\n\nfn f() { let _ = catalog::records::Product; }\n",
            ),
            ("src/features/home.rs", "use super::super::features::catalog::records;\n"),
        ]);
        assert_eq!(
            codes(&tmp),
            [
                "RORS-ARCH-001 src/features/home.rs:1",
                "RORS-ARCH-001 src/features/orders/actions.rs:1",
                "RORS-ARCH-001 src/features/orders/actions.rs:4"
            ]
        );
    }

    #[test]
    fn slice_toml_limits_dependencies_and_public_names() {
        let tmp = project(&[
            CATALOG,
            ("src/features/catalog/slice.toml", "[slice]\nname = \"catalog\"\nlevel = 2\npublic = [\"Product\"]\n"),
            ("src/features/catalog/records.rs", "pub struct Product;\n"),
            ("src/features/accounts/mod.rs", "pub struct User;\n"),
            ("src/features/orders/mod.rs", "mod actions;\n"),
            ("src/features/orders/slice.toml", "[slice]\ndepends_on = [\"catalog\"]\n"),
            (
                "src/features/orders/actions.rs",
                "use crate::features::catalog::{Product, price};\nuse crate::features::accounts::User;\n",
            ),
        ]);
        assert_eq!(
            codes(&tmp),
            ["RORS-ARCH-001 src/features/orders/actions.rs:1", "RORS-ARCH-002 src/features/orders/actions.rs:2"]
        );
    }

    #[test]
    fn invalid_slice_toml_is_arch_005() {
        let tmp = project(&[
            ("src/features/a/mod.rs", ""),
            ("src/features/a/slice.toml", "[slice]\nname = \"b\"\ndepends_on = [\"nada\", \"a\"]\n"),
            ("src/features/c/mod.rs", ""),
            ("src/features/c/slice.toml", "[slice]\nlevell = 2\n"),
        ]);
        let report = check(tmp.path()).unwrap();
        assert_eq!(
            report.violations.iter().filter(|v| v.code == "RORS-ARCH-005").count(),
            4,
            "{:?}",
            report.violations
        );
    }

    #[test]
    fn domain_stays_pure_and_infra_is_only_for_composition() {
        let tmp = project(&[
            ("src/features/catalog/mod.rs", "pub mod domain;\nmod actions;\n"),
            (
                "src/features/catalog/domain.rs",
                "use rors::{Result, Validation};\nuse rors::record::Db;\nfn f() { let _ = std::fs::read(\"x\"); }\n",
            ),
            ("src/features/catalog/actions.rs", "use crate::infra::InMemory;\nuse rors::record::Db;\n"),
        ]);
        assert_eq!(
            codes(&tmp),
            [
                "RORS-ARCH-004 src/features/catalog/actions.rs:1",
                "RORS-ARCH-003 src/features/catalog/domain.rs:2",
                "RORS-ARCH-003 src/features/catalog/domain.rs:3"
            ]
        );
    }

    #[test]
    fn cycles_between_slices_are_arch_006() {
        let tmp = project(&[
            ("src/features/a/mod.rs", "pub struct A;\nuse crate::features::b::B;\n"),
            ("src/features/b/mod.rs", "pub struct B;\nuse crate::features::a::A;\n"),
        ]);
        let report = check(tmp.path()).unwrap();
        let cycles: Vec<_> = report.violations.iter().filter(|v| v.code == "RORS-ARCH-006").collect();
        assert_eq!(cycles.len(), 1, "um ciclo, relatado uma vez: {cycles:?}");
        assert!(cycles[0].message.contains("a → b → a"), "{}", cycles[0].message);
    }

    #[test]
    fn unreadable_files_are_skipped_not_fatal() {
        let tmp = project(&[("src/features/a/mod.rs", "fn (")]);
        let report = check(tmp.path()).unwrap();
        assert_eq!(report.skipped, ["src/features/a/mod.rs"]);
        assert_eq!(report.status, "passed");
    }

    #[test]
    fn architecture_is_read_from_rors_toml_and_fails_closed_when_invalid() {
        let tmp = tempfile::tempdir().unwrap();
        let read = |text: &str| {
            std::fs::write(tmp.path().join("rors.toml"), text).unwrap();
            architecture(tmp.path())
        };
        let (arch, warnings) = architecture(tmp.path());
        assert_eq!((arch.enforce, arch.default_slice_level), (Enforce::InCi, 1), "sem rors.toml");
        assert!(warnings.is_empty());

        let (arch, warnings) = read("[architecture]\nenforce_boundaries = false\ndefault_slice_level = 3\n");
        assert_eq!((arch.enforce, arch.default_slice_level), (Enforce::Never, 3));
        assert!(warnings.is_empty());

        let (arch, warnings) = read("[architecture]\nenforce_boundaries = 1\ndefault_slice_level = 9\nstrict = true\n");
        assert_eq!((arch.enforce, arch.default_slice_level), (Enforce::Always, 1));
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.starts_with("[RORS-ARCH-007]")));

        let (arch, warnings) = read("architecture = 1\n");
        assert_eq!(arch.enforce, Enforce::Always);
        assert_eq!(warnings.len(), 1);
        let (arch, warnings) = read("[architecture\n");
        assert_eq!(arch.enforce, Enforce::Always, "rors.toml ilegível exige as fronteiras");
        assert_eq!(warnings.len(), 1);
    }
}
