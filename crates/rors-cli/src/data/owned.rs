//! `rors generate scaffold --owner` (ADR 0071): Records que pertencem ao usuário logado.
//!
//! O dono (`user_id`) vem da sessão, nunca do corpo: as actions recebem `<Record>Input`, sem o
//! dono, e montam o changeset com `into_form(&user)`. A lista e as leituras por id passam pelo
//! escopo `<Record>Policy` (ADR 0377): o registro de outro usuário responde `404`. Detalhe,
//! edição, alteração e remoção passam também pela policy `manage_<record>(&user, &registro)`.

use std::path::Path;

use anyhow::{Result, bail};
use heck::ToSnakeCase;

use super::Names;
use super::fields::{Field, Kind};
use super::render::{page_struct, sample_body};
use super::scaffold::{index_props, new_props, policy_fn, record_props};

/// Uma referência do Record a outro Record.
pub(super) struct Reference {
    /// A coluna (`note_id`).
    column: String,
    /// O Record alvo (`Note`) e o nome dele em snake_case (`note`).
    target: String,
    target_var: String,
    /// `<alvo>:references:null`.
    nullable: bool,
    /// O alvo também tem dono (`manage_<alvo>(user, alvo)` na mesma fatia): a action confere que
    /// ele é do usuário logado antes de gravar a referência.
    owned: bool,
    /// Como o teste gerado cria um alvo, pela factory dele; `None` quando ela não existe ou pede
    /// mais que `n` (e o dono).
    factory: Option<Factory>,
}

/// Os argumentos da factory `create_<alvo>`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Factory {
    /// `create_<alvo>(n, exec)`.
    Plain,
    /// `create_<alvo>(n, user_id, exec)`.
    WithOwner,
}

/// As referências dos campos (sem o dono), com o que o gerador sabe de cada alvo. Um alvo com
/// dono em outra fatia é recusado: a policy dele não é visível daqui.
pub(super) fn references(root: &Path, names: &Names, fields: &[Field]) -> Result<Vec<Reference>> {
    let factories = std::fs::read_to_string(root.join("db/seeds/factories.rs")).unwrap_or_default();
    let mut out = Vec::new();
    for field in fields {
        let Kind::References { target, .. } = &field.kind else { continue };
        let target_var = target.to_snake_case();
        let slice = super::find_record(root, target)?.unwrap_or_default();
        let policies =
            std::fs::read_to_string(root.join(format!("src/features/{slice}/policies.rs"))).unwrap_or_default();
        let owned = signature(&policies, &format!("fn manage_{target_var}("))
            .is_some_and(|sig| sig.contains(&format!("&{target}")) && sig.contains("User"));
        if owned && slice != names.slice {
            bail!(
                "`{}` aponta para `{target}`, que tem dono e fica na fatia `{slice}`: o scaffold com dono precisa \
                 conferir que o `{target}` é do usuário, pela policy `manage_{target_var}`, que só é visível na \
                 fatia dela. Gere `{}` com `--in {slice}`",
                field.name,
                names.record
            );
        }
        let factory = signature(&factories, &format!("pub async fn create_{target_var}<'e>(")).and_then(|sig| {
            let params: Vec<&str> =
                sig.split(',').filter_map(|p| p.split(':').next()).map(str::trim).filter(|p| !p.is_empty()).collect();
            match params.as_slice() {
                ["n", "exec"] => Some(Factory::Plain),
                ["n", "user_id", "exec"] => Some(Factory::WithOwner),
                _ => None,
            }
        });
        out.push(Reference {
            column: field.column(),
            target: target.clone(),
            target_var,
            nullable: field.nullable,
            owned,
            factory,
        });
    }
    Ok(out)
}

/// O texto entre `head` e o `)` que fecha a lista de parâmetros.
fn signature<'a>(source: &'a str, head: &str) -> Option<&'a str> {
    let at = source.find(head)?;
    source.get(at + head.len()..)?.split(')').next()
}

/// Os Records alvo com dono (na mesma fatia), que precisam da `<Alvo>Policy` (ADR 0378).
pub(super) fn owned_targets(refs: &[Reference]) -> impl Iterator<Item = &str> {
    refs.iter().filter(|r| r.owned).map(|r| r.target.as_str())
}

/// As linhas que conferem, antes de gravar, que cada alvo com dono é do usuário logado: lido
/// pelo escopo dele, o de outro usuário responde `404`, como um que não existe (ADR 0378).
fn reference_checks(refs: &[Reference]) -> String {
    let mut out = String::new();
    for r in refs.iter().filter(|r| r.owned) {
        let Reference { column, target, target_var, .. } = r;
        let policy = format!("manage_{target_var}");
        if r.nullable {
            out.push_str(&format!(
                "    if let Some(id) = input.{column} {{\n        let {target_var} = \
                 {target}::query().scoped::<{target}Policy>(&user).find(id, &db).await?;\n        \
                 authorize!({policy}(&user, &{target_var}))?;\n    }}\n"
            ));
        } else {
            out.push_str(&format!(
                "    let {target_var} = {target}::query().scoped::<{target}Policy>(&user).find(input.{column}, &db).await?;\n    \
                 authorize!({policy}(&user, &{target_var}))?;\n"
            ));
        }
    }
    out
}

/// Aviso no topo de um `actions.rs` novo com dono.
pub(super) const ACTIONS_NOTE: &str = "//! Páginas e actions geradas por `rors generate scaffold --owner`.
//!
//! Cada registro é do usuário logado: o dono vem da sessão, as leituras passam pelo escopo
//! `<Record>Policy` de `policies.rs` (o de outro usuário é `404`) e as demais actions também pela
//! policy `manage_<record>`, que compara o dono.
";

/// O campo do dono, acrescentado ao Record quando falta.
pub(super) const OWNER_FIELD: &str = "user";

/// Os `use` das actions com dono.
pub(super) fn action_imports(
    names: &Names,
    fields: &[Field],
    targets: &[(String, String)],
    refs: &[Reference],
) -> Vec<String> {
    let mut imports = vec![
        "use rors::prelude::*;".to_owned(),
        "use serde::{Deserialize, Serialize};".to_owned(),
        format!("use super::policies::{{{}, {}Policy}};", policy_fn(names), names.record),
        format!("use super::records::{{{0}, {0}Form, {0}Id, {1}}};", names.record, names.table),
        "use crate::features::accounts::{UserId, current_user};".to_owned(),
    ];
    for r in refs.iter().filter(|r| r.owned) {
        imports.push(format!("use super::policies::{{manage_{}, {}Policy}};", r.target_var, r.target));
        imports.push(format!("use super::records::{};", r.target));
    }
    if fields.iter().any(|f| f.kind == Kind::Date) {
        imports.push("use rors::record::Date;".to_owned());
    }
    for ty in super::fields::enum_types(fields) {
        imports.push(format!("use super::records::{ty};"));
    }
    for field in fields {
        if let Kind::References { target, .. } = &field.kind {
            match targets.iter().find(|(t, _)| t == target) {
                Some((_, slice)) if *slice == names.slice => {
                    imports.push(format!("use super::records::{target}Id;"));
                }
                Some((_, slice)) => imports.push(format!("use crate::features::{slice}::{target}Id;")),
                None => {}
            }
        }
    }
    imports
}

/// `<Record>Input`, sem o dono, e `into_form`.
fn input(names: &Names, fields: &[Field]) -> String {
    let record = &names.record;
    let mut declared = String::new();
    let mut moved = String::new();
    for field in fields {
        if field.nullable {
            declared.push_str("    #[serde(default)]\n");
        }
        declared.push_str(&format!("    pub {}: {},\n", field.column(), field.rust_type()));
        moved.push_str(&format!(", {0}: self.{0}", field.column()));
    }
    format!(
        r#"/// Corpo aceito para criar ou alterar um `{record}`. Não tem o dono: ele vem da sessão, e um
/// `user_id` no corpo é recusado (`422`).
#[derive(Debug, Deserialize, Contract)]
#[serde(deny_unknown_fields)]
pub struct {record}Input {{
{declared}}}

impl {record}Input {{
    /// O changeset, com `user_id` como dono: o usuário logado no cadastro e o dono atual na
    /// alteração (o registro nunca muda de dono por uma alteração).
    pub fn into_form(self, user_id: UserId) -> {record}Form {{
        {record}Form {{ user_id{moved} }}
    }}
}}
"#
    )
}

/// As sete actions com dono.
pub(super) fn actions(names: &Names, fields: &[Field], refs: &[Reference], functions: &[String; 7]) -> String {
    let Names { record, var, table, path, .. } = names;
    let page = page_struct(names);
    let index = index_props(names);
    let props = record_props(names);
    let new = new_props(names);
    let policy = policy_fn(names);
    let [list, new_fn, create, show, edit, update, delete] = functions;
    let input = input(names, fields);
    let checks = reference_checks(refs);
    // Sem referência a dado de outro usuário, o cadastro não decide acesso: o dono é quem está logado.
    let create_attr = if checks.is_empty() { ", skip_authz = \"o dono é o usuário logado\"" } else { "" };
    // Com `attachment`, as chaves precisam ser da pasta do dono, e o arquivo que sai do registro é
    // descartado depois da gravação (ADR 0459, ADR 0441).
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    let own_files = format!("{table}_files_of");
    let discard = format!("discard_replaced_{table}_files");
    let (files_fn, create_files, update_files, after_update, delete_body) = if files {
        (
            files_check(names, fields),
            format!("    {own_files}(user.id, &input)?;\n"),
            format!("\n    {own_files}(owner, &input)?;\n    let before = {var}.clone();"),
            format!("\n    {discard}(&ctx, &before, Some(&{var})).await;"),
            format!("{var}.clone().delete(&db).await?;\n    {discard}(&ctx, &{var}, None).await;"),
        )
    } else {
        (String::new(), String::new(), String::new(), String::new(), format!("{var}.delete(&db).await?;"))
    };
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

{input}{files_fn}
/// Os `{record}` do usuário logado, paginados (`web/src/pages/{table}/Index.tsx`).
#[action(GET "/{path}", name = "{table}.index")]
pub async fn {list}(ctx: Ctx, session: Session, Query(params): Query<{page}>) -> Result<Page> {{
    let user = current_user(&ctx, &session).await?;
    let page = {record}::query()
        .scoped::<{record}Policy>(&user)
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

/// Cria um `{record}` do usuário logado: o dono vem da sessão.
#[action(POST "/{path}", name = "{table}.create"{create_attr})]
pub async fn {create}(ctx: Ctx, session: Session, flash: Flash, body: Body<{record}Input>) -> Result<Created<{record}>> {{
    let user = current_user(&ctx, &session).await?;
    let input = body.parse()?;
    let db = ctx.db();
{checks}{create_files}    let {var} = {record}::create(input.into_form(user.id), &db).await?;
    let location = format!("/{path}/{{}}", {var}.id);
    flash.notice("Registro criado.")?;
    Ok(Created::new({var}).at(location))
}}

/// Detalhe (`web/src/pages/{table}/Show.tsx`), só para o dono.
#[action(GET "/{path}/{{id}}", name = "{table}.show")]
pub async fn {show}(ctx: Ctx, session: Session, Path(id): Path<{record}Id>) -> Result<Page> {{
    let user = current_user(&ctx, &session).await?;
    let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &ctx.db()).await?;
    authorize!({policy}(&user, &{var}))?;
    Ok(Page::new("{table}/Show", {props} {{ {var} }}))
}}

/// Formulário de alteração (`web/src/pages/{table}/Edit.tsx`), só para o dono.
#[action(GET "/{path}/{{id}}/edit", name = "{table}.edit")]
pub async fn {edit}(ctx: Ctx, session: Session, Path(id): Path<{record}Id>) -> Result<Page> {{
    let user = current_user(&ctx, &session).await?;
    let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &ctx.db()).await?;
    authorize!({policy}(&user, &{var}))?;
    Ok(Page::new("{table}/Edit", {props} {{ {var} }}))
}}

#[action(PATCH "/{path}/{{id}}", name = "{table}.update")]
pub async fn {update}(
    ctx: Ctx,
    session: Session,
    flash: Flash,
    Path(id): Path<{record}Id>,
    body: Body<{record}Input>,
) -> Result<Json<{record}>> {{
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let mut {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &db).await?;
    authorize!({policy}(&user, &{var}))?;
    let input = body.parse()?;
{checks}    let owner = {var}.user_id;{update_files}
    {var}.update(input.into_form(owner), &db).await?;{after_update}
    flash.notice("Registro atualizado.")?;
    Ok(Json({var}))
}}

#[action(DELETE "/{path}/{{id}}", name = "{table}.delete")]
pub async fn {delete}(ctx: Ctx, session: Session, flash: Flash, Path(id): Path<{record}Id>) -> Result<NoContent> {{
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &db).await?;
    authorize!({policy}(&user, &{var}))?;
    {delete_body}
    flash.notice("Registro apagado.")?;
    Ok(NoContent)
}}
"#
    )
}

/// A função que confere, no cadastro e na alteração, que cada `attachment` de `<Record>Input` é
/// uma chave da pasta do dono (`<tabela>/<campo>/<id>/`, ADR 0459): a de outro usuário dá `422`
/// no campo.
fn files_check(names: &Names, fields: &[Field]) -> String {
    let Names { record, table, .. } = names;
    let mut checks = String::new();
    for field in fields {
        let Kind::Attachment { prefix, .. } = &field.kind else { continue };
        let column = field.column();
        let folder = format!("&format!(\"{prefix}/{{}}\", owner.get())");
        checks.push_str(&if field.nullable {
            format!(
                "    if let Some(key) = &input.{column}\n        && let Err(message) = StorageKey::check_in(key, {folder})\n    {{\n        \
                 errors.insert(\"{column}\".to_owned(), vec![message]);\n    }}\n"
            )
        } else {
            format!(
                "    if let Err(message) = StorageKey::check_in(&input.{column}, {folder}) {{\n        \
                 errors.insert(\"{column}\".to_owned(), vec![message]);\n    }}\n"
            )
        });
    }
    format!(
        r#"
/// Os arquivos de `input` precisam ser da pasta de `owner`, para onde as actions de upload enviam
/// os dele: sem isso, quem soubesse a chave de um arquivo de outro usuário o gravaria no próprio
/// registro e o baixaria por ele. A de outra pasta dá `422` no campo (ADR 0459).
pub(super) fn {table}_files_of(owner: UserId, input: &{record}Input) -> Result<()> {{
    let mut errors = rors::FieldErrors::new();
{checks}    if errors.is_empty() {{ Ok(()) }} else {{ Err(AppError::validation(errors)) }}
}}
"#
    )
}

/// O escopo do dono (ADR 0377): as actions leem por ele, e o registro de outro usuário responde
/// `404`, como um que não existe.
pub(super) fn scope(names: &Names) -> String {
    let Names { record, table, .. } = names;
    format!(
        r#"/// O que cada usuário vê de `{record}`: só os seus. As actions leem por este escopo
/// (`{record}::query().scoped::<{record}Policy>(&user)`), e um `{record}` de outro usuário
/// responde `404`, como um que não existe (gerado por `rors generate scaffold --owner`).
pub struct {record}Policy;

impl Policy<{record}> for {record}Policy {{
    type Subject = User;

    fn scope(user: &User, query: QueryOf<{record}>) -> QueryOf<{record}> {{
        query.filter({table}::user_id.eq(user.id))
    }}
}}
"#
    )
}

/// A policy do dono.
pub(super) fn policy(names: &Names) -> String {
    let Names { record, var, .. } = names;
    let function = policy_fn(names);
    format!(
        r#"/// Quem pode ver, alterar e apagar um `{record}`: só o dono (`user_id`), que a action de
/// cadastro grava a partir da sessão (gerado por `rors generate scaffold --owner`).
pub fn {function}(user: &User, {var}: &{record}) -> Decision {{
    Decision::from({var}.user_id == user.id).with_reason("owner_only")
}}
"#
    )
}

/// O corpo válido com cada referência obrigatória criada pela factory do alvo, para `owner`
/// (a variável com o id do usuário); `None` quando alguma não tem factory utilizável.
fn reference_setup(refs: &[Reference], crate_name: &str, owner: &str) -> Option<String> {
    if refs.iter().all(|r| r.nullable) {
        return Some("\n    let body = valid();".to_owned());
    }
    let mut out = String::from("\n    let db = app.ctx().db();\n    let mut body = valid();");
    for r in refs.iter().filter(|r| !r.nullable) {
        let Reference { column, target_var, .. } = r;
        let args = match r.factory? {
            Factory::Plain => "1, &db".to_owned(),
            Factory::WithOwner => format!("1, rors::record::Id::new({owner}), &db"),
        };
        out.push_str(&format!(
            "\n    let {target_var} = {crate_name}::seeds::factories::create_{target_var}({args}).await.expect(\"{target_var} de exemplo\");\n    body[\"{column}\"] = json!({target_var}.id.get());"
        ));
    }
    Some(out)
}

/// O teste HTTP das páginas e actions com dono.
pub(super) fn test(names: &Names, fields: &[Field], refs: &[Reference], crate_name: &str) -> String {
    let Names { record, var, table, path, .. } = names;
    let body = sample_body(fields);
    let required: Vec<&Reference> = refs.iter().filter(|r| !r.nullable).collect();
    // Com `attachment`, o corpo válido leva chaves da pasta da Ana, a única que o cadastro aceita
    // dela (ADR 0459): o teste precisa do id dela.
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    let needs_owner_id = files || required.iter().any(|r| r.factory == Some(Factory::WithOwner));
    let ana_id = if needs_owner_id { "ana_id" } else { "_" };
    let setup = reference_setup(refs, crate_name, "ana_id").map(|s| owned_body(&s, files));
    let (storage_use, valid_of) = if files {
        ("use rors::storage::{CtxStorageExt as _, StorageKey};\n", valid_of(fields))
    } else {
        ("", String::new())
    };
    // A limpeza dos uploads órfãos (ADR 0461), gerada com os arquivos.
    let (orphan_use, orphan) = if files {
        super::scaffold::orphan_test(names, fields, crate_name, true)
    } else {
        (String::new(), String::new())
    };
    // `app.ctx().db()` aparece quando o teste cria os alvos das referências ou enfileira a
    // limpeza dos órfãos.
    let record_uses = if files || setup.as_deref().is_some_and(|s| s.contains(".db()")) {
        "CtxDbExt as _, DatabaseAdmin"
    } else {
        "DatabaseAdmin"
    };
    let mut out = format!(
        r#"//! Páginas e contrato HTTP de `/{path}`, com dono (gerado por `rors generate scaffold {record} --owner`).

use rors::axum::body::Body;
use rors::axum::http::{{Request, StatusCode}};
use rors::record::{{{record_uses}}};
{storage_use}use rors::testing::{{TestApp, TestClient}};
use serde_json::{{Value, json}};
{orphan_use}
/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {{
    let app = TestApp::new({crate_name}::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}}

/// Um cliente logado numa conta nova (fictícia) e o id dela.
async fn signed_in<'a>(app: &'a TestApp, email: &str) -> (TestClient<'a>, i64) {{
    let client = app.client();
    let account = json!({{ "email": email, "password": "cavalo correto bateria grampo" }});
    let user: Value = client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED).json();
    (client, user["id"].as_i64().expect("id da conta"))
}}

/// A página como o Bridge a manda ao navegador numa visita do Inertia.
async fn page(client: &TestClient<'_>, uri: &str) -> (StatusCode, Value) {{
    let req = Request::builder().uri(uri).header("X-Inertia", "true").body(Body::empty()).expect("requisição");
    let res = client.request(req).await;
    let status = res.status;
    (status, if status == StatusCode::OK {{ res.json() }} else {{ Value::Null }})
}}

/// Corpo válido de exemplo (fictício), sem o dono.
fn valid() -> Value {{
    {body}
}}
{valid_of}
#[tokio::test]
async fn the_{table}_pages_render_through_the_bridge() {{
    let app = app().await;
    let (ana, _) = signed_in(&app, "ana@example.com").await;
    let (status, index) = page(&ana, "/{path}").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(index["component"], "{table}/Index");
    assert_eq!(index["props"]["page"]["total"], 0);
    let (_, new) = page(&ana, "/{path}/new").await;
    assert_eq!(new["component"], "{table}/New");
    let (status, _) = page(&ana, "/{path}/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}}

#[tokio::test]
async fn {table}_need_a_login() {{
    let app = app().await;
    assert_eq!(app.get("/{path}").await.status, StatusCode::UNAUTHORIZED);
    let res = app.post_json("/{path}", &valid()).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED, "{{}}", res.text());
}}

#[tokio::test]
async fn the_owner_comes_from_the_session_never_from_the_body() {{
    let app = app().await;
    let (ana, _) = signed_in(&app, "ana@example.com").await;
    let mut body = valid();
    body["user_id"] = json!(1);
    let res = ana.post_json("/{path}", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-422"));
}}
"#
    );
    if let Some(reference) = required.first() {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;
    let (ana, _) = signed_in(&app, "ana@example.com").await;
    let res = ana.post_json("/{path}", &valid()).await;
    // 404 quando o alvo tem dono (a action o carrega); senão, 409 no SQLite e 422 no campo
    // `{column}` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::NOT_FOUND | StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `{column}` 999 não existe: {{}}",
        res.text()
    );
}}
"#,
            name = reference.target_var,
            column = reference.column,
        ));
    }
    if let Some(setup) = &setup {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn only_the_owner_sees_edits_and_deletes_a_{var}() {{
    let app = app().await;
    let (ana, {ana_id}) = signed_in(&app, "ana@example.com").await;{setup}
    let created: Value = ana.post_json("/{path}", &body).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");
    let (_, show) = page(&ana, &format!("/{path}/{{id}}")).await;
    assert_eq!(show["props"]["{var}"], created);
    let (_, index) = page(&ana, "/{path}").await;
    assert_eq!(index["props"]["page"]["total"], 1);

    let (bia, _) = signed_in(&app, "bia@example.com").await;
    let (_, index) = page(&bia, "/{path}").await;
    assert_eq!(index["props"]["page"]["total"], 0, "a lista só mostra os do usuário");
    // o de outro usuário responde como um que não existe: a Bia não descobre que o id existe
    assert_eq!(page(&bia, &format!("/{path}/{{id}}")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(page(&bia, &format!("/{path}/{{id}}/edit")).await.0, StatusCode::NOT_FOUND);
    bia.patch_json(&format!("/{path}/{{id}}"), &body).await.assert_status(StatusCode::NOT_FOUND);
    bia.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);

    let patched: Value = ana.patch_json(&format!("/{path}/{{id}}"), &body).await.assert_status(StatusCode::OK).json();
    assert_eq!(patched["user_id"], created["user_id"], "a alteração não troca o dono");
    ana.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(page(&ana, &format!("/{path}/{{id}}")).await.0, StatusCode::NOT_FOUND);
}}
"#
        ));
        for r in required.iter().filter(|r| r.owned) {
            let Reference { target, target_var, .. } = r;
            out.push_str(&format!(
                r#"
#[tokio::test]
async fn a_{var}_cannot_point_to_a_{target_var}_of_another_user() {{
    let app = app().await;
    let ({ana_id}_owner, ana_id) = signed_in(&app, "ana@example.com").await;{setup}
    let (bia, _) = signed_in(&app, "bia@example.com").await;
    let res = bia.post_json("/{path}", &body).await;
    // o de outro usuário responde como um que não existe (ADR 0378)
    assert_eq!(res.status, StatusCode::NOT_FOUND, "o `{target}` é da Ana: {{}}", res.text());
}}
"#,
                ana_id = "_ana",
            ));
        }
    }
    for field in fields {
        if let Kind::Attachment { prefix, accept } = &field.kind {
            out.push_str(&attachment_test(names, field, prefix, accept, setup.as_deref()));
        }
    }
    if files {
        out.push_str(super::scaffold::ATTACHMENT_TEST_HELPERS);
    }
    out.push_str(&orphan);
    out.push_str(&blank_test(&format!("/{path}"), fields, refs, setup.as_deref()));
    out
}

/// O corpo do teste com as chaves dos arquivos na pasta da Ana (`valid_of(ana_id)`, ADR 0459).
fn owned_body(setup: &str, files: bool) -> String {
    if files { setup.replace("valid()", "valid_of(ana_id)") } else { setup.to_owned() }
}

/// `valid_of(owner)`: o corpo válido com cada arquivo numa chave da pasta de `owner`.
fn valid_of(fields: &[Field]) -> String {
    let mut keys = String::new();
    for field in fields {
        let Kind::Attachment { prefix, accept } = &field.kind else { continue };
        let ext = super::fields::sample_extension(accept);
        keys.push_str(&format!(
            "    body[\"{}\"] = json!(format!(\"{prefix}/{{owner}}/exemplo.{ext}\"));\n",
            field.column()
        ));
    }
    format!(
        r#"
/// O corpo válido com os arquivos na pasta de `owner`, a única que o cadastro aceita dele
/// (ADR 0459). A chave não precisa existir no storage: o cadastro confere só a pasta.
fn valid_of(owner: i64) -> Value {{
    let mut body = valid();
{keys}    body
}}
"#
    )
}

/// O teste dos arquivos de `field` com dono (ADR 0459): cada usuário envia para a própria
/// pasta, só grava chaves dela e só baixa os seus. Sem um corpo válido (`setup`), só o envio.
fn attachment_test(
    names: &Names,
    field: &Field,
    prefix: &str,
    accept: &[super::fields::FileType],
    setup: Option<&str>,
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
    ana.request(svg).await.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    ana.post_json("/{path}/uploads/{name}/direct", &json!({{"file_name": "exemplo.svg", "size": 11}}))
        .await
        .assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);"#
        )
    };
    let record = match setup {
        None => String::new(),
        Some(setup) => format!(
            r#"
{setup}
    let mut body = body;
    // Um arquivo da pasta da Bia, e uma pasta que só começa como a da Ana, não entram no cadastro.
    let other = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", {file});
    let other: Value = bia.request(other).await.assert_status(StatusCode::OK).json();
    for foreign in [other["key"].clone(), json!(format!("{prefix}/{{ana_id}}0/exemplo.{ext}"))] {{
        body["{column}"] = foreign;
        let res = ana.post_json("/{path}", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        let problem: Value = res.json();
        assert!(problem["errors"]["{column}"].is_array(), "{{problem}}");
    }}
    body["{column}"] = json!(key);
    let created: Value = ana.post_json("/{path}", &body).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");
    let res = ana.get(&format!("/{path}/{{id}}/{name}")).await.assert_status(StatusCode::OK);
    assert_eq!(&res.body[..], {file});
    // O arquivo de outro usuário responde como um que não existe.
    bia.get(&format!("/{path}/{{id}}/{name}")).await.assert_status(StatusCode::NOT_FOUND);

    // A limpeza dos órfãos não toca o arquivo de um registro, por mais velho que seja (ADR 0461).
    let later = std::time::SystemTime::now() + {age} + std::time::Duration::from_secs(60);
    discard_orphan_{table}_files(app.ctx(), later).await.expect("a limpeza roda");
    assert!(stored(&app, &key).await, "o arquivo do registro fica");

    // Nem na alteração.
    body["{column}"] = other["key"].clone();
    let res = ana.patch_json(&format!("/{path}/{{id}}"), &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let problem: Value = res.json();
    assert!(problem["errors"]["{column}"].is_array(), "{{problem}}");

    // Apagar o registro descarta o arquivo dele (ADR 0441).
    ana.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    assert!(!stored(&app, &key).await, "o arquivo do registro apagado saiu do storage");"#
        ),
    };
    format!(
        r#"
/// O arquivo fictício enviado a `{name}`.
const {file}: &[u8] = {sample};

#[tokio::test]
async fn the_{name}_files_belong_to_whoever_sent_them() {{
    let app = app().await;
    let anonymous = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", {file});
    app.request(anonymous).await.assert_status(StatusCode::UNAUTHORIZED);
    let (ana, ana_id) = signed_in(&app, "ana@example.com").await;
    let (bia, _) = signed_in(&app, "bia@example.com").await;
    let upload = upload_form("/{path}/uploads/{name}", "exemplo.{ext}", {file});
    let upload: Value = ana.request(upload).await.assert_status(StatusCode::OK).json();
    let key = upload["key"].as_str().expect("a chave do arquivo").to_owned();
    assert!(key.starts_with(&format!("{prefix}/{{ana_id}}/")) && key.ends_with(".{ext}"), "{{key}}");

    // Fora do `s3`, o envio direto devolve `null`; a confirmação só aceita a pasta de quem confirma.
    let start: Value = ana
        .post_json("/{path}/uploads/{name}/direct", &json!({{"file_name": "exemplo.{ext}", "size": 19}}))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert!(start.is_null(), "{{start}}");
    let confirm = "/{path}/uploads/{name}/confirm";
    ana.post_json(confirm, &json!({{"key": key}})).await.assert_status(StatusCode::OK);
    bia.post_json(confirm, &json!({{"key": key}})).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);{refused}{record}
}}
"#
    )
}

/// O teste do texto obrigatório em branco (`422` com o erro no campo), em `base`.
fn blank_test(base: &str, fields: &[Field], refs: &[Reference], setup: Option<&str>) -> String {
    let required: Vec<&Reference> = refs.iter().filter(|r| !r.nullable).collect();
    let files = fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. }));
    let owner_id = files || required.iter().any(|r| r.factory == Some(Factory::WithOwner));
    let ana_id = if owner_id { "ana_id" } else { "_" };
    let mut out = String::new();
    if let Some(field) = fields.iter().find(|f| f.is_required_string()) {
        let name = &field.name;
        // Com um alvo com dono, a action o carrega antes de gravar: o corpo precisa de alvos reais.
        let body_setup = match (setup, required.iter().any(|r| r.owned)) {
            (Some(setup), true) => Some(setup.to_owned()),
            (None, true) => None,
            (_, false) => Some(owned_body("\n    let mut body = valid();", files)),
        };
        if let Some(body_setup) = body_setup {
            out.push_str(&format!(
                r#"
#[tokio::test]
async fn blank_{name}_is_a_422_with_the_field_error() {{
    let app = app().await;
    let (ana, {ana_id}) = signed_in(&app, "ana@example.com").await;{body_setup}
    body["{name}"] = json!(" ");
    let res = ana.post_json("{base}", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert!(body["errors"]["{name}"].is_array(), "{{body}}");
}}
"#
            ));
        }
    }
    out
}

/// As cinco actions da API `/api/<versão>/<tabela>` de um Record com dono (ADR 0071): as mesmas
/// regras do scaffold, com o `<Record>Input` e o `into_form` de `actions.rs`.
pub(super) fn api_actions(names: &Names, version: &str, resource: &str, refs: &[Reference]) -> String {
    let Names { record, var, table, path, .. } = names;
    let policy = policy_fn(names);
    let checks = reference_checks(refs);
    let create_attr = if checks.is_empty() { ", skip_authz = \"o dono é o usuário logado\"" } else { "" };
    format!(
        r#"
/// Os `{record}` do usuário logado.
#[action(GET "/api/{version}/{path}", name = "api.{version}.{table}.index")]
pub async fn list_{table}_{version}(
    ctx: Ctx,
    session: Session,
    links: PageLinks,
    Query(mut params): Query<ListParams>,
) -> Result<(PageLinks, Sparse<CursorPage<{resource}>>)> {{
    let user = current_user(&ctx, &session).await?;
    let fields = params.fields.take().unwrap_or_default();
    let page = page_of({record}::query().scoped::<{record}Policy>(&user), params, &ctx.db()).await?;
    // `Link: <…&cursor=…>; rel="next"` enquanto houver página seguinte (ADR 0178), e só os
    // campos de `?fields=` em cada item (ADR 0309).
    Ok((links.next(page.next_cursor.as_deref()), fields.select_items(page.map({resource}::from))))
}}

/// Um `{record}` pelo id; `?fields=id,name` devolve só esses campos (ADR 0309).
#[action(GET "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.show")]
pub async fn show_{var}_{version}(
    ctx: Ctx,
    session: Session,
    Path(id): Path<{record}Id>,
    fields: Fields,
) -> Result<Sparse<{resource}>> {{
    let user = current_user(&ctx, &session).await?;
    let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &ctx.db()).await?;
    authorize!({policy}(&user, &{var}))?;
    Ok(fields.select({resource}::from({var})))
}}

/// Cria um `{record}` do usuário logado: o dono vem da sessão.
#[action(POST "/api/{version}/{path}", name = "api.{version}.{table}.create"{create_attr})]
pub async fn create_{var}_{version}(
    ctx: Ctx,
    session: Session,
    body: Body<{record}Input>,
) -> Result<Created<{resource}>> {{
    let user = current_user(&ctx, &session).await?;
    let input = body.parse()?;
    let db = ctx.db();
{checks}    let {var} = {record}::create(input.into_form(user.id), &db).await?;
    let location = format!("/api/{version}/{path}/{{}}", {var}.id);
    Ok(Created::new({resource}::from({var})).at(location))
}}

/// Altera um `{record}`. Com `If-Match` (o `ETag` do `show` sem `?fields=`), só altera a
/// versão que o cliente leu; a resposta leva o `ETag` da nova versão (ADR 0332).
#[action(PATCH "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.update")]
pub async fn update_{var}_{version}(
    ctx: Ctx,
    session: Session,
    Path(id): Path<{record}Id>,
    if_match: IfMatch,
    body: Body<{record}Input>,
) -> Result<(ETag, Json<{resource}>)> {{
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let mut {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &db).await?;
    authorize!({policy}(&user, &{var}))?;
    if_match.check(&ETag::of_json(&{resource}::from({var}.clone()))?)?;
    let input = body.parse()?;
{checks}    let owner = {var}.user_id;
    {var}.update(input.into_form(owner), &db).await?;
    let updated = {resource}::from({var});
    Ok((ETag::of_json(&updated)?, Json(updated)))
}}

/// Apaga um `{record}`. Com `If-Match`, só apaga a versão que o cliente leu (ADR 0333).
#[action(DELETE "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.delete")]
pub async fn delete_{var}_{version}(
    ctx: Ctx,
    session: Session,
    Path(id): Path<{record}Id>,
    if_match: IfMatch,
) -> Result<NoContent> {{
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let {var} = {record}::query().scoped::<{record}Policy>(&user).find(id, &db).await?;
    authorize!({policy}(&user, &{var}))?;
    if_match.check(&ETag::of_json(&{resource}::from({var}.clone()))?)?;
    {var}.delete(&db).await?;
    Ok(NoContent)
}}
"#
    )
}

/// Os `use` da API com dono, além dos do Resource.
pub(super) fn api_imports(names: &Names, refs: &[Reference]) -> Vec<String> {
    let slice = &names.slice;
    let mut imports = vec![
        format!("use crate::features::{slice}::actions::{}Input;", names.record),
        format!("use crate::features::{slice}::policies::{}Policy;", names.record),
        "use crate::features::accounts::current_user;".to_owned(),
    ];
    for r in refs.iter().filter(|r| r.owned) {
        imports
            .push(format!("use crate::features::{slice}::policies::{{manage_{}, {}Policy}};", r.target_var, r.target));
        imports.push(format!("use crate::features::{slice}::records::{};", r.target));
    }
    imports
}

/// O teste HTTP da API com dono.
pub(super) fn api_test(names: &Names, version: &str, fields: &[Field], refs: &[Reference], crate_name: &str) -> String {
    let Names { record, var, table, path, .. } = names;
    let base = format!("/api/{version}/{path}");
    let body = sample_body(fields);
    let required: Vec<&Reference> = refs.iter().filter(|r| !r.nullable).collect();
    let ana_id = if required.iter().any(|r| r.factory == Some(Factory::WithOwner)) { "ana_id" } else { "_" };
    let setup = reference_setup(refs, crate_name, "ana_id");
    let record_uses = if setup.as_deref().is_some_and(|s| s.contains(".db()")) {
        "CtxDbExt as _, DatabaseAdmin"
    } else {
        "DatabaseAdmin"
    };
    let mut out = format!(
        r#"//! Contrato HTTP de `{base}`, com dono (gerado por `rors generate api {record} --version {version}`).

use rors::axum::http::StatusCode;
use rors::record::{{{record_uses}}};
use rors::testing::{{TestApp, TestClient}};
use serde_json::{{Value, json}};

/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {{
    let app = TestApp::new({crate_name}::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}}

/// Um cliente logado numa conta nova (fictícia) e o id dela.
async fn signed_in<'a>(app: &'a TestApp, email: &str) -> (TestClient<'a>, i64) {{
    let client = app.client();
    let account = json!({{ "email": email, "password": "cavalo correto bateria grampo" }});
    let user: Value = client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED).json();
    (client, user["id"].as_i64().expect("id da conta"))
}}

/// Corpo válido de exemplo (fictício), sem o dono.
fn valid() -> Value {{
    {body}
}}

#[tokio::test]
async fn the_{version}_api_of_{table}_needs_a_login() {{
    let app = app().await;
    app.get("{base}").await.assert_status(StatusCode::UNAUTHORIZED);
    app.post_json("{base}", &valid()).await.assert_status(StatusCode::UNAUTHORIZED);
    let (ana, _) = signed_in(&app, "ana@example.com").await;
    let page: Value = ana.get("{base}").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["items"], json!([]));
    ana.get("{base}/999").await.assert_status(StatusCode::NOT_FOUND);
}}

#[tokio::test]
async fn the_{version}_api_takes_the_owner_of_{table}_from_the_session() {{
    let app = app().await;
    let (ana, _) = signed_in(&app, "ana@example.com").await;
    let mut body = valid();
    body["user_id"] = json!(1);
    let res = ana.post_json("{base}", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-422"));
}}
"#
    );
    if let Some(setup) = &setup {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn only_the_owner_reads_updates_and_deletes_a_{var}_through_the_{version}_api() {{
    let app = app().await;
    let (ana, {ana_id}) = signed_in(&app, "ana@example.com").await;{setup}
    let created: Value = ana.post_json("{base}", &body).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");
    let shown: Value = ana.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
    // `?fields=` escolhe os campos do item e de cada item da lista (ADR 0309)
    let sparse: Value = ana.get(&format!("{base}/{{id}}?fields=id")).await.assert_status(StatusCode::OK).json();
    assert_eq!(sparse, json!({{ "id": id }}));
    let sparse: Value = ana.get("{base}?fields=id").await.assert_status(StatusCode::OK).json();
    assert_eq!(sparse["items"], json!([{{ "id": id }}]));

    let (bia, _) = signed_in(&app, "bia@example.com").await;
    let page: Value = bia.get("{base}").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["items"], json!([]), "a lista só mostra os do usuário");
    // o de outro usuário responde como um que não existe: a Bia não descobre que o id existe
    bia.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);
    bia.patch_json(&format!("{base}/{{id}}"), &body).await.assert_status(StatusCode::NOT_FOUND);
    bia.delete(&format!("{base}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);

    let patched: Value = ana.patch_json(&format!("{base}/{{id}}"), &body).await.assert_status(StatusCode::OK).json();
    assert_eq!(patched["user_id"], created["user_id"], "a alteração não troca o dono");
    ana.delete(&format!("{base}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    ana.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);
}}
"#
        ));
        for r in required.iter().filter(|r| r.owned) {
            let Reference { target, target_var, .. } = r;
            out.push_str(&format!(
                r#"
#[tokio::test]
async fn the_{version}_api_refuses_a_{target_var}_of_another_user() {{
    let app = app().await;
    let (_ana, ana_id) = signed_in(&app, "ana@example.com").await;{setup}
    let (bia, _) = signed_in(&app, "bia@example.com").await;
    let res = bia.post_json("{base}", &body).await;
    // o de outro usuário responde como um que não existe (ADR 0378)
    assert_eq!(res.status, StatusCode::NOT_FOUND, "o `{target}` é da Ana: {{}}", res.text());
}}
"#
            ));
        }
    }
    out.push_str(&blank_test(&base, fields, refs, setup.as_deref()));
    out
}
