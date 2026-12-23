//! `rors generate scaffold` (ADR 0042): o `resource` com páginas pelo Bridge, formulário e
//! policy. Lê e grava pelo mesmo [`Plan`] dos outros geradores: um conflito não deixa o
//! projeto pela metade.

use std::path::Path;

use anyhow::{Result, bail};
use heck::{ToTitleCase, ToUpperCamelCase};

use super::fields::{Field, Kind};
use super::{DataOpts, Names, Plan, append_line, declares_struct, merge, plan_record, plan_test};

/// O `@rors/react` do projeto (ADR 0021): sem ele, as páginas não compilam.
const RORS_REACT: &str = "web/src/rors/index.ts";

/// Nomes que o `<Record>Form.tsx` declara ou importa: um Record com o mesmo nome não compila.
const TS_NAMES: [&str; 3] = ["Route", "Props", "Errors"];

/// Aviso da CLI a cada scaffold.
pub const WARNING: &str = "as páginas e leituras (`GET`) geradas são públicas, e as escritas só valem em development e \
     test (build de depuração) até você escrever a policy em policies.rs; o `rors verify` avisa enquanto ela estiver pendente";

/// Aviso da CLI a cada `scaffold --owner`.
pub const OWNER_WARNING: &str = "cada registro é do usuário logado: a lista mostra só os dele, e o de outro usuário \
     responde `404`, como um que não existe (o escopo `<Record>Policy` de policies.rs). Uma referência a um Record com dono só aceita um registro do próprio usuário. A \
     página `new` continua pública; confira em policies.rs se o dono é mesmo a regra certa. Uma referência impede \
     apagar o registro apontado (`RESTRICT`): decida o que fazer com ele antes de oferecer a remoção";

/// O menu do `AppLayout` (ADR 0316) e a marca acima da qual o scaffold acrescenta os links.
pub(super) const NAV_TS: &str = "web/src/layouts/nav.ts";
pub(super) const NAV_MARK: &str = "  // rors:nav\n";
const NAV_ROUTES_IMPORT: &str = "import { routes } from \"@/generated/routes\";\n";

/// Quantas colunas a tabela da lista mostra, além do id.
const INDEX_COLUMNS: usize = 4;

/// `generate scaffold`: migration, Record e changeset com `Contract`, as sete actions (quatro
/// páginas e três comandos JSON com `authorize!`), a policy, as páginas React e o teste HTTP.
pub fn scaffold(root: &Path, opts: &DataOpts<'_>, now: u64) -> Result<Plan> {
    scaffold_with(root, opts, now, Owner::Nobody)
}

/// De quem são os registros do scaffold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// Sem dono: a policy `manage_<record>` decide (padrão).
    Nobody,
    /// `--owner`: cada registro pertence ao usuário logado (ADR 0071).
    SignedInUser,
}

/// `generate scaffold [--owner]`.
pub fn scaffold_with(root: &Path, opts: &DataOpts<'_>, now: u64, owner: Owner) -> Result<Plan> {
    if !root.join(RORS_REACT).is_file() {
        bail!(
            "este projeto não tem frontend ({RORS_REACT} não existe), e o scaffold gera páginas React. \
             Para a fatia com as actions JSON, use os mesmos argumentos em `rors generate resource`"
        );
    }
    if let Some(field) = opts.fields.iter().find(|f| f.split(':').nth(1) == Some("binary")) {
        bail!(
            "o campo `{field}` é `binary`, que não tem campo de formulário; use `rors generate resource` ou guarde o \
             arquivo no storage com `attachment`"
        );
    }
    if let Some(field) = opts.fields.iter().find(|f| f.split(':').nth(1) == Some("attachment")) {
        bail!(
            "o campo `{field}` é `attachment`, cujo formulário depende do upload de arquivos, que ainda não existe; \
             use `rors generate resource` (a action recebe a chave do arquivo já gravado no storage) ou gere sem ele"
        );
    }
    if let Some(field) = opts.fields.iter().find(|f| f.split(':').nth(1) == Some("json")) {
        bail!(
            "o campo `{field}` é `json`, que não tem campo de formulário; use `rors generate resource`, ou gere sem \
             ele e acrescente o campo e o formulário à mão"
        );
    }
    if TS_NAMES.contains(&opts.record) {
        bail!(
            "`{}` é um nome que o formulário gerado já usa em TypeScript (`{}`); escolha outro nome para o Record",
            opts.record,
            TS_NAMES.join("`, `")
        );
    }
    let mut with_owner = opts.fields.to_vec();
    if owner == Owner::SignedInUser {
        with_owner = owner_fields(root, opts.fields)?;
    }
    let opts = &DataOpts { fields: &with_owner, ..*opts };
    let (mut plan, names, fields) = plan_record(root, opts, now, "scaffold")?;
    let access = match owner {
        Owner::Nobody => access(&plan, root, &names)?,
        Owner::SignedInUser => Access::Owned,
    };
    // O formulário e o corpo das escritas: sem o dono, que vem da sessão.
    let form_fields: Vec<Field> = match access {
        Access::Owned => fields.iter().filter(|f| f.name != super::owned::OWNER_FIELD).cloned().collect(),
        _ => fields.clone(),
    };

    let refs = match access {
        Access::Owned => super::owned::references(root, &names, &form_fields)?,
        _ => Vec::new(),
    };
    let actions_rel = format!("src/features/{}/actions.rs", names.slice);
    let current = plan.current(root, &actions_rel)?;
    if let Some(existing) = &current {
        check_conflicts(existing, &names, &actions_rel)?;
    }
    let (imports, code) = match access {
        Access::Owned => {
            let targets = reference_targets(root, &form_fields)?;
            (
                super::owned::action_imports(&names, &form_fields, &targets, &refs),
                super::owned::actions(&names, &form_fields, &refs, &functions(&names)),
            )
        }
        _ => (action_imports(&names, access), actions(&names, access)),
    };
    let mut content = merge(current.as_deref(), &imports, &code);
    if current.is_none() {
        let note = if access == Access::Owned { super::owned::ACTIONS_NOTE } else { ACTIONS_NOTE };
        content = format!("{note}\n{content}");
    }
    plan.put(root, &actions_rel, content);

    plan_policy(&mut plan, root, &names, ExistingPolicy::Refuse, access)?;
    plan_target_scopes(&mut plan, root, &names, &refs)?;
    declare_modules(&mut plan, root, &names.slice, &["mod actions;"])?;

    let dir = format!("web/src/pages/{}", names.table);
    plan.create(root, &format!("{dir}/Index.tsx"), index_page(&names, &fields))?;
    plan.create(root, &format!("{dir}/Show.tsx"), show_page(&names, &fields))?;
    plan.create(root, &format!("{dir}/New.tsx"), new_page(&names))?;
    plan.create(root, &format!("{dir}/Edit.tsx"), edit_page(&names))?;
    plan.create(root, &form_rel(&names), form_component(&names, &form_fields, access))?;
    let (label, route) = (names.table.to_title_case(), format!("routes.{}.index()", names.table));
    if let Some(nav) = plan.current(root, NAV_TS)?.and_then(|text| with_nav_link(&text, &label, &route)) {
        plan.put(root, NAV_TS, nav);
    }

    let test = match access {
        Access::Owned => super::owned::test(&names, &form_fields, &refs, opts.crate_name),
        _ => test(&names, &fields, opts.crate_name, access),
    };
    plan_test(&mut plan, root, &names, test)?;
    Ok(plan)
}

/// O `nav.ts` com o link `route` (`routes.products.index()`) acima da marca `rors:nav` (ADRs
/// 0316 e 0317), e o import das rotas se ainda não existe. `None` sem a marca (o projeto tirou o
/// menu do gerador) ou com o link já lá.
pub(super) fn with_nav_link(text: &str, label: &str, route: &str) -> Option<String> {
    if text.matches(NAV_MARK).count() != 1 || text.contains(route) {
        return None;
    }
    let link = format!("  {{ label: \"{label}\", href: {route} }},\n");
    let mut out = text.replacen(NAV_MARK, &format!("{link}{NAV_MARK}"), 1);
    if !out.contains(NAV_ROUTES_IMPORT) {
        // Logo depois do primeiro bloco de imports.
        out = match out.split_once("\n\n") {
            Some((imports, rest)) => format!("{imports}\n{NAV_ROUTES_IMPORT}\n{rest}"),
            None => format!("{NAV_ROUTES_IMPORT}{out}"),
        };
    }
    Some(out)
}

/// Os campos com o dono (`user:references`) no começo, se ainda não estiver lá. Exige a fatia
/// `accounts` do `rors generate auth`.
fn owner_fields(root: &Path, fields: &[String]) -> Result<Vec<String>> {
    let accounts = std::fs::read_to_string(root.join("src/features/accounts/mod.rs")).unwrap_or_default();
    if !accounts.contains("current_user") {
        bail!("`--owner` liga cada registro ao usuário logado e exige contas: rode `rors generate auth` antes");
    }
    let owner = super::owned::OWNER_FIELD;
    match fields.iter().find(|f| f.split(':').next() == Some(owner)) {
        Some(field) if field.split(':').nth(1) == Some("references") && !field.contains(":null") => Ok(fields.to_vec()),
        Some(field) => bail!(
            "com `--owner`, o campo `{owner}` é o dono (`{owner}:references`, obrigatório); `{field}` não serve. \
             Tire-o dos argumentos ou renomeie-o"
        ),
        None => Ok(std::iter::once(format!("{owner}:references")).chain(fields.iter().cloned()).collect()),
    }
}

/// `(Record, fatia)` de cada referência.
fn reference_targets(root: &Path, fields: &[Field]) -> Result<Vec<(String, String)>> {
    let mut targets = Vec::new();
    for field in fields {
        if let Kind::References { target, .. } = &field.kind
            && let Some(slice) = super::find_record(root, target)?
        {
            targets.push((target.clone(), slice));
        }
    }
    Ok(targets)
}

/// O que fazer quando a fatia já tem a policy `manage_<record>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExistingPolicy {
    /// O scaffold gera as actions de escrita: uma policy com o mesmo nome é conflito.
    Refuse,
    /// A API aplica a mesma regra das páginas: reaproveita a policy que já existe.
    Reuse,
}

/// Quem pode chamar as actions de escrita geradas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    /// Projeto sem `rors generate auth`: a policy recebe só o `Ctx`.
    Anyone,
    /// Projeto com a fatia `accounts`: a action exige login (`current_user`, `401` sem ele) e a
    /// policy recebe o `User` (ADR 0066, lacuna 3).
    SignedIn,
    /// `scaffold --owner`: login, e cada registro é do usuário logado; a policy recebe o `User`
    /// e o registro (ADR 0071).
    Owned,
}

impl Access {
    /// `session: Session, ` nas actions de escrita.
    pub(super) fn session_param(self) -> &'static str {
        match self {
            Self::Anyone => "",
            Self::SignedIn | Self::Owned => "session: Session, ",
        }
    }

    /// As linhas que abrem cada action de escrita: login, se houver, e a policy.
    pub(super) fn guard(self, policy: &str) -> String {
        match self {
            Self::Anyone => format!("authorize!({policy}(&ctx))?;"),
            Self::SignedIn | Self::Owned => {
                format!("let user = current_user(&ctx, &session).await?;\n    authorize!({policy}(&ctx, &user))?;")
            }
        }
    }

    /// Os `use` extras das actions.
    pub(super) fn action_imports(self) -> Vec<String> {
        match self {
            Self::Anyone => Vec::new(),
            Self::SignedIn | Self::Owned => vec![ACCOUNTS_CURRENT_USER.to_owned()],
        }
    }
}

const ACCOUNTS_CURRENT_USER: &str = "use crate::features::accounts::current_user;";
const ACCOUNTS_USER: &str = "use crate::features::accounts::User;";

/// O modo das actions geradas. Uma policy `manage_<record>` que já existe decide pela assinatura
/// dela (a API a reaproveita); senão, decide a fatia `accounts` do `rors generate auth`.
pub(super) fn access(plan: &Plan, root: &Path, names: &Names) -> Result<Access> {
    let policies_rel = format!("src/features/{}/policies.rs", names.slice);
    let head = format!("fn {}(", policy_fn(names));
    if let Some(current) = plan.current(root, &policies_rel)?
        && let Some(at) = current.find(&head)
    {
        let signature = current.get(at..).and_then(|rest| rest.split(')').next()).unwrap_or_default();
        return Ok(if signature.contains(&format!("&{}", names.record)) {
            Access::Owned
        } else if signature.contains("User") {
            Access::SignedIn
        } else {
            Access::Anyone
        });
    }
    let accounts = plan.current(root, "src/features/accounts/mod.rs")?;
    Ok(if accounts.is_some_and(|m| m.contains("current_user")) { Access::SignedIn } else { Access::Anyone })
}

/// Cria ou estende `policies.rs` com `manage_<record>` e declara `mod policies;` na fatia.
pub(super) fn plan_policy(
    plan: &mut Plan,
    root: &Path,
    names: &Names,
    existing: ExistingPolicy,
    access: Access,
) -> Result<()> {
    let policies_rel = format!("src/features/{}/policies.rs", names.slice);
    let current = plan.current(root, &policies_rel)?;
    if current.as_deref().is_some_and(|c| c.contains(&format!("fn {}(", policy_fn(names)))) {
        if existing == ExistingPolicy::Refuse {
            bail!("a função `{}` já existe em {policies_rel}", policy_fn(names));
        }
    } else {
        let text = match access {
            Access::Owned => super::owned::policy(names),
            _ => policy(names, access),
        };
        plan.put(root, &policies_rel, add_policy(current.as_deref(), &text, names, access));
    }
    if access == Access::Owned {
        plan_owner_scope(plan, root, names)?;
    }
    declare_modules(plan, root, &names.slice, &["mod policies;"])
}

/// A `<Alvo>Policy` de cada referência a um Record com dono (ADR 0378): a action lê o alvo pelo
/// escopo dele, e um alvo de um `scaffold --owner` anterior ao ADR 0377 ainda não a tem.
pub(super) fn plan_target_scopes(
    plan: &mut Plan,
    root: &Path,
    names: &Names,
    refs: &[super::owned::Reference],
) -> Result<()> {
    for target in super::owned::owned_targets(refs) {
        plan_owner_scope(plan, root, &Names::new(target, Some(&names.slice))?)?;
    }
    Ok(())
}

/// Acrescenta a `<Record>Policy` com o `scope` do dono (ADR 0377), se o `policies.rs` ainda não
/// a tem: também num `policies.rs` de um `scaffold --owner` anterior, que a API reaproveita.
pub(super) fn plan_owner_scope(plan: &mut Plan, root: &Path, names: &Names) -> Result<()> {
    let policies_rel = format!("src/features/{}/policies.rs", names.slice);
    let current = plan.current(root, &policies_rel)?.unwrap_or_default();
    if current.contains(&format!("pub struct {}Policy", names.record)) {
        return Ok(());
    }
    let imports = [format!("use super::records::{{{}, {}}};", names.record, names.table)];
    let with_imports = merge(Some(&current), &imports, "");
    let with_imports = with_imports.trim_end();
    let scope = super::owned::scope(names);
    let text = match with_imports.find("#[cfg(test)]") {
        Some(at) => {
            let (before, after) = with_imports.split_at(at);
            format!(
                "{}

{scope}
{after}
",
                before.trim_end()
            )
        }
        None => format!(
            "{with_imports}

{scope}"
        ),
    };
    plan.put(root, &policies_rel, text);
    Ok(())
}

/// Função usada pelas policies geradas, com o teste dela, uma vez por `policies.rs`.
const LOCAL_DEVELOPMENT: &str = r#"/// Liberado só num build de depuração (`cargo run`, `cargo test`) em `development` ou `test`: o
/// padrão das policies geradas até a regra ser escrita. Em todo build `--release` nega, mesmo sem
/// `RORS_ENV` (que cai em `development`). Apague-a quando nenhuma policy a usar.
fn local_development(env: &str) -> bool {
    cfg!(debug_assertions) && matches!(env, "development" | "test")
}
"#;

const LOCAL_DEVELOPMENT_TEST: &str = r#"#[cfg(test)]
mod generated_policy_tests {
    use super::local_development;

    #[test]
    fn generated_policies_deny_writes_outside_local_development() {
        for env in ["production", "staging", "homologacao", ""] {
            assert!(!local_development(env), "`{env}` precisa negar");
        }
        assert!(local_development("development") && local_development("test"));
    }
}
"#;

/// `policies.rs` com a policy nova: antes do primeiro módulo de teste (o clippy recusa itens
/// depois dele) e, na primeira vez, com `local_development` e o teste dela.
fn add_policy(current: Option<&str>, policy: &str, names: &Names, access: Access) -> String {
    let mut imports = vec!["use rors::prelude::*;".to_owned()];
    if matches!(access, Access::SignedIn | Access::Owned) {
        imports.push(ACCOUNTS_USER.to_owned());
    }
    if access == Access::Owned {
        // `Record` para a policy do dono e a tabela para o escopo dele (ADR 0377).
        imports.push(format!("use super::records::{{{}, {}}};", names.record, names.table));
    }
    let Some(current) = current else {
        if access == Access::Owned {
            // A regra do dono já está escrita: sem `local_development`, que ficaria sem uso.
            return format!("{POLICIES_NOTE}\n{}", merge(None, &imports, policy));
        }
        return format!(
            "{POLICIES_NOTE}\n{}\n{LOCAL_DEVELOPMENT}\n{LOCAL_DEVELOPMENT_TEST}",
            merge(None, &imports, policy)
        );
    };
    let with_imports = merge(Some(current), &imports, "");
    let with_imports = with_imports.trim_end();
    let has_helper = with_imports.contains("fn local_development(") || access == Access::Owned;
    let items = if has_helper { policy.to_owned() } else { format!("{policy}\n{LOCAL_DEVELOPMENT}") };
    let tests = if has_helper { "" } else { LOCAL_DEVELOPMENT_TEST };
    match with_imports.find("#[cfg(test)]") {
        Some(at) => {
            let (before, after) = with_imports.split_at(at);
            let tests = if tests.is_empty() { String::new() } else { format!("{tests}\n") };
            format!("{}\n\n{items}\n{tests}{after}\n", before.trim_end())
        }
        None if tests.is_empty() => format!("{with_imports}\n\n{items}"),
        None => format!("{with_imports}\n\n{items}\n{tests}"),
    }
}

/// Acrescenta `mod x;` ao `mod.rs` da fatia, se ainda não estiver lá (público ou não).
pub(super) fn declare_modules(plan: &mut Plan, root: &Path, slice: &str, lines: &[&str]) -> Result<()> {
    let mod_rel = format!("src/features/{slice}/mod.rs");
    let mut module = plan.current(root, &mod_rel)?.unwrap_or_default();
    for line in lines {
        let public = format!("pub {line}");
        if !module.lines().any(|l| l.trim() == *line || l.trim() == public) {
            module = append_line(&module, line, "mod ");
        }
    }
    plan.put(root, &mod_rel, module);
    Ok(())
}

fn check_conflicts(existing: &str, names: &Names, rel: &str) -> Result<()> {
    for route in ["index", "new", "create", "show", "edit", "update", "delete"] {
        if existing.contains(&format!("name = \"{}.{route}\"", names.table)) {
            bail!("a rota `{}.{route}` já existe em {rel}; use `--in <outra_fatia>`", names.table);
        }
    }
    for function in functions(names) {
        if existing.contains(&format!("fn {function}(")) {
            bail!("a função `{function}` já existe em {rel}");
        }
    }
    for item in [super::render::page_struct(names), index_props(names), record_props(names), new_props(names)] {
        if declares_struct(existing, &item) {
            bail!("o struct `{item}` já existe em {rel}");
        }
    }
    Ok(())
}

/// Nomes das sete funções, na ordem da tabela REST do docs/08.
pub(super) fn functions(names: &Names) -> [String; 7] {
    let Names { table, var, .. } = names;
    [
        format!("list_{table}"),
        format!("new_{var}"),
        format!("create_{var}"),
        format!("show_{var}"),
        format!("edit_{var}"),
        format!("update_{var}"),
        format!("delete_{var}"),
    ]
}

pub(super) fn index_props(names: &Names) -> String {
    format!("{}IndexProps", names.table.to_upper_camel_case())
}

pub(super) fn record_props(names: &Names) -> String {
    format!("{}Props", names.record)
}

pub(super) fn new_props(names: &Names) -> String {
    format!("New{}Props", names.record)
}

pub(super) fn policy_fn(names: &Names) -> String {
    format!("manage_{}", names.var)
}

fn form_rel(names: &Names) -> String {
    format!("web/src/components/{}/{}Form.tsx", names.table, names.record)
}

/// Aviso no topo de um `actions.rs` novo.
const ACTIONS_NOTE: &str = "//! Páginas e actions geradas por `rors generate scaffold`.
//!
//! Atenção: as leituras (`GET`) são públicas. As que alteram dados chamam `authorize!` com a
//! policy de `policies.rs`, que só libera em `development` e `test` até você escrever a regra.
";

const POLICIES_NOTE: &str = "//! Quem pode fazer o quê nesta fatia (ADR 0025). Uma policy é uma função que devolve
//! `Decision`; as actions a aplicam com `authorize!(..)?;`.
";

fn action_imports(names: &Names, access: Access) -> Vec<String> {
    let mut imports = vec![
        "use rors::prelude::*;".to_owned(),
        "use serde::{Deserialize, Serialize};".to_owned(),
        format!("use super::policies::{};", policy_fn(names)),
        format!("use super::records::{{{0}, {0}Form, {0}Id, {1}}};", names.record, names.table),
    ];
    imports.extend(access.action_imports());
    imports
}

fn actions(names: &Names, access: Access) -> String {
    let Names { record, var, table, path, .. } = names;
    let page = super::render::page_struct(names);
    let index = index_props(names);
    let props = record_props(names);
    let new = new_props(names);
    let guard = access.guard(&policy_fn(names));
    let session = access.session_param();
    let [list, new_fn, create, show, edit, update, delete] = functions(names);
    format!(
        r#"/// `?page=` (a partir de 1) e `?per_page=` (padrão 20) da lista.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct {page} {{
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}}

/// Props da página `{table}/Index`.
#[derive(Debug, Serialize, Contract)]
pub struct {index} {{
    pub page: Paginated<{record}>,
}}

/// Props das páginas `{table}/Show` e `{table}/Edit`.
#[derive(Debug, Serialize, Contract)]
pub struct {props} {{
    pub {var}: {record},
}}

/// Props da página `{table}/New`.
#[derive(Debug, Serialize, Contract)]
pub struct {new} {{}}

/// Lista paginada (`web/src/pages/{table}/Index.tsx`).
#[action(GET "/{path}", name = "{table}.index")]
pub async fn {list}(ctx: Ctx, Query(params): Query<{page}>) -> Result<Page> {{
    let page = {record}::query()
        .order({table}::id.asc())
        .paginate(params.page.unwrap_or(1), params.per_page.unwrap_or(20), &ctx.db())
        .await?;
    Ok(Page::new("{table}/Index", {index} {{ page }}))
}}

/// Formulário de cadastro (`web/src/pages/{table}/New.tsx`).
#[action(GET "/{path}/new", name = "{table}.new")]
pub async fn {new_fn}() -> Page {{
    Page::new("{table}/New", {new} {{}})
}}

#[action(POST "/{path}", name = "{table}.create")]
pub async fn {create}(ctx: Ctx, {session}flash: Flash, body: Body<{record}Form>) -> Result<Created<{record}>> {{
    {guard}
    let form = body.parse()?;
    let {var} = {record}::create(form, &ctx.db()).await?;
    let location = format!("/{path}/{{}}", {var}.id);
    flash.notice("Registro criado.")?;
    Ok(Created::new({var}).at(location))
}}

/// Detalhe (`web/src/pages/{table}/Show.tsx`).
#[action(GET "/{path}/{{id}}", name = "{table}.show")]
pub async fn {show}(ctx: Ctx, Path(id): Path<{record}Id>) -> Result<Page> {{
    let {var} = {record}::find(id, &ctx.db()).await?;
    Ok(Page::new("{table}/Show", {props} {{ {var} }}))
}}

/// Formulário de alteração (`web/src/pages/{table}/Edit.tsx`).
#[action(GET "/{path}/{{id}}/edit", name = "{table}.edit")]
pub async fn {edit}(ctx: Ctx, Path(id): Path<{record}Id>) -> Result<Page> {{
    let {var} = {record}::find(id, &ctx.db()).await?;
    Ok(Page::new("{table}/Edit", {props} {{ {var} }}))
}}

#[action(PATCH "/{path}/{{id}}", name = "{table}.update")]
pub async fn {update}(
    ctx: Ctx,
    {session}flash: Flash,
    Path(id): Path<{record}Id>,
    body: Body<{record}Form>,
) -> Result<Json<{record}>> {{
    {guard}
    let form = body.parse()?;
    let db = ctx.db();
    let mut {var} = {record}::find(id, &db).await?;
    {var}.update(form, &db).await?;
    flash.notice("Registro atualizado.")?;
    Ok(Json({var}))
}}

#[action(DELETE "/{path}/{{id}}", name = "{table}.delete")]
pub async fn {delete}(ctx: Ctx, {session}flash: Flash, Path(id): Path<{record}Id>) -> Result<NoContent> {{
    {guard}
    let db = ctx.db();
    {record}::find(id, &db).await?.delete(&db).await?;
    flash.notice("Registro apagado.")?;
    Ok(NoContent)
}}
"#
    )
}

fn policy(names: &Names, access: Access) -> String {
    let Names { record, var, .. } = names;
    let function = policy_fn(names);
    let common = format!(
        r#"/// Quem pode criar, alterar e apagar `{record}`.
///
/// Padrão gerado: liberado só num build de depuração (`cargo run`, `cargo test`) rodando em
/// `development` ou `test`, para o CRUD funcionar logo. Em qualquer outro ambiente e em todo
/// build `--release`, mesmo sem `RORS_ENV`, é negado (`403`, `RORS-SEC-021`) até você escrever a
/// regra; o `rors verify` avisa enquanto o motivo `{var}_policy_not_written` estiver aqui."#
    );
    match access {
        Access::Anyone => format!(
            r#"{common} Com
/// `rors generate auth`, receba o usuário de `current_user(&ctx, &session).await?` e decida pelo
/// dono ou pelo papel.
pub fn {function}(ctx: &Ctx) -> Decision {{
    Decision::from(local_development(ctx.env())).with_reason("{var}_policy_not_written")
}}
"#
        ),
        // `Owned` usa `owned::policy`; o braço só mantém o `match` completo.
        Access::SignedIn | Access::Owned => format!(
            r#"{common} As
/// actions já exigem login (`401` sem ele): decida pelo dono ou pelo papel de `user`.
pub fn {function}(ctx: &Ctx, _user: &User) -> Decision {{
    Decision::from(local_development(ctx.env())).with_reason("{var}_policy_not_written")
}}
"#
        ),
    }
}

// -------------------------------------------------------------------------------------------
// Páginas
// -------------------------------------------------------------------------------------------

fn label(field: &Field) -> String {
    field.name.to_title_case()
}

/// Valor de um campo para exibição (`record` é a variável TS).
fn display(record: &str, field: &Field) -> String {
    let value = format!("{record}.{}", field.column());
    match (&field.kind, field.nullable) {
        (Kind::Boolean, false) => format!("{{{value} ? \"sim\" : \"não\"}}"),
        (Kind::Boolean, true) => format!("{{{value} === null ? \"—\" : {value} ? \"sim\" : \"não\"}}"),
        (_, true) => format!("{{{value} ?? \"—\"}}"),
        (_, false) => format!("{{{value}}}"),
    }
}

fn index_page(names: &Names, fields: &[Field]) -> String {
    let Names { record, var, table, .. } = names;
    let title = table.to_title_case();
    let shown: Vec<&Field> = fields.iter().take(INDEX_COLUMNS).collect();
    let heads: String =
        shown.iter().map(|f| format!("              <th className=\"p-2\">{}</th>\n", label(f))).collect();
    let cells: String =
        shown.iter().map(|f| format!("                <td className=\"p-2\">{}</td>\n", display(var, f))).collect();
    let props = index_props(names);
    format!(
        r#"import {{ Link }} from "@rors/react";
import type {{ {props} }} from "@/generated/contracts";
import {{ routes }} from "@/generated/routes";

/** Lista de `{record}` (gerado por `rors generate scaffold`). */
export default function Index({{ page }}: {props}) {{
  return (
    <main className="mx-auto max-w-4xl p-8">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold">{title}</h1>
        <Link href={{routes.{table}.new()}} className="rounded bg-black px-3 py-2 text-white">
          Novo
        </Link>
      </div>
      {{page.items.length === 0 ? (
        <p className="mt-6 text-gray-600">Nenhum registro ainda.</p>
      ) : (
        <table className="mt-6 w-full text-left text-sm">
          <thead>
            <tr>
              <th className="p-2">#</th>
{heads}              <th className="p-2" />
            </tr>
          </thead>
          <tbody>
            {{page.items.map(({var}) => (
              <tr key={{{var}.id}} className="border-t">
                <td className="p-2">
                  <Link href={{routes.{table}.show({{ id: {var}.id }})}}>{{{var}.id}}</Link>
                </td>
{cells}                <td className="p-2 text-right">
                  <Link href={{routes.{table}.edit({{ id: {var}.id }})}}>Editar</Link>
                </td>
              </tr>
            ))}}
          </tbody>
        </table>
      )}}
      {{page.total_pages > 1 && (
        <nav className="mt-6 flex gap-4 text-sm">
          {{page.page > 1 && <Link href={{routes.{table}.index({{ page: page.page - 1 }})}}>Anterior</Link>}}
          <span>
            Página {{page.page}} de {{page.total_pages}}
          </span>
          {{page.page < page.total_pages && <Link href={{routes.{table}.index({{ page: page.page + 1 }})}}>Próxima</Link>}}
        </nav>
      )}}
    </main>
  );
}}
"#
    )
}

fn show_page(names: &Names, fields: &[Field]) -> String {
    let Names { record, var, table, .. } = names;
    let props = record_props(names);
    let rows: String = fields
        .iter()
        .map(|f| {
            format!("        <dt className=\"font-medium\">{}</dt>\n        <dd>{}</dd>\n", label(f), display(var, f))
        })
        .collect();
    format!(
        r#"import {{ Link, useForm }} from "@rors/react";
import {{ Errors }} from "@/components/{table}/{record}Form";
import type {{ {props} }} from "@/generated/contracts";
import {{ routes }} from "@/generated/routes";

/** Detalhe de `{record}` (gerado por `rors generate scaffold`). */
export default function Show({{ {var} }}: {props}) {{
  const remove = useForm(routes.{table}.delete({{ id: {var}.id }}), {{}});

  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">{record} {{{var}.id}}</h1>
      <dl className="mt-6 grid grid-cols-[auto_1fr] gap-x-6 gap-y-2">
{rows}      </dl>
      <div className="mt-6 flex gap-4">
        <Link href={{routes.{table}.edit({{ id: {var}.id }})}}>Editar</Link>
        <Link href={{routes.{table}.index()}}>Voltar</Link>
        <button
          type="button"
          disabled={{remove.processing}}
          className="text-red-600 disabled:opacity-50"
          onClick={{() => {{
            if (window.confirm("Apagar este registro?")) void remove.submit({{ visit: routes.{table}.index() }});
          }}}}
        >
          Apagar
        </button>
      </div>
      <Errors messages={{remove.errors._form}} />
    </main>
  );
}}
"#
    )
}

fn new_page(names: &Names) -> String {
    let Names { record, table, .. } = names;
    format!(
        r#"import {{ Link }} from "@rors/react";
import {{ {record}Form, empty{record} }} from "@/components/{table}/{record}Form";
import {{ routes }} from "@/generated/routes";

/** Cadastro de `{record}` (gerado por `rors generate scaffold`). */
export default function New() {{
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Novo {record}</h1>
      <{record}Form route={{routes.{table}.create()}} initial={{empty{record}}} submitLabel="Criar" />
      <p className="mt-4 text-sm">
        <Link href={{routes.{table}.index()}}>Voltar</Link>
      </p>
    </main>
  );
}}
"#
    )
}

fn edit_page(names: &Names) -> String {
    let Names { record, var, table, .. } = names;
    let props = record_props(names);
    format!(
        r#"import {{ Link }} from "@rors/react";
import {{ {record}Form, formFrom }} from "@/components/{table}/{record}Form";
import type {{ {props} }} from "@/generated/contracts";
import {{ routes }} from "@/generated/routes";

/** Alteração de `{record}` (gerado por `rors generate scaffold`). */
export default function Edit({{ {var} }}: {props}) {{
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Editar {record} {{{var}.id}}</h1>
      <{record}Form route={{routes.{table}.update({{ id: {var}.id }})}} initial={{formFrom({var})}} submitLabel="Salvar" />
      <p className="mt-4 text-sm">
        <Link href={{routes.{table}.show({{ id: {var}.id }})}}>Voltar</Link>
      </p>
    </main>
  );
}}
"#
    )
}

/// Valor inicial de um campo no formulário vazio.
fn empty_value(field: &Field) -> &'static str {
    if field.nullable {
        return "null";
    }
    match field.kind {
        Kind::Integer | Kind::BigInt | Kind::Float | Kind::References { .. } => "0",
        Kind::Boolean => "false",
        _ => "\"\"",
    }
}

/// Valor inicial de um enum obrigatório: o primeiro valor (`"draft"`).
fn empty_enum(field: &Field) -> Option<String> {
    match &field.kind {
        Kind::Enum { values, .. } if !field.nullable => values.first().map(|v| format!("\"{v}\"")),
        _ => None,
    }
}

/// O campo do formulário: `input`, `textarea` ou caixa de seleção, convertendo o valor para o
/// tipo do JSON (número, `null` quando vazio e opcional, RFC 3339 em UTC).
fn input(field: &Field) -> String {
    let c = field.column();
    let value = format!("form.data.{c}");
    let required = if field.nullable { "" } else { "\n            required" };
    let empty = if field.nullable { "null" } else { "\"\"" };
    let (tag, attrs, shown, parsed) = match &field.kind {
        Kind::Text => ("textarea", String::new(), format!("{value} ?? \"\""), "e.target.value".to_owned()),
        Kind::Integer | Kind::BigInt | Kind::References { .. } | Kind::Float => {
            let step = if field.kind == Kind::Float { "any" } else { "1" };
            let parsed = if field.nullable {
                "e.target.value === \"\" ? null : Number(e.target.value)".to_owned()
            } else {
                "Number(e.target.value)".to_owned()
            };
            (
                "input",
                format!("\n            type=\"number\"\n            step=\"{step}\""),
                format!("{value} ?? \"\""),
                parsed,
            )
        }
        Kind::Enum { values, .. } => {
            let blank = if field.nullable { "\n            <option value=\"\">—</option>" } else { "" };
            let options: String =
                values.iter().map(|v| format!("\n            <option value=\"{v}\">{v}</option>")).collect();
            let parsed = if field.nullable {
                format!("e.target.value === \"\" ? null : (e.target.value as NonNullable<typeof {value}>)")
            } else {
                format!("e.target.value as typeof {value}")
            };
            return format!(
                r#"        <label className="block">
          <span className="text-sm font-medium">{label}</span>
          <select{required}
            className="mt-1 w-full rounded border p-2"
            value={{{value} ?? ""}}
            onChange={{(e) => form.setData("{c}", {parsed})}}
          >{blank}{options}
          </select>
          <Errors messages={{form.errors.{c}}} />
        </label>
"#,
                label = label(field)
            );
        }
        Kind::Boolean => {
            return format!(
                r#"        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            checked={{{value} ?? false}}
            onChange={{(e) => form.setData("{c}", e.target.checked)}}
          />
          <span className="text-sm font-medium">{label}</span>
        </label>
        <Errors messages={{form.errors.{c}}} />
"#,
                label = label(field)
            );
        }
        Kind::Date => {
            ("input", "\n            type=\"date\"".to_owned(), format!("{value} ?? \"\""), "e.target.value".to_owned())
        }
        Kind::DateTime => (
            "input",
            "\n            type=\"datetime-local\"".to_owned(),
            format!("({value} ?? \"\").slice(0, 16)"),
            "`${e.target.value}:00Z`".to_owned(),
        ),
        // O scaffold recusa `binary`, `json` e `attachment` antes de chegar aqui; o `uuid` é texto de
        // 36 caracteres.
        Kind::String | Kind::Binary | Kind::Json | Kind::Uuid | Kind::Attachment { .. } => {
            let limit = if field.kind == Kind::Uuid { Some(36) } else { field.limit };
            let max = limit.map(|n| format!("\n            maxLength={{{n}}}")).unwrap_or_default();
            (
                "input",
                format!("\n            type=\"text\"{max}"),
                format!("{value} ?? \"\""),
                "e.target.value".to_owned(),
            )
        }
    };
    let parsed = if matches!(field.kind, Kind::Integer | Kind::BigInt | Kind::References { .. } | Kind::Float) {
        parsed
    } else {
        format!("e.target.value === \"\" ? {empty} : {parsed}")
    };
    let suffix = if field.kind == Kind::DateTime { " (UTC)" } else { "" };
    format!(
        r#"        <label className="block">
          <span className="text-sm font-medium">{label}{suffix}</span>
          <{tag}{attrs}{required}
            className="mt-1 w-full rounded border p-2"
            value={{{shown}}}
            onChange={{(e) => form.setData("{c}", {parsed})}}
          />
          <Errors messages={{form.errors.{c}}} />
        </label>
"#,
        label = label(field)
    )
}

fn form_component(names: &Names, fields: &[Field], access: Access) -> String {
    let Names { record, var, table, .. } = names;
    // Com dono, o corpo é o `<Record>Input`, sem o `user_id`.
    let body = if access == Access::Owned { "Input" } else { "Form" };
    let empty: String = fields
        .iter()
        .map(|f| format!("  {}: {},\n", f.column(), empty_enum(f).unwrap_or_else(|| empty_value(f).to_owned())))
        .collect();
    let from: String = fields.iter().map(|f| format!("    {0}: {var}.{0},\n", f.column())).collect();
    let inputs: String = fields.iter().map(input).collect();
    format!(
        r#"import {{ type Route, router, useForm }} from "@rors/react";
import type {{ {record}, {record}{body} as {record}FormData }} from "@/generated/contracts";
import {{ routes }} from "@/generated/routes";

/** Formulário vazio de `{record}`. */
export const empty{record}: {record}FormData = {{
{empty}}};

/** Os campos editáveis de um `{record}` existente. */
export function formFrom({var}: {record}): {record}FormData {{
  return {{
{from}  }};
}}

interface Props {{
  route: Route;
  initial: {record}FormData;
  submitLabel: string;
}}

/** Formulário de `{record}` (gerado por `rors generate scaffold`): envia JSON e mostra os erros do `422`. */
export function {record}Form({{ route, initial, submitLabel }}: Props) {{
  const form = useForm(route, initial);

  return (
    <form
      className="mt-6 space-y-4"
      onSubmit={{(event) => {{
        event.preventDefault();
        void form.submit({{
          onSuccess: (body) => router.visit(routes.{table}.show({{ id: (body as {record}).id }})),
        }});
      }}}}
    >
      <Errors messages={{form.errors._form}} />
{inputs}      <button
        type="submit"
        disabled={{form.processing}}
        className="rounded bg-black px-4 py-2 text-white disabled:opacity-50"
      >
        {{submitLabel}}
      </button>
    </form>
  );
}}

export function Errors({{ messages }}: {{ messages: string[] | undefined }}) {{
  if (!messages?.length) return null;
  return (
    <ul role="alert" className="mt-1 text-sm text-red-600">
      {{messages.map((message) => (
        <li key={{message}}>{{message}}</li>
      ))}}
    </ul>
  );
}}
"#
    )
}

// -------------------------------------------------------------------------------------------
// Teste
// -------------------------------------------------------------------------------------------

fn test(names: &Names, fields: &[Field], crate_name: &str, access: Access) -> String {
    let Names { record, var, table, path, .. } = names;
    let body = super::render::sample_body(fields);
    let TestAccess { testing, helper, setup, writer, login_test } = test_access(access, &format!("/{path}"), table);
    let mut out = format!(
        r#"//! Páginas e contrato HTTP de `/{path}` (gerado por `rors generate scaffold {record}`).

use rors::axum::body::Body;
use rors::axum::http::{{Request, StatusCode}};
use rors::record::DatabaseAdmin;
{testing}
use serde_json::{{Value, json}};

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {{
    let app = TestApp::new({crate_name}::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}}

/// A página como o Bridge a manda ao navegador numa visita do Inertia.
async fn page(app: &TestApp, uri: &str) -> (StatusCode, Value) {{
    let req = Request::builder().uri(uri).header("X-Inertia", "true").body(Body::empty()).expect("requisição");
    let res = app.request(req).await;
    let status = res.status;
    (status, if status == StatusCode::OK {{ res.json() }} else {{ Value::Null }})
}}

/// Corpo válido de exemplo (fictício).
fn valid() -> Value {{
    {body}
}}
{helper}
#[tokio::test]
async fn the_{table}_pages_render_through_the_bridge() {{
    let app = app().await;
    let (status, index) = page(&app, "/{path}").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(index["component"], "{table}/Index");
    assert_eq!(index["props"]["page"]["total"], 0);
    let (_, new) = page(&app, "/{path}/new").await;
    assert_eq!(new["component"], "{table}/New");
    let (status, _) = page(&app, "/{path}/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}}
{login_test}"#
    );
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;{setup}
    let res = {writer}.post_json("/{path}", &valid()).await;
    // 409 no SQLite; 422 no campo `{column}` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `{column}` 999 não existe: {{}}",
        res.text()
    );
}}
"#,
            name = reference.name,
            column = reference.column(),
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_are_created_shown_edited_and_deleted() {{
    let app = app().await;{setup}
    let created: Value = {writer}.post_json("/{path}", &valid()).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");

    let (_, show) = page(&app, &format!("/{path}/{{id}}")).await;
    assert_eq!(show["component"], "{table}/Show");
    assert_eq!(show["props"]["{var}"], created);
    let (_, edit) = page(&app, &format!("/{path}/{{id}}/edit")).await;
    assert_eq!(edit["component"], "{table}/Edit");
    let (_, index) = page(&app, "/{path}").await;
    assert_eq!(index["props"]["page"]["total"], 1);

    {writer}.patch_json(&format!("/{path}/{{id}}"), &valid()).await.assert_status(StatusCode::OK);
    {writer}.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    let (status, _) = page(&app, &format!("/{path}/{{id}}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}}
"#
        ));
    }
    if let Some(field) = fields.iter().find(|f| f.is_required_string()) {
        let name = &field.name;
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn blank_{name}_is_a_422_with_the_field_error() {{
    let mut body = valid();
    body["{name}"] = json!(" ");
    let app = app().await;{setup}
    let res = {writer}.post_json("/{path}", &body).await;
    let res = res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert!(body["errors"]["{name}"].is_array(), "{{body}}");
}}
"#
        ));
    }
    out
}

/// O que muda nos testes gerados quando as escritas exigem login.
pub(super) struct TestAccess {
    /// O `use rors::testing::…`.
    pub testing: &'static str,
    /// A função `signed_in`, ou nada.
    pub helper: &'static str,
    /// A linha que cria o cliente logado, ou nada.
    pub setup: &'static str,
    /// Quem faz as escritas: `app` ou `client`.
    pub writer: &'static str,
    /// O teste do `401` sem login, ou nada.
    pub login_test: String,
}

pub(super) fn test_access(access: Access, base: &str, table: &str) -> TestAccess {
    match access {
        Access::Anyone => TestAccess {
            testing: "use rors::testing::TestApp;",
            helper: "",
            setup: "",
            writer: "app",
            login_test: String::new(),
        },
        Access::SignedIn | Access::Owned => TestAccess {
            testing: "use rors::testing::{TestApp, TestClient};",
            helper: SIGNED_IN_HELPER,
            setup: "\n    let client = signed_in(&app).await;",
            writer: "client",
            login_test: format!(
                r#"
#[tokio::test]
async fn writing_{table}_needs_a_login() {{
    let app = app().await;
    let res = app.post_json("{base}", &valid()).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED, "{{}}", res.text());
}}
"#
            ),
        },
    }
}

/// Cliente logado dos testes gerados num projeto com `rors generate auth`.
const SIGNED_IN_HELPER: &str = r#"
/// Um cliente logado numa conta nova (fictícia): as escritas exigem login.
async fn signed_in(app: &TestApp) -> TestClient<'_> {
    let client = app.client();
    let account = json!({ "email": "ana@example.com", "password": "cavalo correto bateria grampo" });
    client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED);
    client
}
"#;
