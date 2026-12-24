//! `rors generate data_migration <Nome>` (ADR 0104): o arquivo da migration de dados em
//! `db/data_migrations/`, o `mod.rs` da pasta e, na primeira vez, o módulo em `src/lib.rs`.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use heck::ToSnakeCase;

use super::{Plan, append_line, fields, next_stamp, parse_stamp, require_database};

const DIR: &str = "db/data_migrations";
const MOD: &str = "db/data_migrations/mod.rs";
const LIB: &str = "src/lib.rs";
/// O módulo das migrations de schema, depois do qual o de dados entra no `lib.rs`.
const SCHEMA_MOD: &str = "#[path = \"../db/migrations/mod.rs\"]\nmod migrations;\n";
const DATA_MOD: &str = "\n/// Migrations de dados (`rors db data`), separadas das de schema.\n\
                        #[path = \"../db/data_migrations/mod.rs\"]\nmod data_migrations;\n";

/// A migration de dados e o que o gerador não conseguiu fazer.
#[derive(Debug)]
pub struct DataMigrationPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// `rors generate data_migration <NomeEmCamel>`.
pub fn data_migration(root: &Path, name: &str, now: u64) -> Result<DataMigrationPlan> {
    require_database(root)?;
    let mut plan = Plan::default();
    let warnings = plan_data_migration(&mut plan, root, name, now, body)?;
    Ok(DataMigrationPlan { plan, warnings })
}

/// Planeja a migration de dados `name` com o corpo de `body(carimbo, nome, arquivo)`, o
/// `mod.rs` da pasta e, na primeira vez, o módulo em `src/lib.rs`. Devolve os avisos.
pub(super) fn plan_data_migration(
    plan: &mut Plan,
    root: &Path,
    name: &str,
    now: u64,
    body: impl FnOnce(&str, &str, &str) -> String,
) -> Result<Vec<String>> {
    fields::check_camel("nome de migration de dados", name)?;
    let label = name.to_snake_case();
    if fields::is_keyword(&label) {
        bail!(
            "a migration de dados `{name}` viraria a função `{label}`, palavra reservada do Rust; escolha outro nome"
        );
    }
    let existing = existing(root)?;
    if existing.iter().any(|(_, l)| *l == label) {
        bail!("já existe uma migration de dados `{label}` em {DIR}; escolha outro nome");
    }
    let stamp = next_stamp(now, existing.iter().map(|(s, _)| *s));
    let module = format!("d{stamp}_{label}");
    let file = format!("{DIR}/{module}.rs");

    plan.create(root, &file, body(&stamp, &label, &file))?;
    let current = plan.current(root, MOD)?.unwrap_or_else(|| MOD_HEADER.to_owned());
    plan.put(root, MOD, append_line(&current, &format!("mod {module};"), "mod "));

    let mut warnings = Vec::new();
    let lib = plan.current(root, LIB)?.unwrap_or_default();
    if !lib.contains("mod data_migrations;") {
        match lib.find(SCHEMA_MOD) {
            Some(at) => {
                let end = at + SCHEMA_MOD.len();
                let mut updated = String::with_capacity(lib.len() + DATA_MOD.len());
                updated.push_str(lib.get(..end).unwrap_or_default());
                updated.push_str(DATA_MOD);
                updated.push_str(lib.get(end..).unwrap_or_default());
                plan.put(root, LIB, updated);
            }
            None => warnings.push(format!(
                "não encontrei `mod migrations;` em {LIB}; declare o módulo à mão para a migration de dados entrar \
                 no binário:\n    #[path = \"../db/data_migrations/mod.rs\"]\n    mod data_migrations;"
            )),
        }
    }
    Ok(warnings)
}

const MOD_HEADER: &str = "//! Migrations de dados (`rors db data`, docs/04 §4.11): cada arquivo processa um lote por\n\
                          //! vez e é registrado por `#[rors::data_migration]`. Crie com `rors g data_migration <Nome>`.\n\n";

/// Migrations de dados existentes: (segundos do carimbo, nome sem carimbo).
fn existing(root: &Path) -> Result<Vec<(u64, String)>> {
    let dir = root.join(DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("lendo {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix('d').and_then(|n| n.strip_suffix(".rs")) else { continue };
        let (Some(stamp), Some(b'_'), Some(label)) = (rest.get(..14), rest.as_bytes().get(14), rest.get(15..)) else {
            continue;
        };
        if let Some(secs) = parse_stamp(stamp) {
            found.push((secs, label.to_owned()));
        }
    }
    Ok(found)
}

fn body(stamp: &str, label: &str, file: &str) -> String {
    format!(
        r#"//! Migration de dados `{label}`: roda com `rors db data`, um lote por transação (docs/04 §4.11).

use rors::record::{{DataStep, DbError, Tx}};

/// Processa um lote a partir do cursor (`None` no primeiro) e diz onde parou: devolva
/// `DataStep::Next(maior_id_do_lote)` enquanto houver linhas e `DataStep::Done` no fim. O lote e
/// o cursor são gravados na mesma transação; uma falha desfaz só o lote.
///
/// Exemplo, 500 linhas por lote na ordem do `id`:
///
/// ```ignore
/// let batch = Product::query()
///     .filter(products::id.gt(Id::new(after.unwrap_or(0))))
///     .order(products::id.asc())
///     .limit(500)
///     .all(&mut *tx)
///     .await?;
/// let Some(last) = batch.last().map(|p| p.id.get()) else {{ return Ok(DataStep::Done) }};
/// // … altere as linhas do lote com `&mut *tx` …
/// Ok(DataStep::Next(last))
/// ```
#[rors::data_migration("{stamp}_{label}")]
pub async fn {label}(tx: &mut Tx, after: Option<i64>) -> Result<DataStep, DbError> {{
    let _ = (tx, after);
    Err(DbError::UnimplementedDataMigration {{ id: "{stamp}_{label}".into(), file: "{file}".into() }})
}}
"#
    )
}
