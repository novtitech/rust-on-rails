//! `rors generate api` (ADR 0044): API JSON versionada sobre um Record existente, com uma
//! representação própria (`<Record>Resource`), para que o modelo de persistência não vaze.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::fields::{Field, Kind, table_name};
use super::scaffold::{
    Access, ExistingPolicy, TestAccess, access, declare_modules, plan_policy, policy_fn, test_access,
};
use super::{Names, Plan, append_line, find_record, require_database};

/// Opções de `generate api`.
#[derive(Debug, Clone)]
pub struct ApiOpts<'a> {
    pub record: &'a str,
    /// `v1`, `v2`…
    pub version: &'a str,
    pub crate_name: &'a str,
}

/// Aviso da CLI a cada `generate api`.
pub const WARNING: &str = "as leituras da API são públicas, e as escritas usam a policy da fatia, que só libera em \
     development e test (build de depuração) até você escrever a regra; a lista é paginada por cursor \
     (`?cursor=`/`?limit=`); o OpenAPI sai em `/api/openapi.json` (development e test) e no `rors contracts`";

/// Um campo de struct lido de `records.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RustField {
    name: String,
    ty: String,
    /// `#[validate(not_blank…)]` logo acima: texto em branco dá `422`.
    not_blank: bool,
    /// `length(max = N)` no `#[validate(..)]` logo acima.
    max_len: Option<u32>,
    /// `custom = <campo>_key_is_an_upload` logo acima: a coluna de um `attachment` (ADR 0439).
    storage_key: bool,
}

/// Aviso da CLI sobre a ordenação da lista (ADR 0193).
pub const SORT_WARNING: &str = "a lista aceita `?sort=` por um dos campos de `SORTABLE` (`-` na frente para decrescente), \
     com o cursor preso à ordem pedida, e os filtros `filter[..]` declarados no `ListParams` (igualdade nos textos, \
     intervalo nos números e datas); em tabelas grandes, crie um índice para cada campo ordenado ou filtrado (o `id` \
     já tem) ou tire-o da lista";

/// Aviso da CLI a cada `generate api` de um Record com dono (ADR 0071).
pub const OWNER_WARNING: &str = "cada registro é do usuário logado: toda rota exige login, a lista mostra só os dele, e o de \
     outro usuário responde `404`, como um que não existe (o escopo `<Record>Policy` de policies.rs); a lista é paginada por cursor; o OpenAPI sai em `/api/openapi.json` (development e test) e no `rors contracts`";

/// Complemento do aviso quando as actions têm login: se aceitam o token de API (ADR 0073).
const WITH_TOKENS: &str =
    "as actions com login também aceitam `Authorization: Bearer` (tokens de `rors generate api-tokens`)";
const WITHOUT_TOKENS: &str =
    "para aceitar `Authorization: Bearer` nas actions com login, rode `rors generate api-tokens` antes deste gerador";

/// `generate api`: `api/<versão>/<tabela>.rs` com o Resource e as cinco actions, a policy da
/// fatia (reaproveitada se já existir) e `tests/api_<versão>_<tabela>.rs`.
#[cfg(test)]
pub fn api(root: &Path, opts: &ApiOpts<'_>) -> Result<Plan> {
    api_with_warning(root, opts).map(|(plan, _)| plan)
}

/// [`api`] e os avisos que a CLI mostra: [`WARNING`] ou, com dono, [`OWNER_WARNING`], e se as
/// actions com login aceitam o token de API.
pub fn api_with_warning(root: &Path, opts: &ApiOpts<'_>) -> Result<(Plan, Vec<&'static str>)> {
    require_database(root)?;
    check_version(opts.version)?;
    super::fields::check_record_name(opts.record)?;
    let Some(slice) = find_record(root, opts.record)? else {
        bail!(
            "o Record `{0}` não existe em src/features/*/records.rs; crie-o antes com `rors generate model {0} \
             campos…` (ou `resource`/`scaffold`)",
            opts.record
        );
    };
    let names = Names::new(opts.record, Some(&slice))?;
    let records_rel = format!("src/features/{slice}/records.rs");
    let records = fs::read_to_string(root.join(&records_rel)).with_context(|| format!("lendo {records_rel}"))?;
    let record_fields = struct_fields(&records, &names.record)
        .with_context(|| format!("o struct `{}` em {records_rel} não pôde ser lido", names.record))?;
    if !record_fields.iter().any(|f| f.name == "id") {
        bail!("o Record `{}` em {records_rel} não tem o campo `id`", names.record);
    }
    let form = format!("{}Form", names.record);
    let form_fields = struct_fields(&records, &form).with_context(|| {
        format!(
            "o changeset `{form}` não existe em {records_rel}: a API grava por ele. Declare-o com \
             `#[derive(Changeset, Deserialize)]` e `#[changeset(for = {})]`",
            names.record
        )
    })?;
    let body_fields = form_fields.iter().map(|f| to_field(f, &records, &names.table)).collect::<Result<Vec<_>>>()?;

    let mut plan = Plan::default();
    let access = access(&plan, root, &names)?;
    let owned = match access {
        Access::Owned => Some(owned_api(root, &names, &body_fields)?),
        _ => None,
    };
    // Sem dono, as escritas recebem o `<Record>Form`. Com dono, recebem o `<Record>Input` de
    // `actions.rs`, e a lista filtra pela coluna do dono.
    let local = if owned.is_some() { vec![names.table.clone()] } else { vec![names.table.clone(), form] };
    let imports = resource_imports(root, &names, &record_fields, local, &records)?;
    let dir = format!("src/features/{slice}/api");
    add_module(
        &mut plan,
        root,
        &format!("{dir}/mod.rs"),
        "//! API JSON versionada (gerada por `rors generate api`).\n",
        opts.version,
    )?;
    let version_doc = format!("//! Versão `{}` da API.\n", opts.version);
    add_module(&mut plan, root, &format!("{dir}/{}/mod.rs", opts.version), &version_doc, &names.table)?;
    let writes = owned.as_ref().map_or(Writes::Policy(access), |o| Writes::Owned(&o.refs));
    let mut code = module(&names, opts.version, &record_fields, &imports, &slice, writes);
    // Com os tokens de API (ADR 0073), quem faz login também entra por `Authorization: Bearer`.
    let tokens = access != Access::Anyone
        && plan.current(root, "src/features/accounts/mod.rs")?.is_some_and(|m| m.contains("current_api_user"));
    if tokens {
        code = with_api_tokens(&code, &names.table);
    }
    plan.create(root, &format!("{dir}/{}/{}.rs", opts.version, names.table), code)?;
    declare_modules(&mut plan, root, &slice, &["mod api;"])?;
    plan_policy(&mut plan, root, &names, ExistingPolicy::Reuse, access)?;
    if let Some(o) = &owned {
        super::scaffold::plan_target_scopes(&mut plan, root, &names, &o.refs)?;
    }

    let test_rel = format!("tests/api_{}_{}.rs", opts.version, names.table);
    let mut test_code = match &owned {
        Some(o) => super::owned::api_test(&names, opts.version, &o.fields, &o.refs, opts.crate_name),
        None => test(&names, opts, &body_fields, &form_fields, access),
    };
    if tokens {
        test_code.push_str(&token_test(&names, opts.version));
    }
    plan.create(root, &test_rel, test_code)?;
    let mut warnings = vec![if owned.is_some() { OWNER_WARNING } else { WARNING }, SORT_WARNING];
    if access != Access::Anyone {
        warnings.push(if tokens { WITH_TOKENS } else { WITHOUT_TOKENS });
    }
    Ok((plan, warnings))
}

/// As actions com login aceitam também o token de API: `current_api_user` no lugar do
/// `current_user`, com o `Option<BearerToken>` ao lado da sessão. As actions `GET` pedem o
/// escopo `ApiScope::Read`; as demais, `ApiScope::Write` (ADR 0189), sempre sobre o recurso da
/// tabela (`.on("products")`, ADR 0208) e com o nome da rota (`.action("api.v1.products.index")`,
/// ADR 0386), para os tokens restritos a actions.
fn with_api_tokens(code: &str, table: &str) -> String {
    let code = code
        .replace(
            "use crate::features::accounts::current_user;",
            "use crate::features::accounts::{ApiScope, current_api_user};",
        )
        .replace("session: Session, ", "session: Session, token: Option<BearerToken>, ")
        .replace("    session: Session,\n", "    session: Session,\n    token: Option<BearerToken>,\n");
    let mut out = String::with_capacity(code.len());
    for (i, part) in code.split("#[action(").enumerate() {
        if i > 0 {
            out.push_str("#[action(");
        }
        let scope = if part.starts_with("GET ") { "ApiScope::Read" } else { "ApiScope::Write" };
        let mut scope = format!("{scope}.on(\"{table}\")");
        if let Some(name) = route_name(part) {
            scope.push_str(&format!(".action(\"{name}\")"));
        }
        out.push_str(&part.replace(
            "current_user(&ctx, &session)",
            &format!("current_api_user(&ctx, &session, token.as_ref(), {scope})"),
        ));
    }
    out
}

/// O `name = ".."` dos argumentos de um `#[action(..)]` (o texto logo depois de `#[action(`).
fn route_name(args: &str) -> Option<&str> {
    let args = args.split(")]").next()?;
    let rest = args.split_once("name = \"")?.1;
    rest.split_once('"').map(|(name, _)| name)
}

/// O teste do token de API: sem login é `401`; com um token `write` criado pela sessão, a action
/// passa do login (e um id inexistente é `404`); um token inválido é `401`, e um `read` é `403`.
fn token_test(names: &Names, version: &str) -> String {
    let base = format!("/api/{version}/{}", names.path);
    format!(
        r#"
/// `DELETE` só com o token, sem cookies.
async fn delete_with_token(app: &TestApp, uri: &str, token: &str) -> StatusCode {{
    let req = rors::axum::http::Request::builder()
        .method("DELETE")
        .uri(uri)
        .header(rors::axum::http::header::AUTHORIZATION, format!("Bearer {{token}}"))
        .body(rors::axum::body::Body::empty())
        .expect("requisição válida");
    app.request(req).await.status
}}

#[tokio::test]
async fn the_{version}_api_of_{table}_accepts_an_api_token() {{
    let app = app().await;
    let client = app.client();
    let account = json!({{ "email": "token@example.com", "password": "cavalo correto bateria grampo" }});
    client.post_json("/registration", &account).await.assert_status(StatusCode::CREATED);
    let created: Value = client.post_json("/api_tokens", &json!({{ "name": "teste", "scope": "write" }})).await.json();
    let token = created["token"].as_str().expect("token criado");
    app.delete("{base}/999").await.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(delete_with_token(&app, "{base}/999", token).await, StatusCode::NOT_FOUND);
    assert_eq!(delete_with_token(&app, "{base}/999", "rors_invalido").await, StatusCode::UNAUTHORIZED);
    // Um token só de leitura (o padrão) não altera dados (ADR 0189).
    let read: Value = client.post_json("/api_tokens", &json!({{ "name": "leitura" }})).await.json();
    let read = read["token"].as_str().expect("token criado");
    assert_eq!(delete_with_token(&app, "{base}/999", read).await, StatusCode::FORBIDDEN);
    // Restrito a outro recurso, não passa; restrito a este, passa (ADR 0208).
    let other = json!({{ "name": "outro", "scope": "write", "resources": ["outro_recurso"] }});
    let other: Value = client.post_json("/api_tokens", &other).await.json();
    let other = other["token"].as_str().expect("token criado");
    assert_eq!(delete_with_token(&app, "{base}/999", other).await, StatusCode::FORBIDDEN);
    let own = json!({{ "name": "este", "scope": "write", "resources": ["{table}"] }});
    let own: Value = client.post_json("/api_tokens", &own).await.json();
    let own = own["token"].as_str().expect("token criado");
    assert_eq!(delete_with_token(&app, "{base}/999", own).await, StatusCode::NOT_FOUND);
    // Restrito a outra action, não passa; restrito a esta, passa (ADR 0386).
    let show = json!({{ "name": "consulta", "scope": "write", "actions": ["api.{version}.{table}.show"] }});
    let show: Value = client.post_json("/api_tokens", &show).await.json();
    let show = show["token"].as_str().expect("token criado");
    assert_eq!(delete_with_token(&app, "{base}/999", show).await, StatusCode::FORBIDDEN);
    let delete = json!({{ "name": "remoção", "scope": "write", "actions": ["api.{version}.{table}.delete"] }});
    let delete: Value = client.post_json("/api_tokens", &delete).await.json();
    let delete = delete["token"].as_str().expect("token criado");
    assert_eq!(delete_with_token(&app, "{base}/999", delete).await, StatusCode::NOT_FOUND);
}}
"#,
        table = names.table,
    )
}

/// `v1`, `v2`… até `v999`, sem zero à esquerda: vira parte do caminho e do nome do módulo.
fn check_version(version: &str) -> Result<()> {
    let digits = version.strip_prefix('v').unwrap_or_default();
    let valid = !digits.is_empty()
        && digits.len() <= 3
        && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit());
    if !valid {
        bail!("versão `{version}` inválida: use `v1`, `v2`… (a letra `v` e um número sem zero à esquerda)");
    }
    Ok(())
}

/// Quem pode escrever pela API.
#[derive(Clone, Copy)]
enum Writes<'a> {
    /// A policy da fatia, sem dono: leituras públicas.
    Policy(Access),
    /// Cada registro tem dono (ADR 0071): tudo exige login, e só o dono lê e altera.
    Owned(&'a [super::owned::Reference]),
}

const PUBLIC_READS: &str = "Atenção: as leituras são públicas. As escritas chamam `authorize!` com a policy";
const OWNED_READS: &str = "Cada registro tem dono: tudo exige login, a lista só traz os do usuário e o resto \
     chama `authorize!` com a policy";

/// O que a API com dono (ADR 0071) precisa saber do Record.
struct OwnedApi {
    /// Os campos do corpo, sem o dono.
    fields: Vec<Field>,
    refs: Vec<super::owned::Reference>,
}

/// Confere que o Record foi gerado por `scaffold --owner`: o dono no changeset e o
/// `<Record>Input` (o corpo sem o dono) em `actions.rs`, que a API reaproveita.
fn owned_api(root: &Path, names: &Names, body_fields: &[Field]) -> Result<OwnedApi> {
    let owner = super::owned::OWNER_FIELD;
    if !body_fields.iter().any(|f| f.name == owner && matches!(f.kind, Kind::References { .. }) && !f.nullable) {
        bail!(
            "a policy `{}` recebe o `{}`, mas o changeset `{}Form` não tem o dono `{owner}_id`: a API com dono só \
             é gerada para Records de `rors generate scaffold --owner`",
            policy_fn(names),
            names.record,
            names.record
        );
    }
    let actions_rel = format!("src/features/{}/actions.rs", names.slice);
    let actions = fs::read_to_string(root.join(&actions_rel)).unwrap_or_default();
    if !actions.contains(&format!("pub struct {}Input", names.record)) {
        bail!(
            "`{}` tem dono, mas {actions_rel} não tem o `{}Input` (o corpo sem o dono) que a API reaproveita; \
             gere o Record com `rors generate scaffold --owner`",
            names.record,
            names.record
        );
    }
    // As escritas da API reaproveitariam o `<Record>Input` sem conferir a pasta do dono de cada
    // arquivo, que o `scaffold --owner` confere nas actions dele (ADR 0459).
    // Pelos campos, não pelo texto do `actions.rs`: um `attachment` acrescentado à mão também conta.
    if body_fields.iter().any(|f| matches!(f.kind, Kind::Attachment { .. })) {
        bail!(
            "`{}` tem dono e arquivo (`attachment`): a API com dono ainda não confere que cada chave é da pasta do \
             dono, como as actions do `scaffold --owner`. Use as actions do scaffold, ou escreva a action da API \
             chamando `{}_files_of` antes de gravar",
            names.record,
            names.table
        );
    }
    let fields: Vec<Field> = body_fields.iter().filter(|f| f.name != owner).cloned().collect();
    let refs = super::owned::references(root, names, &fields)?;
    Ok(OwnedApi { fields, refs })
}

/// Cria o `mod.rs` com `mod <filho>;` ou acrescenta a linha ao existente.
fn add_module(plan: &mut Plan, root: &Path, rel: &str, doc: &str, child: &str) -> Result<()> {
    let line = format!("mod {child};");
    let content = match plan.current(root, rel)? {
        None => format!("{doc}\n{line}\n"),
        Some(current) if current.lines().any(|l| l.trim() == line || l.trim() == format!("pub {line}")) => current,
        Some(current) => append_line(&current, &line, "mod "),
    };
    plan.put(root, rel, content);
    Ok(())
}

/// Campos `pub nome: Tipo,` do struct `name`, com o `not_blank` de cada um.
fn struct_fields(content: &str, name: &str) -> Option<Vec<RustField>> {
    let mut lines = content.lines();
    lines.find(|l| {
        l.trim_start()
            .strip_prefix("pub struct ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|after| after.trim_start().starts_with('{'))
    })?;
    let mut fields = Vec::new();
    let mut not_blank = false;
    let mut max_len = None;
    let mut storage_key = false;
    for line in lines {
        let line = line.trim();
        if line.starts_with('}') {
            return Some(fields);
        }
        if line.starts_with("#[") {
            if line.starts_with("#[validate(") {
                not_blank |= line.contains("not_blank");
                max_len = max_len.or_else(|| length_max(line));
                storage_key |= line.contains("_key_is_an_upload)");
            }
            continue;
        }
        let Some((field, ty)) = line.strip_prefix("pub ").and_then(|rest| rest.split_once(':')) else {
            continue;
        };
        let ty = ty.trim().trim_end_matches(',').trim();
        fields.push(RustField { name: field.trim().to_owned(), ty: ty.to_owned(), not_blank, max_len, storage_key });
        not_blank = false;
        max_len = None;
        storage_key = false;
    }
    None
}

/// O `N` de `length(max = N)` numa linha `#[validate(..)]`.
fn length_max(line: &str) -> Option<u32> {
    let rest = line.split_once("length(")?.1.split_once(')')?.0;
    rest.split(',').find_map(|arg| arg.trim().strip_prefix("max")?.trim().strip_prefix('=')?.trim().parse().ok())
}

/// O campo do changeset no formato dos geradores, para o corpo de exemplo do teste.
/// Os valores de `pub enum <name>` em `records.rs` (o nome de cada variante em snake_case, como
/// o `#[derive(DbEnum)]` grava), se o enum existir.
fn enum_values(records: &str, name: &str) -> Option<Vec<String>> {
    use heck::ToSnakeCase as _;
    let mut lines = records.lines();
    lines.find(|l| {
        l.trim_start()
            .strip_prefix("pub enum ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|after| after.trim_start().starts_with('{'))
    })?;
    let mut values = Vec::new();
    for line in lines {
        let line = line.trim();
        if line.starts_with('}') {
            return Some(values);
        }
        if line.is_empty() || line.starts_with("//") || line.starts_with("#[") {
            continue;
        }
        let variant = line.trim_end_matches(',');
        if !variant.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        values.push(variant.to_snake_case());
    }
    None
}

fn to_field(field: &RustField, records: &str, table: &str) -> Result<Field> {
    let (ty, nullable) = match field.ty.strip_prefix("Option<").and_then(|t| t.strip_suffix('>')) {
        Some(inner) => (inner.trim(), true),
        None => (field.ty.as_str(), false),
    };
    let kind = match ty {
        // A chave de um arquivo: o teste gerado manda uma chave válida.
        "String" if field.storage_key => Kind::Attachment { prefix: String::new(), accept: Vec::new() },
        "String" => Kind::String,
        "i32" => Kind::Integer,
        "i64" => Kind::BigInt,
        "f64" => Kind::Float,
        "bool" => Kind::Boolean,
        "Date" => Kind::Date,
        "Timestamp" => Kind::DateTime,
        "Vec<u8>" => Kind::Binary,
        "Uuid" | "rors::record::Uuid" => Kind::Uuid,
        // O teste gerado manda um objeto qualquer: só cabe num `Json` de `serde_json::Value`.
        "Json<Value>"
        | "Json<serde_json::Value>"
        | "Json<rors::serde_json::Value>"
        | "rors::record::Json<serde_json::Value>"
        | "rors::record::Json<rors::serde_json::Value>" => Kind::Json,
        other if enum_values(records, other).is_some_and(|v| !v.is_empty()) => {
            Kind::Enum { type_name: other.to_owned(), values: enum_values(records, other).unwrap_or_default() }
        }
        other => match other.strip_suffix("Id") {
            Some(target) if target.starts_with(|c: char| c.is_ascii_uppercase()) && field.name.ends_with("_id") => {
                Kind::References { target: target.to_owned(), table: table_name(target) }
            }
            _ => bail!(
                "o campo `{}: {}` do changeset não tem um tipo que o teste gerado saiba preencher; use os tipos \
                 dos geradores (String, i32, i64, f64, bool, Date, Timestamp, Uuid, Json<serde_json::Value>, <Record>Id)",
                field.name,
                field.ty
            ),
        },
    };
    let name = match kind {
        Kind::References { .. } => field.name.trim_end_matches("_id").to_owned(),
        Kind::Attachment { .. } => field.name.strip_suffix("_key").unwrap_or(&field.name).to_owned(),
        _ => field.name.clone(),
    };
    let limit = if kind == Kind::String { field.max_len } else { None };
    // A chave de exemplo do teste fica no prefixo que a validação gerada exige.
    let kind = match kind {
        Kind::Attachment { .. } => {
            Kind::Attachment { prefix: super::fields::attachment_prefix(table, &name), accept: Vec::new() }
        }
        other => other,
    };
    Ok(Field { name, kind, nullable, unique: false, index: false, default: None, limit })
}

/// `use` do Resource: `Date` e os `<Outro>Id` de outras fatias (`pub use` no `mod.rs` delas).
fn resource_imports(
    root: &Path,
    names: &Names,
    fields: &[RustField],
    local_extra: Vec<String>,
    records: &str,
) -> Result<Vec<String>> {
    let mut imports = Vec::new();
    let types = |f: &RustField| f.ty.trim_start_matches("Option<").trim_end_matches('>').to_owned();
    if fields.iter().any(|f| types(f) == "Date") {
        imports.push("use rors::record::Date;".to_owned());
    }
    let own = format!("{}Id", names.record);
    let mut local = vec![names.record.clone(), own.clone()];
    local.extend(local_extra);
    for field in fields {
        let ty = types(field);
        if enum_values(records, &ty).is_some() {
            local.push(ty);
            continue;
        }
        let Some(target) = ty.strip_suffix("Id") else { continue };
        if ty == own || target.is_empty() || !target.starts_with(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        match find_record(root, target)? {
            Some(slice) if slice == names.slice => local.push(ty.clone()),
            Some(slice) => {
                // o nome vem de uma pasta e vira código: o mesmo critério de `--in`
                crate::generate::validate_ident("nome de fatia", &slice)?;
                imports.push(format!("use crate::features::{slice}::{ty};"));
            }
            None => {
                bail!("o tipo `{ty}` do campo `{}` não é de nenhum Record em src/features/*/records.rs", field.name)
            }
        }
    }
    local.sort();
    local.dedup();
    imports.push(format!("use crate::features::{}::records::{{{}}};", names.slice, local.join(", ")));
    imports.sort();
    imports.dedup();
    Ok(imports)
}

/// Os campos que o `cursor_page_by` ordena: o `id` do Record, texto, inteiros, `Timestamp` e
/// `Date`, sem `Option` (`NULL` não entra numa comparação). Referências a outros Records ficam
/// de fora: ordenar por elas raramente serve e cada uma pediria outro índice.
fn sortable<'a>(names: &Names, fields: &'a [RustField]) -> Vec<&'a RustField> {
    let own = format!("{}Id", names.record);
    fields
        .iter()
        .filter(|f| {
            let ty = f.ty.as_str();
            ty == own || matches!(ty, "String" | "i16" | "i32" | "i64" | "Timestamp" | "Date")
        })
        .collect()
}

/// Os filtros da lista (ADR 0194), declarados no `ListParams` com o nome de `filter[..]`: os
/// campos ordenáveis menos o `id`, com igualdade nos textos e `gte`/`lte` nos números e datas.
/// `contains` fica de fora: um `LIKE '%termo%'` não usa índice e varre a tabela.
fn filters(names: &Names, sortable: &[&RustField]) -> Vec<(String, String, &'static str, String)> {
    let own = format!("{}Id", names.record);
    let mut out = Vec::new();
    for f in sortable.iter().filter(|f| f.ty != own) {
        let ops: &[(&str, &str)] = if f.ty == "String" { &[("eq", "eq")] } else { &[("gte", "ge"), ("lte", "le")] };
        for (op, method) in ops {
            let (key, ident) = if *op == "eq" {
                (format!("filter[{}]", f.name), format!("filter_{}", f.name))
            } else {
                (format!("filter[{}][{op}]", f.name), format!("filter_{}_{op}", f.name))
            };
            out.push((key, ident, *method, f.name.clone()));
        }
    }
    out
}

fn resource_name(names: &Names, version: &str) -> String {
    if version == "v1" {
        format!("{}Resource", names.record)
    } else {
        format!("{}Resource{}", names.record, version.to_uppercase())
    }
}

/// `api/<versão>/<tabela>.rs`.
fn module(
    names: &Names,
    version: &str,
    fields: &[RustField],
    imports: &[String],
    slice: &str,
    writes: Writes<'_>,
) -> String {
    let Names { record, var, .. } = names;
    let resource = resource_name(names, version);
    let policy = policy_fn(names);
    let mut imports = imports.to_vec();
    let (actions, note) = match writes {
        Writes::Policy(access) => {
            imports.extend(access.action_imports());
            (policy_actions(names, version, &resource, access), PUBLIC_READS)
        }
        Writes::Owned(refs) => {
            imports.extend(super::owned::api_imports(names, refs));
            (super::owned::api_actions(names, version, &resource, refs), OWNED_READS)
        }
    };
    let path = &names.path;
    let table = &names.table;
    let sortable_fields = sortable(names, fields);
    let sortable: String = sortable_fields.iter().map(|f| format!("\"{}\"", f.name)).collect::<Vec<_>>().join(", ");
    let arms: String = sortable_fields
        .iter()
        .map(|f| {
            format!(
                "        Some((\"{0}\", sort)) => query.cursor_page_by({table}::{0}, sort, cursor, limit, db).await?,\n",
                f.name
            )
        })
        .collect();
    let filter_list = filters(names, &sortable_fields);
    let filter_fields: String = filter_list
        .iter()
        .map(|(key, ident, method, column)| {
            let ty = &fields.iter().find(|f| &f.name == column).map_or("String", |f| f.ty.as_str());
            let what = match *method {
                "eq" => format!("`{column}` igual ao valor"),
                "ge" => format!("`{column}` maior ou igual ao valor"),
                _ => format!("`{column}` menor ou igual ao valor"),
            };
            format!("    /// Só os com {what}.\n    #[serde(rename = \"{key}\")]\n    pub {ident}: Option<{ty}>,\n")
        })
        .collect();
    let apply: String = filter_list
        .iter()
        .map(|(_, ident, method, column)| {
            format!(
                "    if let Some(value) = params.{ident}.take() {{\n        query = query.filter({table}::{column}.{method}(value));\n    }}\n"
            )
        })
        .collect();
    // Sem filtro, a função só devolve a consulta: sem `mut` nem parâmetro usado.
    let (query_param, params_param) = if apply.is_empty() { ("query", "_params") } else { ("mut query", "params") };
    let struct_fields: String = fields.iter().map(|f| format!("    pub {}: {},\n", f.name, f.ty)).collect();
    let moves: String = fields.iter().map(|f| format!("            {0}: {var}.{0},\n", f.name)).collect();
    let (external, internal): (Vec<&String>, Vec<&String>) =
        imports.iter().partition(|i| !i.starts_with("use crate::"));
    let external: String = external.iter().map(|i| format!("{i}\n")).collect();
    let internal: String = internal.iter().map(|i| format!("{i}\n")).collect();
    format!(
        r#"//! API JSON `/api/{version}/{path}` de `{record}` (gerada por `rors generate api {record}`).
//!
//! {note} `{policy}` de
//! `src/features/{slice}/policies.rs`, a mesma das páginas, se houver.

use rors::prelude::*;
{external}use serde::{{Deserialize, Serialize}};

use crate::features::{slice}::policies::{policy};
{internal}
// Só o que está aqui sai nas respostas, então o Record pode ganhar colunas sem mudar a API.
// Tire os campos que não devem sair. O `///` abaixo é público: vira a descrição no OpenAPI.
/// `{record}` como a API {version} o mostra.
#[derive(Debug, Serialize, Contract)]
pub struct {resource} {{
{struct_fields}}}

impl From<{record}> for {resource} {{
    fn from({var}: {record}) -> Self {{
        Self {{
{moves}        }}
    }}
}}

/// A query da lista (`?cursor=…&limit=…&sort=…&fields=…&filter[…]=…`). Um parâmetro fora daqui é `400`.
#[derive(Debug, Deserialize, Contract)]
#[serde(deny_unknown_fields)]
#[contract(rename = "{resource}ListParams")]
pub struct ListParams {{
    /// O `next_cursor` da página anterior; sem ele, a primeira página. Só vale na mesma ordem.
    pub cursor: Option<String>,
    /// Itens por página: padrão 20, no máximo 100.
    pub limit: Option<u32>,
    /// Um campo de `SORTABLE`, com `-` na frente para decrescente (`-created_at`); sem ele, o `id`.
    pub sort: Option<Sorting>,
    /// Só estes campos de cada item, separados por vírgula (`id,name`); sem ele, todos.
    pub fields: Option<Fields>,
{filter_fields}}}

/// Campos aceitos em `?sort=`. Só os que saem no `{resource}`: ordenar por um campo revela a
/// ordem dos valores. Em tabelas grandes, cada um precisa de um índice (o `id` já tem).
const SORTABLE: &[&str] = &[{sortable}];

/// Uma página de `query` por cursor, na ordem de `?sort=`: sem total nem `OFFSET`, o custo não
/// cresce com a página, e o cursor de uma ordem é `422` em outra (ADR 0193).
async fn page_of(query: QueryOf<{record}>, mut params: ListParams, db: &rors::record::Db) -> Result<CursorPage<{record}>> {{
    let query = filtered(query, &mut params);
    let (cursor, limit) = (params.cursor.as_deref(), params.limit.unwrap_or(20).min(100));
    let sorting = params.sort.unwrap_or_default();
    let page = match sorting.single(SORTABLE)? {{
        None => query.cursor_page(cursor, limit, db).await?,
{arms}        Some((field, _)) => return Err(AppError::bad_request(format!("não dá para ordenar por `{{field}}`."))),
    }};
    Ok(page)
}}

/// `query` com os filtros `filter[..]` pedidos (ADR 0194).
fn filtered({query_param}: QueryOf<{record}>, {params_param}: &mut ListParams) -> QueryOf<{record}> {{
{apply}    query
}}
{actions}"#
    )
}

/// As cinco actions de quem escreve pela policy da fatia, com leituras públicas.
fn policy_actions(names: &Names, version: &str, resource: &str, access: Access) -> String {
    let Names { record, var, table, path, .. } = names;
    let guard = access.guard(&policy_fn(names));
    let session = access.session_param();
    format!(
        r#"
/// Lista os `{record}` em páginas por cursor.
#[action(GET "/api/{version}/{path}", name = "api.{version}.{table}.index")]
pub async fn list_{table}_{version}(
    ctx: Ctx,
    links: PageLinks,
    Query(mut params): Query<ListParams>,
) -> Result<(PageLinks, Sparse<CursorPage<{resource}>>)> {{
    let fields = params.fields.take().unwrap_or_default();
    let page = page_of({record}::query(), params, &ctx.db()).await?;
    // `Link: <…&cursor=…>; rel="next"` enquanto houver página seguinte (ADR 0178), e só os
    // campos de `?fields=` em cada item (ADR 0309).
    Ok((links.next(page.next_cursor.as_deref()), fields.select_items(page.map({resource}::from))))
}}

/// Um `{record}` pelo id; `?fields=id,name` devolve só esses campos (ADR 0309).
#[action(GET "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.show")]
pub async fn show_{var}_{version}(ctx: Ctx, Path(id): Path<{record}Id>, fields: Fields) -> Result<Sparse<{resource}>> {{
    Ok(fields.select({resource}::from({record}::find(id, &ctx.db()).await?)))
}}

/// Cria um `{record}`.
#[action(POST "/api/{version}/{path}", name = "api.{version}.{table}.create")]
pub async fn create_{var}_{version}(
    ctx: Ctx,
    {session}body: Body<{record}Form>,
) -> Result<Created<{resource}>> {{
    {guard}
    let form = body.parse()?;
    let {var} = {record}::create(form, &ctx.db()).await?;
    let location = format!("/api/{version}/{path}/{{}}", {var}.id);
    Ok(Created::new({resource}::from({var})).at(location))
}}

/// Altera um `{record}`. Com `If-Match` (o `ETag` do `show` sem `?fields=`), só altera a
/// versão que o cliente leu; a resposta leva o `ETag` da nova versão (ADR 0332).
#[action(PATCH "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.update")]
pub async fn update_{var}_{version}(
    ctx: Ctx,
    {session}Path(id): Path<{record}Id>,
    if_match: IfMatch,
    body: Body<{record}Form>,
) -> Result<(ETag, Json<{resource}>)> {{
    {guard}
    let form = body.parse()?;
    let db = ctx.db();
    let mut {var} = {record}::find(id, &db).await?;
    if_match.check(&ETag::of_json(&{resource}::from({var}.clone()))?)?;
    {var}.update(form, &db).await?;
    let updated = {resource}::from({var});
    Ok((ETag::of_json(&updated)?, Json(updated)))
}}

/// Apaga um `{record}`. Com `If-Match` (o `ETag` do `show` sem `?fields=`), só apaga a
/// versão que o cliente leu (ADR 0333).
#[action(DELETE "/api/{version}/{path}/{{id}}", name = "api.{version}.{table}.delete")]
pub async fn delete_{var}_{version}(
    ctx: Ctx,
    {session}Path(id): Path<{record}Id>,
    if_match: IfMatch,
) -> Result<NoContent> {{
    {guard}
    let db = ctx.db();
    let {var} = {record}::find(id, &db).await?;
    if_match.check(&ETag::of_json(&{resource}::from({var}.clone()))?)?;
    {var}.delete(&db).await?;
    Ok(NoContent)
}}
"#
    )
}

/// `tests/api_<versão>_<tabela>.rs`.
fn test(names: &Names, opts: &ApiOpts<'_>, fields: &[Field], form: &[RustField], access: Access) -> String {
    let Names { record, table, path, .. } = names;
    let (version, crate_name) = (opts.version, opts.crate_name);
    let base = format!("/api/{version}/{path}");
    let TestAccess { testing, helper, setup, writer, login_test } =
        test_access(access, &base, &format!("{table}_through_the_{version}_api"));
    let body = super::render::sample_body(fields);
    let mut out = format!(
        r#"//! Contrato HTTP de `{base}` (gerado por `rors generate api {record} --version {version}`).

use rors::axum::http::StatusCode;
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

/// Corpo válido de exemplo (fictício).
fn valid() -> Value {{
    {body}
}}
{helper}
#[tokio::test]
async fn the_{version}_api_lists_{table}_and_answers_404_for_unknown_ids() {{
    let app = app().await;
    let page: Value = app.get("{base}").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["items"], json!([]));
    assert_eq!(page["next_cursor"], Value::Null);
    app.get("{base}/999").await.assert_status(StatusCode::NOT_FOUND);
    // o cursor vem do `next_cursor`: um inventado é 422
    let res = app.get("{base}?cursor=abc").await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-026"));
    // `?sort=` aceita um campo de `SORTABLE`; o cursor da ordem do `id` não vale em outra (ADR 0193)
    app.get("{base}?sort=-id").await.assert_status(StatusCode::OK);
    for bad in ["nope", "id,-nope", "a;b"] {{
        let res = app.get(&format!("{base}?sort={{bad}}")).await.assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"), "{{bad}}");
    }}
    let res = app.get("{base}?sort=-id&cursor=1").await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-026"));
    // só os filtros declarados no `ListParams` (ADR 0194): o resto é 400
    for bad in ["filter[id]=1", "filter[nope]=1", "outro=1"] {{
        let res = app.get(&format!("{base}?{{bad}}")).await.assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"), "{{bad}}");
    }}
}}
{login_test}"#
    );
    if let Some(reference) = fields.iter().find(|f| f.is_required_reference()) {
        let column = reference.column();
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn the_{version}_api_needs_an_existing_{name}() {{
    let app = app().await;{setup}
    let res = {writer}.post_json("{base}", &valid()).await;
    // 409 no SQLite; 422 no campo `{column}` no PostgreSQL, que informa a coluna
    assert!(
        matches!(res.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY),
        "o `{column}` 999 não existe: {{}}",
        res.text()
    );
}}
"#,
            name = reference.name,
        ));
    } else {
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn {table}_are_created_read_updated_and_deleted_through_the_{version}_api() {{
    let app = app().await;{setup}
    let created: Value = {writer}.post_json("{base}", &valid()).await.assert_status(StatusCode::CREATED).json();
    let id = created["id"].as_i64().expect("id numérico");

    let shown: Value = app.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
    // `?fields=` escolhe os campos do item e de cada item da lista (ADR 0309)
    let sparse: Value = app.get(&format!("{base}/{{id}}?fields=id")).await.assert_status(StatusCode::OK).json();
    assert_eq!(sparse, json!({{ "id": id }}));
    let sparse: Value = app.get("{base}?fields=id").await.assert_status(StatusCode::OK).json();
    assert_eq!(sparse["items"], json!([{{ "id": id }}]));
    app.get("{base}?fields=nope").await.assert_status(StatusCode::BAD_REQUEST);
    let res = app.get("{base}?limit=1").await.assert_status(StatusCode::OK);
    assert_eq!(res.header("link"), None, "a última página não aponta para outra");
    let page: Value = res.json();
    assert_eq!(page["items"], json!([created]));
    assert_eq!(page["next_cursor"], Value::Null, "não há uma segunda linha");

    {writer}.patch_json(&format!("{base}/{{id}}"), &valid()).await.assert_status(StatusCode::OK);
    // `If-Match` com o `ETag` do `show`: outra versão é 412, e a mesma altera (ADR 0332)
    let etag = app.get(&format!("{base}/{{id}}")).await.header("etag").expect("ETag no show").to_owned();
    let patch = |if_match: &str| {{
        rors::axum::http::Request::patch(format!("{base}/{{id}}"))
            .header("content-type", "application/json")
            .header("if-match", if_match)
            .body(rors::axum::body::Body::from(valid().to_string()))
            .expect("requisição válida")
    }};
    let stale = {writer}.request(patch("\"outra\"")).await.assert_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(stale.problem_code().as_deref(), Some("RORS-WEB-412"));
    let res = {writer}.request(patch(&etag)).await.assert_status(StatusCode::OK);
    assert!(res.header("etag").is_some(), "a resposta leva o ETag da nova versão");
    // `If-Match` também no `delete`: com outra versão é 412 e o registro fica (ADR 0333)
    let delete = |if_match: &str| {{
        rors::axum::http::Request::delete(format!("{base}/{{id}}"))
            .header("if-match", if_match)
            .body(rors::axum::body::Body::empty())
            .expect("requisição válida")
    }};
    let stale = {writer}.request(delete("\"outra\"")).await.assert_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(stale.problem_code().as_deref(), Some("RORS-WEB-412"));
    let etag = app.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::OK).header("etag").expect("ETag no show").to_owned();
    {writer}.request(delete(&etag)).await.assert_status(StatusCode::NO_CONTENT);
    app.get(&format!("{base}/{{id}}")).await.assert_status(StatusCode::NOT_FOUND);
}}
"#
        ));
    }
    if let Some(field) = form.iter().find(|f| f.not_blank && f.ty == "String") {
        let name = &field.name;
        out.push_str(&format!(
            r#"
#[tokio::test]
async fn blank_{name}_is_a_422_with_the_field_error() {{
    let mut body = valid();
    body["{name}"] = json!(" ");
    let app = app().await;{setup}
    let res = {writer}.post_json("{base}", &body).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_fields_follow_the_struct_and_its_validations() {
        let content = "pub struct ProductForm {\n    #[validate(not_blank, length(max = 255))]\n    pub name: String,\n    \
                       #[serde(default)]\n    pub notes: Option<String>,\n}\n\npub struct ProductFormExtra {\n    pub x: i32,\n}\n";
        let fields = struct_fields(content, "ProductForm").unwrap();
        assert_eq!(
            fields,
            [
                RustField {
                    name: "name".into(),
                    ty: "String".into(),
                    not_blank: true,
                    max_len: Some(255),
                    storage_key: false,
                },
                RustField {
                    name: "notes".into(),
                    ty: "Option<String>".into(),
                    not_blank: false,
                    max_len: None,
                    storage_key: false,
                },
            ]
        );
        assert!(struct_fields(content, "Product").is_none(), "prefixo não basta");
        assert!(
            struct_fields("pub struct ProductForm {\n    pub name: String,\n", "ProductForm").is_none(),
            "sem `}}`"
        );
    }

    #[test]
    fn length_max_reads_the_limit_of_the_validation() {
        assert_eq!(length_max("#[validate(not_blank, length(max = 32))]"), Some(32));
        assert_eq!(length_max("#[validate(length(min = 1, max = 120))]"), Some(120));
        assert_eq!(length_max("#[validate(not_blank)]"), None);
    }

    #[test]
    fn rust_types_map_back_to_generator_fields() {
        let field = |name: &str, ty: &str| {
            to_field(
                &RustField { name: name.into(), ty: ty.into(), not_blank: false, max_len: None, storage_key: false },
                "",
                "products",
            )
        };
        let reference = field("category_id", "CategoryId").unwrap();
        assert_eq!(reference.name, "category");
        assert_eq!(reference.kind, Kind::References { target: "Category".into(), table: "categories".into() });
        assert!(field("seen_at", "Option<Timestamp>").unwrap().nullable);
        assert_eq!(field("born_on", "Date").unwrap().kind, Kind::Date);
        assert!(field("owner", "UserId").is_err(), "referência sem `_id` no nome");
        assert!(field("tags", "Vec<String>").is_err());
    }
}
