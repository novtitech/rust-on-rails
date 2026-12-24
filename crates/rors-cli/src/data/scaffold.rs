//! `rors generate scaffold` (ADR 0042): o `resource` com páginas pelo Bridge, formulário e
//! policy. Lê e grava pelo mesmo [`Plan`] dos outros geradores: um conflito não deixa o
//! projeto pela metade.

use std::path::Path;

use anyhow::{Result, bail};
use heck::{ToTitleCase, ToUpperCamelCase};

use super::fields::{Field, Kind};
use super::{DataOpts, Names, Plan, add_imports, append_line, declares_struct, merge, plan_record, plan_test};

/// O `@rors/react` do projeto (ADR 0021): sem ele, as páginas não compilam.
const RORS_REACT: &str = "web/src/rors/index.ts";

/// Nomes que o `<Record>Form.tsx` declara ou importa: um Record com o mesmo nome não compila.
const TS_NAMES: [&str; 3] = ["Route", "Props", "Errors"];

/// Aviso da CLI a cada scaffold.
pub const WARNING: &str = "as páginas e leituras (`GET`) geradas são públicas, e as escritas só valem em development e \
     test (build de depuração) até você escrever a policy em policies.rs; o `rors verify` avisa enquanto ela estiver pendente";

/// Aviso da CLI a cada `scaffold` com `attachment`: a limpeza dos órfãos é um job (ADR 0461).
pub const ORPHAN_WARNING: &str = "os uploads órfãos saem pelo job agendado `DiscardOrphan<Record>Files` (`<fatia>/jobs.rs`, \
     todo dia às 04:17 UTC): rode `rors db migrate` (a fila de jobs) e, em produção, o worker (`<app> worker`), senão a \
     limpeza nunca roda. Cada ambiente precisa da própria pasta ou do próprio bucket: a limpeza apaga o que o banco dele \
     não conhece, e para com erro se quase tudo parecer órfão";

/// Os avisos de um `scaffold` com estes campos: o das policies (ou o do dono) e, com
/// `attachment`, o da limpeza dos órfãos.
pub fn warnings(fields: &[String], owner: bool) -> Vec<&'static str> {
    let mut out = vec![if owner { OWNER_WARNING } else { WARNING }];
    if fields.iter().any(|f| f.split(':').nth(1).is_some_and(|kind| kind.starts_with("attachment"))) {
        out.push(ORPHAN_WARNING);
    }
    out
}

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
    let edit_attachment = |f: &&String| {
        let mut parts = f.split(':');
        parts.next() == Some("edit") && parts.next().is_some_and(|kind| kind.starts_with("attachment"))
    };
    if let Some(field) = opts.fields.iter().find(edit_attachment) {
        bail!(
            "o campo `{field}` daria ao download a rota `/<recurso>/{{id}}/edit`, que é a do formulário de \
             alteração; escolha outro nome para o arquivo"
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

    let attachments = form_fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));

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
        _ => (action_imports(&names, access), actions(&names, access, &form_fields)),
    };
    let (mut imports, mut code) = (imports, code);
    if attachments {
        imports.push("use rors::storage::{DirectUpload, Upload, UploadConfirmation, UploadRequest};".to_owned());
        if form_fields.iter().any(|f| matches!(&f.kind, Kind::Attachment { accept, .. } if !accept.is_empty())) {
            imports.push("use rors::storage::FileKind;".to_owned());
        }
        code.push_str(&attachment_actions(&names, &form_fields, access));
    }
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
    // O envio direto ao bucket precisa do `uploadFile` com `DirectRoutes` (ADR 0454).
    let direct = attachments && plan_storage(&mut plan, root)?;
    if attachments {
        plan_orphan_job(&mut plan, root, &names, &form_fields, now)?;
    }
    plan.create(root, &form_rel(&names), form_component(&names, &form_fields, access, direct))?;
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

fn actions(names: &Names, access: Access, fields: &[Field]) -> String {
    let Names { record, var, table, path, .. } = names;
    // Com `attachment`, o arquivo que sai do registro é descartado depois da gravação (ADR 0441).
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    let discard = format!("discard_replaced_{table}_files");
    let (keep, after_update) = if files {
        (format!("let before = {var}.clone();\n    "), format!("\n    {discard}(&ctx, &before, Some(&{var})).await;"))
    } else {
        (String::new(), String::new())
    };
    let delete_body = if files {
        format!(
            "let {var} = {record}::find(id, &db).await?;\n    {var}.clone().delete(&db).await?;\n    \
             {discard}(&ctx, &{var}, None).await;"
        )
    } else {
        format!("{record}::find(id, &db).await?.delete(&db).await?;")
    };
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
    {keep}{var}.update(form, &db).await?;{after_update}
    flash.notice("Registro atualizado.")?;
    Ok(Json({var}))
}}

#[action(DELETE "/{path}/{{id}}", name = "{table}.delete")]
pub async fn {delete}(ctx: Ctx, {session}flash: Flash, Path(id): Path<{record}Id>) -> Result<NoContent> {{
    {guard}
    let db = ctx.db();
    {delete_body}
    flash.notice("Registro apagado.")?;
    Ok(NoContent)
}}
"#
    )
}

/// A limpeza dos uploads órfãos (ADR 0461): `discard_orphan_<tabela>_files` e o job agendado
/// que a chama todo dia, em `<fatia>/jobs.rs`, com a fila de jobs ligada (`.jobs()` e a
/// migration `create_rors_jobs`) se o projeto ainda não a tem.
fn plan_orphan_job(plan: &mut Plan, root: &Path, names: &Names, fields: &[Field], now: u64) -> Result<()> {
    let jobs = format!("src/features/{}/jobs.rs", names.slice);
    let imports: Vec<String> = super::job::IMPORTS
        .iter()
        .map(|i| (*i).to_owned())
        .chain([format!("use super::records::{{{}, {}}};", names.record, names.table)])
        .collect();
    let code = match plan.current(root, &jobs)? {
        Some(current) => add_imports(&current, &imports),
        None => add_imports(ORPHAN_JOBS_HEADER, &imports),
    };
    let job = orphan_job_name(names);
    if code.contains(&format!("pub struct {job};")) {
        bail!("`{job}` já existe em {jobs}; nada foi alterado");
    }
    plan.put(root, &jobs, format!("{}\n{}", code.trim_end(), orphan_job(names, fields)));
    let slice_mod = format!("src/features/{}/mod.rs", names.slice);
    let current = plan.current(root, &slice_mod)?.unwrap_or_default();
    if !current.lines().any(|l| matches!(l.trim(), "pub mod jobs;" | "mod jobs;")) {
        plan.put(root, &slice_mod, append_line(&current, "pub mod jobs;", "pub mod "));
    }
    super::job::plan_job_queue(plan, root, now, "rors generate scaffold")?;
    Ok(())
}

/// O topo de um `jobs.rs` criado pelo scaffold.
const ORPHAN_JOBS_HEADER: &str = r"//! Jobs da fatia (o de limpeza gerado por `rors generate scaffold`; outros, por `rors generate
//! job`). O worker (`<app> worker`, ou o `serve` com `jobs.worker_in_server`) executa os jobs
//! enfileirados e os agendados; veja docs/03 e o ADR 0022.

use rors::prelude::*;
use serde::{Deserialize, Serialize};
";

fn orphan_job_name(names: &Names) -> String {
    format!("DiscardOrphan{}Files", names.record)
}

/// O código da limpeza dos órfãos de `names`: uma página de cada prefixo por vez, e só os
/// arquivos mais velhos que o prazo vão ao banco, numa consulta `IN` (ADR 0461). A trava para a
/// limpeza quando a maioria dos arquivos antigos não tem registro: é o sinal de um banco e de
/// um storage de ambientes diferentes, e não de uploads abandonados.
fn orphan_job(names: &Names, fields: &[Field]) -> String {
    let Names { record, table, .. } = names;
    let upper = table.to_uppercase();
    let (age, guard) = (format!("{upper}_ORPHAN_AGE"), format!("{upper}_ORPHAN_GUARD"));
    let job = orphan_job_name(names);
    let attachments: Vec<&Field> = fields.iter().filter(|f| matches!(f.kind, Kind::Attachment { .. })).collect();
    let labels = attachments.iter().map(|f| format!("`{}`", f.name)).collect::<Vec<_>>().join(" e ");
    let (mut helpers, mut calls) = (String::new(), Vec::new());
    for field in &attachments {
        let Kind::Attachment { prefix, .. } = &field.kind else { continue };
        let column = field.column();
        // Uma coluna `NULL` volta como `Option`: os registros sem arquivo não contam.
        let flatten = if field.nullable {
            "\n                .into_iter()\n                .flatten()\n                .collect()"
        } else {
            ""
        };
        let helper = format!("discard_orphan_{table}_{}_files", field.name);
        calls.push(format!("{helper}(ctx, cutoff).await"));
        helpers.push_str(&format!(
            r#"
/// Os órfãos de `{name}`, em `{prefix}/`: uma página por vez, e só os arquivos mais velhos que
/// `cutoff` vão ao banco. Um arquivo que não sai não para os outros: o erro volta no fim.
async fn {helper}(ctx: &Ctx, cutoff: std::time::SystemTime) -> Result<usize, JobError> {{
    let (storage, db) = (ctx.storage(), ctx.db());
    let (mut after, mut failure): (Option<String>, Option<JobError>) = (None, None);
    let (mut old_total, mut orphan_total, mut discarded) = (0, 0, 0);
    loop {{
        let page = storage.list("{prefix}", after.as_deref(), 500).await?;
        let old: Vec<&StorageKey> = page
            .entries
            .iter()
            .filter(|entry| entry.modified.is_some_and(|modified| modified < cutoff))
            .map(|entry| &entry.key)
            .collect();
        if !old.is_empty() {{
            // Com `soft_delete`, o registro apagado ainda pode voltar com o arquivo dele.
            let used: Vec<String> = {record}::query()
                .with_deleted()
                .filter({table}::{column}.eq_any(old.iter().map(|key| key.to_string())))
                .select({table}::{column})
                .all(&db)
                .await?{flatten};
            let orphans: Vec<&StorageKey> =
                old.iter().copied().filter(|key| !used.iter().any(|u| u == key.as_str())).collect();
            (old_total, orphan_total) = (old_total + old.len(), orphan_total + orphans.len());
            check_{table}_orphan_share("{prefix}", old_total, orphan_total)?;
            for key in orphans {{
                match storage.delete(key).await {{
                    Ok(true) => discarded += 1,
                    Ok(false) => {{}}
                    Err(error) => failure = Some(error.into()),
                }}
            }}
        }}
        match page.next {{
            Some(next) => after = Some(next),
            None => return failure.map_or(Ok(discarded), Err),
        }}
    }}
}}
"#,
            name = field.name,
        ));
    }
    // Um campo devolve o resultado da função dele; mais de um soma (`Ok(a? + b?)`).
    let total = match calls.as_slice() {
        [one] => one.clone(),
        many => format!("Ok({})", many.iter().map(|c| format!("{c}?")).collect::<Vec<_>>().join(" + ")),
    };
    format!(
        r#"
/// Idade a partir da qual um arquivo de `{table}` que nenhum registro aponta sai do storage: o
/// upload que ainda vai entrar num formulário tem esse prazo para virar registro (ADR 0461).
pub const {age}: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Quantos arquivos antigos sem registro a limpeza aceita antes de conferir a proporção: acima
/// disso, se mais da metade dos arquivos antigos não tem registro, ela para sem apagar o resto.
/// É o que acontece com um banco vazio, restaurado ou de outro ambiente apontando para este
/// storage (cada ambiente precisa da própria pasta ou do próprio bucket). Se os órfãos são
/// esperados (um ataque que encheu o storage, por exemplo), aumente o valor (ADR 0461).
pub const {guard}: usize = 100;

/// Apaga do storage os arquivos de {labels} que nenhum `{record}` aponta e que, em `now`, têm
/// mais de [`{age}`]: os enviados e nunca gravados num registro, e os que um descarte não
/// conseguiu apagar. Devolve quantos apagou (ADR 0461). Se outra tabela também aponta estes
/// arquivos, inclua a coluna dela na consulta.
///
/// # Errors
///
/// A falha do storage ou do banco, e a trava de [`{guard}`]: o job volta à fila e tenta de
/// novo, e `jobs failed` mostra a mensagem.
pub async fn discard_orphan_{table}_files(ctx: &Ctx, now: std::time::SystemTime) -> Result<usize, JobError> {{
    let Some(cutoff) = now.checked_sub({age}) else {{
        return Ok(0);
    }};
    {total}
}}

/// A trava de [`{guard}`], com o que foi visto até agora em `prefix`.
fn check_{table}_orphan_share(prefix: &str, old: usize, orphans: usize) -> Result<(), JobError> {{
    if orphans > {guard} && orphans.saturating_mul(2) > old {{
        return Err(JobError::new(format!(
            "a limpeza de `{{prefix}}` parou: {{orphans}} de {{old}} arquivos com mais de um dia não têm registro. \
             Confira se o banco e o storage são do mesmo ambiente; se os órfãos são esperados, aumente `{guard}`"
        )));
    }}
    Ok(())
}}
{helpers}
/// Job agendado que roda [`discard_orphan_{table}_files`] todo dia às 04:17 (UTC); o agendador
/// o enfileira uma vez por horário (ADR 0461).
#[derive(Debug, Default, Serialize, Deserialize, Job)]
#[job(cron = "17 4 * * *")]
pub struct {job};

impl Perform for {job} {{
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {{
        discard_orphan_{table}_files(&ctx, std::time::SystemTime::now()).await?;
        Ok(())
    }}
}}
"#
    )
}

/// O `use` e os testes da limpeza dos órfãos (ADR 0461): um arquivo sem registro em cada
/// prefixo (na pasta de um usuário, com dono) fica enquanto é recente, sai depois do prazo, e
/// o job roda da fila; e a trava para a limpeza quando quase tudo é órfão.
pub(super) fn orphan_test(names: &Names, fields: &[Field], crate_name: &str, owner_folder: bool) -> (String, String) {
    let Names { table, slice, .. } = names;
    let upper = table.to_uppercase();
    let (age, guard) = (format!("{upper}_ORPHAN_AGE"), format!("{upper}_ORPHAN_GUARD"));
    let job = orphan_job_name(names);
    let use_line = format!(
        "use rors::jobs::Job as _;\nuse {crate_name}::features::{slice}::jobs::{{{job}, {age}, {guard}, discard_orphan_{table}_files}};\n"
    );
    let folder = if owner_folder { "/1" } else { "" };
    let (mut puts, mut checks, mut count) = (String::new(), String::new(), 0);
    let mut first = None;
    for field in fields {
        let Kind::Attachment { prefix, accept } = &field.kind else { continue };
        let ext = super::fields::sample_extension(accept);
        let (name, file) = (&field.name, format!("{}_FILE", field.name.to_uppercase()));
        first.get_or_insert((prefix.clone(), ext, file.clone()));
        puts.push_str(&format!(
            "    let {name}_orphan = StorageKey::new(\"{prefix}{folder}/orfao.{ext}\").expect(\"chave válida\");\n    \
             app.ctx().storage().put(&{name}_orphan, {file}).await.expect(\"o storage grava\");\n"
        ));
        checks.push_str(&format!(
            "    assert!(!stored(&app, {name}_orphan.as_str()).await, \"o órfão de `{name}` saiu\");\n"
        ));
        count += 1;
    }
    let Some((prefix, ext, file)) = first else { return (String::new(), String::new()) };
    let test = format!(
        r#"
#[tokio::test]
async fn the_orphan_{table}_files_leave_the_storage_after_a_day() {{
    let app = app().await;
    // Arquivos que nenhum registro aponta: um upload que nunca entrou num formulário.
{puts}    let today = std::time::SystemTime::now();
    let kept = discard_orphan_{table}_files(app.ctx(), today).await.expect("a limpeza roda");
    assert_eq!(kept, 0, "um upload recente ainda pode virar registro");
    let later = today + {age} + std::time::Duration::from_secs(60);
    let discarded = discard_orphan_{table}_files(app.ctx(), later).await.expect("a limpeza roda");
    assert_eq!(discarded, {count});
{checks}
    // O agendador enfileira o job todo dia; da fila, ele roda sem erro.
    {job}.enqueue(&app.ctx().db()).await.expect("enfileira");
    let run = app.perform_jobs().await;
    assert_eq!((run.performed, run.failed), (1, 0), "o job rodou sem erro");
}}

#[tokio::test]
async fn the_orphan_{table}_cleanup_stops_when_almost_nothing_has_a_record() {{
    let app = app().await;
    // Um banco vazio, restaurado ou de outro ambiente vê todos os arquivos como órfãos.
    for n in 0..={guard} {{
        let key = StorageKey::new(&format!("{prefix}{folder}/outro-ambiente-{{n}}.{ext}")).expect("chave válida");
        app.ctx().storage().put(&key, {file}).await.expect("o storage grava");
    }}
    let later = std::time::SystemTime::now() + {age} + std::time::Duration::from_secs(60);
    let error = discard_orphan_{table}_files(app.ctx(), later).await.expect_err("a trava para a limpeza");
    assert!(error.message().contains("parou"), "{{}}", error.message());
    assert!(stored(&app, "{prefix}{folder}/outro-ambiente-0.{ext}").await, "nada foi apagado");
}}
"#
    );
    (use_line, test)
}

/// O que o upload de um `attachment` precisa no projeto (ADR 0440): `.storage()` no
/// `App::builder()`, o serviço `memory` nos testes, `/storage` fora do Git e o `uploadFile`
/// do `@rors/react` nos projetos gerados antes dele. O `uploadFile` do ADR 0440 ainda intacto
/// vira o atual, com o envio direto (ADR 0454); alterado, fica como está. Devolve se o
/// `uploadFile` do projeto terá o envio direto.
fn plan_storage(plan: &mut Plan, root: &Path) -> Result<bool> {
    let lib = plan.current(root, super::auth::LIB_RS)?.unwrap_or_default();
    let call = [(".storage()", Some("use rors::storage::StorageExt as _;"))];
    if let Some(updated) = super::auth::with_builder_calls(&lib, &call, "o upload de arquivos")? {
        plan.put(root, super::auth::LIB_RS, updated);
    }
    let test = plan.current(root, CONFIG_TEST)?.unwrap_or_default();
    if !test.lines().any(|l| l.trim() == "[storage]") {
        plan.put(root, CONFIG_TEST, format!("{}\n{STORAGE_TEST_CONFIG}", test.trim_end()).trim_start().to_owned());
    }
    let ignore = plan.current(root, ".gitignore")?.unwrap_or_default();
    if !ignore.lines().any(|l| matches!(l.trim(), "/storage" | "storage" | "storage/" | "/storage/")) {
        plan.put(
            root,
            ".gitignore",
            format!("{ignore}{}/storage\n", if ignore.ends_with('\n') || ignore.is_empty() { "" } else { "\n" }),
        );
    }
    match plan.current(root, RORS_UPLOAD)? {
        None => plan.create(root, RORS_UPLOAD, crate::templates::RORS_UPLOAD_TS.to_owned())?,
        Some(text) if text == crate::templates::RORS_UPLOAD_TS_0440 => {
            plan.put(root, RORS_UPLOAD, crate::templates::RORS_UPLOAD_TS.to_owned());
        }
        Some(text) => return Ok(text == crate::templates::RORS_UPLOAD_TS),
    }
    Ok(true)
}

const CONFIG_TEST: &str = "config/test.toml";
const RORS_UPLOAD: &str = "web/src/rors/upload.ts";

const STORAGE_TEST_CONFIG: &str = r#"
# Gerado por `rors generate scaffold` (campo `attachment`): nos testes, os arquivos enviados ficam
# na memória. Fora dos testes vale o `disk` em storage/ (`storage.root`).
[storage]
service = "memory"
"#;

/// O upload e o download de cada `attachment` (ADR 0440). O upload exige a mesma policy das
/// escritas e grava no prefixo que o changeset aceita; o download lê como a página de detalhe.
fn attachment_actions(names: &Names, fields: &[Field], access: Access) -> String {
    let Names { record, var, table, path, .. } = names;
    let guard = access.guard(&policy_fn(names));
    let session = access.session_param();
    let mut checks = String::new();
    for field in fields.iter().filter(|f| matches!(f.kind, Kind::Attachment { .. })) {
        let c = field.column();
        checks.push_str(&if field.nullable {
            format!(
                "    if let Some(old) = &before.{c}\n        && after.is_none_or(|after| after.{c}.as_ref() != Some(old))\n    {{\n        \
                 storage.discard(old).await;\n    }}\n"
            )
        } else {
            format!("    if after.is_none_or(|after| after.{c} != before.{c}) {{\n        storage.discard(&before.{c}).await;\n    }}\n")
        });
    }
    let mut out = format!(
        r#"
/// Descarta do storage os arquivos que `before` tinha e `after` não tem mais: o substituído na
/// alteração, ou todos quando o registro é apagado (`after` vazio). A coluna é única, então
/// nenhum outro registro aponta para eles (ADR 0441).
async fn discard_replaced_{table}_files(ctx: &Ctx, before: &{record}, after: Option<&{record}>) {{
    let storage = ctx.storage();
{checks}}}
"#
    );
    for field in fields {
        let Kind::Attachment { prefix, accept } = &field.kind else { continue };
        let (name, column) = (&field.name, field.column());
        // Com dono, cada usuário envia para a própria pasta, `<prefixo>/<id>`, e o cadastro e a
        // alteração só aceitam chaves dela (ADR 0459). Sem dono, o prefixo do campo.
        let owned = access == Access::Owned;
        let (guard, folder, target, authz, limited, download_session) = if owned {
            (
                format!(
                    "let user = current_user(&ctx, &session).await?;\n    let prefix = format!(\"{prefix}/{{}}\", user.id.get());"
                ),
                format!(
                    "`{prefix}/<id do usuário>/`, a pasta de quem envia: o cadastro e a alteração só aceitam\n/// chaves dela (ADR 0459)"
                ),
                "&prefix".to_owned(),
                ", skip_authz = \"cada usuário envia só para a própria pasta\"",
                // Qualquer conta logada envia: o limite por IP segura quem tenta encher o storage.
                ", skip_authz = \"cada usuário envia só para a própria pasta\", rate_limit = \"30/min\"",
                session,
            )
        } else {
            let folder = format!("`{prefix}/`, o único prefixo que o changeset aceita");
            (guard.clone(), folder, format!("\"{prefix}\""), "", "", "")
        };
        // Com tipos aceitos, as três entradas conferem o conteúdo pelos primeiros bytes (ADR 0458).
        let (kinds, put, start, finish, accepted) = if accept.is_empty() {
            (
                String::new(),
                format!("put_upload({target}, part)"),
                format!("start_direct_upload({target}, &request, std::time::Duration::from_secs(300))"),
                format!("finish_direct_upload({target}, &confirmation)"),
                String::new(),
            )
        } else {
            let constant = format!("{}_{}_KINDS", table.to_uppercase(), name.to_uppercase());
            let labels = super::fields::file_kinds_labels(accept);
            (
                format!(
                    "\n/// Os tipos aceitos em `{name}`, conferidos pelos primeiros bytes do arquivo nas actions de\n\
                     /// upload (ADR 0458): outro conteúdo recebe `415`.\n\
                     const {constant}: &[FileKind] = &[{}];\n",
                    super::fields::file_kinds_code(accept)
                ),
                format!("put_upload_as({target}, part, {constant})"),
                format!("start_direct_upload_as({target}, &request, std::time::Duration::from_secs(300), {constant})"),
                format!("finish_direct_upload_as({target}, &confirmation, {constant})"),
                format!(" Só aceita {labels}, pelo conteúdo, com `415` para o resto."),
            )
        };
        // Com dono, o download lê como a página de detalhe: só o dono, e o de outro usuário é `404`.
        let (load, download_doc) = if owned {
            (
                format!(
                    "let user = current_user(&ctx, &session).await?;\n    \
                     let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &ctx.db()).await?;\n    \
                     authorize!({policy}(&user, &{var}))?;",
                    policy = policy_fn(names)
                ),
                " Só o dono baixa:\n/// o arquivo de outro usuário responde `404`, como o registro (ADR 0459).",
            )
        } else {
            (format!("let {var} = {record}::find(id, &ctx.db()).await?;"), "")
        };
        let key = if field.nullable {
            format!(
                "let key = {var}.{column}.as_deref().ok_or_else(|| AppError::not_found(\"O registro não tem arquivo em `{name}`.\"))?;\n    \
                 let key = StorageKey::new(key)"
            )
        } else {
            format!("let key = StorageKey::new(&{var}.{column})")
        };
        out.push_str(&format!(
            r#"{kinds}
/// Recebe o arquivo de `{name}` no campo `file` do formulário e devolve a chave a gravar em
/// `{column}`. O arquivo fica em {folder}, e o
/// limite do corpo acompanha o `storage.max_object_bytes` padrão (25 MiB) com folga (ADR 0440).{accepted}
#[action(POST "/{path}/uploads/{name}", name = "{table}.upload_{name}", body_limit = "26MiB"{limited})]
pub async fn upload_{table}_{name}(ctx: Ctx, {session}mut form: Multipart) -> Result<Json<Upload>> {{
    {guard}
    while let Some(part) = form.next_part().await? {{
        if part.name() == Some("file") {{
            return Ok(Json(ctx.storage().{put}.await?));
        }}
        // Os outros campos são lidos (até 64 KiB cada) e descartados.
        part.text().await?;
    }}
    Err(AppError::bad_request("Envie o arquivo no campo `file`."))
}}

/// Começa o envio direto de `{name}` ao bucket: devolve a chave e a URL do `PUT`, que aceita só
/// o tamanho pedido e vale 5 minutos, ou `null` fora do serviço `s3`, e o arquivo vai pela action
/// de upload (ADR 0454).
#[action(POST "/{path}/uploads/{name}/direct", name = "{table}.start_upload_{name}"{limited})]
pub async fn start_upload_{table}_{name}(ctx: Ctx, {session}Json(request): Json<UploadRequest>) -> Result<Json<Option<DirectUpload>>> {{
    {guard}
    let upload = ctx.storage().{start}?;
    Ok(Json(upload))
}}

/// Confirma o envio direto de `{name}`: confere que a chave é de {folder}, e que o arquivo
/// chegou, e devolve a chave a gravar em `{column}` (ADR 0454).
#[action(POST "/{path}/uploads/{name}/confirm", name = "{table}.finish_upload_{name}"{authz})]
pub async fn finish_upload_{table}_{name}(ctx: Ctx, {session}Json(confirmation): Json<UploadConfirmation>) -> Result<Json<Upload>> {{
    {guard}
    Ok(Json(ctx.storage().{finish}.await?))
}}

/// O arquivo de `{name}`. No serviço `s3`, redireciona para uma URL pré-assinada que vale 5
/// minutos, e o navegador baixa direto do bucket (ADR 0450); no `disk` e no `memory`, serve
/// daqui, com `Range` para retomar o download (ADR 0440).{download_doc}
#[action(GET "/{path}/{{id}}/{name}", name = "{table}.download_{name}")]
pub async fn download_{var}_{name}(ctx: Ctx, {download_session}Path(id): Path<{record}Id>, range: Option<ByteRange>) -> Result<Response> {{
    {load}
    {key}.map_err(|e| AppError::internal(e.to_string()))?;
    let filename = match key.extension() {{
        Some(ext) => format!("{name}-{{id}}.{{ext}}"),
        None => format!("{name}-{{id}}"),
    }};
    let storage = ctx.storage();
    let link = storage
        .presigned_download(&key, &filename, std::time::Duration::from_secs(300))
        .map_err(|e| AppError::internal(e.to_string()))?;
    if let Some(url) = link {{
        return Ok(Redirect::to(&url).into_response());
    }}
    Ok(storage.download_range(&key, &filename, range.as_ref()).await?.into_response())
}}
"#
        ));
    }
    out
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
            let value = match &f.kind {
                Kind::Attachment { .. } => download_link(names, f),
                _ => display(var, f),
            };
            format!("        <dt className=\"font-medium\">{}</dt>\n        <dd>{value}</dd>\n", label(f))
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

/// O link de download de um `attachment` na página de detalhe (`—` sem arquivo).
fn download_link(names: &Names, field: &Field) -> String {
    let Names { var, table, .. } = names;
    let link = format!(
        "<a className=\"underline\" href={{routes.{table}.download_{name}({{ id: {var}.id }}).url}}>Baixar</a>",
        name = field.name
    );
    if field.nullable { format!("{{{var}.{} === null ? \"—\" : {link}}}", field.column()) } else { link }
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
        // O scaffold recusa `binary` e `json` antes de chegar aqui, e o `attachment` vai para
        // `attachment_input`; o `uuid` é texto de 36 caracteres.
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

/// O campo de arquivo de um `attachment`: ao escolher, envia o arquivo à action de upload e
/// guarda a chave devolvida em `<nome>_key` (ADR 0440). Sem `required`: na alteração, o campo
/// vazio mantém o arquivo atual, e o changeset recusa a chave vazia.
fn attachment_input(names: &Names, field: &Field, direct: bool) -> String {
    let (c, name, table) = (field.column(), &field.name, &names.table);
    // Com tipos aceitos, o navegador já filtra a escolha; a conferência vale no servidor (ADR 0458).
    let accept = match &field.kind {
        Kind::Attachment { accept, .. } if !accept.is_empty() => {
            let types: Vec<&str> = accept.iter().map(|kind| kind.media_type).collect();
            format!("\n            accept=\"{}\"", types.join(","))
        }
        _ => String::new(),
    };
    let direct = if direct {
        format!(", {{ start: routes.{table}.start_upload_{name}(), finish: routes.{table}.finish_upload_{name}() }}")
    } else {
        String::new()
    };
    format!(
        r#"        <label className="block">
          <span className="text-sm font-medium">{label}</span>
          <input
            type="file"{accept}
            className="mt-1 w-full rounded border p-2"
            onChange={{(e) => {{
              const file = e.target.files?.[0];
              if (!file) return;
              setUploading((n) => n + 1);
              void uploadFile(routes.{table}.upload_{name}(), file{direct}).then((result) => {{
                if ("upload" in result) form.setData("{c}", result.upload.key);
                setUploadErrors((current) => ({{ ...current, {c}: "errors" in result ? result.errors : [] }}));
                setUploading((n) => n - 1);
              }});
            }}}}
          />
          {{form.data.{c} ? <span className="text-xs text-gray-600">Arquivo enviado.</span> : null}}
          <Errors messages={{uploadErrors.{c}?.length ? uploadErrors.{c} : form.errors.{c}}} />
        </label>
"#,
        label = label(field)
    )
}

fn form_component(names: &Names, fields: &[Field], access: Access, direct: bool) -> String {
    let Names { record, var, table, .. } = names;
    // Com dono, o corpo é o `<Record>Input`, sem o `user_id`.
    let body = if access == Access::Owned { "Input" } else { "Form" };
    let empty: String = fields
        .iter()
        .map(|f| format!("  {}: {},\n", f.column(), empty_enum(f).unwrap_or_else(|| empty_value(f).to_owned())))
        .collect();
    let from: String = fields.iter().map(|f| format!("    {0}: {var}.{0},\n", f.column())).collect();
    let inputs: String = fields
        .iter()
        .map(|f| if matches!(f.kind, Kind::Attachment { .. }) { attachment_input(names, f, direct) } else { input(f) })
        .collect();
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    // Com arquivo: o estado do envio e os erros do upload, e o botão espera os envios.
    let (react, upload, state, busy) = if files {
        (
            "import { useState } from \"react\";\n",
            "import { uploadFile } from \"@/rors/upload\";\n",
            "\n  const [uploading, setUploading] = useState(0);\n  \
             const [uploadErrors, setUploadErrors] = useState<Record<string, string[]>>({});",
            " || uploading > 0",
        )
    } else {
        ("", "", "", "")
    };
    format!(
        r#"{react}import {{ type Route, router, useForm }} from "@rors/react";
import type {{ {record}, {record}{body} as {record}FormData }} from "@/generated/contracts";
import {{ routes }} from "@/generated/routes";
{upload}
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
  const form = useForm(route, initial);{state}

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
        disabled={{form.processing{busy}}}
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
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    let (orphan_use, orphan) =
        if files { orphan_test(names, fields, crate_name, false) } else { (String::new(), String::new()) };
    // O teste da limpeza enfileira o job com `app.ctx().db()`.
    let record_uses = if files { "{CtxDbExt as _, DatabaseAdmin}" } else { "DatabaseAdmin" };
    let (storage_use, files_helpers) = if files {
        ("use rors::storage::{CtxStorageExt as _, StorageKey};\n", ATTACHMENT_TEST_HELPERS)
    } else {
        ("", "")
    };
    let mut out = format!(
        r#"//! Páginas e contrato HTTP de `/{path}` (gerado por `rors generate scaffold {record}`).

use rors::axum::body::Body;
use rors::axum::http::{{Request, StatusCode}};
use rors::record::{record_uses};
{storage_use}{testing}
use serde_json::{{Value, json}};
{orphan_use}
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
{helper}{files_helpers}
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
    let reference = fields.iter().any(Field::is_required_reference);
    for field in fields {
        if let Kind::Attachment { prefix, accept } = &field.kind {
            out.push_str(&attachment_test(names, field, prefix, accept, setup, writer, reference));
        }
    }
    out.push_str(&orphan);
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

/// O teste do upload e do download de um `attachment` (ADR 0440). Com uma referência obrigatória,
/// o registro não é criado (o `valid()` aponta para um id que não existe): só o upload é testado.
/// Com tipos aceitos, o arquivo é uma amostra do primeiro tipo, e o teste confere a recusa de
/// outro conteúdo e de outra extensão (ADR 0458).
fn attachment_test(
    names: &Names,
    field: &Field,
    prefix: &str,
    accept: &[super::fields::FileType],
    setup: &str,
    writer: &str,
    reference: bool,
) -> String {
    let Names { path, table, .. } = names;
    let (name, column) = (&field.name, field.column());
    let ext = super::fields::sample_extension(accept);
    let file = format!("{}_FILE", name.to_uppercase());
    let age = format!("{}_ORPHAN_AGE", table.to_uppercase());
    let sample = match accept.first() {
        Some(kind) => format!("b\"{}\"", kind.sample.escape_ascii()),
        None => "\"conteúdo fictício\".as_bytes()".to_owned(),
    };
    let refused = if accept.is_empty() {
        String::new()
    } else {
        let labels = super::fields::file_kinds_labels(accept);
        format!(
            r#"

    // Só {labels}, pelo conteúdo: um SVG com a extensão certa e um nome de outro tipo recebem `415`.
    let svg = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", b"<svg></svg>");
    {writer}.request(svg).await.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    {writer}
        .post_json("/{path}/uploads/{name}/direct", &json!({{"file_name": "exemplo.svg", "size": 11}}))
        .await
        .assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);"#
        )
    };
    let download = if reference {
        String::new()
    } else {
        format!(
            r#"
    let mut body = valid();
    body["{column}"] = json!(key);
    let created: Value = {writer}.post_json("/{path}", &body).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");
    let res = app.get(&format!("/{path}/{{id}}/{name}")).await.assert_status(StatusCode::OK);
    assert_eq!(&res.body[..], {file});
    let disposition = res.header("content-disposition").unwrap_or_default();
    assert!(disposition.contains(&format!("{name}-{{id}}.{ext}")), "{{disposition}}");

    // A limpeza dos órfãos não toca o arquivo de um registro, por mais velho que seja (ADR 0461).
    let later = std::time::SystemTime::now() + {age} + std::time::Duration::from_secs(60);
    discard_orphan_{table}_files(app.ctx(), later).await.expect("a limpeza roda");
    assert!(stored(&app, &key).await, "o arquivo do registro fica");

    // Só vale a chave de um arquivo enviado a este campo, e de nenhum outro registro.
    let mut other = body.clone();
    other["{column}"] = json!("relatorios/mensal.csv");
    {writer}.post_json("/{path}", &other).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let res = {writer}.post_json("/{path}", &body).await;
    assert!(matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY), "{{}}", res.text());

    // Trocar o arquivo descarta o anterior, e apagar o registro descarta o atual (ADR 0441).
    let next = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", {file});
    let next: Value = {writer}.request(next).await.assert_status(StatusCode::OK).json();
    let next = next["key"].as_str().expect("a chave do arquivo").to_owned();
    body["{column}"] = json!(next);
    {writer}.patch_json(&format!("/{path}/{{id}}"), &body).await.assert_status(StatusCode::OK);
    assert!(!stored(&app, &key).await, "o arquivo substituído saiu do storage");
    assert!(stored(&app, &next).await);
    {writer}.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    assert!(!stored(&app, &next).await, "o arquivo do registro apagado saiu do storage");
"#
        )
    };
    format!(
        r#"
/// O arquivo fictício enviado a `{name}`.
const {file}: &[u8] = {sample};

#[tokio::test]
async fn the_{name}_upload_stores_the_file_that_the_download_serves() {{
    let app = app().await;{setup}
    let upload = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", {file});
    let upload: Value = {writer}.request(upload).await.assert_status(StatusCode::OK).json();
    let key = upload["key"].as_str().expect("a chave do arquivo").to_owned();
    assert!(key.starts_with("{prefix}/") && key.ends_with(".{ext}"), "{{key}}");

    // Fora do `s3`, o envio direto devolve `null` e o arquivo vai pela action de upload; a
    // confirmação aceita só um arquivo deste campo que já chegou (ADR 0454).
    let start: Value = {writer}
        .post_json("/{path}/uploads/{name}/direct", &json!({{"file_name": "exemplo.{ext}", "size": 19}}))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert!(start.is_null(), "{{start}}");
    let confirm = "/{path}/uploads/{name}/confirm";
    let done: Value = {writer}.post_json(confirm, &json!({{"key": key}})).await.assert_status(StatusCode::OK).json();
    assert_eq!((&done["key"], &done["size"]), (&upload["key"], &upload["size"]));
    {writer}.post_json(confirm, &json!({{"key": "relatorios/mensal.csv"}})).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    {writer}.post_json(confirm, &json!({{"key": "{prefix}/nao-enviado.{ext}"}})).await.assert_status(StatusCode::CONFLICT);{refused}
{download}}}
"#
    )
}

/// Os auxiliares dos testes de `attachment`: o formulário do upload e a consulta ao storage.
pub(super) const ATTACHMENT_TEST_HELPERS: &str = r#"
/// Um formulário multipart com `file` (chamado `file_name`) no campo `file`, para a action de
/// upload `uri`.
fn upload_form(uri: &str, file_name: &str, file: &[u8]) -> Request<Body> {
    let boundary = "rors-teste";
    let mut form = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    form.extend_from_slice(file);
    form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(Body::from(form))
        .expect("requisição")
}

/// Se o arquivo `key` está no storage.
async fn stored(app: &TestApp, key: &str) -> bool {
    let key = StorageKey::new(key).expect("chave válida");
    app.ctx().storage().exists(&key).await.expect("o storage responde")
}
"#;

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
