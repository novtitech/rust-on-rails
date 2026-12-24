//! `rors generate rename_column <Record> <campo> <coluna_nova>` (ADR 0413): as fases "expand" e
//! "migrate" do expand/contract (docs/04 §4.11) para renomear uma coluna sem janela.
//!
//! - a migration `add_<nova>_to_<tabela>` cria a coluna nova, anulável, com o tipo do campo;
//! - o Record ganha `dual_write(<campo> = "<nova>")` e passa a gravar nas duas;
//! - a migration de dados `backfill_<tabela>_<nova>` copia os valores antigos em lotes.
//!
//! Com `--phase switch` (ADR 0415), a fase seguinte, num deploy depois do `rors db data`: o campo
//! passa a se chamar como a coluna nova e o `dual_write` se inverte (`<nova> = "<campo>"`), para a
//! versão anterior, que ainda roda na troca blue/green, ler a coluna antiga em dia.

use std::path::Path;

use anyhow::{Result, bail};
use heck::ToUpperCamelCase;

use super::data_migration::plan_data_migration;
use super::{AuthPlan, Plan, fields, find_record, parse_fields, plan_migration, render, require_database};

/// Linhas copiadas por lote na migration de dados gerada.
const BATCH: u32 = 500;

/// A fase do expand/contract que o gerador produz (docs/04 §4.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenamePhase {
    /// Fases 1 e 2: a coluna nova, o `dual_write` e a cópia em lotes (ADR 0413).
    Expand,
    /// Fase 3: o campo com o nome novo e o `dual_write` invertido (ADR 0415).
    Switch,
}

impl RenamePhase {
    /// A fase pelo nome da CLI e do MCP (`expand` ou `switch`).
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "expand" => Ok(Self::Expand),
            "switch" => Ok(Self::Switch),
            other => bail!("fase `{other}` desconhecida; use `expand` (padrão) ou `switch`"),
        }
    }
}

/// O que renomear.
#[derive(Debug, Clone, Copy)]
pub struct RenameOpts<'a> {
    /// O Record, em CamelCase.
    pub record: &'a str,
    /// O campo de hoje, que é também a coluna.
    pub field: &'a str,
    /// A coluna nova.
    pub column: &'a str,
    /// A fase a gerar.
    pub phase: RenamePhase,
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
    if opts.phase == RenamePhase::Switch {
        return switch(root, plan, &rel, &content, &found, opts);
    }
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

/// Fase "switch": o campo `<campo>` vira `<nova>`, e `dual_write(<campo> = "<nova>")` vira
/// `dual_write(<nova> = "<campo>")`. Nenhuma migration: as duas colunas já existem e estão em dia.
fn switch(
    root: &Path,
    mut plan: Plan,
    rel: &str,
    content: &str,
    found: &Located,
    opts: &RenameOpts<'_>,
) -> Result<AuthPlan> {
    let expand = format!("dual_write({} = \"{}\")", opts.field, opts.column);
    if !found.attribute.contains(&expand) {
        bail!(
            "`{}` não tem `{expand}`: gere antes a fase \"expand\" (`rors g rename_column {} {} {}`), publique-a e \
             rode `rors db data`",
            opts.record,
            opts.record,
            opts.field,
            opts.column
        );
    }
    if found.fields.iter().any(|(name, _)| name == opts.column) {
        bail!("o Record `{}` já tem o campo `{}`: a fase \"switch\" já foi gerada", opts.record, opts.column);
    }
    if !found.fields.iter().any(|(name, _)| name == opts.field) {
        bail!("o Record `{}` não tem o campo `{}`", opts.record, opts.field);
    }
    let updated = switched(content, found, opts);
    let updated = super::port::rustfmt(root, &updated).unwrap_or(updated);
    plan.put(root, rel, updated);
    // As factories (`rors g model`, ADR 0067) montam os Changesets do Record campo a campo.
    if let Some(factories) = plan.current(root, super::factory::FACTORIES_REL)? {
        let changesets = changeset_names(content, opts.record);
        let renamed = in_literals(&factories, &changesets, opts);
        if renamed != factories {
            plan.put(root, super::factory::FACTORIES_REL, renamed);
        }
    }
    let warnings = vec![format!(
        "Fase \"switch\" gerada: o Record lê `{new}` e continua gravando `{old}` (`dual_write({new} = \"{old}\")`), \
         para a versão anterior ler `{old}` em dia durante a troca. Troque `.{old}` por `.{new}` onde o `cargo check` \
         apontar (actions, testes) e as consultas `sql!` que citam `{old}`. Os Changesets do Record em records.rs já \
         usam `{new}`: a chave JSON muda nas respostas e nos corpos; para manter `{old}` na API, ponha \
         `#[serde(rename = \"{old}\")]` no campo. A fase \"contract\" vem no deploy seguinte, quando nenhuma versão em \
         produção ler `{old}`",
        old = opts.field,
        new = opts.column
    )];
    Ok(AuthPlan { plan, warnings })
}

/// `content` com o campo renomeado e o `dual_write` invertido no `#[record(..)]` do Record. O
/// campo muda também nos Changesets do Record (`#[changeset(for = <Record>)]`) no mesmo arquivo,
/// que só aceitam campos do Record.
fn switched(content: &str, found: &Located, opts: &RenameOpts<'_>) -> String {
    let expand = format!("dual_write({} = \"{}\")", opts.field, opts.column);
    let inverted = format!("dual_write({} = \"{}\")", opts.column, opts.field);
    let (start, end) = found.attribute_lines;
    let old_field = format!("pub {}:", opts.field);
    let record = format!("pub struct {} {{", opts.record);
    let changeset = format!("#[changeset(for = {})]", opts.record);
    let (mut in_struct, mut changeset_next) = (false, false);
    let mut out: Vec<String> = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if (start..=end).contains(&i) {
            out.push(line.replace(&expand, &inverted));
            continue;
        }
        let trimmed = line.trim();
        if trimmed == changeset {
            changeset_next = true;
        } else if !in_struct && trimmed.starts_with("pub struct ") && trimmed.ends_with('{') {
            in_struct = trimmed == record || changeset_next;
            changeset_next = false;
        } else if in_struct && trimmed == "}" {
            in_struct = false;
        } else if in_struct && line.trim_start().starts_with(&old_field) {
            out.push(line.replacen(&old_field, &format!("pub {}:", opts.column), 1));
            continue;
        }
        out.push(line.to_owned());
    }
    let mut text = out.join("\n");
    if content.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Os Changesets do Record em `content`: as structs logo depois de `#[changeset(for = <Record>)]`.
fn changeset_names(content: &str, record: &str) -> Vec<String> {
    let marker = format!("#[changeset(for = {record})]");
    let mut names = Vec::new();
    let mut next = false;
    for line in content.lines().map(str::trim) {
        if line == marker {
            next = true;
        } else if next && let Some(name) = line.strip_prefix("pub struct ").and_then(|r| r.strip_suffix(" {")) {
            names.push(name.to_owned());
            next = false;
        }
    }
    names
}

/// `content` com `<campo>: valor` trocado por `<nova>: valor` dentro dos literais `Changeset {..}`
/// de `changesets`, como os das factories geradas.
fn in_literals(content: &str, changesets: &[String], opts: &RenameOpts<'_>) -> String {
    let old_field = format!("{}:", opts.field);
    let mut depth: Option<usize> = None;
    let mut out: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start().len();
        match depth {
            None if changesets.iter().any(|c| trimmed == format!("{c} {{")) => depth = Some(indent),
            Some(at) if trimmed.starts_with('}') && indent == at => depth = None,
            Some(at) if indent > at && trimmed.starts_with(&old_field) => {
                out.push(line.replacen(&old_field, &format!("{}:", opts.column), 1));
                continue;
            }
            _ => {}
        }
        out.push(line.to_owned());
    }
    let mut text = out.join("\n");
    if content.ends_with('\n') {
        text.push('\n');
    }
    text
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
        let opts = RenameOpts { record: "Product", field: "stock", column: "quantity", phase: RenamePhase::Expand };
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

    #[test]
    fn the_switch_renames_the_field_and_inverts_the_dual_write() {
        let expanded = "#[derive(Record)]\n#[record(\n    table = \"products\",\n    dual_write(stock = \"quantity\")\n)]\npub struct Product {\n    pub id: ProductId,\n    /// Unidades.\n    pub stock: i32,\n}\n\n#[derive(Changeset)]\n#[changeset(for = Product)]\npub struct ProductForm {\n    #[validate(range(min = 0))]\n    pub stock: i32,\n}\n\npub struct StockReport {\n    pub stock: i32,\n}\n";
        let found = locate(expanded, "Product").unwrap();
        let opts = RenameOpts { record: "Product", field: "stock", column: "quantity", phase: RenamePhase::Switch };
        let updated = switched(expanded, &found, &opts);
        assert!(updated.contains("    dual_write(quantity = \"stock\")\n)]"), "{updated}");
        assert!(updated.contains("    /// Unidades.\n    pub quantity: i32,\n}"), "{updated}");
        assert!(
            updated.contains("pub struct ProductForm {\n    #[validate(range(min = 0))]\n    pub quantity: i32,"),
            "o Changeset do Record também muda: {updated}"
        );
        assert!(updated.contains("pub struct StockReport {\n    pub stock: i32,"), "as outras structs não: {updated}");
        assert_eq!(changeset_names(expanded, "Product"), ["ProductForm"]);
        let factory = "pub fn product_form(n: u32) -> ProductForm {\n    ProductForm {\n        name: format!(\"N {n}\"),\n        stock: 1,\n    }\n}\n\nfn report() -> StockReport {\n    StockReport {\n        stock: 1,\n    }\n}\n";
        let renamed = in_literals(factory, &["ProductForm".to_owned()], &opts);
        assert!(
            renamed.contains("    ProductForm {\n        name: format!(\"N {n}\"),\n        quantity: 1,\n    }"),
            "{renamed}"
        );
        assert!(renamed.contains("    StockReport {\n        stock: 1,"), "outros literais não: {renamed}");
        assert_eq!(RenamePhase::parse("switch").unwrap(), RenamePhase::Switch);
        assert!(RenamePhase::parse("contract").unwrap_err().to_string().contains("`expand` (padrão) ou `switch`"));
    }
}
