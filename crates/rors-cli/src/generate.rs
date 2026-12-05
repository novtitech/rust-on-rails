//! Geradores: funções puras sobre o sistema de arquivos, testáveis sem cargo.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use heck::{ToKebabCase, ToSnakeCase, ToTitleCase};

use crate::templates as t;

pub const PRESETS: &[&str] = &["fullstack", "api", "minimal"];
pub const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

const RESERVED_NAMES: &[&str] =
    &["rors", "test", "tests", "self", "super", "crate", "core", "std", "alloc", "main", "build"];

/// Arquivo criado ou alterado por um gerador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub action: &'static str,
    pub path: PathBuf,
}

fn validate_ident(kind: &str, name: &str) -> Result<()> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !ok {
        bail!("{kind} inválido `{name}`: use snake_case começando com letra (sugestão: `{}`)", name.to_snake_case());
    }
    if RESERVED_NAMES.contains(&name) {
        bail!("{kind} `{name}` é reservado; escolha outro nome");
    }
    Ok(())
}

fn write_new(root: &Path, rel: &str, content: &str, changes: &mut Vec<Change>) -> Result<()> {
    let path = root.join(rel);
    if path.exists() {
        bail!("{} já existe; nada foi sobrescrito", path.display());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
    }
    fs::write(&path, content).with_context(|| format!("escrevendo {}", path.display()))?;
    changes.push(Change { action: "create", path: PathBuf::from(rel) });
    Ok(())
}

/// Dependência do `rors` no projeto gerado: caminho local (desenvolvimento do framework) ou
/// versão publicada.
pub fn rors_dependency(rors_path: Option<&Path>) -> String {
    match rors_path {
        Some(path) => format!("rors = {{ path = \"{}\" }}", path.display().to_string().replace('\\', "/")),
        None => format!("rors = \"{}\"", env!("CARGO_PKG_VERSION")),
    }
}

#[derive(Debug, Clone)]
pub struct NewProject<'a> {
    pub name: &'a str,
    pub preset: &'a str,
    pub rors_dep: String,
}

/// `rors new`: cria a estrutura completa em `dir` (que não pode existir ou deve estar vazio).
pub fn new_project(dir: &Path, opts: &NewProject<'_>) -> Result<Vec<Change>> {
    let crate_name = opts.name.to_snake_case();
    validate_ident("nome de projeto", &crate_name)?;
    if !PRESETS.contains(&opts.preset) && !opts.preset.starts_with('@') {
        bail!(
            "preset desconhecido `{}`; use um de: {} (ou um preset de organização `@org/nome`)",
            opts.preset,
            PRESETS.join(", ")
        );
    }
    if dir.exists() && fs::read_dir(dir)?.next().is_some() {
        bail!("o diretório {} já existe e não está vazio", dir.display());
    }

    let version = {
        let mut parts = env!("CARGO_PKG_VERSION").split('.');
        format!("{}.{}", parts.next().unwrap_or("0"), parts.next().unwrap_or("1"))
    };
    let title = crate_name.to_title_case();
    let render = |s: &str| {
        s.replace("__RORS_DEP__", &opts.rors_dep)
            .replace("__NAME__", &crate_name)
            .replace("__TITLE__", &title)
            .replace("__PRESET__", opts.preset)
            .replace("__VERSION__", &version)
    };

    let files: &[(&str, &str)] = &[
        ("Cargo.toml", t::CARGO_TOML),
        ("rors.toml", t::RORS_TOML),
        ("config/default.toml", t::CONFIG_DEFAULT),
        ("config/development.toml", t::CONFIG_DEVELOPMENT),
        ("config/test.toml", t::CONFIG_TEST),
        ("config/production.toml", t::CONFIG_PRODUCTION),
        ("src/main.rs", t::MAIN_RS),
        ("src/lib.rs", t::LIB_RS),
        ("src/features/mod.rs", t::FEATURES_MOD_RS),
        ("src/features/home/mod.rs", &t::SLICE_MOD_RS.replace("__SLICE__", "home")),
        ("src/features/home/actions.rs", t::HOME_ACTIONS_RS),
        ("tests/smoke.rs", t::SMOKE_TEST_RS),
        ("AGENTS.md", t::AGENTS_MD),
        ("CLAUDE.md", t::CLAUDE_MD),
        ("README.md", t::README_MD),
        (".gitignore", t::GITIGNORE),
    ];

    let mut changes = Vec::new();
    for (rel, template) in files {
        write_new(dir, rel, &render(template), &mut changes)?;
    }
    Ok(changes)
}

/// Lê o nome do crate do `Cargo.toml` do projeto.
pub fn crate_name(root: &Path) -> Result<String> {
    let manifest = fs::read_to_string(root.join("Cargo.toml")).context("lendo Cargo.toml")?;
    manifest
        .lines()
        .skip_while(|l| l.trim() != "[package]")
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("name")
                .map(str::trim_start)
                .and_then(|r| r.strip_prefix('='))
                .map(|r| r.trim().trim_matches('"').replace('-', "_"))
        })
        .context("Cargo.toml sem [package] name")
}

/// `rors generate slice <nome>`.
pub fn slice(root: &Path, name: &str) -> Result<Vec<Change>> {
    validate_ident("nome de fatia", name)?;
    let features_mod = root.join("src/features/mod.rs");
    if !features_mod.exists() {
        bail!("src/features/mod.rs não encontrado: execute dentro de um projeto RoRs");
    }
    let krate = crate_name(root)?;
    let mut changes = Vec::new();
    write_new(root, &format!("src/features/{name}/mod.rs"), &t::SLICE_MOD_RS.replace("__SLICE__", name), &mut changes)?;
    write_new(
        root,
        &format!("src/features/{name}/actions.rs"),
        &t::SLICE_ACTIONS_RS.replace("__SLICE_PATH__", &name.to_kebab_case()).replace("__SLICE__", name),
        &mut changes,
    )?;
    write_new(
        root,
        &format!("tests/{name}.rs"),
        &t::SLICE_TEST_RS
            .replace("__SLICE_PATH__", &name.to_kebab_case())
            .replace("__SLICE__", name)
            .replace("__NAME__", &krate),
        &mut changes,
    )?;

    let current = fs::read_to_string(&features_mod)?;
    let line = format!("pub mod {name};");
    if !current.lines().any(|l| l.trim() == line) {
        let mut updated = current.trim_end().to_owned();
        updated.push('\n');
        updated.push_str(&line);
        updated.push('\n');
        fs::write(&features_mod, updated)?;
        changes.push(Change { action: "update", path: PathBuf::from("src/features/mod.rs") });
    }
    Ok(changes)
}

#[derive(Debug, Clone)]
pub struct NewAction<'a> {
    pub slice: &'a str,
    pub function: &'a str,
    pub method: &'a str,
    pub path: Option<&'a str>,
    pub route_name: Option<&'a str>,
}

/// `rors generate action <fatia> <função>`.
pub fn action(root: &Path, opts: &NewAction<'_>) -> Result<Vec<Change>> {
    validate_ident("nome de fatia", opts.slice)?;
    validate_ident("nome de função", opts.function)?;
    let method = opts.method.to_ascii_uppercase();
    if !METHODS.contains(&method.as_str()) {
        bail!("método HTTP desconhecido `{}`; use um de: {}", opts.method, METHODS.join(", "));
    }
    let path = opts
        .path
        .map(str::to_owned)
        .unwrap_or_else(|| format!("/{}/{}", opts.slice.to_kebab_case(), opts.function.to_kebab_case()));
    if !path.starts_with('/') {
        bail!("o path deve começar com `/` (recebido: `{path}`)");
    }
    if path.split('/').any(|s| s.starts_with(':')) {
        bail!("use `{{param}}` em vez de `:param` no path");
    }
    let route_name = opts.route_name.map(str::to_owned).unwrap_or_else(|| format!("{}.{}", opts.slice, opts.function));

    let slice_dir = root.join("src/features").join(opts.slice);
    if !slice_dir.exists() {
        bail!("a fatia `{}` não existe; crie com `rors generate slice {}`", opts.slice, opts.slice);
    }
    let actions = slice_dir.join("actions.rs");
    let mut content = if actions.exists() { fs::read_to_string(&actions)? } else { String::new() };
    if content.contains(&format!("fn {}(", opts.function)) {
        bail!("a função `{}` já existe em {}", opts.function, actions.display());
    }
    if content.contains(&format!("name = \"{route_name}\"")) {
        bail!("o nome de rota `{route_name}` já existe nesta fatia");
    }
    if !content.contains("use rors::prelude::*;") {
        content = format!("use rors::prelude::*;\n{content}");
    }
    content.push_str(
        &t::ACTION_STUB
            .replace("__METHOD__", &method)
            .replace("__PATH__", &path)
            .replace("__ROUTE_NAME__", &route_name)
            .replace("__FN__", opts.function),
    );
    fs::write(&actions, content)?;

    let mut changes =
        vec![Change { action: "update", path: PathBuf::from(format!("src/features/{}/actions.rs", opts.slice)) }];
    let slice_mod = slice_dir.join("mod.rs");
    let mod_content = fs::read_to_string(&slice_mod).unwrap_or_default();
    if !mod_content.lines().any(|l| l.trim() == "mod actions;" || l.trim() == "pub mod actions;") {
        fs::write(&slice_mod, format!("{}\nmod actions;\n", mod_content.trim_end()))?;
        changes.push(Change { action: "update", path: PathBuf::from(format!("src/features/{}/mod.rs", opts.slice)) });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_in(dir: &Path) -> Vec<Change> {
        new_project(
            dir,
            &NewProject {
                name: "loja",
                preset: "fullstack",
                rors_dep: rors_dependency(Some(Path::new("C:\\x\\rors"))),
            },
        )
        .unwrap()
    }

    #[test]
    fn new_project_creates_expected_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        let changes = new_in(&dir);
        assert_eq!(changes.len(), 16);
        let cargo = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("name = \"loja\""));
        assert!(cargo.contains("rors = { path = \"C:/x/rors\" }"));
        assert!(fs::read_to_string(dir.join("src/main.rs")).unwrap().contains("loja::app()"));
        assert!(fs::read_to_string(dir.join("rors.toml")).unwrap().contains("preset = \"fullstack\""));
        assert_eq!(crate_name(&dir).unwrap(), "loja");
        for change in &changes {
            let content = fs::read_to_string(dir.join(&change.path)).unwrap();
            for marker in ["__NAME__", "__TITLE__", "__PRESET__", "__VERSION__", "__RORS_DEP__", "__SLICE__"] {
                assert!(!content.contains(marker), "{marker} não substituído em {}", change.path.display());
            }
        }
    }

    #[test]
    fn new_project_refuses_bad_input() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = |name, preset| NewProject { name, preset, rors_dep: rors_dependency(None) };
        assert!(new_project(&tmp.path().join("a"), &opts("9x", "api")).is_err());
        assert!(new_project(&tmp.path().join("b"), &opts("loja", "inexistente")).is_err());
        assert!(new_project(&tmp.path().join("c"), &opts("test", "api")).is_err());
        // diretório não vazio
        fs::write(tmp.path().join("arquivo"), "x").unwrap();
        assert!(new_project(tmp.path(), &opts("loja", "api")).is_err());
    }

    #[test]
    fn names_are_normalized_to_snake_case() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("minha-loja");
        new_project(&dir, &NewProject { name: "Minha-Loja", preset: "api", rors_dep: rors_dependency(None) }).unwrap();
        assert_eq!(crate_name(&dir).unwrap(), "minha_loja");
    }

    #[test]
    fn slice_and_action_generators() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        new_in(&dir);

        let changes = slice(&dir, "orders").unwrap();
        assert_eq!(changes.len(), 4);
        let features = fs::read_to_string(dir.join("src/features/mod.rs")).unwrap();
        assert!(features.contains("pub mod home;") && features.contains("pub mod orders;"));
        let test = fs::read_to_string(dir.join("tests/orders.rs")).unwrap();
        assert!(test.contains("fn orders_index_responds") && test.contains("loja::app()"));
        assert!(slice(&dir, "orders").is_err(), "não sobrescreve");

        action(
            &dir,
            &NewAction {
                slice: "orders",
                function: "cancel_order",
                method: "post",
                path: Some("/orders/{id}/cancel"),
                route_name: None,
            },
        )
        .unwrap();
        let actions = fs::read_to_string(dir.join("src/features/orders/actions.rs")).unwrap();
        assert!(actions.contains("#[action(POST \"/orders/{id}/cancel\", name = \"orders.cancel_order\")]"));
        assert!(actions.contains("pub async fn cancel_order(ctx: Ctx)"));

        let dup = NewAction { slice: "orders", function: "cancel_order", method: "GET", path: None, route_name: None };
        assert!(action(&dir, &dup).is_err());
        let bad = NewAction { slice: "nope", function: "x", method: "GET", path: None, route_name: None };
        assert!(action(&dir, &bad).unwrap_err().to_string().contains("rors generate slice nope"));
        let old_syntax =
            NewAction { slice: "orders", function: "y", method: "GET", path: Some("/o/:id"), route_name: None };
        assert!(action(&dir, &old_syntax).is_err());
    }

    #[test]
    fn default_action_path_is_kebab_case() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        new_in(&dir);
        slice(&dir, "store_admin").unwrap();
        action(
            &dir,
            &NewAction { slice: "store_admin", function: "list_items", method: "GET", path: None, route_name: None },
        )
        .unwrap();
        let actions = fs::read_to_string(dir.join("src/features/store_admin/actions.rs")).unwrap();
        assert!(actions.contains("\"/store-admin/list-items\""), "{actions}");
    }
}
