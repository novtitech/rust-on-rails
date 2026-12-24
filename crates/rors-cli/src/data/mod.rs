//! Geradores da camada de dados (ADR 0007): `generate migration`, `model` e `resource`.
//!
//! Cada gerador monta um [`Plan`] com todos os arquivos a criar e alterar, conferindo os
//! conflitos antes; só então [`Plan::apply`] escreve. Um erro não deixa o projeto pela metade.

mod api;
mod api_tokens;
mod auth;
mod data_migration;
mod decision;
mod email_confirmation;
mod factory;
mod fields;
mod job;
mod layout;
mod magic_link;
mod mailer;
mod owned;
mod page;
mod port;
mod rbac;
mod rename;
mod render;
mod scaffold;
mod tenant;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use heck::{ToKebabCase, ToSnakeCase};

#[cfg(test)]
pub use api::api;
pub use api::{ApiOpts, api_with_warning};
pub use api_tokens::api_tokens;
pub use auth::{AuthPlan, auth};
pub use data_migration::{DataMigrationPlan, data_migration};
pub use decision::decision;
pub use email_confirmation::email_confirmation;
pub use fields::{
    Field, Kind, check_record_name, is_keyword, next_stamp, parse_columns, parse_fields, parse_stamp, table_name,
};
pub use job::{JobOpts, JobPlan, job, job_queue};
pub use layout::{LayoutPlan, layout};
pub use magic_link::magic_link;
pub use mailer::{MailerPlan, mailer};
pub use page::{PageOpts, WARNING as PAGE_WARNING, page};
pub use port::{PortOpts, PortPlan, port};
pub use rbac::rbac;
pub use rename::{RenameOpts, RenamePhase, rename_column};
pub use scaffold::{
    OWNER_WARNING as SCAFFOLD_OWNER_WARNING, Owner, WARNING as SCAFFOLD_WARNING, scaffold, scaffold_with,
};
pub use tenant::tenant;

use crate::generate::Change;

const MIGRATIONS_DIR: &str = "db/migrations";
const MIGRATIONS_MOD: &str = "db/migrations/mod.rs";
const FEATURES_MOD: &str = "src/features/mod.rs";

/// Arquivos a criar e alterar, com o conteúdo final de cada um.
#[derive(Debug, Default)]
pub struct Plan {
    files: BTreeMap<String, Planned>,
    order: Vec<String>,
}

#[derive(Debug)]
struct Planned {
    content: String,
    create: bool,
}

impl Plan {
    /// Conteúdo atual: o já planejado, senão o do disco.
    fn current(&self, root: &Path, rel: &str) -> Result<Option<String>> {
        if let Some(planned) = self.files.get(rel) {
            return Ok(Some(planned.content.clone()));
        }
        reject_symlinks(root, rel)?;
        let path = root.join(rel);
        if path.exists() {
            return fs::read_to_string(&path).map(Some).with_context(|| format!("lendo {}", path.display()));
        }
        Ok(None)
    }

    pub(crate) fn create(&mut self, root: &Path, rel: &str, content: String) -> Result<()> {
        if self.files.contains_key(rel) || root.join(rel).exists() {
            bail!("{rel} já existe; nada foi alterado");
        }
        self.order.push(rel.to_owned());
        self.files.insert(rel.to_owned(), Planned { content, create: true });
        Ok(())
    }

    /// Grava `content` em `rel`, criando o arquivo se ainda não existir.
    fn put(&mut self, root: &Path, rel: &str, content: String) {
        if let Some(planned) = self.files.get_mut(rel) {
            planned.content = content;
            return;
        }
        let create = !root.join(rel).exists();
        self.order.push(rel.to_owned());
        self.files.insert(rel.to_owned(), Planned { content, create });
    }

    /// Escreve tudo (ou, em `dry_run`, só devolve o que seria escrito).
    pub fn apply(self, root: &Path, dry_run: bool) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        let mut files = self.files;
        for rel in self.order {
            let Some(planned) = files.remove(&rel) else { continue };
            reject_symlinks(root, &rel)?;
            if !dry_run {
                let path = root.join(&rel);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
                }
                fs::write(&path, &planned.content).with_context(|| format!("escrevendo {}", path.display()))?;
            }
            changes.push(Change { action: if planned.create { "create" } else { "update" }, path: PathBuf::from(rel) });
        }
        // Páginas ou componentes novos entram na lista do `web/AGENTS.md`.
        let touches_web = changes.iter().any(|c| {
            c.action == "create" && (c.path.starts_with("web/src/pages") || c.path.starts_with("web/src/components"))
        });
        if touches_web && crate::slice_agents::refresh_web(root, dry_run)? {
            changes.push(Change { action: "update", path: PathBuf::from("web/AGENTS.md") });
        }
        Ok(changes)
    }

    /// Arquivos planejados e o conteúdo final de cada um, na ordem em que seriam gravados.
    pub fn preview(&self) -> Vec<(String, String)> {
        self.order.iter().filter_map(|rel| Some((rel.clone(), self.files.get(rel)?.content.clone()))).collect()
    }

    #[cfg(test)]
    fn content(&self, rel: &str) -> Option<&str> {
        self.files.get(rel).map(|p| p.content.as_str())
    }
}

/// Os geradores só leem e gravam dentro do projeto: nenhum componente de `rel` pode ser um
/// link simbólico (que levaria para fora da raiz).
fn reject_symlinks(root: &Path, rel: &str) -> Result<()> {
    let mut path = root.to_path_buf();
    for part in Path::new(rel).components() {
        let std::path::Component::Normal(part) = part else {
            bail!("caminho inválido: {rel}");
        };
        path.push(part);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("{} é um link simbólico; os geradores não o seguem. Nada foi alterado", path.display());
        }
    }
    Ok(())
}

/// O projeto tem banco (`db/migrations/mod.rs`)?
fn require_database(root: &Path) -> Result<()> {
    if !root.join(MIGRATIONS_MOD).is_file() {
        bail!(
            "este projeto não tem banco ({MIGRATIONS_MOD} não existe). Projetos novos já vêm com SQLite \
             (`rors new <nome>`); para ligar o banco num projeto existente, siga a seção \
             \"Banco em projeto existente\" do docs/07-cli.md do Rust on Rails"
        );
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------
// Migrations
// -------------------------------------------------------------------------------------------

/// Migrations existentes: (segundos do carimbo, nome sem carimbo).
fn existing_migrations(root: &Path) -> Result<Vec<(u64, String)>> {
    let dir = root.join(MIGRATIONS_DIR);
    let mut found = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("lendo {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix('m').and_then(|n| n.strip_suffix(".rs")) else { continue };
        if rest.as_bytes().get(14) != Some(&b'_') {
            continue;
        }
        let (Some(stamp), Some(label)) = (rest.get(..14), rest.get(15..)) else { continue };
        if let Some(secs) = parse_stamp(stamp) {
            found.push((secs, label.to_owned()));
        }
    }
    Ok(found)
}

/// (segundos do carimbo, nome) de um caminho `db/migrations/m<carimbo>_<nome>.rs`.
fn planned_migration(rel: &str) -> Option<(u64, String)> {
    let rest = rel.strip_prefix(MIGRATIONS_DIR)?.strip_prefix("/m")?.strip_suffix(".rs")?;
    let (stamp, label) = (rest.get(..14)?, rest.get(15..)?);
    Some((parse_stamp(stamp)?, label.to_owned()))
}

/// Planeja o arquivo da migration e o registro no `mod.rs`. Devolve o nome do módulo.
fn plan_migration(plan: &mut Plan, root: &Path, label: &str, body: &str, doc: &str, now: u64) -> Result<String> {
    let mut existing = existing_migrations(root)?;
    // As já planejadas neste mesmo gerador também contam: duas migrations nunca dividem o carimbo.
    existing.extend(plan.order.iter().filter_map(|rel| planned_migration(rel)));
    if existing.iter().any(|(_, l)| l == label) {
        bail!("já existe uma migration `{label}` em {MIGRATIONS_DIR}; escolha outro nome");
    }
    let stamp = next_stamp(now, existing.iter().map(|(s, _)| *s));
    let module = format!("m{stamp}_{label}");
    plan.create(root, &format!("{MIGRATIONS_DIR}/{module}.rs"), render::migration(&stamp, label, body, doc))?;
    let current = plan.current(root, MIGRATIONS_MOD)?.unwrap_or_default();
    plan.put(root, MIGRATIONS_MOD, append_line(&current, &format!("mod {module};"), "mod "));
    Ok(module)
}

/// A migration e, em `AddXToY`, o Record da tabela com os campos novos.
#[derive(Debug)]
pub struct MigrationPlan {
    pub plan: Plan,
    /// O que o gerador não fez e o próximo passo para fazê-lo.
    pub warnings: Vec<String>,
}

/// `rors generate migration <NomeEmCamel> [campos…]`.
pub fn migration(root: &Path, name: &str, args: &[String], now: u64) -> Result<MigrationPlan> {
    require_database(root)?;
    fields::check_camel("nome de migration", name)?;
    let label = name.to_snake_case();
    if fields::is_keyword(&label) {
        bail!(
            "a migration `{name}` viraria a função `{label}`, palavra reservada do Rust; escolha um nome mais descritivo"
        );
    }
    let (body, doc) = migration_body(name, args)?;
    let mut plan = Plan::default();
    plan_migration(&mut plan, root, &label, &body, &doc, now)?;
    let mut warnings = Vec::new();
    if let Some((_, table)) = split_camel(name, "Add", "To")
        && !name.starts_with("AddIndexTo")
    {
        if let Some(field) = parse_fields(args)?.iter().find(|f| matches!(f.kind, Kind::Enum { .. })) {
            bail!(
                "`{}:enum{{…}}` numa migration de colunas ainda não é gerado: crie a coluna como `{}:string:null` e \
                 escreva o enum com `#[derive(DbEnum)]` em records.rs (docs/04)",
                field.name,
                field.name
            );
        }
        warnings = plan_record_columns(&mut plan, root, &table.to_snake_case(), &parse_fields(args)?)?;
    }
    Ok(MigrationPlan { plan, warnings })
}

/// Acrescenta as colunas novas ao Record de `table` (ADR 0066, lacuna 1): antes de `created_at`,
/// se houver, senão no fim da struct. Campos que já existem ficam como estão. Referências e
/// changesets ficam para quem gerou, com aviso: a referência precisa do `use` do id de outra
/// fatia, e o changeset mudaria o corpo que os clientes mandam.
fn plan_record_columns(plan: &mut Plan, root: &Path, table: &str, fields: &[Field]) -> Result<Vec<String>> {
    let Some((rel, record)) = find_record_by_table(plan, root, table)? else {
        return Ok(vec![format!(
            "nenhum Record grava a tabela `{table}` em src/features/*/records.rs: acrescente os campos à struct à mão"
        )]);
    };
    let Some(content) = plan.current(root, &rel)? else { return Ok(Vec::new()) };
    let mut warnings = Vec::new();
    let mut lines = Vec::new();
    for field in fields {
        let column = field.column();
        if matches!(field.kind, Kind::References { .. }) {
            warnings.push(format!(
                "`{column}` é uma referência: acrescente `pub {column}: {},` a `{record}` em {rel}, com o `use` do id",
                field.rust_type()
            ));
        } else if struct_has_field(&content, &record, &column) {
            warnings.push(format!("`{record}` já tem o campo `{column}`: ficou como estava"));
        } else {
            lines.push(format!("    pub {column}: {},", field.rust_type()));
        }
    }
    if lines.is_empty() {
        return Ok(warnings);
    }
    let Some(updated) = insert_struct_fields(&content, &record, &lines) else {
        warnings.push(format!("não achei o corpo de `{record}` em {rel}: acrescente os campos à mão"));
        return Ok(warnings);
    };
    plan.put(root, &rel, updated);
    warnings.push(format!(
        "os campos novos entraram em `{record}` ({rel}). Se vierem do formulário, acrescente-os também ao changeset"
    ));
    Ok(warnings)
}

/// `(src/features/<fatia>/records.rs, Record)` do `#[record(table = "<table>" …)]`.
fn find_record_by_table(plan: &Plan, root: &Path, table: &str) -> Result<Option<(String, String)>> {
    let Ok(dirs) = fs::read_dir(root.join("src/features")) else { return Ok(None) };
    let mut slices: Vec<String> =
        dirs.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    slices.sort();
    let marker = format!("table = \"{table}\"");
    for slice in slices {
        let rel = format!("src/features/{slice}/records.rs");
        let Some(content) = plan.current(root, &rel)? else { continue };
        let mut lines = content.lines();
        while let Some(line) = lines.next() {
            let line = line.trim_start();
            if !(line.starts_with("#[record(") && line.contains(&marker)) {
                continue;
            }
            let record = lines.find_map(|l| {
                let rest = l.trim_start().strip_prefix("pub struct ")?;
                Some(rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next()?.to_owned())
            });
            if let Some(record) = record.filter(|r| !r.is_empty()) {
                return Ok(Some((rel, record)));
            }
        }
    }
    Ok(None)
}

/// As linhas do corpo de `pub struct <name> {`, até a `}` na coluna zero.
fn struct_body<'a>(content: &'a str, name: &str) -> Option<(usize, Vec<&'a str>)> {
    let head = format!("pub struct {name} {{");
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.iter().position(|l| l.trim_end() == head)?;
    let len = lines.get(start + 1..)?.iter().position(|l| *l == "}")?;
    Some((start + 1, lines.get(start + 1..start + 1 + len)?.to_vec()))
}

fn struct_has_field(content: &str, name: &str, field: &str) -> bool {
    let prefix = format!("pub {field}:");
    struct_body(content, name).is_some_and(|(_, body)| body.iter().any(|l| l.trim_start().starts_with(&prefix)))
}

fn insert_struct_fields(content: &str, name: &str, fields: &[String]) -> Option<String> {
    let (start, body) = struct_body(content, name)?;
    let offset = body.iter().position(|l| l.trim_start().starts_with("pub created_at:")).unwrap_or(body.len());
    let mut lines: Vec<&str> = content.lines().collect();
    let at = start + offset;
    for (i, field) in fields.iter().enumerate() {
        lines.insert(at + i, field);
    }
    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// Corpo da migration conforme o nome (ADR 0007, item 6), e o comentário de documentação.
fn migration_body(name: &str, args: &[String]) -> Result<(String, String)> {
    if let Some(table) = after_prefix(name, "AddIndexTo") {
        let table = table.to_snake_case();
        let (columns, unique) = parse_columns(args)?;
        if columns.is_empty() {
            bail!("informe as colunas do índice: `rors g migration {name} coluna [outra…]`");
        }
        let list = columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
        let method = if unique { "add_unique_index" } else { "add_index" };
        return Ok((format!("    m.{method}(\"{table}\", &[{list}]);\n"), format!("Índice em `{table}`.")));
    }
    if let Some(table) = after_prefix(name, "Create") {
        let table = table.to_snake_case();
        let fields = parse_fields(args)?;
        fields::refuse_accept(&fields, "migration")?;
        return Ok((render::create_table(&table, &fields), format!("Tabela `{table}`.")));
    }
    if let Some((columns, table)) = split_camel(name, "Add", "To") {
        let fields = parse_fields(args)?;
        fields::refuse_accept(&fields, "migration")?;
        if fields.is_empty() {
            bail!("informe as colunas: `rors g migration {name} {}:string:null`", columns.to_snake_case());
        }
        if let Some(field) = fields.iter().find(|f| !f.nullable && f.default.is_none()) {
            bail!(
                "a coluna `{}` precisa de `:null` ou de um valor padrão (`{}:…:default=<valor>`): numa tabela com \
                 linhas, o banco não tem o que gravar nas linhas existentes de uma coluna NOT NULL sem padrão",
                field.column(),
                field.name
            );
        }
        let table = table.to_snake_case();
        return Ok((render::add_columns(&table, &fields), format!("Colunas novas em `{table}`.")));
    }
    if let Some((_, table)) = split_camel(name, "Remove", "From") {
        let table = table.to_snake_case();
        let (columns, _) = parse_columns(args)?;
        if columns.is_empty() {
            bail!("informe as colunas a remover: `rors g migration {name} coluna [outra…]`");
        }
        let body: String = columns.iter().map(|c| format!("    m.drop_column(\"{table}\", \"{c}\");\n")).collect();
        return Ok((body, format!("Remove colunas de `{table}`. **Irreversível**: os dados das colunas se perdem.")));
    }
    if !args.is_empty() {
        bail!(
            "o nome `{name}` não segue nenhum padrão (CreateX, AddXToY, RemoveXFromY, AddIndexToY), então os campos \
             não teriam onde entrar; gere a migration sem campos e escreva o corpo"
        );
    }
    Ok((render::EMPTY_MIGRATION_BODY.to_owned(), "Descreva aqui o que esta migration muda.".to_owned()))
}

/// O resto do nome depois de `prefix`, se começar com maiúscula (`CreateProducts` → `Products`;
/// `CreatedAtBackfill` não segue o padrão).
fn after_prefix<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    name.strip_prefix(prefix).filter(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// `AddSkuToProducts` com ("Add", "To") → ("Sku", "Products"). Divide no último `To` seguido de
/// maiúscula, para que `AddTokenToUsers` dê ("Token", "Users").
fn split_camel<'a>(name: &'a str, prefix: &str, sep: &str) -> Option<(&'a str, &'a str)> {
    let rest = after_prefix(name, prefix)?;
    let at = rest
        .match_indices(sep)
        .map(|(i, _)| i)
        .filter(|&i| {
            i > 0 && rest.get(i + sep.len()..).is_some_and(|t| t.starts_with(|c: char| c.is_ascii_uppercase()))
        })
        .last()?;
    Some((rest.get(..at)?, rest.get(at + sep.len()..)?))
}

// -------------------------------------------------------------------------------------------
// Model e resource
// -------------------------------------------------------------------------------------------

/// Opções de `generate model` e `generate resource`.
#[derive(Debug, Clone)]
pub struct DataOpts<'a> {
    pub record: &'a str,
    pub fields: &'a [String],
    pub slice: Option<&'a str>,
    pub crate_name: &'a str,
    /// `--tenant` (ADR 0405): o Record é de uma organização do `rors generate tenant`.
    pub tenant: bool,
}

/// Nomes derivados do Record (ADR 0007, item 5).
#[derive(Debug, Clone)]
pub struct Names {
    pub record: String,
    pub var: String,
    pub table: String,
    pub path: String,
    pub slice: String,
}

impl Names {
    fn new(record: &str, slice: Option<&str>) -> Result<Self> {
        check_record_name(record)?;
        let table = table_name(record);
        let slice = slice.map_or_else(|| table.clone(), str::to_owned);
        crate::generate::validate_ident("nome de fatia", &slice)?;
        Ok(Self { record: record.to_owned(), var: record.to_snake_case(), path: table.to_kebab_case(), table, slice })
    }
}

/// Fatias e Records existentes: procura `pub struct <Nome>` em `src/features/*/records.rs`.
pub(super) fn find_record(root: &Path, record: &str) -> Result<Option<String>> {
    let features = root.join("src/features");
    let Ok(dirs) = fs::read_dir(&features) else { return Ok(None) };
    let mut slices: Vec<String> = Vec::new();
    for entry in dirs {
        let entry = entry?;
        if entry.path().join("records.rs").is_file() {
            slices.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    slices.sort();
    for slice in slices {
        let content = fs::read_to_string(features.join(&slice).join("records.rs"))?;
        if declares_struct(&content, record) {
            return Ok(Some(slice));
        }
    }
    Ok(None)
}

fn declares_struct(content: &str, name: &str) -> bool {
    content.lines().any(|line| {
        line.trim_start()
            .strip_prefix("pub struct ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|after| after.is_empty() || after.starts_with([' ', '{', '<', '(', ';']))
    })
}

/// O teste gerado vai em `tests/<tabela>.rs`.
fn plan_test(plan: &mut Plan, root: &Path, names: &Names, content: String) -> Result<()> {
    let rel = format!("tests/{}.rs", names.table);
    if root.join(&rel).exists() {
        bail!(
            "{rel} já existe (talvez criado por `rors g slice {}`) e o teste gerado iria nele; apague-o ou \
             renomeie-o e rode o gerador de novo. Nada foi alterado",
            names.table
        );
    }
    plan.create(root, &rel, content)
}

/// `generate model`: migration, Record, changeset e teste de persistência.
pub fn model(root: &Path, opts: &DataOpts<'_>, now: u64) -> Result<Plan> {
    let (mut plan, names, fields) = plan_record(root, opts, now, "model")?;
    let test = if opts.tenant {
        render::model_test_in_tenant(&names, &fields, opts.crate_name)
    } else {
        render::model_test(&names, &fields, opts.crate_name)
    };
    plan_test(&mut plan, root, &names, test)?;
    Ok(plan)
}

/// A fatia das organizações do `rors generate tenant`, exigida pelo `--tenant` (ADR 0405).
use render::TENANT_SLICE;

/// Confere o `--tenant`: só no `model`, depois do `rors generate tenant` e sem um campo com o
/// nome da coluna do tenant.
fn check_tenant(root: &Path, fields: &[Field], command: &str) -> Result<()> {
    if !matches!(command, "model" | "resource") {
        bail!(
            "`--tenant` vale em `rors generate model` e `resource` por enquanto: as páginas do `{command}` \
             ainda não pedem o subdomínio. Gere com `rors g resource .. --tenant` e escreva as páginas"
        );
    }
    let module = fs::read_to_string(root.join(format!("src/features/{TENANT_SLICE}/mod.rs"))).unwrap_or_default();
    if !module.contains("OrganizationTenant") {
        bail!("`--tenant` grava o Record numa organização: rode `rors generate tenant` antes");
    }
    if let Some(field) = fields.iter().find(|f| f.column() == render::TENANT_COLUMN) {
        bail!(
            "o campo `{}` vira a coluna `{}`, que o `--tenant` já cria; tire-o da lista",
            field.name,
            render::TENANT_COLUMN
        );
    }
    Ok(())
}

/// `generate resource`: o mesmo do `model`, mais as cinco actions JSON e o teste HTTP.
pub fn resource(root: &Path, opts: &DataOpts<'_>, now: u64) -> Result<Plan> {
    let (mut plan, names, fields) = plan_record(root, opts, now, "resource")?;
    let actions_rel = format!("src/features/{}/actions.rs", names.slice);
    let current = plan.current(root, &actions_rel)?;
    if let Some(existing) = &current {
        for route in ["index", "show", "create", "update", "delete"] {
            if existing.contains(&format!("name = \"{}.{route}\"", names.table)) {
                bail!("a rota `{}.{route}` já existe em {actions_rel}; use `--in <outra_fatia>`", names.table);
            }
        }
        for function in render::action_functions(&names) {
            if existing.contains(&format!("fn {function}(")) {
                bail!("a função `{function}` já existe em {actions_rel}");
            }
        }
        if declares_struct(existing, &render::page_struct(&names)) {
            bail!("o struct `{}` já existe em {actions_rel}", render::page_struct(&names));
        }
    }
    let mut body = render::actions(&names, opts.tenant);
    // A função que exige a organização entra uma vez por arquivo (ADR 0411).
    let guard = format!("fn {}(", render::ORGANIZATION_GUARD);
    if opts.tenant && !current.as_deref().is_some_and(|c| c.contains(&guard)) {
        body = format!("{}\n{body}", render::ORGANIZATION_GUARD_FN);
    }
    let mut content = merge(current.as_deref(), &render::action_imports(&names, opts.tenant), &body);
    if current.is_none() {
        let note = if opts.tenant { render::TENANT_ROUTES_NOTE } else { render::PUBLIC_ROUTES_NOTE };
        content = format!("{note}\n{content}");
    }
    plan.put(root, &actions_rel, content);
    let mod_rel = format!("src/features/{}/mod.rs", names.slice);
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    if !module.lines().any(|l| matches!(l.trim(), "mod actions;" | "pub mod actions;")) {
        plan.put(root, &mod_rel, append_line(&module, "mod actions;", "mod "));
    }
    let test = if opts.tenant {
        render::resource_test_in_tenant(&names, &fields, opts.crate_name)
    } else {
        render::resource_test(&names, &fields, opts.crate_name)
    };
    plan_test(&mut plan, root, &names, test)?;
    Ok(plan)
}

/// Parte comum: migration `create_<tabela>`, Record e changeset em `records.rs`, `mod.rs` da
/// fatia e `src/features/mod.rs`.
fn plan_record(root: &Path, opts: &DataOpts<'_>, now: u64, command: &str) -> Result<(Plan, Names, Vec<Field>)> {
    require_database(root)?;
    if !root.join(FEATURES_MOD).is_file() {
        bail!("{FEATURES_MOD} não encontrado: execute dentro de um projeto RoRs");
    }
    let names = Names::new(opts.record, opts.slice)?;
    let mut fields = parse_fields(opts.fields)?;
    fields::name_enums(&mut fields, &names.record);
    fields::name_attachments(&mut fields, &names.table);
    if command != "scaffold" {
        fields::refuse_accept(&fields, command)?;
    }
    if fields.is_empty() {
        bail!("informe ao menos um campo: `rors g {command} {} name:string`", names.record);
    }
    if let Some(slice) = find_record(root, &names.record)? {
        bail!("o Record `{}` já existe em src/features/{slice}/records.rs", names.record);
    }
    if opts.tenant {
        check_tenant(root, &fields, command)?;
    }
    // Alvos das referências: precisam existir (ADR 0007, item 4).
    let mut imports = Vec::new();
    let mut targets = Vec::new();
    for field in &fields {
        if let Kind::References { target, .. } = &field.kind {
            let found = find_record(root, target)?;
            if let Some(slice) = &found {
                targets.push((target.clone(), slice.clone()));
            }
            match found {
                Some(slice) if slice == names.slice => {}
                Some(slice) => {
                    imports.push(format!("use crate::features::{slice}::{{{target}, {target}Id}};"));
                }
                None => bail!(
                    "o Record `{target}` (de `{}:references`) não existe em src/features/*/records.rs; gere-o antes \
                     com `rors g {command} {target} ...`",
                    field.name
                ),
            }
        }
    }

    let mut plan = Plan::default();
    let body = if opts.tenant {
        render::create_table_in_tenant(&names.table, &fields)
    } else {
        render::create_table(&names.table, &fields)
    };
    if opts.tenant {
        imports.push(format!("use crate::features::{TENANT_SLICE}::{{Organization, OrganizationId}};"));
    }
    let doc = format!("Tabela `{}` do Record `{}` (gerada por `rors generate {command}`).", names.table, names.record);
    plan_migration(&mut plan, root, &format!("create_{}", names.table), &body, &doc, now)?;

    let records_rel = format!("src/features/{}/records.rs", names.slice);
    let current = plan.current(root, &records_rel)?;
    let mut needed = render::record_imports(&fields);
    needed.extend(imports);
    plan.put(
        root,
        &records_rel,
        merge(current.as_deref(), &needed, &render::record(&names, &fields, command, opts.tenant)),
    );

    let mod_rel = format!("src/features/{}/mod.rs", names.slice);
    let existing_module = plan.current(root, &mod_rel)?;
    if existing_module.is_none() {
        let manifest = format!("src/features/{}/slice.toml", names.slice);
        if !root.join(&manifest).exists() {
            let text = crate::generate::slice_toml(root, &names.slice);
            let md = crate::slice_agents::new_file(&names.slice, &text);
            plan.create(root, &manifest, text)?;
            let agents = format!("src/features/{}/AGENTS.md", names.slice);
            if let Some(md) = md
                && !root.join(&agents).exists()
            {
                plan.create(root, &agents, md)?;
            }
        }
    }
    let mut module = existing_module.unwrap_or_else(|| render::slice_mod(&names.slice, command));
    if !module.lines().any(|l| matches!(l.trim(), "mod records;" | "pub mod records;")) {
        module = append_line(&module, "mod records;", "mod ");
    }
    // como no examples/hello: o módulo de colunas fica dentro da fatia
    // Em ordem alfabética, como o `rustfmt` deixa.
    let mut enum_names = fields::enum_types(&fields);
    enum_names.sort();
    let enums: String = enum_names.iter().map(|t| format!(", {t}")).collect();
    let export = format!("pub use records::{{{0}, {0}Form, {0}Id{enums}}};", names.record);
    module = append_line(&module, &export, "pub use ");
    plan.put(root, &mod_rel, module);

    let features = plan.current(root, FEATURES_MOD)?.unwrap_or_default();
    let line = format!("pub mod {};", names.slice);
    if !features.lines().any(|l| l.trim() == line) {
        plan.put(root, FEATURES_MOD, append_line(&features, &line, "pub mod "));
    }
    factory::plan_factory(&mut plan, root, &names, &fields, &targets, opts.crate_name)?;
    Ok((plan, names, fields))
}

/// Instruções de nível zero que começam com `group`: (primeira linha, incluindo atributos e
/// docs colados acima; linha do `group`; última linha, a que fecha com `;`).
fn statements(lines: &[&str], group: &str) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines.get(i).is_some_and(|l| l.starts_with(group)) {
            let mut start = i;
            while start > 0 && lines.get(start - 1).is_some_and(|l| l.starts_with("#[") || l.starts_with("///")) {
                start -= 1;
            }
            let mut end = i;
            while end + 1 < lines.len() && !lines.get(end).is_some_and(|l| l.trim_end().ends_with(';')) {
                end += 1;
            }
            found.push((start, i, end));
            i = end;
        }
        i += 1;
    }
    found
}

/// Insere `line` no grupo de instruções que começam com `group` (`mod `, `pub use `…), em
/// ordem alfabética, como o `rustfmt` deixaria. Sem o grupo, acrescenta no fim após uma linha
/// em branco.
pub(crate) fn append_line(content: &str, line: &str, group: &str) -> String {
    let trimmed = content.trim_end();
    if trimmed.is_empty() {
        return format!("{line}\n");
    }
    let mut lines: Vec<&str> = trimmed.lines().collect();
    let groups = statements(&lines, group);
    let before = groups.iter().find(|(_, head, _)| lines.get(*head).is_some_and(|l| *l > line));
    match (before, groups.last()) {
        (Some(&(start, _, _)), _) => lines.insert(start, line),
        (None, Some(&(_, _, end))) => lines.insert(end + 1, line),
        (None, None) => return format!("{trimmed}\n\n{line}\n"),
    }
    lines.join("\n") + "\n"
}

/// Junta código novo a um arquivo: só os `use` (e os nomes) que faltam, depois dos existentes,
/// e o código no fim. Sem arquivo, cria com os `use` e o código.
fn merge(current: Option<&str>, imports: &[String], code: &str) -> String {
    let Some(current) = current else {
        let local = |i: &&String| i.starts_with("use crate::") || i.starts_with("use super::");
        let external: Vec<&str> = imports.iter().filter(|i| !local(i)).map(String::as_str).collect();
        let internal: Vec<&str> = imports.iter().filter(local).map(String::as_str).collect();
        let mut head = external.join("\n");
        if !internal.is_empty() {
            head = format!("{head}\n\n{}", internal.join("\n"));
        }
        return format!("{head}\n\n{code}");
    };
    format!("{}\n\n{code}", add_imports(current, imports).trim_end())
}

/// Acrescenta os `use` (e os nomes) que faltam em `content`, depois dos existentes.
fn add_imports(content: &str, imports: &[String]) -> String {
    let missing: Vec<String> = imports.iter().filter_map(|i| missing_import(content, i)).collect();
    let mut lines: Vec<String> = content.trim_end().lines().map(str::to_owned).collect();
    if !missing.is_empty() {
        let borrowed: Vec<&str> = lines.iter().map(String::as_str).collect();
        let at = statements(&borrowed, "use ").last().map_or_else(
            || borrowed.iter().position(|l| !l.starts_with("//!") && !l.trim().is_empty()).unwrap_or(borrowed.len()),
            |&(_, _, end)| end + 1,
        );
        for (offset, import) in missing.into_iter().enumerate() {
            lines.insert(at + offset, import);
        }
    }
    lines.join("\n") + "\n"
}

/// O que falta de `import` em `content`: nada, a instrução inteira ou só os nomes ausentes
/// (`use serde::Deserialize;` quando já há `use serde::Serialize;`).
fn missing_import(content: &str, import: &str) -> Option<String> {
    let spec = import.strip_prefix("use ")?.strip_suffix(';')?;
    let lines: Vec<&str> = content.lines().collect();
    let existing: Vec<String> = statements(&lines, "use ")
        .iter()
        .map(|&(_, head, end)| lines.get(head..=end).unwrap_or_default().join(" "))
        .collect();
    let (module, names) = match spec.split_once("::{") {
        Some((module, names)) => (module, names.trim_end_matches('}')),
        None => spec.rsplit_once("::")?,
    };
    let prefix = format!("use {module}::");
    let from_module: Vec<&String> = existing.iter().filter(|s| s.starts_with(&prefix)).collect();
    if names == "*" {
        let glob = format!("{prefix}*");
        return (!from_module.iter().any(|s| s.starts_with(&glob))).then(|| import.to_owned());
    }
    let absent: Vec<&str> = names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .filter(|name| {
            !from_module.iter().any(|s| s.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == *name))
        })
        .collect();
    match absent.as_slice() {
        [] => None,
        [one] => Some(format!("use {module}::{one};")),
        many => Some(format!("use {module}::{{{}}};", many.join(", "))),
    }
}
