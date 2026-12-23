//! Geradores: funções puras sobre o sistema de arquivos, testáveis sem cargo.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use heck::{ToKebabCase, ToSnakeCase, ToTitleCase};

use crate::templates as t;

pub const PRESETS: &[&str] = &["fullstack", "api", "minimal", "microservice"];
pub const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

const RESERVED_NAMES: &[&str] =
    &["rors", "test", "tests", "self", "super", "crate", "core", "std", "alloc", "main", "build"];

/// Arquivo criado ou alterado por um gerador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub action: &'static str,
    pub path: PathBuf,
}

pub(crate) fn validate_ident(kind: &str, name: &str) -> Result<()> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !ok {
        bail!("{kind} inválido `{name}`: use snake_case começando com letra (sugestão: `{}`)", name.to_snake_case());
    }
    if RESERVED_NAMES.contains(&name) || crate::data::is_keyword(name) {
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

/// Banco do projeto gerado (ADR 0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Database {
    Sqlite,
    /// PostgreSQL em desenvolvimento; os testes seguem no SQLite em memória.
    Postgres,
    None,
}

impl Database {
    pub const NAMES: &'static [&'static str] = &["sqlite", "postgres", "none"];

    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "sqlite" => Ok(Self::Sqlite),
            "postgres" => Ok(Self::Postgres),
            "none" => Ok(Self::None),
            other => bail!("banco desconhecido `{other}`; use um de: {}", Self::NAMES.join(", ")),
        }
    }

    fn features(self) -> &'static str {
        match self {
            Self::Sqlite => "[\"sqlite\"]",
            Self::Postgres => "[\"postgres\"]",
            Self::None => "",
        }
    }
}

/// Dependência do `rors` no projeto gerado: caminho local (desenvolvimento do framework) ou
/// versão publicada, com as features do banco.
pub fn rors_dependency(rors_path: Option<&Path>, database: Database) -> String {
    let source = match rors_path {
        Some(path) => format!("path = \"{}\"", path.display().to_string().replace('\\', "/")),
        None => format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
    };
    match database {
        Database::None if rors_path.is_none() => format!("rors = \"{}\"", env!("CARGO_PKG_VERSION")),
        Database::None => format!("rors = {{ {source} }}"),
        db => format!("rors = {{ {source}, features = {} }}", db.features()),
    }
}

/// Dependência só de teste: com `--db postgres`, os testes usam SQLite em memória e o driver
/// SQLite fica fora do binário de produção (o resolver 2 só une as features no build de teste).
pub fn rors_dev_dependency(rors_path: Option<&Path>, database: Database) -> String {
    if database != Database::Postgres {
        return String::new();
    }
    let source = match rors_path {
        Some(path) => format!("path = \"{}\"", path.display().to_string().replace('\\', "/")),
        None => format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
    };
    format!("rors = {{ {source}, features = [\"sqlite\"] }}\n")
}

#[derive(Debug, Clone)]
pub struct NewProject<'a> {
    pub name: &'a str,
    pub preset: &'a str,
    pub rors_dep: String,
    /// Linha de `[dev-dependencies]` (vazia fora do `--db postgres`).
    pub rors_dev_dep: String,
    pub database: Database,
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
    // O microservice nasce com a fila de jobs, que mora no banco (ADR 0446).
    if opts.preset == "microservice" && opts.database == Database::None {
        bail!("o preset `microservice` usa a fila de jobs, que fica no banco: use `--db sqlite` ou `--db postgres`");
    }
    if dir.exists() && fs::read_dir(dir)?.next().is_some() {
        bail!("o diretório {} já existe e não está vazio", dir.display());
    }

    let version = {
        let mut parts = env!("CARGO_PKG_VERSION").split('.');
        format!("{}.{}", parts.next().unwrap_or("0"), parts.next().unwrap_or("1"))
    };
    let title = crate_name.to_title_case();
    // Só o preset `fullstack` traz o frontend em `web/` (ADR 0017).
    let web = opts.preset == "fullstack";
    let (frontend_section, frontend_lines) =
        if web { (t::AGENTS_FRONTEND, t::README_FRONTEND_LINES) } else { ("", "") };
    let (db_commands, db_readme) = match opts.database {
        Database::None => ("", ""),
        _ => (t::AGENTS_DB_ROWS, t::README_DB_LINES),
    };
    let render = |s: &str| {
        s.replace("__DB_ROWS__\n", db_commands)
            .replace("__DB_LINES__\n", db_readme)
            .replace("__FRONTEND__\n", frontend_section)
            .replace("__FRONTEND_LINES__\n", frontend_lines)
            .replace("__RORS_DEV_DEP__\n", &opts.rors_dev_dep)
            .replace("__RORS_DEP__", &opts.rors_dep)
            .replace("__NAME__", &crate_name)
            .replace("__TITLE__", &title)
            .replace("__PRESET__", opts.preset)
            .replace("__VERSION__", &version)
            .replace("__SHARED_MOD__", if web { t::LIB_SHARED_MOD } else { "" })
            .replace("__SHARED_PROPS__", if web { t::LIB_SHARED_PROPS } else { "" })
    };

    let (mut development, mut test, lib, mut gitignore) = match opts.database {
        Database::Sqlite => (
            format!("{}{}", t::CONFIG_DEVELOPMENT, t::DEVELOPMENT_SQLITE),
            format!("{}{}", t::CONFIG_TEST, t::TEST_SQLITE),
            t::LIB_RS_DB,
            format!("{}{}", t::GITIGNORE, t::GITIGNORE_SQLITE),
        ),
        Database::Postgres => (
            format!("{}{}", t::CONFIG_DEVELOPMENT, t::DEVELOPMENT_POSTGRES),
            format!("{}{}", t::CONFIG_TEST, t::TEST_SQLITE),
            t::LIB_RS_DB,
            format!("{}{}", t::GITIGNORE, t::GITIGNORE_SQLITE),
        ),
        Database::None => {
            (t::CONFIG_DEVELOPMENT.to_owned(), t::CONFIG_TEST.to_owned(), t::LIB_RS, t::GITIGNORE.to_owned())
        }
    };
    let mut rors_toml = t::RORS_TOML.to_owned();
    if web {
        rors_toml.push_str(t::RORS_TOML_FRONTEND);
        development.push_str(t::DEV_SERVER);
        test.push_str(t::DEV_SERVER);
        gitignore.push_str(t::GITIGNORE_WEB);
    }
    let (home_actions, smoke) =
        if web { (t::HOME_ACTIONS_RS_PAGE, t::SMOKE_TEST_RS_PAGE) } else { (t::HOME_ACTIONS_RS, t::SMOKE_TEST_RS) };
    // O `rors.toml` novo não muda `default_slice_level`: o nível é 1.
    let home_slice = t::SLICE_TOML.replace("__SLICE__", "home").replace("__LEVEL__", "1");
    let home_mod = t::SLICE_MOD_RS.replace("__SLICE__", "home");
    let home_agents = crate::slice_agents::new_file("home", &home_slice).unwrap_or_default();
    let mut files: Vec<(&str, &str)> = vec![
        ("Cargo.toml", t::CARGO_TOML),
        ("rors.toml", &rors_toml),
        ("config/default.toml", t::CONFIG_DEFAULT),
        ("config/development.toml", &development),
        ("config/test.toml", &test),
        ("config/production.toml", t::CONFIG_PRODUCTION),
        ("build.rs", t::BUILD_RS),
        ("config/locales/pt-BR/app.ftl", t::LOCALE_PT_BR),
        ("config/locales/en/app.ftl", t::LOCALE_EN),
        ("src/main.rs", t::MAIN_RS),
        ("src/lib.rs", lib),
        ("src/features/mod.rs", t::FEATURES_MOD_RS),
        ("src/features/home/mod.rs", &home_mod),
        ("src/features/home/slice.toml", &home_slice),
        ("src/features/home/AGENTS.md", &home_agents),
        ("src/features/home/actions.rs", home_actions),
        ("tests/smoke.rs", smoke),
        ("AGENTS.md", t::AGENTS_MD),
        ("CLAUDE.md", t::CLAUDE_MD),
        (".mcp.json", t::MCP_JSON),
        ("README.md", t::README_MD),
        (".gitignore", &gitignore),
    ];
    if opts.database != Database::None {
        files.push(("db/migrations/mod.rs", t::MIGRATIONS_MOD_RS));
        files.push(("db/seeds/mod.rs", t::SEEDS_MOD_RS));
    }
    let schema_rs =
        t::SCHEMA_RS.replace("__DIALECT__", if opts.database == Database::Postgres { "postgres" } else { "sqlite" });
    if opts.database != Database::None {
        files.push(("db/schema.rs", &schema_rs));
    }
    let (contracts_ts, routes_ts, i18n_ts) = initial_typescript()?;
    if web {
        files.extend_from_slice(t::WEB_FILES);
        files.push(("src/shared/mod.rs", t::SHARED_MOD_RS));
        files.push(("src/shared/layouts.rs", t::SHARED_LAYOUTS_RS));
        files.push((".gitattributes", t::GITATTRIBUTES_WEB));
        files.push(("web/src/generated/contracts.ts", &contracts_ts));
        files.push(("web/src/generated/routes.ts", &routes_ts));
        files.push(("web/src/generated/i18n.ts", &i18n_ts));
    }

    let mut changes = Vec::new();
    for (rel, template) in files {
        write_new(dir, rel, &render(template), &mut changes)?;
    }
    if web {
        // Gerado depois das páginas, que ele lista (ADR 0128).
        write_new(dir, "web/AGENTS.md", &crate::slice_agents::new_web_file(dir), &mut changes)?;
    }
    if opts.preset == "microservice" {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let queue = crate::data::job_queue(dir, now)?.apply(dir, false)?;
        // `src/lib.rs` já está na lista como criado; só a migration é nova.
        changes.extend(queue.into_iter().filter(|c| c.action == "create"));
    }
    // Skills oficiais e o registro do que foi instalado (para o `rors ai sync` atualizar depois).
    let (synced, _) = crate::skills::sync(dir, false)?;
    changes.extend(synced.into_iter().map(|s| Change { action: "create", path: PathBuf::from(s.path) }));
    changes.push(Change { action: "create", path: PathBuf::from(crate::skills::LOCK_PATH) });
    Ok(changes)
}

/// `contracts.ts`, `routes.ts` e `i18n.ts` do projeto novo, iguais aos que `rors contracts`
/// grava a partir do binário: assim o projeto passa em `rors contracts --check` sem compilar
/// antes.
fn initial_typescript() -> Result<(String, String, String)> {
    // Só o `contracts.ts` sai daqui; o esquema não é usado.
    let contracts = rors_contract::contracts_ts(&[
        rors_contract::ContractDef {
            name: t::HOME_PROPS,
            rust_path: "features::home::actions::HomeProps",
            declaration: || t::HOME_PROPS_TS.to_owned(),
            schema: || rors_contract::serde_json::json!({}),
        },
        rors_contract::ContractDef {
            name: t::SHARED_PROPS,
            rust_path: "shared::layouts::SharedProps",
            declaration: || t::SHARED_PROPS_TS.to_owned(),
            schema: || rors_contract::serde_json::json!({}),
        },
    ])?;
    let routes =
        rors_contract::routes_ts(&[rors_contract::RouteSpec { name: "home.index", method: "GET", path: "/" }])?;
    // Os mesmos `.ftl` que o `rors new` grava, com o `i18n.default_locale` padrão.
    let locales = [
        rors_contract::FtlSource { locale: "en", path: "config/locales/en/app.ftl", source: t::LOCALE_EN },
        rors_contract::FtlSource { locale: "pt-BR", path: "config/locales/pt-BR/app.ftl", source: t::LOCALE_PT_BR },
    ];
    let i18n = rors_contract::i18n_ts(&locales, "pt-BR").map_err(|e| anyhow::anyhow!("[RORS-I18N-002] {e}"))?;
    Ok((contracts, routes, i18n))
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

/// O `slice.toml` de uma fatia nova, com o nível de `architecture.default_slice_level` (um
/// valor inválido usa 1). Todo gerador que cria uma fatia o cria também (ADR 0057).
pub(crate) fn slice_toml(root: &Path, name: &str) -> String {
    let (arch, _) = crate::boundaries::architecture(root);
    t::SLICE_TOML.replace("__SLICE__", name).replace("__LEVEL__", &arch.default_slice_level.to_string())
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
    let manifest = slice_toml(root, name);
    write_new(root, &format!("src/features/{name}/slice.toml"), &manifest, &mut changes)?;
    if let Some(agents) = crate::slice_agents::new_file(name, &manifest) {
        write_new(root, &format!("src/features/{name}/AGENTS.md"), &agents, &mut changes)?;
    }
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
        fs::write(&features_mod, crate::data::append_line(&current, &line, "pub mod "))?;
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
        fs::write(&slice_mod, crate::data::append_line(&mod_content, "mod actions;", "mod "))?;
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
                rors_dep: rors_dependency(Some(Path::new("C:\\x\\rors")), Database::Sqlite),
                rors_dev_dep: String::new(),
                database: Database::Sqlite,
            },
        )
        .unwrap()
    }

    #[test]
    fn the_production_config_samples_debug_and_is_a_valid_log_section() {
        #[derive(serde::Deserialize)]
        struct Production {
            log: rors_core::config::LogSection,
        }
        let dir = tempfile::tempdir().unwrap();
        new_in(dir.path());
        let raw = std::fs::read_to_string(dir.path().join("config/production.toml")).unwrap();
        // As outras seções ficam de fora; a `[log]` passa pelo `deny_unknown_fields` da seção.
        let log: Production = toml::from_str(&raw).unwrap();
        assert_eq!(log.log.debug_sample, 10, "{raw}");
        assert_eq!(log.log.format, rors_core::config::LogFormat::Json);
    }

    /// A declaração pré-calculada de `HomeProps` é a que o derive gera para a struct do template.
    #[test]
    fn home_props_declaration_matches_the_derive() {
        /// Props da página `Home` (`web/src/pages/Home.tsx`).
        #[derive(rors::Contract)]
        #[expect(dead_code, reason = "só o tipo importa")]
        struct HomeProps {
            title: String,
            env: String,
        }
        assert_eq!(<HomeProps as rors::contract::Contract>::declaration(), t::HOME_PROPS_TS);
        assert!(t::HOME_ACTIONS_RS_PAGE.contains("/// Props da página `Home` (`web/src/pages/Home.tsx`).\n#[derive(Debug, Serialize, Contract)]\npub struct HomeProps {\n    pub title: String,\n    pub env: String,\n}"));
    }

    /// A declaração pré-calculada de `SharedProps` é a que o derive gera para a struct do template.
    #[test]
    fn shared_props_declaration_matches_the_derive() {
        /// Props compartilhadas de toda página (`web/src/layouts/AppLayout.tsx`).
        #[derive(rors::Contract)]
        #[expect(dead_code, reason = "só o tipo importa")]
        struct SharedProps {
            flash: rors::FlashMessages,
        }
        assert_eq!(<SharedProps as rors::contract::Contract>::declaration(), t::SHARED_PROPS_TS);
        assert!(t::SHARED_LAYOUTS_RS.contains("/// Props compartilhadas de toda página (`web/src/layouts/AppLayout.tsx`).\n#[derive(Debug, Serialize, Contract)]\npub struct SharedProps {\n    pub flash: FlashMessages,\n}"));
    }

    #[test]
    fn fullstack_project_has_the_web_frontend() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        new_in(&dir);
        let read = |rel: &str| fs::read_to_string(dir.join(rel)).unwrap();
        assert!(read("rors.toml").contains("[frontend]\nkind = \"react\""));
        for env in ["config/development.toml", "config/test.toml"] {
            assert!(read(env).contains("dev_server = \"http://localhost:5173\""), "{env}");
        }
        assert!(!read("config/production.toml").contains("dev_server"));
        let package: serde_json::Value = serde_json::from_str(&read("web/package.json")).unwrap();
        assert_eq!(package["name"], "loja-web");
        assert_eq!(package["scripts"]["typecheck"], "tsc --noEmit");
        let contracts = read("web/src/generated/contracts.ts");
        assert!(
            contracts.starts_with(rors_contract::GENERATED_HEADER) && contracts.contains("export interface HomeProps")
        );
        assert!(
            read("web/src/generated/routes.ts")
                .contains("index: (query?: Query): Route => ({ url: url(`/`, query), method: \"get\" })")
        );
        let i18n = read("web/src/generated/i18n.ts");
        assert!(
            i18n.contains("export const defaultLocale: Locale = \"pt-BR\";") && i18n.contains("\"home-running\""),
            "{i18n}"
        );
        assert!(read("src/features/home/actions.rs").contains("Page::new(\n        \"Home\","));
        assert!(read(".gitignore").contains("/web/node_modules\n/public/build\n"));
        assert!(read(".gitattributes").contains("web/src/generated/*.ts text eol=lf"));
        assert!(read("AGENTS.md").contains("## Frontend (React pelo Bridge)"));
        assert!(read("README.md").contains("npm run dev"));
        // `@rors/react` fica no projeto, com o mesmo alias no TypeScript e no Vite.
        assert!(read("web/src/main.tsx").contains("import { createBridgeApp } from \"@rors/react\";"));
        assert!(read("web/src/rors/index.ts").contains("export { useForm"));
        assert!(read("web/src/rors/index.ts").contains("export { useShared } from \"./shared\";"));
        assert!(read("web/src/rors/index.ts").contains("export { Deferred, Head, Link, router, usePage }"));
        assert!(read("web/src/rors/shared.ts").contains("export function useShared<"));
        // As props compartilhadas com o flash, registradas no `lib.rs` e lidas pelo layout (ADR 0262).
        let lib = read("src/lib.rs");
        assert!(lib.contains("pub mod features;\n\n/// Código transversal, sem regra de negócio (layouts, middleware).\npub mod shared;\n\nuse "), "{lib}");
        assert!(
            lib.contains("        .i18n(rors::locales!())\n        .shared_props::<shared::layouts::SharedProps>()\n}"),
            "{lib}"
        );
        assert!(read("src/shared/mod.rs").contains("pub mod layouts;"));
        assert!(
            read("src/shared/layouts.rs").contains("let flash = FlashMessages::from_request_parts(parts, ctx).await?;")
        );
        assert!(read("web/src/main.tsx").contains("layout: (page) => <AppLayout>{page}</AppLayout>,"));
        assert!(read("web/src/layouts/AppLayout.tsx").contains("useShared<Partial<SharedProps>>()"));
        assert!(read("AGENTS.md").contains("`SharedProps`\n  de `src/shared/layouts.rs`"));
        assert!(
            read("AGENTS.md").contains("`Page::new(..).defer(\"prop\")` com `PartialReload::requested` e `<Deferred>`")
        );
        let skill = read(".claude/skills/rors-page/SKILL.md");
        for api in
            ["useShared<SharedProps>()", "flash.notice(", "reload.wants(", ".defer(\"relatorio\")", "<Deferred data="]
        {
            assert!(skill.contains(api), "a skill rors-page cita {api}");
        }
        // O `serde_json` do projeto gerado é só dependência de desenvolvimento: a action usa o da fachada.
        assert!(skill.contains("rors::serde_json::Map::new()") && !skill.contains(" serde_json::Map"), "{skill}");
        assert!(read("web/src/generated/contracts.ts").contains(t::SHARED_PROPS_TS));
        let tsconfig: serde_json::Value = serde_json::from_str(&read("web/tsconfig.json")).unwrap();
        assert_eq!(tsconfig["compilerOptions"]["paths"]["@rors/react"][0], "./src/rors/index.ts");
        assert!(read("web/vite.config.ts").contains("{ find: \"@rors/react\", replacement: \"/src/rors/index.ts\" }"));
    }

    #[test]
    fn api_project_has_no_web_frontend() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("api");
        let opts = NewProject {
            name: "api",
            preset: "api",
            rors_dep: rors_dependency(None, Database::None),
            rors_dev_dep: String::new(),
            database: Database::None,
        };
        new_project(&dir, &opts).unwrap();
        assert!(!dir.join("web").exists() && !dir.join(".gitattributes").exists());
        assert!(!fs::read_to_string(dir.join("rors.toml")).unwrap().contains("[frontend]"));
        assert!(!fs::read_to_string(dir.join("AGENTS.md")).unwrap().contains("## Frontend"));
        assert!(fs::read_to_string(dir.join("src/features/home/actions.rs")).unwrap().contains("Html<String>"));
        // Sem frontend, sem props compartilhadas, e os marcadores somem.
        let lib = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(!lib.contains("shared") && !lib.contains("__"), "{lib}");
        assert!(lib.contains("pub mod features;\n\nuse ") && lib.contains(".i18n(rors::locales!())\n}"), "{lib}");
        assert!(!dir.join("src/shared").exists());
    }

    #[test]
    fn new_project_creates_expected_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        let changes = new_in(&dir);
        assert_eq!(changes.len(), 48 + crate::skills::official().len());
        assert!(crate::slice_agents::drift(&dir).0.is_empty(), "os AGENTS.md da fatia home e de web/ estão em dia");
        assert!(fs::read_to_string(dir.join("web/AGENTS.md")).unwrap().contains("**Páginas**"));
        assert!(
            fs::read_to_string(dir.join("src/features/home/slice.toml"))
                .unwrap()
                .contains("name = \"home\"\nlevel = 1\n")
        );
        assert!(fs::read_to_string(dir.join("src/lib.rs")).unwrap().contains(".i18n(rors::locales!())"));
        assert!(fs::read_to_string(dir.join("src/lib.rs")).unwrap().contains(".seeds(seeds::run)"));
        assert!(
            fs::read_to_string(dir.join("src/lib.rs")).unwrap().contains(".version(env!(\"CARGO_PKG_VERSION\"))"),
            "a versão do app vai para o /metrics (ADR 0246)"
        );
        assert!(fs::read_to_string(dir.join("db/seeds/mod.rs")).unwrap().contains("pub async fn run(ctx: rors::Ctx)"));
        assert!(fs::read_to_string(dir.join("config/locales/en/app.ftl")).unwrap().contains("home-running ="));
        assert!(fs::read_to_string(dir.join("build.rs")).unwrap().contains("rerun-if-changed=config/locales"));
        assert!(dir.join(crate::skills::LOCK_PATH).is_file());
        assert!(
            fs::read_to_string(dir.join(".claude/skills/rors-feature/SKILL.md"))
                .unwrap()
                .contains("name: rors-feature")
        );
        let mcp: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join(".mcp.json")).unwrap()).unwrap();
        assert_eq!(mcp["mcpServers"]["rors"]["args"][0], "mcp");
        assert!(fs::read_to_string(dir.join(".gitignore")).unwrap().contains(".rors/ai/audit.jsonl"));
        let schema = fs::read_to_string(dir.join("db/schema.rs")).unwrap();
        assert!(schema.contains("a partir do banco (sqlite)") && schema.ends_with("rors::schema! {}\n"), "{schema}");
        assert!(fs::read_to_string(dir.join("src/lib.rs")).unwrap().contains("#[path = \"../db/schema.rs\"]"));
        let cargo = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("name = \"loja\""));
        assert!(cargo.contains("rors = { path = \"C:/x/rors\", features = [\"sqlite\"] }"));
        assert!(fs::read_to_string(dir.join("src/main.rs")).unwrap().contains("loja::app()"));
        assert!(fs::read_to_string(dir.join("rors.toml")).unwrap().contains("preset = \"fullstack\""));
        assert_eq!(crate_name(&dir).unwrap(), "loja");
        for change in &changes {
            let content = fs::read_to_string(dir.join(&change.path)).unwrap();
            for marker in [
                "__NAME__",
                "__TITLE__",
                "__PRESET__",
                "__VERSION__",
                "__RORS_DEP__",
                "__SLICE__",
                "__DB_ROWS__",
                "__DB_LINES__",
                "__RORS_DEV_DEP__",
                "__DIALECT__",
                "__FRONTEND__",
                "__FRONTEND_LINES__",
            ] {
                assert!(!content.contains(marker), "{marker} não substituído em {}", change.path.display());
            }
        }
    }

    #[test]
    fn new_project_refuses_bad_input() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = |name, preset| NewProject {
            name,
            preset,
            rors_dep: rors_dependency(None, Database::None),
            rors_dev_dep: String::new(),
            database: Database::None,
        };
        assert!(new_project(&tmp.path().join("a"), &opts("9x", "api")).is_err());
        assert!(new_project(&tmp.path().join("b"), &opts("loja", "inexistente")).is_err());
        assert!(new_project(&tmp.path().join("c"), &opts("test", "api")).is_err());
        // diretório não vazio
        fs::write(tmp.path().join("arquivo"), "x").unwrap();
        assert!(new_project(tmp.path(), &opts("loja", "api")).is_err());
    }

    #[test]
    fn the_microservice_preset_starts_with_the_job_queue_and_no_frontend() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = |database| NewProject {
            name: "pagamentos",
            preset: "microservice",
            rors_dep: rors_dependency(None, database),
            rors_dev_dep: String::new(),
            database,
        };
        let dir = tmp.path().join("pagamentos");
        let changes = new_project(&dir, &opts(Database::Sqlite)).unwrap();
        let lib = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(lib.contains(".jobs()") && lib.contains("use rors::jobs::JobsExt as _;"), "{lib}");
        let migrations: Vec<_> = fs::read_dir(dir.join("db/migrations"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with("_create_rors_jobs.rs"))
            .collect();
        assert_eq!(migrations.len(), 1, "a migration da fila");
        let migration = format!("db/migrations/{}", migrations.first().unwrap());
        assert!(changes.iter().any(|c| c.path == Path::new(&migration) && c.action == "create"), "{changes:?}");
        assert_eq!(changes.iter().filter(|c| c.path == Path::new("src/lib.rs")).count(), 1, "lib.rs aparece uma vez");
        assert!(fs::read_to_string(dir.join("db/migrations/mod.rs")).unwrap().contains("create_rors_jobs"));
        assert!(!dir.join("web").exists(), "microservice não tem frontend");
        assert!(fs::read_to_string(dir.join("rors.toml")).unwrap().contains("preset = \"microservice\""));

        // Sem banco não há onde a fila morar: recusa antes de criar qualquer arquivo.
        let none = tmp.path().join("sem-banco");
        let err = new_project(&none, &opts(Database::None)).unwrap_err().to_string();
        assert!(err.contains("--db sqlite"), "{err}");
        assert!(!none.exists());
    }

    #[test]
    fn names_are_normalized_to_snake_case() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("minha-loja");
        let opts = NewProject {
            name: "Minha-Loja",
            preset: "api",
            rors_dep: rors_dependency(None, Database::None),
            rors_dev_dep: String::new(),
            database: Database::None,
        };
        new_project(&dir, &opts).unwrap();
        assert_eq!(crate_name(&dir).unwrap(), "minha_loja");
    }

    #[test]
    fn slice_and_action_generators() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("loja");
        new_in(&dir);

        // O nível do slice.toml vem de `architecture.default_slice_level`.
        let rors_toml = fs::read_to_string(dir.join("rors.toml")).unwrap();
        assert!(rors_toml.contains("[architecture]\nenforce_boundaries = true\n"), "{rors_toml}");
        fs::write(
            dir.join("rors.toml"),
            rors_toml.replace("[architecture]\n", "[architecture]\ndefault_slice_level = 2\n"),
        )
        .unwrap();
        let changes = slice(&dir, "orders").unwrap();
        assert_eq!(changes.len(), 6);
        let agents = fs::read_to_string(dir.join("src/features/orders/AGENTS.md")).unwrap();
        assert!(agents.contains("**Nível:** 2 (Domínio)"), "{agents}");
        let manifest = fs::read_to_string(dir.join("src/features/orders/slice.toml")).unwrap();
        assert!(manifest.contains("[slice]\nname = \"orders\"\nlevel = 2\n"), "{manifest}");
        assert!(crate::boundaries::check(&dir).unwrap().violations.is_empty(), "o slice.toml gerado é válido");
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
