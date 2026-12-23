//! `rors generate rename_column <Record> <campo> <coluna_nova>` (ADR 0413): as fases "expand" e
//! "migrate" do expand/contract (docs/04 §4.11) para renomear uma coluna sem janela.
//!
//! - a migration `add_<nova>_to_<tabela>` cria a coluna nova, anulável, com o tipo do campo;
//! - o Record ganha `dual_write(<campo> = "<nova>")` e passa a gravar nas duas;
//! - a migration de dados `backfill_<tabela>_<nova>` copia os valores antigos em lotes.

use std::path::Path;

use anyhow::{Result, bail};
use heck::ToUpperCamelCase;

use super::data_migration::plan_data_migration;
use super::{AuthPlan, Plan, fields, find_record, parse_fields, plan_migration, render, require_database};

/// Linhas copiadas por lote na migration de dados gerada.
const BATCH: u32 = 500;

/// O que renomear.
#[derive(Debug, Clone, Copy)]
pub struct RenameOpts<'a> {
    /// O Record, em CamelCase.
    pub record: &'a str,
    /// O campo de hoje, que é também a coluna.
    pub field: &'a str,
    /// A coluna nova.
    pub column: &'a str,
}

/// `rors generate rename_column`.
pub fn rename_column(root: &Path, opts: &RenameOpts<'_>, now: u64) -> Result<AuthPlan> {
    require_database(root)?;
    fields::check_camel("nome de Record", opts.record)?;
    fields::check_snake("campo", opts.field)?;
    fields::check_snake("coluna nova", opts.column)?;
    if opts.field == opts.column {
        bail!("a coluna nova tem o nome do campo `{}`; escolha outro nome", opts.field);
    }
    let Some(slice) = find_record(root, opts.record)? else {
        bail!("o Record `{}` não está em src/features/*/records.rs", opts.record);
    };
    let rel = format!("src/features/{slice}/records.rs");
    let mut plan = Plan::default();
    let Some(content) = plan.current(root, &rel)? else { bail!("{rel} não encontrado") };
    let found = locate(&content, opts.record)?;
    if found.attribute.contains(&format!("{} = \"", opts.field)) && found.attribute.contains("dual_write(") {
        bail!("`{}.{}` já tem `dual_write`: a fase \"expand\" já foi gerada", opts.record, opts.field);
    }
    if found.attribute.contains(&format!("tenant = \"{}\"", opts.field)) {
        bail!("`{}` é a coluna do tenant: renomeá-la pede outro caminho, fora deste gerador", opts.field);
    }
    if opts.field == "id" || found.fields.iter().any(|(name, _)| name == opts.column) {
        bail!("o Record `{}` já tem o campo `{}`; escolha outra coluna nova", opts.record, opts.column);
    }
    let Some((_, ty)) = found.fields.iter().find(|(name, _)| name == opts.field) else {
        bail!("o Record `{}` não tem o campo `{}`", opts.record, opts.field);
    };
    let kind = cli_kind(ty).ok_or_else(|| {
        anyhow::anyhow!(
            "o tipo `{ty}` de `{}` ainda não é gerado (referências, enums e newtypes): crie a coluna com `rors g \
             migration`, ponha `dual_write({} = \"{}\")` no `#[record(..)]` e copie os dados com `rors g \
             data_migration`",
            opts.field,
            opts.field,
            opts.column
        )
    })?;
    let table = found.table.clone();

    // A coluna nova aceita `NULL`: as linhas de antes só a recebem na migration de dados.
    let column = parse_fields(&[format!("{}:{kind}:null", opts.column)])?;
    let label = format!("add_{}_to_{table}", opts.column);
    let doc = format!(
        "Expand de `{table}.{}` → `{}` (`rors g rename_column`): a coluna nova, que o `dual_write` grava.",
        opts.field, opts.column
    );
    plan_migration(&mut plan, root, &label, &render::add_columns(&table, &column), &doc, now)?;

    let updated = with_dual_write(&content, &found, opts);
    let updated = super::port::rustfmt(root, &updated).unwrap_or(updated);
    plan.put(root, &rel, updated);

    let name = format!("Backfill{}{}", table.to_upper_camel_case(), opts.column.to_upper_camel_case());
    let (field, new) = (opts.field.to_owned(), opts.column.to_owned());
    let mut warnings = plan_data_migration(&mut plan, root, &name, now, |stamp, label, _file| {
        backfill(stamp, label, &table, &field, &new)
    })?;
    warnings.push(format!(
        "Fase \"expand\" gerada: publique este deploy (o `dual_write` grava nas duas colunas) e rode `rors db data` \
         para copiar as linhas de antes. Índices e restrições de `{}` não são copiados: recrie-os em `{}` com \
         `rors g migration`. As fases \"switch\" e \"contract\" (docs/04 §4.11) vêm em deploys seguintes",
        opts.field, opts.column
    ));
    Ok(AuthPlan { plan, warnings })
}

/// O Record dentro de `records.rs`: o atributo `#[record(..)]` e os campos.
#[derive(Debug)]
struct Located {
    /// Linhas do atributo (do `#[record(` ao `)]`), início e fim inclusive.
    attribute_lines: (usize, usize),
    attribute: String,
    table: String,
    /// `(nome, tipo)` de cada campo `pub`.
    fields: Vec<(String, String)>,
}

fn locate(content: &str, record: &str) -> Result<Located> {
    let lines: Vec<&str> = content.lines().collect();
    let header = format!("pub struct {record} {{");
    let Some(at) = lines.iter().position(|l| l.trim() == header) else {
        bail!("não encontrei `{header}` em records.rs");
    };
    let start = (0..at)
        .rev()
        .take_while(|i| {
            lines.get(*i).is_some_and(|l| l.starts_with("#[") || l.starts_with("    ") || l.starts_with(')'))
        })
        .find(|i| lines.get(*i).is_some_and(|l| l.starts_with("#[record(")));
    let Some(start) = start else { bail!("o Record `{record}` não tem `#[record(..)]` logo acima") };
    let Some(end) = (start..at).find(|i| lines.get(*i).is_some_and(|l| l.trim_end().ends_with(")]"))) else {
        bail!("o `#[record(..)]` de `{record}` não termina antes da struct");
    };
    let attribute = lines.get(start..=end).unwrap_or_default().join("\n");
    let table = attribute
        .split("table = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("o `#[record(..)]` de `{record}` não diz a tabela (`table = \"..\"`)"))?;
    let mut fields = Vec::new();
    for line in lines.iter().skip(at + 1) {
        let line = line.trim();
        if line == "}" {
            break;
        }
        if let Some((name, ty)) = line.strip_prefix("pub ").and_then(|rest| rest.split_once(':')) {
            fields.push((name.trim().to_owned(), ty.trim().trim_end_matches(',').trim().to_owned()));
        }
    }
    Ok(Located { attribute_lines: (start, end), attribute, table, fields })
}

/// O tipo da CLI (`rors g migration`) para o tipo Rust do campo; `None` para os que o gerador
/// não sabe recriar (referências, enums e newtypes).
fn cli_kind(ty: &str) -> Option<&'static str> {
    let inner = ty.strip_prefix("Option<").and_then(|t| t.strip_suffix('>')).unwrap_or(ty);
    Some(match inner {
        // `text` e não `string`: cabe todo valor da coluna de hoje, seja ela `string` ou `text`.
        "String" => "text",
        "i32" => "integer",
        "i64" => "bigint",
        "f64" => "float",
        "bool" => "boolean",
        "Date" => "date",
        "Timestamp" => "datetime",
        "Vec<u8>" => "binary",
        t if t.starts_with("rors::record::Json<") || t.starts_with("Json<") => "json",
        _ => return None,
    })
}

/// `content` com `dual_write(<campo> = "<nova>")` no fim do `#[record(..)]` do Record.
fn with_dual_write(content: &str, found: &Located, opts: &RenameOpts<'_>) -> String {
    let entry = format!("dual_write({} = \"{}\")", opts.field, opts.column);
    let (start, end) = found.attribute_lines;
    let mut out: Vec<String> = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if start == end && i == start {
            // `#[record(table = "x")]` → `#[record(table = "x", dual_write(..))]`
            let head = line.trim_end().strip_suffix(")]").unwrap_or(line);
            out.push(format!("{head}, {entry})]"));
        } else if start != end && i + 1 == end {
            // O último argumento de um atributo em várias linhas ganha a vírgula.
            let last = line.trim_end();
            out.push(if last.ends_with(',') { last.to_owned() } else { format!("{last},") });
            out.push(format!("    {entry}"));
        } else {
            out.push(line.to_owned());
        }
    }
    let mut text = out.join("\n");
    if content.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// A migration de dados que copia `<campo>` para `<nova>` em lotes de [`BATCH`], na ordem do
/// `id`. O `sql!` é `unchecked`: a coluna nova só entra no `db/schema.rs` depois do `db migrate`.
fn backfill(stamp: &str, label: &str, table: &str, field: &str, column: &str) -> String {
    format!(
        r#"//! Migration de dados `{label}`: a fase "migrate" do expand/contract de `{table}.{field}` →
//! `{column}` (gerada por `rors generate rename_column`). Roda com `rors db data`, um lote por
//! transação; as linhas gravadas depois do deploy do "expand" já têm as duas colunas.

use rors::record::{{DataStep, DbError, Tx}};

/// Linhas copiadas por lote.
const BATCH: i64 = {BATCH};

#[rors::data_migration("{stamp}_{label}")]
pub async fn {label}(tx: &mut Tx, after: Option<i64>) -> Result<DataStep, DbError> {{
    let after = after.unwrap_or(0);
    // O maior `id` do lote; sem linhas depois do cursor, `NULL`.
    let last: Option<i64> = rors::sql!(
        unchecked: "SELECT MAX(id) FROM (SELECT id FROM {table} WHERE id > {{after}} ORDER BY id LIMIT {{BATCH}}) AS batch"
    )
    .fetch_scalar(&mut *tx)
    .await?;
    let Some(last) = last else {{ return Ok(DataStep::Done) }};
    rors::sql!(unchecked: "UPDATE {table} SET {column} = {field} WHERE id > {{after}} AND id <= {{last}}")
        .execute(&mut *tx)
        .await?;
    Ok(DataStep::Next(last))
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_types_the_generator_can_recreate_have_a_kind() {
        assert_eq!(cli_kind("String"), Some("text"));
        assert_eq!(cli_kind("Option<i32>"), Some("integer"));
        assert_eq!(cli_kind("i64"), Some("bigint"));
        assert_eq!(cli_kind("rors::record::Json<rors::serde_json::Value>"), Some("json"));
        for other in ["ProductId", "Status", "Option<ShelfId>", "u8"] {
            assert_eq!(cli_kind(other), None, "{other}");
        }
    }

    #[test]
    fn the_dual_write_goes_at_the_end_of_the_record_attribute() {
        let one = "#[derive(Record)]\n#[record(table = \"products\")]\npub struct Product {\n    pub id: ProductId,\n    pub stock: i32,\n}\n";
        let found = locate(one, "Product").unwrap();
        assert_eq!(found.table, "products");
        assert_eq!(found.fields, [("id".to_owned(), "ProductId".to_owned()), ("stock".to_owned(), "i32".to_owned())]);
        let opts = RenameOpts { record: "Product", field: "stock", column: "quantity" };
        let updated = with_dual_write(one, &found, &opts);
        assert!(updated.contains("#[record(table = \"products\", dual_write(stock = \"quantity\"))]"), "{updated}");

        let many = "#[derive(Record)]\n#[record(\n    table = \"products\",\n    has_many(Review)\n)]\npub struct Product {\n    pub id: ProductId,\n    pub stock: i32,\n}\n";
        let found = locate(many, "Product").unwrap();
        let updated = with_dual_write(many, &found, &opts);
        assert!(
            updated.contains("    has_many(Review),\n    dual_write(stock = \"quantity\")\n)]\npub struct Product {"),
            "{updated}"
        );
    }
}
