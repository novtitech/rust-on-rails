//! Lint de migrations (ADR 0043): mudanças que quebram o deploy ou travam o banco, encontradas
//! sem banco, só pelas operações declaradas.
//!
//! Uma tabela criada numa migration anterior pode ter dados e estar em uso pela release que roda
//! durante o deploy. As regras valem para ela; para a tabela criada na própria migration, não.

use std::collections::{HashMap, HashSet};

use rors_core::admin::{LintSeverity, MigrationLint};

use super::MigrationDef;
use super::dsl::{Column, ColumnType, Op};
use super::sql;
use crate::db::Dialect;
use crate::registry::{RecordDef, SqlDef};

/// Um risco que o lint aponta. Uma migration revisada o aceita com [`Migration::allow`](super::Migration::allow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Lint {
    /// Renomear tabela: a release anterior, ainda no ar durante o deploy, usa o nome antigo.
    RenameTable,
    /// Renomear coluna: a release anterior usa o nome antigo.
    RenameColumn,
    /// Apagar tabela: apaga os dados, e a release anterior ainda pode lê-la.
    DropTable,
    /// Apagar coluna: apaga os dados, e a release anterior ainda pode lê-la.
    DropColumn,
    /// Índice numa tabela existente: no PostgreSQL, bloqueia as escritas na tabela até terminar.
    IndexOnExistingTable,
    /// `SET NOT NULL` no SQL à mão sobre uma tabela existente (ADR 0420): no PostgreSQL, trava a
    /// tabela inteira enquanto confere todas as linhas, e falha se alguma tiver `NULL`.
    SetNotNull,
    /// `ALTER COLUMN .. TYPE` no SQL à mão sobre uma tabela existente (ADR 0421): no PostgreSQL,
    /// em geral reescreve a tabela e os índices com ela travada, e a release anterior lê o tipo
    /// antigo.
    AlterColumnType,
    /// `ADD COLUMN` no SQL à mão que preenche cada linha existente (ADR 0425): um padrão volátil
    /// (`gen_random_uuid()`), `serial`, `IDENTITY` ou `GENERATED .. STORED`. No PostgreSQL,
    /// reescreve a tabela com ela travada.
    AddColumnRewrite,
}

impl Lint {
    /// Identificador estável da regra, usado no relatório e no `--json`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Lint::RenameTable => "rename_table",
            Lint::RenameColumn => "rename_column",
            Lint::DropTable => "drop_table",
            Lint::DropColumn => "drop_column",
            Lint::IndexOnExistingTable => "index_on_existing_table",
            Lint::SetNotNull => "set_not_null",
            Lint::AlterColumnType => "alter_column_type",
            Lint::AddColumnRewrite => "add_column_rewrite",
        }
    }
}

/// `src/../db/migrations/m.rs` → `db/migrations/m.rs`: o `file!()` de um módulo com `#[path]`
/// mantém o `..`, que só atrapalha quem lê o relatório.
fn tidy_path(file: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in file.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let tidy = parts.join("/");
    if file.starts_with('/') { format!("/{tidy}") } else { tidy }
}

/// Regra da definição que o `db migrate` recusa.
const INVALID_DEFINITION: &str = "invalid_definition";

/// Regra dos `allow` sem motivo.
const ALLOW_WITHOUT_REASON: &str = "allow_without_reason";

/// Regra do Record que lê uma tabela ou coluna que as migrations apagam (ADR 0102).
const GONE_IN_RECORD: &str = "record_reads_removed_column";

/// Regra do `dual_write` cuja coluna nova as migrations não criam (ADR 0351).
const DUAL_WRITE_MISSING: &str = "dual_write_column_missing";

/// Regra do Record com tenant cuja coluna as migrations não criam (ADR 0393).
const TENANT_MISSING: &str = "tenant_column_missing";

/// Regra do Record com tenant cuja coluna aceita `NULL` (ADR 0394).
const TENANT_NULLABLE: &str = "tenant_column_nullable";

/// Regra do Record com tenant e um índice único que não inclui a coluna do tenant (ADR 0395).
const TENANT_GLOBAL_UNIQUE: &str = "tenant_global_unique_index";

/// Regra do Record com tenant sem índice que comece pela coluna do tenant (ADR 0393).
const TENANT_WITHOUT_INDEX: &str = "tenant_column_without_index";

/// Regra do `dual_write` cuja coluna nova não tem o tipo do campo (ADR 0368).
const DUAL_WRITE_TYPE: &str = "dual_write_column_type";

/// Regra da consulta `sql!` que cita uma tabela ou coluna que as migrations apagam (ADR 0159).
/// `deprecated_column` que é obrigatória (NOT NULL e sem padrão): o Record não a grava (ADR 0369).
const DEPRECATED_REQUIRED: &str = "deprecated_column_required";

/// `deprecated_column` que nenhuma migration criou: erro de digitação na marca (ADR 0369).
const DEPRECATED_UNKNOWN: &str = "deprecated_column_unknown";

/// `sql!` que cita uma `deprecated_column` ainda existente: vai falhar no contract (ADR 0370).
const DEPRECATED_IN_SQL: &str = "sql_reads_deprecated_column";

const GONE_IN_SQL: &str = "sql_reads_removed_column";

/// Onde uma tabela ou coluna deixou de existir: a migration e a operação.
type Removal = (usize, String);

/// Tabelas e colunas apagadas, com onde cada uma deixou de existir.
struct Removals {
    tables: HashMap<String, Removal>,
    columns: HashMap<(String, String), Removal>,
}

/// Tabelas e colunas que as migrations, aplicadas em ordem, apagam ou renomeiam sem recriar.
/// SQL escrito à mão (`m.sql`) não entra na conta.
fn removals(migrations: &[MigrationDef]) -> Removals {
    let mut tables: HashMap<String, Removal> = HashMap::new();
    let mut columns: HashMap<(String, String), Removal> = HashMap::new();
    let built: Vec<_> = migrations.iter().map(MigrationDef::build).collect();
    for (index, migration) in built.iter().enumerate() {
        for op in &migration.ops {
            let removal = || (index, op.to_string());
            match op {
                Op::CreateTable { name, .. } => {
                    // a tabela nova não tem colunas apagadas
                    tables.remove(name);
                    columns.retain(|(table, _), _| table != name);
                }
                Op::AddColumn { table, column } => {
                    columns.remove(&(table.clone(), column.name.clone()));
                }
                Op::DropColumn { table, column } => {
                    columns.insert((table.clone(), column.clone()), removal());
                }
                Op::RenameColumn { table, from, to } => {
                    columns.remove(&(table.clone(), to.clone()));
                    columns.insert((table.clone(), from.clone()), removal());
                }
                Op::DropTable { name } => {
                    tables.insert(name.clone(), removal());
                }
                Op::RenameTable { from, to } => {
                    tables.remove(to);
                    // as colunas apagadas seguem a tabela para o nome novo
                    let moved: Vec<_> = columns.keys().filter(|(t, _)| t == from).cloned().collect();
                    for key in moved {
                        if let Some(value) = columns.remove(&key) {
                            columns.insert((to.clone(), key.1), value);
                        }
                    }
                    tables.insert(from.clone(), removal());
                }
                Op::AddIndex(_) | Op::DropIndex(_) | Op::Sql { .. } => {}
            }
        }
    }
    Removals { tables, columns }
}

/// Os Records do binário cruzados com as tabelas e colunas apagadas: um Record que ainda as lê
/// falha em toda consulta (ADR 0102).
pub(crate) fn records(migrations: &[MigrationDef], records: &[&RecordDef]) -> Vec<MigrationLint> {
    let Removals { tables, columns } = removals(migrations);
    let mut findings = Vec::new();
    let mut sorted: Vec<&&RecordDef> = records.iter().collect();
    sorted.sort_by_key(|r| r.name);
    for record in sorted {
        let found = |(index, op): &Removal, what: String| {
            migrations.get(*index).map(|def| {
                MigrationLint::new(
                    def.id(),
                    tidy_path(def.file),
                    GONE_IN_RECORD,
                    LintSeverity::Error,
                    format!(
                        "o Record `{}` ainda lê {what}, que `{op}` apaga; toda consulta dele vai falhar",
                        record.name
                    ),
                    "tire o campo do Record e de todo SQL num deploy e só então apague a coluna ou a tabela \
                     (expand/contract, docs/04 §4.11); se a migration ainda não foi para produção, recrie a coluna"
                        .to_owned(),
                )
            })
        };
        if let Some(removal) = tables.get(record.table) {
            findings.extend(found(removal, format!("a tabela `{}`", record.table)));
            continue;
        }
        for (column, _) in record.columns {
            if let Some(removal) = columns.get(&(record.table.to_owned(), (*column).to_owned())) {
                findings.extend(found(removal, format!("`{}.{column}`", record.table)));
            }
        }
    }
    findings
}

/// O que o lint sabe de uma coluna criada pelo DSL.
#[derive(Debug, Clone, Copy)]
struct ColumnInfo {
    /// O tipo do DSL (`None` no `id`, que o lint não confere).
    ty: Option<ColumnType>,
    /// `NOT NULL` e sem padrão: toda inserção precisa dar um valor a ela.
    required: bool,
    /// Aceita `NULL` (`.nullable()`).
    nullable: bool,
}

impl ColumnInfo {
    fn of(column: &Column) -> Self {
        Self { ty: Some(column.ty), required: !column.nullable && column.default.is_none(), nullable: column.nullable }
    }
}

/// As colunas de uma tabela pelo nome.
type Columns = HashMap<String, ColumnInfo>;

/// As colunas de cada tabela criada pelo DSL, depois de todas as migrations, e os identificadores
/// citados em SQL escrito à mão (`m.sql`), que o lint não interpreta.
fn final_columns(migrations: &[MigrationDef]) -> (HashMap<String, Columns>, HashSet<String>) {
    let mut tables: HashMap<String, Columns> = HashMap::new();
    let mut by_hand = HashSet::new();
    for migration in migrations.iter().map(MigrationDef::build) {
        for op in &migration.ops {
            match op {
                Op::CreateTable { name, columns, with_id } => {
                    let mut names: Columns = columns.iter().map(|c| (c.name.clone(), ColumnInfo::of(c))).collect();
                    if *with_id {
                        names.insert("id".to_owned(), ColumnInfo { ty: None, required: false, nullable: false });
                    }
                    tables.insert(name.clone(), names);
                }
                Op::DropTable { name } => {
                    tables.remove(name);
                }
                Op::RenameTable { from, to } => {
                    if let Some(columns) = tables.remove(from) {
                        tables.insert(to.clone(), columns);
                    }
                }
                Op::AddColumn { table, column } => {
                    tables.entry(table.clone()).or_default().insert(column.name.clone(), ColumnInfo::of(column));
                }
                Op::DropColumn { table, column } => {
                    if let Some(columns) = tables.get_mut(table) {
                        columns.remove(column);
                    }
                }
                Op::RenameColumn { table, from, to } => {
                    if let Some(columns) = tables.get_mut(table)
                        && let Some(info) = columns.remove(from)
                    {
                        columns.insert(to.clone(), info);
                    }
                }
                Op::Sql { up, .. } => by_hand.extend(identifiers(up)),
                Op::AddIndex(_) | Op::DropIndex(_) => {}
            }
        }
    }
    (tables, by_hand)
}

/// Um índice no fim das migrations: as colunas, em ordem, e se é único.
struct FinalIndex {
    columns: Vec<String>,
    unique: bool,
}

/// As colunas de cada índice de cada tabela depois de todas as migrations: os de `add_index` e
/// `.index()` e as colunas `.unique()`. Renomear acompanha; apagar a coluna leva os índices dela.
fn final_indexes(migrations: &[MigrationDef]) -> HashMap<String, Vec<FinalIndex>> {
    let mut tables: HashMap<String, Vec<FinalIndex>> = HashMap::new();
    let unique = |columns: &[Column]| -> Vec<FinalIndex> {
        columns
            .iter()
            .filter(|c| c.unique)
            .map(|c| FinalIndex { columns: vec![c.name.clone()], unique: true })
            .collect()
    };
    for migration in migrations.iter().map(MigrationDef::build) {
        for op in &migration.ops {
            match op {
                Op::CreateTable { name, columns, .. } => {
                    tables.insert(name.clone(), unique(columns));
                }
                Op::AddColumn { table, column } => {
                    tables.entry(table.clone()).or_default().extend(unique(std::slice::from_ref(column)));
                }
                Op::AddIndex(index) => tables
                    .entry(index.table.clone())
                    .or_default()
                    .push(FinalIndex { columns: index.columns.clone(), unique: index.unique }),
                Op::DropIndex(index) => {
                    if let Some(indexes) = tables.get_mut(&index.table) {
                        indexes.retain(|i| i.columns != index.columns);
                    }
                }
                Op::DropTable { name } => {
                    tables.remove(name);
                }
                Op::RenameTable { from, to } => {
                    if let Some(indexes) = tables.remove(from) {
                        tables.insert(to.clone(), indexes);
                    }
                }
                Op::DropColumn { table, column } => {
                    if let Some(indexes) = tables.get_mut(table) {
                        indexes.retain(|i| !i.columns.contains(column));
                    }
                }
                Op::RenameColumn { table, from, to } => {
                    let indexes = tables.get_mut(table).into_iter().flatten();
                    for name in indexes.flat_map(|i| i.columns.iter_mut()) {
                        if name == from {
                            to.clone_into(name);
                        }
                    }
                }
                Op::Sql { .. } => {}
            }
        }
    }
    tables
}

/// Os Records com `#[record(tenant = "..")]` cruzados com as migrations (ADR 0393). Sem a
/// coluna, toda consulta do Record falha; sem um índice que comece por ela, toda consulta, que
/// filtra pelo tenant, varre a tabela. Tabelas que o DSL não criou, ou que o SQL à mão cita
/// junto com a coluna, ficam de fora: o lint não sabe o que esse SQL faz.
pub(crate) fn tenants(migrations: &[MigrationDef], records: &[&RecordDef]) -> Vec<MigrationLint> {
    let Some(last) = migrations.last() else { return Vec::new() };
    let (tables, by_hand) = final_columns(migrations);
    let indexes = final_indexes(migrations);
    let mut sorted: Vec<&&RecordDef> = records.iter().collect();
    sorted.sort_by_key(|r| r.name);
    let mut findings = Vec::new();
    for record in sorted {
        let (Some(tenant), Some(columns)) = (record.tenant, tables.get(record.table)) else { continue };
        if by_hand.contains(record.table) && by_hand.contains(tenant) {
            continue;
        }
        let place = format!("o Record `{}` ({}:{})", record.name, tidy_path(record.file), record.line);
        let table = record.table;
        let Some(column) = columns.get(tenant) else {
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                TENANT_MISSING,
                LintSeverity::Error,
                format!(
                    "{place} tem `tenant = \"{tenant}\"`, mas as migrations não criam `{table}.{tenant}`; toda consulta \
                     do Record vai falhar"
                ),
                format!(
                    "crie a coluna numa migration (`m.alter_table(\"{table}\", |t| {{ t.references(\"{tenant}\", \
                     \"<tabela do tenant>\").index(); }})`), ou corrija o nome em `#[record(tenant = \"..\")]`"
                ),
            ));
            continue;
        };
        if column.nullable {
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                TENANT_NULLABLE,
                LintSeverity::Warning,
                format!(
                    "{place} separa as linhas por `{table}.{tenant}` (`tenant`), mas a coluna aceita `NULL`; uma linha \
                     sem tenant, gravada por SQL à mão ou por outro sistema, não aparece para nenhum tenant"
                ),
                format!(
                    "preencha as linhas sem tenant e torne a coluna obrigatória numa migration \
                     (`m.sql(\"ALTER TABLE {table} ALTER COLUMN {tenant} SET NOT NULL\", ..)` no PostgreSQL), ou crie-a \
                     sem `.nullable()`"
                ),
            ));
        }
        let table_indexes = indexes.get(table).map(Vec::as_slice).unwrap_or_default();
        // Um índice único sem a coluna do tenant vale entre todos os tenants (ADR 0395).
        for global in table_indexes.iter().filter(|i| i.unique && !i.columns.iter().any(|c| c == tenant)) {
            let columns = global.columns.join(", ");
            let quoted = global.columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                TENANT_GLOBAL_UNIQUE,
                LintSeverity::Warning,
                format!(
                    "{place} separa as linhas por `{table}.{tenant}` (`tenant`), mas o índice único de `{table}` \
                     ({columns}) não inclui essa coluna: o mesmo valor não pode existir em dois tenants, e o erro de \
                     unicidade revela a um tenant que outro já o usa"
                ),
                format!(
                    "troque-o por um índice único que comece pelo tenant (`m.add_unique_index(\"{table}\", \
                     &[\"{tenant}\", {quoted}])`, com `add_unique_index_concurrently` numa tabela com dados) e apague \
                     o global; se a unicidade entre tenants for intencional, aceite o aviso"
                ),
            ));
        }
        let leads = |i: &FinalIndex| i.columns.first().is_some_and(|first| first == tenant);
        if !table_indexes.iter().any(leads) {
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                TENANT_WITHOUT_INDEX,
                LintSeverity::Warning,
                format!(
                    "{place} filtra toda consulta por `{table}.{tenant}` (`tenant`), mas nenhum índice começa por essa \
                     coluna; cada consulta vai varrer a tabela"
                ),
                format!(
                    "crie o índice numa migration (`m.add_index_concurrently(\"{table}\", &[\"{tenant}\"])` numa \
                     tabela com dados), ou um índice composto que comece por `{tenant}`"
                ),
            ));
        }
    }
    findings
}

/// Os `dual_write` dos Records cruzados com as colunas que as migrations criam (ADR 0351): sem
/// a coluna nova, toda escrita do campo falha no banco. Uma tabela que o DSL não criou, ou que
/// o SQL à mão cita junto com a coluna, fica de fora: o lint não sabe o que esse SQL faz.
pub(crate) fn dual_writes(migrations: &[MigrationDef], records: &[&RecordDef]) -> Vec<MigrationLint> {
    let Some(last) = migrations.last() else { return Vec::new() };
    let (tables, by_hand) = final_columns(migrations);
    let mut sorted: Vec<&&RecordDef> = records.iter().collect();
    sorted.sort_by_key(|r| r.name);
    let mut findings = Vec::new();
    for record in sorted {
        let Some(columns) = tables.get(record.table) else { continue };
        for (field, target) in record.dual_writes {
            let by_hand = by_hand.contains(record.table) && by_hand.contains(*target);
            if by_hand {
                continue;
            }
            if let Some(column) = columns.get(*target) {
                let rust = record.columns.iter().find(|(name, _)| name == field).map(|(_, ty)| *ty);
                if let (Some(rust), Some(column)) = (rust, column.ty)
                    && let Some(finding) = dual_write_type(last, record, field, target, rust, column)
                {
                    findings.push(finding);
                }
                continue;
            }
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                DUAL_WRITE_MISSING,
                LintSeverity::Error,
                format!(
                    "o Record `{}` ({}:{}) grava `{field}` também em `{}.{target}` (`dual_write`), mas as migrations \
                     não criam essa coluna; toda escrita do campo vai falhar",
                    record.name,
                    tidy_path(record.file),
                    record.line,
                    record.table
                ),
                format!(
                    "crie a coluna numa migration (`m.alter_table(\"{}\", |t| {{ t.<tipo>(\"{target}\").nullable(); }})`) \
                     e rode `db migrate` antes do deploy com `dual_write`; ou tire o `dual_write` do Record",
                    record.table
                ),
            ));
        }
    }
    findings
}

/// As colunas marcadas com `deprecated_column`, com o primeiro Record (pelo nome) que as marca.
fn contracts<'a>(records: &[&'a RecordDef]) -> HashMap<(&'a str, &'a str), &'a RecordDef> {
    let mut sorted: Vec<&RecordDef> = records.to_vec();
    sorted.sort_by_key(|r| r.name);
    let mut out = HashMap::new();
    for record in sorted {
        for column in record.deprecated_columns {
            out.entry((record.table, *column)).or_insert(record);
        }
    }
    out
}

/// O motivo do `drop_column` aceito no contract do expand/contract (ADR 0412).
fn contract_reason(record: &RecordDef, table: &str, column: &str) -> String {
    format!(
        "contract do expand/contract: o Record `{}` ({}:{}) marca `{table}.{column}` como `deprecated_column`; \
         a marca precisa ter ido num deploy anterior a este",
        record.name,
        tidy_path(record.file),
        record.line
    )
}

/// As `deprecated_column` dos Records cruzadas com as colunas do fim das migrations (ADR 0369).
/// A coluna obrigatória faz falhar toda inserção do Record, que não a grava mais; a que nenhuma
/// migration criou é erro de digitação. A coluna já apagada ou renomeada é o contract feito, e
/// tabelas que o DSL não criou ou colunas citadas em `m.sql` ficam de fora.
pub(crate) fn deprecated_columns(migrations: &[MigrationDef], records: &[&RecordDef]) -> Vec<MigrationLint> {
    let Some(last) = migrations.last() else { return Vec::new() };
    let (tables, by_hand) = final_columns(migrations);
    let removed = removals(migrations).columns;
    let mut sorted: Vec<&&RecordDef> = records.iter().collect();
    sorted.sort_by_key(|r| r.name);
    let mut findings = Vec::new();
    for record in sorted {
        let Some(columns) = tables.get(record.table) else { continue };
        for column in record.deprecated_columns {
            if by_hand.contains(record.table) && by_hand.contains(*column) {
                continue;
            }
            let at = format!(
                "o Record `{}` ({}:{}) marca `{}.{column}` como `deprecated_column`",
                record.name,
                tidy_path(record.file),
                record.line,
                record.table
            );
            let (rule, message, fix) = match columns.get(*column) {
                Some(info) if info.required => (
                    DEPRECATED_REQUIRED,
                    format!("{at}, mas a coluna é NOT NULL e sem padrão; toda inserção do Record vai falhar"),
                    format!(
                        "antes deste deploy, torne a coluna anulável ou dê um padrão a ela (no PostgreSQL, \
                         `m.sql(\"ALTER TABLE {table} ALTER COLUMN {column} DROP NOT NULL\", ..)`); ou mantenha o \
                         campo no Record até apagar a coluna",
                        table = record.table
                    ),
                ),
                Some(_) => continue,
                None if removed.contains_key(&(record.table.to_owned(), (*column).to_owned())) => continue,
                None => (
                    DEPRECATED_UNKNOWN,
                    format!("{at}, mas nenhuma migration cria essa coluna"),
                    "corrija o nome na marca, ou tire a marca se a coluna nunca existiu".to_owned(),
                ),
            };
            findings.push(MigrationLint::new(last.id(), tidy_path(last.file), rule, LintSeverity::Error, message, fix));
        }
    }
    findings
}

/// O que o valor de um campo faz numa coluna.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Cabe sempre.
    Fits,
    /// Cabe só em parte: um `i64` numa coluna `integer` falha com os valores grandes.
    Narrows,
    /// Não é o mesmo tipo: o banco recusa ou converte o valor.
    Mismatch,
}

/// O tipo de um campo, pelo texto do tipo Rust no Record, sem o `Option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Text,
    Int32,
    Int64,
    Float,
    Bool,
    Date,
    Timestamp,
    Bytes,
    Json,
    Uuid,
}

impl FieldKind {
    /// `None` para um tipo que o lint não conhece (um enum da aplicação, por exemplo).
    fn of(rust: &str) -> Option<Self> {
        let rust = rust.trim();
        let rust = rust.strip_prefix("Option<").and_then(|r| r.strip_suffix('>')).unwrap_or(rust).trim();
        if rust == "Vec<u8>" {
            return Some(Self::Bytes);
        }
        let base = rust.split('<').next().unwrap_or(rust);
        let base = base.rsplit("::").next().unwrap_or(base);
        Some(match base {
            "String" => Self::Text,
            "i8" | "i16" | "i32" | "u8" | "u16" => Self::Int32,
            "i64" | "u32" => Self::Int64,
            "f32" | "f64" => Self::Float,
            "bool" => Self::Bool,
            "Date" => Self::Date,
            "Timestamp" => Self::Timestamp,
            "Json" => Self::Json,
            "Uuid" => Self::Uuid,
            // `Id<T>` e os ids gerados pelo `#[derive(Record)]` (`CategoryId`) são `i64`.
            "Id" => Self::Int64,
            other if other.len() > 2 && other.ends_with("Id") && other.starts_with(char::is_uppercase) => Self::Int64,
            _ => return None,
        })
    }

    /// Como o valor do campo cabe numa coluna do tipo `column`.
    fn fit(self, column: ColumnType) -> Fit {
        use ColumnType as C;
        match (self, column) {
            (Self::Text, C::String | C::Text)
            | (Self::Int32, C::Integer | C::BigInteger)
            | (Self::Int64, C::BigInteger)
            | (Self::Float, C::Float)
            | (Self::Bool, C::Boolean)
            | (Self::Date, C::Date)
            | (Self::Timestamp, C::Timestamp)
            | (Self::Bytes, C::Binary)
            | (Self::Json, C::Json)
            | (Self::Uuid, C::Uuid) => Fit::Fits,
            (Self::Int64, C::Integer) => Fit::Narrows,
            _ => Fit::Mismatch,
        }
    }

    /// A chamada da DSL que cria a coluna certa para o campo.
    fn dsl(self) -> &'static str {
        match self {
            Self::Text => "t.string(..) ou t.text(..)",
            Self::Int32 => "t.integer(..)",
            Self::Int64 => "t.big_integer(..)",
            Self::Float => "t.float(..)",
            Self::Bool => "t.boolean(..)",
            Self::Date => "t.date(..)",
            Self::Timestamp => "t.timestamp(..)",
            Self::Bytes => "t.binary(..)",
            Self::Json => "t.json(..)",
            Self::Uuid => "t.uuid(..)",
        }
    }
}

/// O nome do tipo de coluna como a DSL o escreve.
fn column_type_name(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::String => "string",
        ColumnType::Text => "text",
        ColumnType::Integer => "integer",
        ColumnType::BigInteger => "big_integer",
        ColumnType::Boolean => "boolean",
        ColumnType::Float => "float",
        ColumnType::Decimal { .. } => "decimal",
        ColumnType::Date => "date",
        ColumnType::Timestamp => "timestamp",
        ColumnType::Uuid => "uuid",
        ColumnType::Json => "json",
        ColumnType::Binary => "binary",
    }
}

/// O achado de um `dual_write` cuja coluna nova não recebe o valor do campo (ADR 0368).
fn dual_write_type(
    last: &MigrationDef,
    record: &RecordDef,
    field: &str,
    target: &str,
    rust: &str,
    column: ColumnType,
) -> Option<MigrationLint> {
    let kind = FieldKind::of(rust)?;
    let (severity, effect) = match kind.fit(column) {
        Fit::Fits => return None,
        Fit::Narrows => (LintSeverity::Warning, "os valores que não cabem nela vão falhar na escrita"),
        Fit::Mismatch => (LintSeverity::Error, "o banco vai recusar ou converter cada valor gravado"),
    };
    Some(MigrationLint::new(
        last.id(),
        tidy_path(last.file),
        DUAL_WRITE_TYPE,
        severity,
        format!(
            "o Record `{}` ({}:{}) grava `{field}` (`{rust}`) também em `{}.{target}` (`dual_write`), que é \
             `{}`; {effect}",
            record.name,
            tidy_path(record.file),
            record.line,
            record.table,
            column_type_name(column),
        ),
        format!(
            "crie `{}.{target}` com o tipo do campo, com `{}`, numa migration nova (ainda sem dados, a coluna pode \
             ser apagada e recriada); ou troque o tipo do campo",
            record.table,
            kind.dsl()
        ),
    ))
}

/// As consultas `sql!` do binário cruzadas com as tabelas e colunas apagadas (ADR 0159).
///
/// O SQL não é interpretado: a consulta que cita a tabela apagada, ou a tabela e a coluna
/// apagada dela, como identificadores fora de textos e comentários, provavelmente as lê. Por
/// isso é aviso, não erro: uma coluna de mesmo nome noutra tabela da consulta também casa.
pub(crate) fn queries(migrations: &[MigrationDef], queries: &[&SqlDef]) -> Vec<MigrationLint> {
    let Removals { tables, columns } = removals(migrations);
    if tables.is_empty() && columns.is_empty() {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for query in queries {
        let names = identifiers(query.sqlite);
        let mut hits: Vec<(&Removal, String)> = Vec::new();
        for (table, removal) in &tables {
            if names.contains(table) {
                hits.push((removal, format!("a tabela `{table}`")));
            }
        }
        for ((table, column), removal) in &columns {
            if names.contains(table) && names.contains(column) && !tables.contains_key(table) {
                hits.push((removal, format!("`{table}.{column}`")));
            }
        }
        hits.sort_by(|a, b| a.0.0.cmp(&b.0.0).then_with(|| a.1.cmp(&b.1)));
        for ((index, op), what) in hits {
            let Some(def) = migrations.get(*index) else { continue };
            findings.push(MigrationLint::new(
                def.id(),
                tidy_path(def.file),
                GONE_IN_SQL,
                LintSeverity::Warning,
                format!(
                    "o `sql!` de {}:{} cita {what}, que `{op}` apaga; se a consulta a lê, vai falhar",
                    tidy_path(query.file),
                    query.line
                ),
                "tire a tabela ou a coluna do SQL num deploy e só então apague-a (expand/contract, docs/04 §4.11); \
                 o `rors check sql` confere a consulta contra o banco migrado"
                    .to_owned(),
            ));
        }
    }
    findings
}

/// As consultas `sql!` cruzadas com as `deprecated_column` dos Records (ADR 0370): a consulta
/// que cita a tabela e a coluna marcada vai falhar quando o contract apagar a coluna. Como no
/// [`queries`], o SQL não é interpretado, e o achado é aviso. A coluna que as migrations já
/// apagaram fica com o `sql_reads_removed_column`; a tabela que o DSL não criou fica de fora.
pub(crate) fn deprecated_in_queries(
    migrations: &[MigrationDef],
    records: &[&RecordDef],
    queries: &[&SqlDef],
) -> Vec<MigrationLint> {
    let Some(last) = migrations.last() else { return Vec::new() };
    let (tables, _) = final_columns(migrations);
    let mut marked: Vec<(&str, &str, &str)> = Vec::new();
    for record in records {
        let Some(columns) = tables.get(record.table) else { continue };
        for column in record.deprecated_columns {
            if columns.contains_key(*column) && !marked.iter().any(|(t, c, _)| (*t, *c) == (record.table, *column)) {
                marked.push((record.table, column, record.name));
            }
        }
    }
    marked.sort_unstable();
    let mut findings = Vec::new();
    for query in queries {
        let names = identifiers(query.sqlite);
        for (table, column, record) in &marked {
            if !(names.contains(*table) && names.contains(*column)) {
                continue;
            }
            findings.push(MigrationLint::new(
                last.id(),
                tidy_path(last.file),
                DEPRECATED_IN_SQL,
                LintSeverity::Warning,
                format!(
                    "o `sql!` de {}:{} cita `{table}.{column}`, que o Record `{record}` marca como \
                     `deprecated_column`; se a consulta a lê, vai falhar quando a coluna for apagada",
                    tidy_path(query.file),
                    query.line
                ),
                "troque a coluna na consulta (pela nova, se houver) antes da migration que a apaga; o \
                 `rors check sql` confere a consulta contra o banco migrado"
                    .to_owned(),
            ));
        }
    }
    findings
}

/// Os identificadores do SQL, em minúsculas: palavras e nomes entre aspas duplas, fora de
/// textos (`'...'`) e comentários (`--` e `/* */`).
fn identifiers(sql: &str) -> HashSet<String> {
    tokens(sql)
        .into_iter()
        .filter_map(|t| match t {
            Token::Word(name) => Some(name),
            Token::Punct(_) => None,
        })
        .collect()
}

/// Uma peça do SQL lida por [`tokens`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// Palavra ou nome entre aspas duplas, em minúsculas.
    Word(String),
    /// `.`, `;`, `,`, `(` ou `)`: separam o schema da tabela, um comando do outro e as
    /// cláusulas de um `ALTER TABLE`.
    Punct(char),
}

/// As palavras do SQL em ordem, com a pontuação de [`Token::Punct`], fora de textos e
/// comentários.
fn tokens(sql: &str) -> Vec<Token> {
    let mut names = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                // `''` dentro do texto é a aspa escapada: o laço só sai na aspa que fecha.
                while let Some(inner) = chars.next() {
                    if inner == '\'' && chars.next_if_eq(&'\'').is_none() {
                        break;
                    }
                }
            }
            '"' => {
                let mut name = String::new();
                while let Some(inner) = chars.next() {
                    if inner == '"' && chars.next_if_eq(&'"').is_none() {
                        break;
                    }
                    name.push(inner);
                }
                names.push(Token::Word(name.to_lowercase()));
            }
            '-' if chars.next_if_eq(&'-').is_some() => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.next_if_eq(&'*').is_some() => {
                let mut star = false;
                for inner in chars.by_ref() {
                    if star && inner == '/' {
                        break;
                    }
                    star = inner == '*';
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut name = String::from(c);
                while let Some(inner) = chars.next_if(|n| n.is_alphanumeric() || *n == '_' || *n == '$') {
                    name.push(inner);
                }
                names.push(Token::Word(name.to_lowercase()));
            }
            // números e `$1`: o resto da palavra não é identificador
            c if c.is_ascii_digit() || c == '$' => {
                while chars.next_if(|n| n.is_alphanumeric() || *n == '_').is_some() {}
            }
            '.' | ';' | ',' | '(' | ')' => names.push(Token::Punct(c)),
            _ => {}
        }
    }
    names
}

/// Funções que o PostgreSQL avalia de novo a cada linha: num `ADD COLUMN .. DEFAULT`, obrigam
/// a reescrever a tabela (ADR 0425).
const VOLATILE_DEFAULTS: [&str; 12] = [
    "gen_random_uuid",
    "uuidv4",
    "uuidv7",
    "uuid_generate_v1",
    "uuid_generate_v1mc",
    "uuid_generate_v4",
    "random",
    "clock_timestamp",
    "timeofday",
    "nextval",
    "txid_current",
    "gen_random_bytes",
];

/// Os tipos `serial`, que são um `DEFAULT nextval(..)`.
const SERIAL_TYPES: [&str; 6] = ["serial", "bigserial", "smallserial", "serial2", "serial4", "serial8"];

/// As cláusulas de um `ALTER TABLE` (o que vem depois de `ALTER TABLE`), separadas pelas
/// vírgulas fora de parênteses.
fn clauses(rest: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    for (i, token) in rest.iter().enumerate() {
        match token {
            Token::Punct('(') => depth = depth.saturating_add(1),
            Token::Punct(')') => depth = depth.saturating_sub(1),
            Token::Punct(',') if depth == 0 => {
                out.extend(rest.get(start..i));
                start = i.saturating_add(1);
            }
            _ => {}
        }
    }
    out.extend(rest.get(start..));
    out
}

/// Se a cláusula adiciona uma coluna que o PostgreSQL preenche linha a linha (ADR 0425).
fn adds_rewriting_column(clause: &[Token]) -> bool {
    let words: Vec<&str> = clause
        .iter()
        .filter_map(|t| match t {
            Token::Word(w) => Some(w.as_str()),
            Token::Punct(_) => None,
        })
        .collect();
    // Na primeira cláusula, o nome da tabela vem antes do `ADD`.
    let Some(add) = words.iter().position(|w| *w == "add") else { return false };
    let mut at = add.saturating_add(1);
    if words.get(at) == Some(&"column") {
        at += 1;
    }
    if words.get(at..at.saturating_add(3)) == Some(&["if", "not", "exists"][..]) {
        at += 3;
    }
    let constraint = ["constraint", "primary", "unique", "foreign", "check", "exclude", "index"];
    if words.get(add.saturating_add(1)).is_none_or(|w| constraint.contains(w)) {
        return false;
    }
    // `at` é o nome da coluna; o tipo vem logo depois.
    let after = words.get(at.saturating_add(1)..).unwrap_or_default();
    let serial = after.first().is_some_and(|ty| SERIAL_TYPES.contains(ty));
    let identity = after.windows(2).any(|w| w == ["as", "identity"]);
    let stored = after.contains(&"generated") && after.contains(&"stored");
    let volatile = after
        .iter()
        .position(|w| *w == "default")
        .is_some_and(|d| after.get(d..).unwrap_or_default().iter().any(|w| VOLATILE_DEFAULTS.contains(w)));
    serial || identity || stored || volatile
}

/// Os riscos de cada `ALTER TABLE` do SQL e a tabela, como o SQL a escreve (com o schema, se
/// houver), em minúsculas: `SET NOT NULL` (ADR 0420) e `ALTER [COLUMN] .. [SET DATA] TYPE`
/// (ADR 0421).
fn risky_alters(sql: &str) -> Vec<(Lint, String)> {
    let tokens = tokens(sql);
    let mut found = Vec::new();
    for statement in tokens.split(|t| *t == Token::Punct(';')) {
        let word = |i: usize| match statement.get(i) {
            Some(Token::Word(w)) => Some(w.as_str()),
            _ => None,
        };
        if word(0) != Some("alter") || word(1) != Some("table") {
            continue;
        }
        let sets_not_null = statement.windows(3).any(|w| {
            matches!(w, [Token::Word(a), Token::Word(b), Token::Word(c)] if a == "set" && b == "not" && c == "null")
        });
        // `ALTER COLUMN c TYPE`, `ALTER c TYPE` e `ALTER c SET DATA TYPE`, depois do `ALTER TABLE`.
        let changes_type = statement.get(2..).is_some_and(|rest| {
            rest.windows(3).any(|w| match w {
                [Token::Word(a), Token::Word(b), Token::Word(c)] => {
                    (a == "alter" && b != "column" && b != "constraint" && c == "type")
                        || (a == "set" && b == "data" && c == "type")
                }
                _ => false,
            }) || rest.windows(4).any(|w| {
                matches!(w, [Token::Word(a), Token::Word(b), Token::Word(_), Token::Word(d)]
                    if a == "alter" && b == "column" && d == "type")
            })
        });
        let rewrites = statement.get(2..).is_some_and(|rest| clauses(rest).into_iter().any(adds_rewriting_column));
        if !sets_not_null && !changes_type && !rewrites {
            continue;
        }
        // `ALTER TABLE [IF EXISTS] [ONLY] [schema.]tabela`
        let mut at = 2;
        if word(at) == Some("if") && word(at + 1) == Some("exists") {
            at += 2;
        }
        if word(at) == Some("only") {
            at += 1;
        }
        let Some(mut table) = word(at).map(str::to_owned) else { continue };
        while statement.get(at + 1) == Some(&Token::Punct('.')) {
            let Some(next) = word(at + 2) else { break };
            table = format!("{table}.{next}");
            at += 2;
        }
        if sets_not_null {
            found.push((Lint::SetNotNull, table.clone()));
        }
        if changes_type {
            found.push((Lint::AlterColumnType, table.clone()));
        }
        if rewrites {
            found.push((Lint::AddColumnRewrite, table));
        }
    }
    found
}

/// Confere as migrations, na ordem das versões.
pub(crate) fn lint(migrations: &[MigrationDef], dialect: Dialect, records: &[&RecordDef]) -> Vec<MigrationLint> {
    let contracts = contracts(records);
    let mut findings = Vec::new();
    for def in migrations {
        let migration = def.build();
        let finding = |rule: &str, severity, message: String, fix: String| {
            MigrationLint::new(def.id(), tidy_path(def.file), rule, severity, message, fix)
        };
        // a mesma validação do `db migrate` (`RORS-DB-009`): nenhum `allow` a aceita, porque a
        // migration não aplica
        if let Err(message) = sql::up(&migration, dialect) {
            findings.push(finding(
                INVALID_DEFINITION,
                LintSeverity::Error,
                message,
                "corrija a definição; o `db migrate` a recusa (`RORS-DB-009`)".to_owned(),
            ));
        }
        for (lint, reason) in &migration.allows {
            if reason.trim().is_empty() {
                findings.push(finding(
                    ALLOW_WITHOUT_REASON,
                    LintSeverity::Error,
                    format!("`m.allow(Lint::{lint:?}, ..)` sem motivo"),
                    "diga por que o risco é aceitável: `m.allow(Lint::DropColumn, \"nenhuma release lê a coluna desde a v1.4\")`"
                        .to_owned(),
                ));
            }
        }
        // tabelas criadas nesta migration: ainda vazias e fora de uso
        let mut new_tables: HashSet<&str> = HashSet::new();
        for op in &migration.ops {
            let found = match op {
                Op::CreateTable { name, .. } => {
                    new_tables.insert(name);
                    None
                }
                Op::RenameTable { from, to } if !new_tables.contains(from.as_str()) => Some((
                    Lint::RenameTable,
                    format!("renomear `{from}` para `{to}` quebra a release anterior, que ainda roda durante o deploy"),
                    "crie a tabela nova, copie os dados e passe o código para ela; apague a antiga num deploy seguinte \
                     (expand/contract, docs/04 §4.11)"
                        .to_owned(),
                )),
                Op::RenameColumn { table, from, to } if !new_tables.contains(table.as_str()) => Some((
                    Lint::RenameColumn,
                    format!(
                        "renomear `{table}.{from}` para `{to}` quebra a release anterior, que ainda roda durante o deploy"
                    ),
                    "adicione a coluna nova, grave nas duas, copie os dados e só então apague a antiga num deploy \
                     seguinte (expand/contract, docs/04 §4.11)"
                        .to_owned(),
                )),
                Op::DropTable { name } if !new_tables.contains(name.as_str()) => Some((
                    Lint::DropTable,
                    format!("apagar `{name}` apaga os dados, e a release anterior ainda pode usá-la durante o deploy"),
                    "tire do código todo uso da tabela num deploy e só então a apague".to_owned(),
                )),
                Op::DropColumn { table, column } if !new_tables.contains(table.as_str()) => Some((
                    Lint::DropColumn,
                    format!(
                        "apagar `{table}.{column}` apaga os dados, e a release anterior ainda pode lê-la durante o deploy"
                    ),
                    "tire a coluna do Record e de todo SQL num deploy e só então a apague".to_owned(),
                )),
                Op::AddIndex(index) if !index.concurrently && !new_tables.contains(index.table.as_str()) => Some((
                    Lint::IndexOnExistingTable,
                    format!(
                        "o índice `{}` em `{}` bloqueia as escritas na tabela enquanto é criado no PostgreSQL{}",
                        index.name(),
                        index.table,
                        if index.unique { ", e falha se já houver valores repetidos" } else { "" }
                    ),
                    "use `m.add_index_concurrently(..)`, que não bloqueia as escritas, numa migration só para ele; numa \
                     tabela pequena, aceite com `m.allow(rors::record::Lint::IndexOnExistingTable, \"motivo\")`"
                        .to_owned(),
                )),
                _ => None,
            };
            // `SET NOT NULL` só existe à mão: o DSL não muda colunas (ADR 0420). O SQLite não o
            // tem, então o `sql_for(Sqlite, ..)` fica de fora.
            let by_hand: Vec<(Lint, String, String)> = match op {
                Op::Sql { up, only, .. } if *only != Some(Dialect::Sqlite) => risky_alters(up)
                    .into_iter()
                    .filter(|(_, table)| !new_tables.contains(table.rsplit('.').next().unwrap_or(table)))
                    .map(|(lint, table)| match lint {
                        Lint::AddColumnRewrite => (
                            lint,
                            format!(
                                "adicionar a `{table}` uma coluna com padrão volátil (como `gen_random_uuid()`), \
                                 `serial`, `IDENTITY` ou `GENERATED .. STORED` reescreve a tabela inteira no \
                                 PostgreSQL com ela travada (leituras e escritas esperam)"
                            ),
                            "adicione a coluna anulável, sem padrão ou com um padrão constante, que não reescreve; \
                             preencha as linhas em lotes com uma migration de dados (`rors g data_migration`); e só \
                             então ponha o padrão (`ALTER COLUMN .. SET DEFAULT`, que vale para as linhas novas) e o \
                             `NOT NULL`; numa tabela pequena, aceite com \
                             `m.allow(rors::record::Lint::AddColumnRewrite, \"motivo\")`"
                                .to_owned(),
                        ),
                        Lint::AlterColumnType => (
                            lint,
                            format!(
                                "`ALTER COLUMN .. TYPE` em `{table}` em geral reescreve a tabela e os índices no \
                                 PostgreSQL com ela travada (leituras e escritas esperam), e a release anterior, que \
                                 ainda roda durante o deploy, lê o tipo antigo"
                            ),
                            "troque o tipo em fases (expand/contract, docs/04 §4.11): uma coluna nova com o tipo \
                             novo, gravada nas duas pelo `dual_write`, a cópia em lotes e a troca do campo; se a \
                             conversão não reescreve a tabela (como `varchar(n)` para um `n` maior ou `text`), aceite \
                             com `m.allow(rors::record::Lint::AlterColumnType, \"motivo\")`"
                                .to_owned(),
                        ),
                        _ => (
                            Lint::SetNotNull,
                            format!(
                                "`SET NOT NULL` em `{table}` trava a tabela no PostgreSQL enquanto confere todas as \
                                 linhas (leituras e escritas esperam), e a migration falha se alguma tiver `NULL`"
                            ),
                            "no PostgreSQL 12 ou mais novo, em migrations separadas: `ADD CONSTRAINT .. CHECK (coluna \
                             IS NOT NULL) NOT VALID`, depois `VALIDATE CONSTRAINT ..`, que confere as linhas sem \
                             travar as escritas, e só então o `SET NOT NULL`, que usa a restrição validada sem varrer \
                             a tabela; aceite esse último com `m.allow(rors::record::Lint::SetNotNull, \"motivo\")`"
                                .to_owned(),
                        ),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for (lint, message, fix) in found.into_iter().chain(by_hand) {
                let mut item = finding(lint.id(), LintSeverity::Warning, message, fix);
                if let Some((_, reason)) = migration.allows.iter().find(|(l, r)| *l == lint && !r.trim().is_empty()) {
                    item = item.allowed(reason.trim());
                } else if let Op::DropColumn { table, column } = op
                    && let Some(record) = contracts.get(&(table.as_str(), column.as_str()))
                {
                    item = item.allowed(&contract_reason(record, table, column));
                }
                findings.push(item);
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migration::Migration;

    fn def(version: i64, name: &'static str, define: fn(&mut Migration)) -> MigrationDef {
        MigrationDef { version, name, file: "db/migrations/m.rs", define }
    }

    fn rules(findings: &[MigrationLint]) -> Vec<(&str, &str, bool)> {
        findings.iter().map(|f| (f.migration.as_str(), f.rule.as_str(), f.allowed.is_some())).collect::<Vec<_>>()
    }

    fn create(m: &mut Migration) {
        m.create_table("products", |t| {
            t.string("name");
            t.integer("stock");
        });
        m.add_index("products", &["name"]);
        m.alter_table("products", |t| {
            t.string("sku").nullable();
        });
        m.rename_column("products", "stock", "quantity");
    }

    #[test]
    fn set_not_null_by_hand_on_an_existing_table_is_reported() {
        fn tighten(m: &mut Migration) {
            m.sql(
                "-- SET NOT NULL num comentário não conta\n\
                 ALTER TABLE products ALTER COLUMN name SET NOT NULL; \
                 UPDATE products SET note = 'set not null'; \
                 alter table if exists only public.\"Orders\" alter column total set  not\n null",
                "ALTER TABLE products ALTER COLUMN name DROP NOT NULL",
            );
        }
        fn accepted(m: &mut Migration) {
            m.sql("ALTER TABLE products ALTER COLUMN name SET NOT NULL", "SELECT 1");
            m.allow(Lint::SetNotNull, "o CHECK foi validado na migration 3");
        }
        fn same_table(m: &mut Migration) {
            m.create_table("tags", |t| {
                t.string("name").nullable();
            });
            m.sql("ALTER TABLE tags ALTER COLUMN name SET NOT NULL", "SELECT 1");
            m.sql_for(Dialect::Sqlite, "ALTER TABLE products ALTER COLUMN name SET NOT NULL", "SELECT 1");
            m.sql("ALTER TABLE products DROP CONSTRAINT x; SELECT 'ALTER TABLE products SET NOT NULL'", "SELECT 1");
        }
        let findings = lint(
            &[
                def(1, "create_products", create),
                def(2, "tighten", tighten),
                def(3, "accepted", accepted),
                def(4, "same_table", same_table),
            ],
            Dialect::Postgres,
            &[],
        );
        assert_eq!(
            rules(&findings),
            [
                ("2_tighten", "set_not_null", false),
                ("2_tighten", "set_not_null", false),
                ("3_accepted", "set_not_null", true)
            ]
        );
        assert!(findings[0].message.contains("`SET NOT NULL` em `products` trava a tabela"), "{}", findings[0].message);
        assert!(findings[1].message.contains("em `public.orders`"), "{}", findings[1].message);
        assert!(findings[0].fix.contains("NOT VALID") && findings[0].fix.contains("VALIDATE CONSTRAINT"));
        assert_eq!(findings[0].severity, LintSeverity::Warning);
        assert_eq!(Lint::SetNotNull.id(), "set_not_null");
    }

    #[test]
    fn a_column_type_change_by_hand_on_an_existing_table_is_reported() {
        fn retype(m: &mut Migration) {
            m.sql(
                "ALTER TABLE products ALTER COLUMN stock TYPE bigint; \
                 alter table orders alter total set data type numeric(12, 2); \
                 ALTER TABLE carts ALTER type TYPE text USING type::text",
                "SELECT 1",
            );
        }
        fn accepted(m: &mut Migration) {
            m.sql("ALTER TABLE products ALTER COLUMN name TYPE text, ALTER COLUMN name SET NOT NULL", "SELECT 1");
            m.allow(Lint::AlterColumnType, "varchar para text não reescreve a tabela");
        }
        fn not_a_type_change(m: &mut Migration) {
            m.create_table("tags", |t| {
                t.string("name");
            });
            m.sql("ALTER TABLE tags ALTER COLUMN name TYPE text", "SELECT 1");
            m.sql(
                "ALTER TYPE mood ADD VALUE 'ok'; ALTER TABLE products ALTER COLUMN type SET DEFAULT 'a'; \
                 ALTER TABLE products ADD COLUMN kind text; -- ALTER TABLE products ALTER x TYPE int",
                "SELECT 1",
            );
        }
        let findings = lint(
            &[
                def(1, "create_products", create),
                def(2, "retype", retype),
                def(3, "accepted", accepted),
                def(4, "not_a_type_change", not_a_type_change),
            ],
            Dialect::Postgres,
            &[],
        );
        assert_eq!(
            rules(&findings),
            [
                ("2_retype", "alter_column_type", false),
                ("2_retype", "alter_column_type", false),
                ("2_retype", "alter_column_type", false),
                ("3_accepted", "set_not_null", false),
                ("3_accepted", "alter_column_type", true),
            ]
        );
        assert!(findings[0].message.contains("em `products` em geral reescreve a tabela"), "{}", findings[0].message);
        assert!(findings[1].message.contains("em `orders`"), "{}", findings[1].message);
        assert!(findings[2].message.contains("em `carts`"), "{}", findings[2].message);
        assert!(findings[0].fix.contains("dual_write") && findings[0].fix.contains("Lint::AlterColumnType"));
        assert_eq!(Lint::AlterColumnType.id(), "alter_column_type");
    }

    #[test]
    fn adding_a_column_that_fills_every_row_is_reported() {
        fn rewrites(m: &mut Migration) {
            m.sql("ALTER TABLE products ADD COLUMN public_id uuid NOT NULL DEFAULT gen_random_uuid()", "SELECT 1");
            m.sql("alter table orders add column if not exists seq bigserial", "SELECT 1");
            m.sql("ALTER TABLE carts ADD n int GENERATED ALWAYS AS IDENTITY", "SELECT 1");
            m.sql("ALTER TABLE lines ADD total numeric GENERATED ALWAYS AS (qty * price) STORED", "SELECT 1");
            m.sql("ALTER TABLE tags ADD COLUMN a int, ADD COLUMN at timestamptz DEFAULT clock_timestamp()", "SELECT 1");
        }
        fn safe(m: &mut Migration) {
            m.sql(
                "ALTER TABLE products ADD COLUMN note text DEFAULT 'random()'; \
                 ALTER TABLE products ADD COLUMN created timestamptz NOT NULL DEFAULT now(); \
                 ALTER TABLE products ADD COLUMN serial_number text; \
                 ALTER TABLE products ADD CONSTRAINT c CHECK (random() > 0); \
                 ALTER TABLE products ADD COLUMN a int, ALTER COLUMN b SET DEFAULT gen_random_uuid(); \
                 ALTER TABLE products ALTER COLUMN id SET DEFAULT nextval('s')",
                "SELECT 1",
            );
        }
        fn accepted(m: &mut Migration) {
            m.sql("ALTER TABLE products ADD COLUMN token uuid DEFAULT gen_random_uuid()", "SELECT 1");
            m.allow(Lint::AddColumnRewrite, "a tabela tem 200 linhas");
        }
        let findings = lint(
            &[
                def(1, "create_products", create),
                def(2, "rewrites", rewrites),
                def(3, "safe", safe),
                def(4, "accepted", accepted),
            ],
            Dialect::Postgres,
            &[],
        );
        let tables: Vec<_> = findings.iter().map(|f| (f.rule.as_str(), f.allowed.is_some())).collect();
        assert_eq!(
            tables,
            [
                ("add_column_rewrite", false),
                ("add_column_rewrite", false),
                ("add_column_rewrite", false),
                ("add_column_rewrite", false),
                ("add_column_rewrite", false),
                ("add_column_rewrite", true),
            ],
            "{findings:#?}"
        );
        for (finding, table) in findings.iter().zip(["products", "orders", "carts", "lines", "tags"]) {
            assert!(finding.message.contains(&format!("adicionar a `{table}`")), "{}", finding.message);
        }
        assert!(findings[0].fix.contains("data_migration") && findings[0].fix.contains("Lint::AddColumnRewrite"));
        assert_eq!(Lint::AddColumnRewrite.id(), "add_column_rewrite");
    }

    #[test]
    fn a_table_created_in_the_same_migration_is_safe_to_change() {
        assert!(lint(&[def(1, "create_products", create)], Dialect::Sqlite, &[]).is_empty());
    }

    #[test]
    fn risky_changes_to_existing_tables_are_reported_with_the_fix() {
        fn change(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.string("sku");
                t.string("note").nullable();
                t.integer("views").default(0);
            });
            m.rename_column("products", "name", "title");
            m.add_unique_index("products", &["sku"]);
            m.drop_column("products", "stock");
            m.rename_table("products", "items");
            m.drop_table("legacy");
        }
        let findings =
            lint(&[def(1, "create_products", create), def(2, "change_products", change)], Dialect::Postgres, &[]);
        assert_eq!(
            rules(&findings),
            [
                ("2_change_products", "invalid_definition", false),
                ("2_change_products", "rename_column", false),
                ("2_change_products", "index_on_existing_table", false),
                ("2_change_products", "drop_column", false),
                ("2_change_products", "rename_table", false),
                ("2_change_products", "drop_table", false),
            ]
        );
        let first = findings.first().unwrap();
        assert_eq!(first.severity, LintSeverity::Error);
        assert_eq!(first.file, "db/migrations/m.rs");
        // a mesma mensagem do `db migrate`, que recusa a migration antes de tocar no banco
        assert!(
            first.message.contains("a coluna `sku` adicionada a `products` é NOT NULL sem valor padrão"),
            "{}",
            first.message
        );
        assert!(first.message.contains(".nullable()") && first.fix.contains("RORS-DB-009"));
        assert!(findings.get(2).unwrap().message.contains("falha se já houver valores repetidos"));
        assert!(findings.iter().skip(1).all(|f| f.severity == LintSeverity::Warning));
    }

    fn product(columns: &'static [(&'static str, &'static str)]) -> RecordDef {
        RecordDef {
            name: "Product",
            table: "products",
            columns,
            timestamps: false,
            associations: &[],
            dual_writes: &[],
            deprecated_columns: &[],
            tenant: None,
            file: "src/catalog/records.rs",
            line: 1,
        }
    }

    fn tenant_product(tenant: &'static str) -> RecordDef {
        RecordDef { tenant: Some(tenant), ..product(&[("id", "ProductId"), ("org_id", "OrgId")]) }
    }

    fn findings_for(define: fn(&mut Migration), tenant: &'static str) -> Vec<(String, LintSeverity)> {
        let record = tenant_product(tenant);
        tenants(&[def(1, "create_products", define)], &[&record]).into_iter().map(|f| (f.rule, f.severity)).collect()
    }

    #[test]
    fn a_tenant_column_needs_to_exist_be_required_and_lead_an_index() {
        fn no_column(m: &mut Migration) {
            m.create_table("products", |t| {
                t.string("name");
            });
        }
        fn no_index(m: &mut Migration) {
            m.create_table("products", |t| {
                t.big_integer("org_id");
            });
        }
        fn second_in_index(m: &mut Migration) {
            no_index(m);
            m.add_index("products", &["name", "org_id"]);
        }
        fn leading_index(m: &mut Migration) {
            no_index(m);
            m.add_index("products", &["org_id", "name"]);
        }
        fn column_index(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").index();
            });
        }
        fn unique_column(m: &mut Migration) {
            m.create_table("products", |t| {
                t.big_integer("org_id").unique();
            });
        }
        fn renamed(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("account_id", "orgs").index();
            });
            m.rename_column("products", "account_id", "org_id");
        }
        fn by_hand(m: &mut Migration) {
            no_index(m);
            m.sql("CREATE INDEX idx_org ON products (org_id)", "DROP INDEX idx_org");
        }

        let missing = findings_for(no_column, "org_id");
        assert_eq!(missing, [(TENANT_MISSING.to_owned(), LintSeverity::Error)], "sem a coluna, toda consulta falha");
        let unindexed = [(TENANT_WITHOUT_INDEX.to_owned(), LintSeverity::Warning)];
        assert_eq!(findings_for(no_index, "org_id"), unindexed);
        assert_eq!(findings_for(second_in_index, "org_id"), unindexed, "o índice precisa começar pela coluna");
        for ok in [leading_index, column_index, unique_column, renamed, by_hand] {
            assert_eq!(findings_for(ok, "org_id"), [], "com índice que começa pelo tenant, nada");
        }
        let plain = product(&[("id", "ProductId")]);
        assert!(tenants(&[def(1, "create_products", no_index)], &[&plain]).is_empty(), "sem tenant, nada");

        fn nullable(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").nullable().index();
            });
        }
        fn made_required(m: &mut Migration) {
            nullable(m);
            m.sql(
                "ALTER TABLE products ALTER COLUMN org_id SET NOT NULL",
                "ALTER TABLE products ALTER COLUMN org_id DROP NOT NULL",
            );
        }
        let null = [(TENANT_NULLABLE.to_owned(), LintSeverity::Warning)];
        assert_eq!(findings_for(nullable, "org_id"), null, "a linha sem tenant some para todos");
        assert_eq!(findings_for(made_required, "org_id"), [], "o SQL à mão que cita a coluna fica de fora");
        let record = tenant_product("org_id");
        let finding = tenants(&[def(1, "create_products", nullable)], &[&record]).remove(0);
        assert!(finding.message.contains("`products.org_id`") && finding.message.contains("`NULL`"), "{finding:?}");
        assert!(finding.fix.contains("SET NOT NULL"), "{finding:?}");

        let record = tenant_product("org_id");
        let finding = tenants(&[def(1, "create_products", no_index)], &[&record]).remove(0);
        assert!(finding.message.contains("`Product`") && finding.message.contains("`products.org_id`"), "{finding:?}");
        assert!(finding.fix.contains("m.add_index_concurrently(\"products\", &[\"org_id\"])"), "{finding:?}");
    }

    #[test]
    fn a_unique_index_of_a_tenant_record_must_include_the_tenant() {
        fn global_column(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").index();
                t.string("sku").unique();
            });
        }
        fn global_index(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").index();
                t.string("sku");
            });
            m.add_unique_index("products", &["sku"]);
        }
        fn per_tenant(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs");
                t.string("sku");
            });
            m.add_unique_index("products", &["org_id", "sku"]);
        }
        fn tenant_second(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").index();
                t.string("sku");
            });
            m.add_unique_index("products", &["sku", "org_id"]);
        }
        fn plain_index(m: &mut Migration) {
            m.create_table("products", |t| {
                t.references("org_id", "orgs").index();
                t.string("sku").index();
            });
        }

        let global = [(TENANT_GLOBAL_UNIQUE.to_owned(), LintSeverity::Warning)];
        assert_eq!(findings_for(global_column, "org_id"), global, "`.unique()` sem o tenant vale entre tenants");
        assert_eq!(findings_for(global_index, "org_id"), global, "`add_unique_index` sem o tenant também");
        for ok in [per_tenant, tenant_second, plain_index] {
            assert_eq!(findings_for(ok, "org_id"), [], "único por tenant, ou índice não único: nada");
        }
        let plain = product(&[("id", "ProductId")]);
        assert!(tenants(&[def(1, "create_products", global_column)], &[&plain]).is_empty(), "sem tenant, nada");

        let record = tenant_product("org_id");
        let finding = tenants(&[def(1, "create_products", global_index)], &[&record]).remove(0);
        assert!(finding.message.contains("(sku)") && finding.message.contains("revela"), "{finding:?}");
        assert!(finding.fix.contains("m.add_unique_index(\"products\", &[\"org_id\", \"sku\"])"), "{finding:?}");
    }

    #[test]
    fn a_record_reading_a_removed_column_or_table_is_an_error() {
        fn drop_quantity(m: &mut Migration) {
            m.drop_column("products", "quantity");
        }
        fn readd_quantity(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.integer("quantity").default(0);
            });
        }
        fn rename_sku(m: &mut Migration) {
            m.rename_column("products", "sku", "code");
        }
        fn drop_products(m: &mut Migration) {
            m.drop_table("products");
        }
        let current = product(&[("id", "ProductId"), ("name", "String"), ("code", "Option<String>")]);
        let stale = product(&[("id", "ProductId"), ("quantity", "i64"), ("sku", "Option<String>")]);
        let migrations = [
            def(1, "create_products", create),
            def(2, "drop_quantity", drop_quantity),
            def(3, "rename_sku", rename_sku),
        ];

        assert!(records(&migrations, &[&current]).is_empty(), "o Record já acompanha as migrations");
        let findings = records(&migrations, &[&stale]);
        assert_eq!(
            rules(&findings),
            [("2_drop_quantity", GONE_IN_RECORD, false), ("3_rename_sku", GONE_IN_RECORD, false)]
        );
        assert!(findings.iter().all(|f| f.severity == LintSeverity::Error));
        let first = findings.first().unwrap();
        assert!(
            first.message.contains("`Product`") && first.message.contains("`products.quantity`"),
            "{}",
            first.message
        );
        assert!(first.message.contains("drop_column(\"products\", \"quantity\")"), "{}", first.message);

        // recriada depois, a coluna volta a existir
        let readded = [migrations[0], migrations[1], def(4, "readd_quantity", readd_quantity)];
        assert!(records(&readded, &[&product(&[("id", "ProductId"), ("quantity", "i64")])]).is_empty());

        // a tabela apagada vale para o Record inteiro, uma vez só
        let dropped = [migrations[0], def(5, "drop_products", drop_products)];
        assert_eq!(rules(&records(&dropped, &[&stale])), [("5_drop_products", GONE_IN_RECORD, false)]);
    }

    #[test]
    fn a_dual_write_needs_its_new_column_in_the_migrations() {
        fn add_quantity(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.integer("amount").nullable();
            });
        }
        fn rename_quantity(m: &mut Migration) {
            m.rename_column("products", "amount", "qty");
        }
        fn by_hand(m: &mut Migration) {
            m.sql("ALTER TABLE products ADD COLUMN amount INTEGER", "ALTER TABLE products DROP COLUMN amount");
        }
        fn others(m: &mut Migration) {
            m.create_table("others", |t| {
                t.string("label");
            });
        }
        let mut record = product(&[("id", "ProductId"), ("stock", "i32")]);
        record.dual_writes = &[("stock", "amount")];
        let created = [def(1, "create_products", create)];

        let findings = dual_writes(&created, &[&record]);
        assert_eq!(rules(&findings), [("1_create_products", DUAL_WRITE_MISSING, false)]);
        let first = findings.first().unwrap();
        assert_eq!(first.severity, LintSeverity::Error);
        assert!(first.message.contains("`Product` (src/catalog/records.rs:1)"), "{}", first.message);
        assert!(first.message.contains("`products.amount`"), "{}", first.message);
        assert!(first.fix.contains("m.alter_table(\"products\""), "{}", first.fix);

        let added = [created[0], def(2, "add_quantity", add_quantity)];
        assert!(dual_writes(&added, &[&record]).is_empty(), "a coluna existe");
        let renamed = [created[0], added[1], def(3, "rename_quantity", rename_quantity)];
        assert_eq!(rules(&dual_writes(&renamed, &[&record])), [("3_rename_quantity", DUAL_WRITE_MISSING, false)]);
        let sql = [created[0], def(4, "by_hand", by_hand)];
        assert!(dual_writes(&sql, &[&record]).is_empty(), "SQL à mão que cita a tabela e a coluna fica de fora");
        let unknown = [def(5, "others", others)];
        assert!(dual_writes(&unknown, &[&record]).is_empty(), "tabela que o DSL não criou fica de fora");
    }

    #[test]
    fn a_uuid_field_fits_only_a_uuid_column() {
        let kind = FieldKind::of("Option<rors::record::Uuid>").expect("o lint conhece o `Uuid` (ADR 0417)");
        assert_eq!((kind.fit(ColumnType::Uuid), kind.fit(ColumnType::String)), (Fit::Fits, Fit::Mismatch));
        assert_eq!(kind.dsl(), "t.uuid(..)");
    }

    #[test]
    fn a_dual_write_column_needs_the_type_of_the_field() {
        fn add_columns(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.string("label").nullable();
                t.integer("small").nullable();
                t.big_integer("large").nullable();
                t.json("specs").nullable();
            });
        }
        fn retype_label(m: &mut Migration) {
            m.drop_column("products", "label");
            m.alter_table("products", |t| {
                t.integer("label").nullable();
            });
        }
        fn rename_small(m: &mut Migration) {
            m.rename_column("products", "small", "tiny");
        }
        let migrations = [def(1, "create_products", create), def(2, "add_columns", add_columns)];
        let mut record = product(&[
            ("id", "ProductId"),
            ("stock", "i32"),
            ("total", "Option<i64>"),
            ("code", "String"),
            ("owner_id", "CategoryId"),
            ("data", "rors::record::Json<serde_json::Value>"),
            ("status", "Status"),
        ]);
        record.dual_writes = &[
            ("stock", "large"),
            ("data", "specs"),
            ("status", "small"),
            ("total", "small"),
            ("owner_id", "small"),
            ("code", "small"),
            ("stock", "specs"),
        ];
        let findings = dual_writes(&migrations, &[&record]);
        let shown: Vec<(&str, LintSeverity, bool)> =
            findings.iter().map(|f| (f.rule.as_str(), f.severity, f.message.contains("`products.small`"))).collect();
        assert_eq!(
            shown,
            [
                (DUAL_WRITE_TYPE, LintSeverity::Warning, true),
                (DUAL_WRITE_TYPE, LintSeverity::Warning, true),
                (DUAL_WRITE_TYPE, LintSeverity::Error, true),
                (DUAL_WRITE_TYPE, LintSeverity::Error, false),
            ],
            "um i32 em big_integer e um Json em json cabem; o enum da aplicação fica de fora; um i64 em integer \
             estreita; texto em integer e i32 em json não cabem: {findings:#?}"
        );
        let first = findings.first().unwrap();
        assert!(first.message.contains("grava `total` (`Option<i64>`)") && first.message.contains("que é `integer`"));
        assert!(first.fix.contains("t.big_integer(..)"), "{}", first.fix);
        let last = findings.last().unwrap();
        assert!(last.message.contains("`products.specs`") && last.fix.contains("t.integer(..)"), "{}", last.fix);

        // O tipo segue a coluna até o fim das migrations: apagada e recriada, vale a nova.
        let mut code = product(&[("id", "ProductId"), ("code", "String")]);
        code.dual_writes = &[("code", "label")];
        assert!(dual_writes(&migrations, &[&code]).is_empty(), "texto em string cabe");
        let retyped = [migrations[0], migrations[1], def(3, "retype_label", retype_label)];
        assert_eq!(rules(&dual_writes(&retyped, &[&code])), [("3_retype_label", DUAL_WRITE_TYPE, false)]);
        let mut large = product(&[("id", "ProductId"), ("total", "i64")]);
        large.dual_writes = &[("total", "tiny")];
        let renamed = [migrations[0], migrations[1], def(4, "rename_small", rename_small)];
        assert_eq!(
            rules(&dual_writes(&renamed, &[&large])),
            [("4_rename_small", DUAL_WRITE_TYPE, false)],
            "renomeada, a coluna mantém o tipo `integer`"
        );
    }

    #[test]
    fn dropping_a_deprecated_column_is_the_accepted_contract() {
        fn contract(m: &mut Migration) {
            m.drop_column("products", "sku");
            m.drop_column("products", "name");
        }
        fn explicit(m: &mut Migration) {
            m.drop_column("products", "quantity");
            m.allow(Lint::DropColumn, "motivo da migration");
        }
        let migrations =
            [def(1, "create_products", create), def(2, "contract", contract), def(3, "explicit", explicit)];
        let mut record = product(&[("id", "ProductId")]);
        record.deprecated_columns = &["sku", "quantity"];
        let mut other = product(&[("id", "ProductId")]);
        other.table = "orders";
        other.deprecated_columns = &["name"];
        let findings = lint(&migrations, Dialect::Sqlite, &[&record, &other]);
        let drops: Vec<_> = findings.iter().filter(|f| f.rule == "drop_column").collect();
        assert_eq!(drops.len(), 3, "{findings:?}");
        let reason = drops[0].allowed.as_deref().expect("a coluna marcada sai aceita");
        assert!(reason.contains("contract do expand/contract"), "{reason}");
        assert!(reason.contains("`Product` (src/catalog/records.rs:1) marca `products.sku`"), "{reason}");
        assert!(drops[1].is_open(), "`products.name` só é marcada em outra tabela: {:?}", drops[1]);
        assert_eq!(drops[2].allowed.as_deref(), Some("motivo da migration"), "o `allow` da migration vence");
        assert!(
            lint(&migrations, Dialect::Sqlite, &[])
                .iter()
                .filter(|f| f.rule == "drop_column")
                .all(|f| { f.migration != "2_contract" || f.is_open() })
        );
    }

    #[test]
    fn a_deprecated_column_must_accept_inserts_without_it_and_exist() {
        fn add_level(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.integer("level").default(0);
            });
        }
        fn drop_sku(m: &mut Migration) {
            m.drop_column("products", "sku");
        }
        fn by_hand(m: &mut Migration) {
            m.sql("ALTER TABLE products ALTER COLUMN quantity DROP NOT NULL", "SELECT 1");
        }
        let created = [def(1, "create_products", create), def(2, "add_level", add_level)];
        let check = |migrations: &[MigrationDef], columns: &'static [&'static str]| {
            let mut record = product(&[("id", "ProductId"), ("name", "String")]);
            record.deprecated_columns = columns;
            rules(&deprecated_columns(migrations, &[&record]))
                .into_iter()
                .map(|(_, r, _)| r.to_owned())
                .collect::<Vec<_>>()
        };

        assert!(check(&created, &["sku", "level"]).is_empty(), "anulável ou com padrão");
        assert!(check(&created, &["stock"]).is_empty(), "renomeada: o contract já foi feito");
        assert_eq!(check(&created, &["quantity"]), [DEPRECATED_REQUIRED]);
        assert_eq!(check(&created, &["skew"]), [DEPRECATED_UNKNOWN]);
        let dropped = [created[0], created[1], def(3, "drop_sku", drop_sku)];
        assert!(check(&dropped, &["sku"]).is_empty(), "apagada: o contract já foi feito");
        let sql = [created[0], def(4, "by_hand", by_hand)];
        assert!(check(&sql, &["quantity"]).is_empty(), "SQL à mão que cita a tabela e a coluna fica de fora");

        let mut record = product(&[("id", "ProductId"), ("name", "String")]);
        record.deprecated_columns = &["quantity"];
        let findings = deprecated_columns(&created, &[&record]);
        let first = findings.first().unwrap();
        assert_eq!((first.migration.as_str(), first.severity), ("2_add_level", LintSeverity::Error));
        assert!(
            first.message.contains("`Product` (src/catalog/records.rs:1) marca `products.quantity`"),
            "{}",
            first.message
        );
        assert!(first.fix.contains("ALTER TABLE products ALTER COLUMN quantity DROP NOT NULL"), "{}", first.fix);
    }

    #[test]
    fn a_concurrent_index_is_not_a_risk_but_must_be_alone() {
        fn concurrent(m: &mut Migration) {
            m.add_index_concurrently("products", &["name"]);
        }
        fn mixed(m: &mut Migration) {
            m.add_index_concurrently("products", &["name"]);
            m.drop_column("products", "stock");
        }
        let findings =
            lint(&[def(1, "create_products", create), def(2, "index_name", concurrent)], Dialect::Postgres, &[]);
        assert!(findings.is_empty(), "{findings:?}");
        let findings = lint(&[def(1, "create_products", create), def(2, "mixed", mixed)], Dialect::Postgres, &[]);
        assert_eq!(rules(&findings).first().map(|r| r.1), Some("invalid_definition"));
        assert!(findings.first().unwrap().message.contains("sozinho"));
    }

    #[test]
    fn an_allowed_risk_keeps_its_reason_and_an_allow_needs_one() {
        fn allowed(m: &mut Migration) {
            m.allow(Lint::DropColumn, "  nenhuma release lê a coluna desde a v1.4 ");
            m.allow(Lint::RenameColumn, " ");
            m.drop_column("products", "stock");
            m.rename_column("products", "name", "title");
        }
        let findings = lint(&[def(1, "create_products", create), def(2, "cleanup", allowed)], Dialect::Sqlite, &[]);
        assert_eq!(
            rules(&findings),
            [
                ("2_cleanup", "allow_without_reason", false),
                ("2_cleanup", "drop_column", true),
                ("2_cleanup", "rename_column", false)
            ]
        );
        assert_eq!(findings.get(1).unwrap().allowed.as_deref(), Some("nenhuma release lê a coluna desde a v1.4"));
        assert_eq!(findings.first().unwrap().severity, LintSeverity::Error);
    }

    #[test]
    fn identifiers_skip_text_comments_and_parameters() {
        let names = identifiers(
            "SELECT \"p\".\"Title\", stock -- legacy\n FROM products p /* old_col */ \
             WHERE note = 'legacy ''x'' text' AND id = $1 AND qty > 10e3",
        );
        let mut sorted: Vec<&str> = names.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        assert_eq!(sorted, ["and", "from", "id", "note", "p", "products", "qty", "select", "stock", "title", "where"]);
    }

    #[test]
    fn sql_queries_that_cite_a_removed_table_or_column_are_warned_about() {
        fn cleanup(m: &mut Migration) {
            m.drop_column("products", "name");
            m.drop_table("legacy");
        }
        let query =
            |line: u32, sql: &'static str| SqlDef { file: "src/../src/report.rs", line, sqlite: sql, postgres: sql };
        let queries = [
            query(1, "SELECT \"name\" FROM \"products\""),
            query(2, "SELECT count(*) FROM legacy"),
            query(3, "SELECT quantity FROM products WHERE sku = 'name'"),
            query(4, "SELECT name FROM categories"),
        ];
        let refs: Vec<&SqlDef> = queries.iter().collect();
        let migrations = [def(1, "create_products", create), def(2, "cleanup", cleanup)];
        let findings = super::queries(&migrations, &refs);
        let lines: Vec<(&str, &str, bool)> = findings
            .iter()
            .map(|f| (f.migration.as_str(), f.rule.as_str(), f.severity == LintSeverity::Warning))
            .collect();
        assert_eq!(lines, [("2_cleanup", GONE_IN_SQL, true), ("2_cleanup", GONE_IN_SQL, true)]);
        let first = findings.first().unwrap();
        assert!(
            first.message.contains("src/report.rs:1") && first.message.contains("`products.name`"),
            "{}",
            first.message
        );
        assert!(findings.get(1).unwrap().message.contains("a tabela `legacy`"));

        // a coluna recriada depois deixa de contar
        fn recreate(m: &mut Migration) {
            m.alter_table("products", |t| {
                t.string("name").nullable();
            });
        }
        let migrations = [def(1, "create_products", create), def(2, "cleanup", cleanup), def(3, "recreate", recreate)];
        let refs: Vec<&SqlDef> = queries.iter().take(1).collect();
        assert!(super::queries(&migrations, &refs).is_empty());
    }

    #[test]
    fn sql_queries_that_cite_a_deprecated_column_are_warned_about() {
        fn drop_sku(m: &mut Migration) {
            m.drop_column("products", "sku");
        }
        let query =
            |line: u32, sql: &'static str| SqlDef { file: "src/../src/report.rs", line, sqlite: sql, postgres: sql };
        let queries = [
            query(1, "SELECT \"sku\" FROM \"products\""),
            query(2, "SELECT name FROM products WHERE name = 'sku'"),
            query(3, "SELECT sku FROM others"),
        ];
        let refs: Vec<&SqlDef> = queries.iter().collect();
        let mut record = product(&[("id", "ProductId"), ("name", "String")]);
        record.deprecated_columns = &["sku"];
        let mut twin = product(&[("id", "ProductId")]);
        twin.name = "ProductTwin";
        twin.deprecated_columns = &["sku"];
        let created = [def(1, "create_products", create)];

        let findings = deprecated_in_queries(&created, &[&record, &twin], &refs);
        assert_eq!(rules(&findings), [("1_create_products", DEPRECATED_IN_SQL, false)], "uma vez por consulta");
        let first = findings.first().unwrap();
        assert_eq!(first.severity, LintSeverity::Warning);
        assert!(
            first.message.contains("src/report.rs:1") && first.message.contains("`products.sku`"),
            "{}",
            first.message
        );
        assert!(first.message.contains("o Record `Product`"), "{}", first.message);

        let dropped = [created[0], def(2, "drop_sku", drop_sku)];
        assert!(
            deprecated_in_queries(&dropped, &[&record], &refs).is_empty(),
            "apagada: é o `sql_reads_removed_column`"
        );
        assert!(deprecated_in_queries(&created, &[&product(&[])], &refs).is_empty(), "sem marca, sem achado");
    }

    #[test]
    fn paths_from_file_macro_are_tidied() {
        assert_eq!(tidy_path("src/../db/migrations/m1.rs"), "db/migrations/m1.rs");
        assert_eq!(tidy_path("src\\..\\db\\migrations\\m1.rs"), "db/migrations/m1.rs");
        assert_eq!(tidy_path("../x/./m.rs"), "../x/m.rs");
        assert_eq!(tidy_path("/abs/src/../m.rs"), "/abs/m.rs");
    }

    #[test]
    fn allows_do_not_change_the_sql() {
        let mut plain = Migration::default();
        create(&mut plain);
        let mut acknowledged = Migration::default();
        acknowledged.allow(Lint::RenameColumn, "tabela nova");
        create(&mut acknowledged);
        assert_eq!(plain.ops, acknowledged.ops);
    }
}
