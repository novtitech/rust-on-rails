//! Factories (ADR 0067): funções em `db/seeds/factories.rs` que montam o changeset de um Record
//! com dados fictícios válidos e o gravam. Servem aos testes e aos seeds, sem macro nem
//! dependência: o compilador confere cada campo quando o Record muda.

use std::path::Path;

use anyhow::Result;
use heck::{ToTitleCase, ToUpperCamelCase};

use super::fields::{Field, Kind};
use super::{Names, Plan, merge};

pub(super) const FACTORIES_REL: &str = "db/seeds/factories.rs";
const SEEDS_MOD: &str = "db/seeds/mod.rs";

fn factories_note(crate_name: &str, record: &str, var: &str) -> String {
    format!(
        "//! Factories: o changeset de cada Record com dados fictícios válidos e uma função que o grava
//! (geradas por `rors generate model`, `resource` e `scaffold`). `n` diferencia as linhas, para
//! campos únicos. Para mudar um campo: `{record}Form {{ campo: valor, ..{var}_form(1) }}`.
//!
//! Nos testes: `{crate_name}::seeds::factories::create_{var}(1, &db).await?`.
"
    )
}

/// Acrescenta a factory de `names.record` a `db/seeds/factories.rs` e declara o módulo nos seeds.
/// Sem `db/seeds/mod.rs` (projetos de antes do ADR 0053), não faz nada.
pub(super) fn plan_factory(
    plan: &mut Plan,
    root: &Path,
    names: &Names,
    fields: &[Field],
    targets: &[(String, String)],
    crate_name: &str,
) -> Result<()> {
    let Some(seeds) = plan.current(root, SEEDS_MOD)? else { return Ok(()) };
    if !seeds.lines().any(|l| matches!(l.trim(), "pub mod factories;" | "mod factories;")) {
        plan.put(root, SEEDS_MOD, add_module_line(&seeds));
    }
    let current = plan.current(root, FACTORIES_REL)?;
    let content = merge(current.as_deref(), &imports(names, fields, targets), &factory(names, fields));
    let content = if current.is_none() {
        format!("{}\n{content}", factories_note(crate_name, &names.record, &names.var))
    } else {
        content
    };
    plan.put(root, FACTORIES_REL, content);
    Ok(())
}

/// `pub mod factories;` logo depois dos comentários de módulo (`//!`) do `seeds/mod.rs`.
fn add_module_line(seeds: &str) -> String {
    let lines: Vec<&str> = seeds.lines().collect();
    let at = lines.iter().take_while(|l| l.starts_with("//!")).count();
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
    out.insert(at, String::new());
    out.insert(at + 1, "/// Dados fictícios válidos para testes e seeds (`rors generate model`).".to_owned());
    out.insert(at + 2, "pub mod factories;".to_owned());
    let mut text = out.join("\n");
    text.push('\n');
    text
}

fn imports(names: &Names, fields: &[Field], targets: &[(String, String)]) -> Vec<String> {
    let mut imports = vec!["use rors::record::{DbError, Executor};".to_owned()];
    // Um enum opcional recebe `None`: só os obrigatórios aparecem na factory.
    let required: Vec<Field> = fields.iter().filter(|f| !f.nullable).cloned().collect();
    let enums: String = super::fields::enum_types(&required).iter().map(|t| format!(", {t}")).collect();
    imports.push(format!("use crate::features::{}::{{{1}, {1}Form{enums}}};", names.slice, names.record));
    for field in fields.iter().filter(|f| f.is_required_reference()) {
        if let Kind::References { target, .. } = &field.kind {
            let slice = targets.iter().find(|(t, _)| t == target).map_or(names.slice.as_str(), |(_, s)| s.as_str());
            imports.push(format!("use crate::features::{slice}::{target}Id;"));
        }
    }
    imports
}

fn factory(names: &Names, fields: &[Field]) -> String {
    let Names { record, var, .. } = names;
    let refs: Vec<(String, String)> = fields
        .iter()
        .filter(|f| f.is_required_reference())
        .filter_map(|f| match &f.kind {
            Kind::References { target, .. } => Some((f.column(), format!("{target}Id"))),
            _ => None,
        })
        .collect();
    let params: String = refs.iter().map(|(column, ty)| format!(", {column}: {ty}")).collect();
    let args: String = refs.iter().map(|(column, _)| format!(", {column}")).collect();
    // Com dono, a chave fica na pasta dele, a única que o `scaffold --owner` aceita (ADR 0459).
    let owner = fields.iter().any(|f| f.column() == "user_id" && f.is_required_reference());
    let field_value = |f: &Field| match &f.kind {
        Kind::Attachment { prefix, accept } if owner && !f.nullable => {
            let extension = accept.first().map_or("bin", |kind| kind.extension);
            format!("format!(\"{prefix}/{{}}/{{n}}.{extension}\", user_id.get())")
        }
        _ => value(f),
    };
    let values: String = fields
        .iter()
        .map(|f| match field_value(f) {
            // `category_id: category_id` vira `category_id` (`clippy::redundant_field_names`)
            v if v == f.column() => format!("        {v},\n"),
            v => format!("        {}: {v},\n", f.column()),
        })
        .collect();
    let n_use = if fields.iter().any(uses_n) { "n" } else { "_n" };
    let n_doc = if n_use == "n" { "; `n` diferencia as linhas, para campos únicos" } else { "" };
    format!(
        r#"/// `{record}Form` válido com dados fictícios{n_doc}.
pub fn {var}_form({n_use}: u32{params}) -> {record}Form {{
    {record}Form {{
{values}    }}
}}

/// Grava um `{record}` de exemplo.
///
/// # Errors
///
/// Os do `{record}::create` (validação, chave única ou estrangeira, banco).
pub async fn create_{var}<'e>(n: u32{params}, exec: impl Executor<'e>) -> Result<{record}, DbError> {{
    {record}::create({var}_form(n{args}), exec).await
}}
"#
    )
}

/// O valor fictício de cada campo, válido pelas regras do changeset gerado.
fn value(field: &Field) -> String {
    if field.nullable {
        return "None".to_owned();
    }
    match &field.kind {
        // Um limite curto (`uf:string:2`) não cabe o nome do campo: só o número.
        Kind::String if (field.max_len() as usize) < field.name.to_title_case().len() + 11 => {
            "n.to_string()".to_owned()
        }
        Kind::String => format!("format!(\"{} {{n}}\")", field.name.to_title_case()),
        Kind::Text => "\"Texto de exemplo\".to_owned()".to_owned(),
        Kind::Integer if field.unique => "i32::try_from(n).unwrap_or(i32::MAX)".to_owned(),
        Kind::BigInt if field.unique => "i64::from(n)".to_owned(),
        Kind::Float if field.unique => "f64::from(n)".to_owned(),
        Kind::Integer | Kind::BigInt => "1".to_owned(),
        Kind::Float => "1.5".to_owned(),
        Kind::Boolean => "true".to_owned(),
        Kind::Date => "rors::record::Date::today()".to_owned(),
        Kind::DateTime => "rors::record::Timestamp::now()".to_owned(),
        Kind::Binary => "vec![1, 2, 3]".to_owned(),
        // Um valor novo por linha: cabe num campo `:uniq`.
        Kind::Uuid => "rors::record::Uuid::now_v7()".to_owned(),
        // Uma chave válida e única por linha, com a extensão do primeiro tipo aceito; o arquivo
        // em si não é criado.
        Kind::Attachment { prefix, accept } => {
            let extension = accept.first().map_or("bin", |kind| kind.extension);
            format!("format!(\"{prefix}/{{n}}.{extension}\")")
        }
        Kind::Json => "rors::record::Json(rors::serde_json::json!({ \"chave\": \"valor\" }))".to_owned(),
        Kind::References { .. } => field.column(),
        Kind::Enum { type_name, values } => {
            format!("{type_name}::{}", values.first().map(|v| v.to_upper_camel_case()).unwrap_or_default())
        }
    }
}

/// O valor do campo depende de `n`.
fn uses_n(field: &Field) -> bool {
    !field.nullable
        && (field.kind == Kind::String
            || matches!(field.kind, Kind::Attachment { .. })
            || (field.unique && matches!(field.kind, Kind::Integer | Kind::BigInt | Kind::Float)))
}
