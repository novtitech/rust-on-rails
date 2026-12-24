//! Código gerado pelos geradores de dados. O formato segue o `rustfmt` padrão, e o gerador
//! ainda passa o `rustfmt` nos arquivos escritos.

use super::Names;
use super::fields::{Field, Kind};

/// Corpo de uma migration que não segue nenhum padrão de nome.
pub const EMPTY_MIGRATION_BODY: &str =
    "    // DSL: m.create_table, m.alter_table, m.add_index, m.rename_column, m.sql(up, down)…
    let _ = m;
";

/// Arquivo da migration.
pub fn migration(stamp: &str, label: &str, body: &str, doc: &str) -> String {
    let on_delete = if body.contains("OnDelete::") { "use rors::record::OnDelete;\n" } else { "" };
    format!(
        "use rors::prelude::*;\n{on_delete}\n/// {doc}\n#[migration(\"{stamp}_{label}\")]\nfn {label}(m: &mut Migration) {{\n{body}}}\n"
    )
}

/// `create_table` com os campos, `timestamps` e os índices das referências e de `:index`.
pub fn create_table(table: &str, fields: &[Field]) -> String {
    let mut body = format!("    m.create_table(\"{table}\", |t| {{\n");
    for field in fields {
        body.push_str(&format!("        {};\n", field.column_call()));
    }
    body.push_str("        t.timestamps();\n    });\n");
    for field in fields.iter().filter(|f| f.needs_index()) {
        body.push_str(&format!("    m.add_index(\"{table}\", &[\"{}\"]);\n", field.column()));
    }
    body
}

/// A coluna do tenant de um Record gerado com `--tenant` (ADR 0405): a organização do
/// `rors generate tenant`.
pub const TENANT_COLUMN: &str = "organization_id";

/// `create_table` de um Record com tenant: a coluna da organização primeiro, indexada, e cada
/// `uniq` como índice único com ela, porque o valor é único dentro de cada organização (ADR 0395).
pub fn create_table_in_tenant(table: &str, fields: &[Field]) -> String {
    let mut body = format!(
        "    m.create_table(\"{table}\", |t| {{\n        \
         // O tenant (`#[record(tenant = \"{TENANT_COLUMN}\")]`): apagar a organização apaga as linhas.\n        \
         t.references(\"{TENANT_COLUMN}\", \"organizations\").on_delete(OnDelete::Cascade);\n"
    );
    for field in fields {
        let plain = Field { unique: false, ..field.clone() };
        body.push_str(&format!("        {};\n", plain.column_call()));
    }
    body.push_str("        t.timestamps();\n    });\n");
    body.push_str(&format!("    m.add_index(\"{table}\", &[\"{TENANT_COLUMN}\"]);\n"));
    for field in fields {
        // A chave de um arquivo é única em toda a tabela, não só na organização: o storage não
        // separa os tenants, e uma chave dividida entre duas organizações levaria o arquivo de
        // uma para a outra (ADR 0441).
        if matches!(field.kind, Kind::Attachment { .. }) {
            body.push_str(&format!("    m.add_unique_index(\"{table}\", &[\"{}\"]);\n", field.column()));
        } else if field.unique {
            body.push_str(&format!(
                "    m.add_unique_index(\"{table}\", &[\"{TENANT_COLUMN}\", \"{}\"]);\n",
                field.column()
            ));
        } else if field.needs_index() {
            body.push_str(&format!("    m.add_index(\"{table}\", &[\"{}\"]);\n", field.column()));
        }
    }
    body
}

/// `alter_table` com colunas novas. `uniq` vira índice único: o SQLite não adiciona coluna
/// `UNIQUE`.
pub fn add_columns(table: &str, fields: &[Field]) -> String {
    let mut body = format!("    m.alter_table(\"{table}\", |t| {{\n");
    for field in fields {
        let plain = Field { unique: false, ..field.clone() };
        body.push_str(&format!("        {};\n", plain.column_call()));
    }
    body.push_str("    });\n");
    for field in fields {
        if field.unique {
            body.push_str(&format!("    m.add_unique_index(\"{table}\", &[\"{}\"]);\n", field.column()));
        } else if field.needs_index() {
            body.push_str(&format!("    m.add_index(\"{table}\", &[\"{}\"]);\n", field.column()));
        }
    }
    body
}

/// `use` de `records.rs` (as referências a outras fatias são acrescentadas pelo chamador).
pub fn record_imports(fields: &[Field]) -> Vec<String> {
    let mut imports = vec!["use rors::prelude::*;".to_owned()];
    if fields.iter().any(|f| f.kind == Kind::Date) {
        imports.push("use rors::record::Date;".to_owned());
    }
    imports.push("use serde::{Deserialize, Serialize};".to_owned());
    imports
}

/// Record e changeset. Com `tenant`, o Record tem a coluna da organização, que o changeset não
/// traz: o `create` a preenche com o tenant do escopo (ADR 0387).
pub fn record(names: &Names, fields: &[Field], command: &str, tenant: bool) -> String {
    let Names { record, table, .. } = names;
    let mut attr = format!("table = \"{table}\", timestamps");
    if tenant {
        attr.push_str(&format!(", tenant = \"{TENANT_COLUMN}\", belongs_to(Organization)"));
    }
    for field in fields {
        if let Kind::References { target, .. } = &field.kind {
            attr.push_str(&format!(", belongs_to({target})"));
        }
    }
    // O scaffold usa o Record e o changeset nas props das páginas e no formulário (ADR 0042).
    let contract = if command == "scaffold" { ", Contract" } else { "" };
    let attr_line = format!("#[record({attr})]");
    let attr_block = if attr_line.len() <= 100 {
        attr_line
    } else {
        let parts: Vec<String> = split_attr(&attr).into_iter().map(|p| format!("    {p},\n")).collect();
        format!("#[record(\n{})]", parts.concat())
    };

    let mut out = String::new();
    for field in fields {
        if let Kind::Enum { type_name, values } = &field.kind {
            out.push_str(&db_enum(type_name, values, &field.name, record, contract));
        }
    }
    out.push_str(&format!(
        "/// `{record}` gravado na tabela `{table}` (gerado por `rors generate {command}`).\n\
         #[derive(Record, Debug, Clone, PartialEq, Serialize{contract})]\n{attr_block}\npub struct {record} {{\n    pub id: {record}Id,\n"
    ));
    if tenant {
        out.push_str(&format!("    /// A organização (o tenant), preenchida pelo escopo da requisição.\n    pub {TENANT_COLUMN}: OrganizationId,\n"));
    }
    for field in fields {
        out.push_str(&format!("    pub {}: {},\n", field.column(), field.rust_type()));
    }
    out.push_str("    pub created_at: Timestamp,\n    pub updated_at: Timestamp,\n}\n\n");
    out.push_str(&format!(
        "/// Dados aceitos para criar ou alterar um `{record}`: só estes campos são gravados.\n\
         #[derive(Changeset, Debug, Deserialize{contract})]\n#[changeset(for = {record})]\n#[serde(deny_unknown_fields)]\n\
         pub struct {record}Form {{\n"
    ));
    for field in fields {
        if field.is_required_string() {
            out.push_str(&format!("    #[validate(not_blank, length(max = {}))]\n", field.max_len()));
        } else if field.kind == Kind::String {
            out.push_str(&format!("    #[validate(length(max = {}))]\n", field.max_len()));
        } else if matches!(field.kind, Kind::Attachment { .. }) {
            out.push_str(&format!("    #[validate(custom = {})]\n", super::fields::attachment_check(&field.name)));
        }
        if field.nullable {
            out.push_str("    #[serde(default)]\n");
        }
        out.push_str(&format!("    pub {}: {},\n", field.column(), field.rust_type()));
    }
    out.push_str("}\n");
    for field in fields {
        if let Kind::Attachment { prefix, .. } = &field.kind {
            out.push_str(&format!(
                "\n/// `{name}` só aceita arquivos enviados em `{prefix}/`: outra chave levaria o\n\
                 /// download a um arquivo que não é deste campo (ADR 0439).\n\
                 fn {check}(key: &str) -> Result<(), String> {{\n    \
                 rors::storage::StorageKey::check_in(key, \"{prefix}\")\n}}\n",
                name = field.column(),
                check = super::fields::attachment_check(&field.name),
            ));
        }
    }
    out
}

/// Enum de um campo `enum{…}`, gravado como texto (ADR 0076).
fn db_enum(type_name: &str, values: &[String], field: &str, record: &str, contract: &str) -> String {
    use heck::ToUpperCamelCase as _;
    let variants: String = values.iter().map(|v| format!("    {},\n", v.to_upper_camel_case())).collect();
    format!(
        "/// Valores de `{record}.{field}`, gravados como texto em snake_case.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, DbEnum{contract})]\n\
         #[serde(rename_all = \"snake_case\")]\npub enum {type_name} {{\n{variants}}}\n\n"
    )
}

/// Divide `table = "x", timestamps, belongs_to(A)` nas vírgulas de nível zero.
fn split_attr(attr: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0_i32, 0);
    for (i, c) in attr.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(attr.get(start..i).unwrap_or_default().trim().to_owned());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(attr.get(start..).unwrap_or_default().trim().to_owned());
    parts
}

/// `mod.rs` de uma fatia nova.
pub fn slice_mod(slice: &str, command: &str) -> String {
    format!("//! Fatia `{slice}` (gerada por `rors generate {command}`).\n")
}

/// Struct dos parâmetros de página de `GET /<tabela>`.
pub fn page_struct(names: &Names) -> String {
    format!("{}Page", heck::ToUpperCamelCase::to_upper_camel_case(names.table.as_str()))
}

/// Nomes das funções das cinco actions.
pub fn action_functions(names: &Names) -> [String; 5] {
    let Names { table, var, .. } = names;
    [
        format!("list_{table}"),
        format!("show_{var}"),
        format!("create_{var}"),
        format!("update_{var}"),
        format!("delete_{var}"),
    ]
}

/// Aviso no topo de um `actions.rs` novo: as rotas nascem sem autorização (ADR 0007, ADR 0025).
pub const PUBLIC_ROUTES_NOTE: &str = "//! Actions JSON geradas por `rors generate resource`.
//!
//! Atenção: estas rotas são públicas, inclusive as que alteram dados. Antes de expô-las, exija
//! login (`rors generate auth`) e chame `authorize!(sua_policy(..))?` nas que alteram dados;
//! `rors check authz` lista as que faltam.
";

/// `use` de `actions.rs`.
pub fn action_imports(names: &Names, tenant: bool) -> Vec<String> {
    let mut out = vec![
        "use rors::prelude::*;".to_owned(),
        "use serde::Deserialize;".to_owned(),
        format!("use super::records::{{{0}, {0}Form, {0}Id, {1}}};", names.record, names.table),
    ];
    if tenant {
        out.push(format!("use crate::features::{TENANT_SLICE}::User;"));
    }
    out
}

/// O cabeçalho do `actions.rs` com `--tenant` (ADR 0411): as rotas pedem login e a organização.
pub const TENANT_ROUTES_NOTE: &str = "//! Actions JSON geradas por `rors generate resource --tenant`.
//!
//! Pedem login e a organização do subdomínio, que o `OrganizationTenant` só resolve para os
//! membros. Dentro da organização, todo membro lê e altera; onde só alguns podem, chame
//! `authorize!(sua_policy(..))?`.
";

/// A fatia do `rors generate tenant`, com `User`, `Organization` e o resolvedor.
pub const TENANT_SLICE: &str = "accounts";

/// O nome da função que, nas actions com `--tenant`, exige a organização do subdomínio.
pub const ORGANIZATION_GUARD: &str = "require_organization";

/// A função das actions com `--tenant` (ADR 0411): sem a organização do subdomínio no escopo,
/// `404`, em vez do `RORS-DB-044` do Record com tenant fora de um escopo.
pub const ORGANIZATION_GUARD_FN: &str = r#"/// A organização do subdomínio, resolvida pelo `OrganizationTenant` só para os membros
/// (`rors generate tenant`). Sem ela, não há registros a mostrar: `404`.
fn require_organization() -> Result<()> {
    match rors::record::tenant::current() {
        rors::record::tenant::TenantScope::One(_) => Ok(()),
        _ => Err(AppError::not_found("Nenhuma organização neste endereço.")),
    }
}
"#;

/// A assinatura de uma action, com o login primeiro nas actions com `--tenant`.
fn signature(function: &str, params: &[String], ret: &str, tenant: bool) -> String {
    let mut all: Vec<String> = Vec::with_capacity(params.len() + 1);
    all.push("ctx: Ctx".to_owned());
    if tenant {
        all.push("Current(_user): Current<User>".to_owned());
    }
    all.extend(params.iter().cloned());
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    one_line_or_split(
        &format!("pub async fn {function}({}) -> {ret} {{", refs.join(", ")),
        &refs,
        &format!("pub async fn {function}("),
        &format!(") -> {ret} {{"),
    )
}

/// As cinco actions JSON. Com `tenant` (ADR 0411), cada uma pede login e a organização do
/// subdomínio; o Record com tenant filtra o resto.
pub fn actions(names: &Names, tenant: bool) -> String {
    let Names { record, var, table, path, .. } = names;
    let page = page_struct(names);
    let [list, show, create, update, delete] = action_functions(names);
    let id = format!("Path(id): Path<{record}Id>");
    let form = format!("Json(form): Json<{record}Form>");
    let index_sig = signature(
        &list,
        &[format!("Query(params): Query<{page}>")],
        &format!("Result<Json<Paginated<{record}>>>"),
        tenant,
    );
    let show_sig = signature(&show, std::slice::from_ref(&id), &format!("Result<Json<{record}>>"), tenant);
    let create_sig = signature(&create, std::slice::from_ref(&form), &format!("Result<Created<{record}>>"), tenant);
    let update_sig = signature(&update, &[id.clone(), form], &format!("Result<Json<{record}>>"), tenant);
    let delete_sig = signature(&delete, &[id], "Result<NoContent>", tenant);
    let guard = if tenant { format!("    {ORGANIZATION_GUARD}()?;\n") } else { String::new() };
    format!(
        r#"/// Página de `GET /{path}`: `?page=` (a partir de 1) e `?per_page=` (padrão 20).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct {page} {{
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}}

#[action(GET "/{path}", name = "{table}.index")]
{index_sig}
{guard}    let page = {record}::query()
        .order({table}::id.asc())
        .paginate(params.page.unwrap_or(1), params.per_page.unwrap_or(20), &ctx.db())
        .await?;
    Ok(Json(page))
}}

#[action(GET "/{path}/{{id}}", name = "{table}.show")]
{show_sig}
{guard}    Ok(Json({record}::find(id, &ctx.db()).await?))
}}

#[action(POST "/{path}", name = "{table}.create")]
{create_sig}
{guard}    let {var} = {record}::create(form, &ctx.db()).await?;
    let location = format!("/{path}/{{}}", {var}.id);
    Ok(Created::new({var}).at(location))
}}

#[action(PUT "/{path}/{{id}}", name = "{table}.update")]
{update_sig}
{guard}    let db = ctx.db();
    let mut {var} = {record}::find(id, &db).await?;
    {var}.update(form, &db).await?;
    Ok(Json({var}))
}}

#[action(DELETE "/{path}/{{id}}", name = "{table}.delete")]
{delete_sig}
{guard}    let db = ctx.db();
    {record}::find(id, &db).await?.delete(&db).await?;
    Ok(NoContent)
}}
"#
    )
}

/// Assinatura numa linha se couber em 100 colunas; senão, um parâmetro por linha.
fn one_line_or_split(line: &str, params: &[&str], open: &str, close: &str) -> String {
    if line.len() <= 100 {
        return line.to_owned();
    }
    let params: String = params.iter().map(|p| format!("    {p},\n")).collect();
    format!("{open}\n{params}{close}")
}

/// Corpo JSON de exemplo com todos os campos.
pub(super) fn sample_body(fields: &[Field]) -> String {
    let pairs: Vec<String> = fields.iter().map(|f| format!("\"{}\": {}", f.column(), f.sample_json())).collect();
    format!("json!({{ {} }})", pairs.join(", "))
}

const TEST_APP: &str = r#"/// Aplicação com o banco de teste (SQLite em memória, um por `TestApp`) já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(__CRATE__::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração do banco");
    admin.migrate().await.expect("as migrations aplicam");
    app
}
"#;

/// Teste de persistência do `generate model`.
pub fn model_test(names: &Names, fields: &[Field], crate_name: &str) -> String {
    let Names { record, var, table, slice, .. } = names;
    let mut out = format!(
        "//! Persistência de `{record}` (gerado por `rors generate model`).\n\n\
         use {crate_name}::features::{slice}::{{{record}, {record}Form}};\n\
         use rors::prelude::*;\nuse rors::record::DatabaseAdmin;\nuse rors::testing::TestApp;\nuse serde_json::json;\n\n"
    );
    out.push_str(&TEST_APP.replace("__CRATE__", crate_name));
    out.push_str(&format!(
        "\n/// Dados de exemplo (fictícios).\nfn form() -> {record}Form {{\n    serde_json::from_value({}).expect(\"dados de exemplo válidos\")\n}}\n",
        sample_body(fields)
    ));
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;
    let db = app.ctx().db();
    assert!({record}::create(form(), &db).await.is_err(), "o `{column}` 999 não existe");
    assert_eq!({record}::count(&db).await.expect("conta"), 0);
}}
"#,
            name = reference.name,
            column = reference.column(),
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_are_saved_found_and_deleted() {{
    let app = app().await;
    let db = app.ctx().db();
    let {var} = {record}::create(form(), &db).await.expect("grava");
    assert_eq!({record}::find({var}.id, &db).await.expect("encontra"), {var});
    assert_eq!({record}::count(&db).await.expect("conta"), 1);
    {var}.delete(&db).await.expect("apaga");
    assert_eq!({record}::count(&db).await.expect("conta"), 0);
}}
"#
        ));
    }
    if let Some(field) = fields.iter().find(|f| f.is_required_string()) {
        let name = &field.name;
        out.push_str(&format!(
            r#"
#[test]
fn blank_{name}_is_rejected() {{
    let mut form = form();
    form.{name} = " ".to_owned();
    assert!(form.validate().is_err());
}}
"#
        ));
    }
    out
}

/// Teste de persistência do `generate model --tenant` (ADR 0405): grava e lê no tenant de uma
/// organização, e confere que outra organização não vê a linha e que, sem tenant, é erro.
pub fn model_test_in_tenant(names: &Names, fields: &[Field], crate_name: &str) -> String {
    let Names { record, var, table, slice, .. } = names;
    let mut out = format!(
        "//! Persistência de `{record}` no tenant (gerado por `rors generate model --tenant`).\n\n\
         use {crate_name}::features::accounts::{{NewOrganization, Organization}};\n\
         use {crate_name}::features::{slice}::{{{record}, {record}Form}};\n\
         use rors::prelude::*;\nuse rors::record::DatabaseAdmin;\nuse rors::record::tenant::with_tenant;\n\
         use rors::testing::TestApp;\nuse serde_json::json;\n\n"
    );
    out.push_str(&TEST_APP.replace("__CRATE__", crate_name));
    out.push_str(&format!(
        "\n/// Dados de exemplo (fictícios).\nfn form() -> {record}Form {{\n    serde_json::from_value({}).expect(\"dados de exemplo válidos\")\n}}\n",
        sample_body(fields)
    ));
    out.push_str(
        r#"
/// Uma organização (fictícia) para o tenant.
async fn organization(app: &TestApp, slug: &str) -> Organization {
    let new = NewOrganization { name: slug.to_owned(), slug: slug.to_owned() };
    Organization::create(new, &app.ctx().db()).await.expect("organização")
}
"#,
    );
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;
    let db = app.ctx().db();
    let acme = organization(&app, "acme").await.id.get();
    assert!(with_tenant(acme, {record}::create(form(), &db)).await.is_err(), "o `{column}` 999 não existe");
    assert_eq!(with_tenant(acme, {record}::count(&db)).await.expect("conta"), 0);
}}
"#,
            name = reference.name,
            column = reference.column(),
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_are_saved_found_and_deleted_in_their_organization() {{
    let app = app().await;
    let db = app.ctx().db();
    let (acme, globex) = (organization(&app, "acme").await, organization(&app, "globex").await);
    let {var} = with_tenant(acme.id.get(), {record}::create(form(), &db)).await.expect("grava no tenant");
    assert_eq!({var}.{TENANT_COLUMN}, acme.id, "a organização vem do escopo");
    let found = with_tenant(acme.id.get(), {record}::find({var}.id, &db)).await.expect("encontra");
    assert_eq!(found, {var});
    assert_eq!(with_tenant(globex.id.get(), {record}::count(&db)).await.expect("conta"), 0, "outra organização não vê");
    assert!({record}::count(&db).await.is_err(), "sem tenant, erro em vez de dados");
    with_tenant(acme.id.get(), {var}.delete(&db)).await.expect("apaga");
    assert_eq!(with_tenant(acme.id.get(), {record}::count(&db)).await.expect("conta"), 0);
}}
"#
        ));
    }
    if let Some(field) = fields.iter().find(|f| f.is_required_string()) {
        let name = &field.name;
        out.push_str(&format!(
            r#"
#[test]
fn blank_{name}_is_rejected() {{
    let mut form = form();
    form.{name} = " ".to_owned();
    assert!(form.validate().is_err());
}}
"#
        ));
    }
    out
}

/// Teste HTTP do `generate resource --tenant` (ADR 0411): dois membros de organizações
/// diferentes, cada um no subdomínio da sua.
pub fn resource_test_in_tenant(names: &Names, fields: &[Field], crate_name: &str) -> String {
    let Names { record, table, path, .. } = names;
    let mut out = format!(
        "//! Contrato HTTP de `/{path}` na organização (gerado por `rors generate resource {record} --tenant`).\n\
         //!\n\
         //! Nos testes, `app.url` é `http://localhost:3000` (`config/test.toml`): a organização `acme`\n\
         //! responde em `acme.localhost`.\n\n\
         use {crate_name}::features::{TENANT_SLICE}::{{User, create_organization}};\n\
         use rors::axum::body::Body;\nuse rors::axum::http::{{Method, Request, StatusCode, header}};\n\
         use rors::prelude::*;\nuse rors::record::DatabaseAdmin;\n\
         use rors::testing::{{TestApp, TestClient, TestResponse}};\nuse serde_json::{{Value, json}};\n\n"
    );
    out.push_str(&TEST_APP.replace("__CRATE__", crate_name));
    out.push_str(&format!(
        "\n/// Corpo válido de exemplo (fictício).\nfn valid() -> Value {{\n    {}\n}}\n",
        sample_body(fields)
    ));
    out.push_str(
        r#"
const PASSWORD: &str = "cavalo correto bateria grampo";

/// Um cliente logado numa conta nova (fictícia), dono de uma organização nova com o `slug`.
async fn member_of<'a>(app: &'a TestApp, email: &str, slug: &str) -> TestClient<'a> {
    let client = app.client();
    let account = json!({ "email": email, "password": PASSWORD });
    client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED);
    let db = app.ctx().db();
    let users = User::query().all(&db).await.expect("contas");
    let user = users.into_iter().find(|u| u.email == email).expect("a conta criada");
    let mut tx = db.begin().await.expect("transação");
    create_organization(slug, slug, user.id, &mut tx).await.expect("organização");
    tx.commit().await.expect("commit");
    client
}

/// Uma requisição no host dado, com corpo JSON se houver.
async fn on(client: &TestClient<'_>, method: Method, host: &str, uri: &str, body: Option<&Value>) -> TestResponse {
    let req = Request::builder().method(method).uri(uri).header(header::HOST, host);
    let req = match body {
        Some(body) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())),
        None => req.body(Body::empty()),
    };
    client.request(req.expect("requisição")).await
}
"#,
    );
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;
    let ana = member_of(&app, "ana@example.com", "acme").await;
    let res = on(&ana, Method::POST, "acme.localhost", "/{path}", Some(&valid())).await;
    // 409 no SQLite; 422 no campo `{column}` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `{column}` 999 não existe: {{}}",
        res.text()
    );
    let page: Value = on(&ana, Method::GET, "acme.localhost", "/{path}", None).await.assert_status(StatusCode::OK).json();
    assert_eq!(page["total"], 0);
}}
"#,
            name = reference.name,
            column = reference.column(),
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_live_in_the_organization_of_the_subdomain() {{
    let app = app().await;
    let ana = member_of(&app, "ana@example.com", "acme").await;
    let bia = member_of(&app, "bia@example.com", "globex").await;
    let (acme, globex) = ("acme.localhost", "globex.localhost");

    let res = on(&ana, Method::POST, acme, "/{path}", Some(&valid())).await.assert_status(StatusCode::CREATED);
    let created: Value = res.json();
    let id = created["id"].as_i64().expect("id numérico");
    let item = format!("/{path}/{{id}}");
    let shown: Value = on(&ana, Method::GET, acme, &item, None).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
    let page: Value = on(&ana, Method::GET, acme, "/{path}", None).await.assert_status(StatusCode::OK).json();
    assert_eq!(page["total"], 1);

    // A outra organização não vê nem altera: o mesmo 404 de um id que não existe.
    let page: Value = on(&bia, Method::GET, globex, "/{path}", None).await.assert_status(StatusCode::OK).json();
    assert_eq!(page["total"], 0);
    on(&bia, Method::GET, globex, &item, None).await.assert_status(StatusCode::NOT_FOUND);
    on(&bia, Method::PUT, globex, &item, Some(&valid())).await.assert_status(StatusCode::NOT_FOUND);
    on(&bia, Method::DELETE, globex, &item, None).await.assert_status(StatusCode::NOT_FOUND);
    // Quem não é membro não entra; sem subdomínio, não há organização; sem login, 401.
    on(&bia, Method::GET, acme, "/{path}", None).await.assert_status(StatusCode::NOT_FOUND);
    on(&ana, Method::GET, "localhost:3000", "/{path}", None).await.assert_status(StatusCode::NOT_FOUND);
    on(&app.client(), Method::GET, acme, "/{path}", None).await.assert_status(StatusCode::UNAUTHORIZED);

    on(&ana, Method::PUT, acme, &item, Some(&valid())).await.assert_status(StatusCode::OK);
    on(&ana, Method::DELETE, acme, &item, None).await.assert_status(StatusCode::NO_CONTENT);
    on(&ana, Method::GET, acme, &item, None).await.assert_status(StatusCode::NOT_FOUND);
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
    let app = app().await;
    let ana = member_of(&app, "ana@example.com", "acme").await;
    let mut body = valid();
    body["{name}"] = json!(" ");
    let res = on(&ana, Method::POST, "acme.localhost", "/{path}", Some(&body)).await;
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

/// Teste HTTP do `generate resource`.
pub fn resource_test(names: &Names, fields: &[Field], crate_name: &str) -> String {
    let Names { record, table, path, .. } = names;
    let mut out = format!(
        "//! Contrato HTTP de `/{path}` (gerado por `rors generate resource {record}`).\n\n\
         use rors::axum::http::StatusCode;\nuse rors::record::DatabaseAdmin;\nuse rors::testing::TestApp;\n\
         use serde_json::{{Value, json}};\n\n"
    );
    out.push_str(&TEST_APP.replace("__CRATE__", crate_name));
    out.push_str(&format!(
        "\n/// Corpo válido de exemplo (fictício).\nfn valid() -> Value {{\n    {}\n}}\n",
        sample_body(fields)
    ));
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_need_an_existing_{name}() {{
    let app = app().await;
    let res = app.post_json("/{path}", &valid()).await;
    // 409 no SQLite; 422 no campo `{column}` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `{column}` 999 não existe: {{}}",
        res.text()
    );
    let page: Value = app.get("/{path}").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["total"], 0);
    let res = app.get("/{path}/1").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
}}
"#,
            name = reference.name,
            column = reference.column(),
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_are_created_listed_updated_and_deleted() {{
    let app = app().await;
    let res = app.post_json("/{path}", &valid()).await.assert_status(StatusCode::CREATED);
    let created: Value = res.json();
    let id = created["id"].as_i64().expect("id numérico");
    assert_eq!(res.header("location"), Some(format!("/{path}/{{id}}").as_str()));
    let shown: Value = app.get(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
    let page: Value = app.get("/{path}").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["total"], 1);

    app.put_json(&format!("/{path}/{{id}}"), &valid()).await.assert_status(StatusCode::OK);
    app.delete(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NO_CONTENT);
    let res = app.get(&format!("/{path}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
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
    let res = app().await.post_json("/{path}", &body).await;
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
