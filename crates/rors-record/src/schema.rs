//! Schema do banco: descrição estática (`rors::schema!`, em `db/schema.rs`), introspecção e
//! geração do arquivo (ADR 0008).
//!
//! `db migrate` lê o schema do banco ([`Db::introspect`]) e grava `db/schema.rs` com
//! [`Schema::to_rust`]. O mesmo arquivo é lido por `sql!` na compilação e, incluído como
//! módulo, vira a constante `SCHEMA`, usada em testes para conferir Records
//! ([`Schema::check`]).

use std::borrow::Cow;
use std::fmt;

use crate::db::{Db, Dialect};
use crate::error::DbError;
use crate::record::{Param, Record, Row};

/// Tipo lógico de uma coluna, igual nos dois dialetos quando o banco permite distinguir.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlType {
    SmallInt,
    Integer,
    BigInt,
    Float,
    Decimal(u16, u16),
    Bool,
    Text,
    Varchar(u32),
    Date,
    Timestamp,
    Uuid,
    Json,
    Binary,
    /// Tipo sem equivalente lógico (ex.: `tsvector`), com o nome do banco.
    Other(Cow<'static, str>),
}

impl fmt::Display for SqlType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SqlType::SmallInt => f.write_str("SmallInt"),
            SqlType::Integer => f.write_str("Integer"),
            SqlType::BigInt => f.write_str("BigInt"),
            SqlType::Float => f.write_str("Float"),
            SqlType::Decimal(p, s) => write!(f, "Decimal({p}, {s})"),
            SqlType::Bool => f.write_str("Bool"),
            SqlType::Text => f.write_str("Text"),
            SqlType::Varchar(n) => write!(f, "Varchar({n})"),
            SqlType::Date => f.write_str("Date"),
            SqlType::Timestamp => f.write_str("Timestamp"),
            SqlType::Uuid => f.write_str("Uuid"),
            SqlType::Json => f.write_str("Json"),
            SqlType::Binary => f.write_str("Binary"),
            SqlType::Other(name) => write!(f, "Other({name:?})"),
        }
    }
}

/// Coluna de uma tabela do schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDef {
    pub name: Cow<'static, str>,
    pub ty: SqlType,
    pub primary_key: bool,
    pub nullable: bool,
    /// Há um índice único só desta coluna.
    pub unique: bool,
    /// Chave estrangeira: `(tabela, coluna)`.
    pub references: Option<(Cow<'static, str>, Cow<'static, str>)>,
}

/// Tabela do schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDef {
    pub name: Cow<'static, str>,
    pub columns: Cow<'static, [ColumnDef]>,
}

impl TableDef {
    /// A coluna `name`, se existir.
    pub fn column(&self, name: &str) -> Option<&ColumnDef> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// Descrição do schema do banco: o conteúdo de `db/schema.rs`.
///
/// ```ignore
/// // src/lib.rs
/// #[path = "../db/schema.rs"]
/// pub mod schema;
///
/// // num teste
/// schema::SCHEMA.check::<Category>()?;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    pub tables: Cow<'static, [TableDef]>,
}

impl Schema {
    /// A tabela `name`, se existir.
    pub fn table(&self, name: &str) -> Option<&TableDef> {
        self.tables.iter().find(|t| t.name == name)
    }

    /// Confere que a tabela e todas as colunas do Record `R` existem neste schema.
    ///
    /// # Errors
    ///
    /// `RORS-DB-019` com a tabela ou as colunas ausentes (o Record ou o `db/schema.rs` estão
    /// desatualizados).
    pub fn check<R: Record>(&self) -> Result<(), DbError> {
        let Some(table) = self.table(R::TABLE) else {
            return Err(DbError::SchemaMismatch(format!(
                "a tabela `{}` do Record não existe em `db/schema.rs`; crie a migration e rode `rors db migrate`",
                R::TABLE
            )));
        };
        let missing: Vec<&str> = R::COLUMNS.iter().copied().filter(|c| table.column(c).is_none()).collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(DbError::SchemaMismatch(format!(
            "colunas do Record ausentes em `{}` no `db/schema.rs`: {}; crie a migration e rode `rors db migrate`",
            R::TABLE,
            missing.join(", ")
        )))
    }

    /// O conteúdo de `db/schema.rs`: determinístico (tabelas em ordem alfabética, colunas na
    /// ordem do banco, sem data), para não gerar diferenças à toa no controle de versão.
    ///
    /// O arquivo é compilado como Rust, e os nomes vêm do banco: tabelas, colunas e
    /// referências fora de `[a-z_][a-z0-9_]*` ficam de fora, com aviso no log, para que um nome
    /// (criado com `m.sql`, por exemplo) nunca vire código.
    pub fn to_rust(&self, dialect: Dialect) -> String {
        let mut out = format!(
            "// GERADO por `db migrate` a partir do banco ({dialect}). Não edite: rode `rors db schema`.\n\
             // Lido por `sql!` na compilação; incluído como módulo, define `SCHEMA` (ADR 0008).\n"
        );
        if self.tables.is_empty() {
            out.push_str("rors::schema! {}\n");
            return out;
        }
        out.push_str("rors::schema! {\n");
        let mut tables: Vec<&TableDef> = self
            .tables
            .iter()
            .filter(|t| {
                let ok = plain_ident(&t.name);
                if !ok {
                    warn_skipped(&t.name);
                }
                ok
            })
            .collect();
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        for (i, table) in tables.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&format!("    {} {{\n", table.name));
            for column in table.columns.iter() {
                if !plain_ident(&column.name) {
                    tracing::warn!(
                        table = %table.name,
                        column = %column.name,
                        "coluna fora de snake_case ficou fora de `db/schema.rs`; `sql!` não a reconhece"
                    );
                    continue;
                }
                let mut mods: Vec<String> = Vec::new();
                if column.primary_key {
                    mods.push("primary_key".into());
                }
                if column.nullable {
                    mods.push("null".into());
                }
                if column.unique {
                    mods.push("unique".into());
                }
                if let Some((t, c)) = &column.references
                    && plain_ident(t)
                    && plain_ident(c)
                {
                    mods.push(format!("references {t}({c})"));
                }
                let mods = if mods.is_empty() { String::new() } else { format!(" [{}]", mods.join(", ")) };
                out.push_str(&format!("        {} -> {}{mods},\n", column.name, column.ty));
            }
            out.push_str("    }\n");
        }
        out.push_str("}\n");
        out
    }
}

/// Nome de tabela ou coluna que o `schema!` sabe ler de volta (`[a-z_][a-z0-9_]*`). Nomes fora
/// disso (criados por `m.sql`) não entram no arquivo, com aviso.
fn plain_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Tipo lógico a partir do tipo declarado no SQLite (que guarda o texto da declaração).
pub(crate) fn sqlite_type(declared: &str) -> SqlType {
    let upper = declared.trim().to_ascii_uppercase();
    let (base, args) = match upper.split_once('(') {
        Some((base, rest)) => (base.trim(), rest.trim_end_matches(')').split(',').map(str::trim).collect::<Vec<_>>()),
        None => (upper.as_str(), Vec::new()),
    };
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<u32>().ok());
    match base {
        "INTEGER" | "INT" | "BIGINT" | "INT8" => SqlType::BigInt,
        "SMALLINT" | "INT2" => SqlType::SmallInt,
        "TEXT" | "CLOB" => SqlType::Text,
        "VARCHAR" | "CHARACTER VARYING" => num(0).map_or(SqlType::Text, SqlType::Varchar),
        "BOOLEAN" | "BOOL" => SqlType::Bool,
        "REAL" | "FLOAT" | "DOUBLE" | "DOUBLE PRECISION" => SqlType::Float,
        "NUMERIC" | "DECIMAL" => decimal(num(0), num(1)),
        "DATE" => SqlType::Date,
        "TIMESTAMP" | "DATETIME" | "TIMESTAMPTZ" => SqlType::Timestamp,
        "BLOB" => SqlType::Binary,
        "UUID" => SqlType::Uuid,
        "JSON" | "JSONB" => SqlType::Json,
        _ => SqlType::Other(Cow::Owned(declared.trim().to_ascii_lowercase())),
    }
}

fn decimal(precision: Option<u32>, scale: Option<u32>) -> SqlType {
    let p = precision.and_then(|p| u16::try_from(p).ok()).unwrap_or(0);
    let s = scale.and_then(|s| u16::try_from(s).ok()).unwrap_or(0);
    SqlType::Decimal(p, s)
}

/// Tipo lógico a partir de `information_schema.columns` do PostgreSQL.
#[cfg_attr(not(feature = "postgres"), allow(dead_code, reason = "só usado com a feature `postgres`"))]
pub(crate) fn postgres_type(
    data_type: &str,
    udt: &str,
    len: Option<i32>,
    prec: Option<i32>,
    scale: Option<i32>,
) -> SqlType {
    let unsigned = |v: Option<i32>| v.and_then(|v| u32::try_from(v).ok());
    match data_type {
        "smallint" => SqlType::SmallInt,
        "integer" => SqlType::Integer,
        "bigint" => SqlType::BigInt,
        "real" | "double precision" => SqlType::Float,
        "numeric" => decimal(unsigned(prec), unsigned(scale)),
        "boolean" => SqlType::Bool,
        "text" => SqlType::Text,
        "character varying" => unsigned(len).map_or(SqlType::Text, SqlType::Varchar),
        "date" => SqlType::Date,
        "timestamp with time zone" | "timestamp without time zone" => SqlType::Timestamp,
        "uuid" => SqlType::Uuid,
        "json" | "jsonb" => SqlType::Json,
        "bytea" => SqlType::Binary,
        _ => SqlType::Other(Cow::Owned(udt.to_owned())),
    }
}

/// Tabela de controle das migrations: nunca entra no schema.
const MIGRATIONS_TABLE: &str = "rors_schema_migrations";

impl Db {
    /// Lê o schema atual do banco (tabelas da aplicação, sem a tabela de controle das
    /// migrations).
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco estiver inacessível.
    pub async fn introspect(&self) -> Result<Schema, DbError> {
        let ctx = |e| DbError::driver("leitura do schema", e);
        let tables = match self.dialect() {
            Dialect::Postgres => self.introspect_postgres().await.map_err(ctx)?,
            _ => self.introspect_sqlite().await.map_err(ctx)?,
        };
        Ok(Schema { tables: Cow::Owned(tables) })
    }

    async fn rows(&self, sql: &str, params: Vec<Param>) -> Result<Vec<Row>, sqlx::Error> {
        use crate::record::Executor as _;
        self.conn().fetch_all(sql.to_owned(), params).await
    }

    async fn introspect_sqlite(&self) -> Result<Vec<TableDef>, sqlx::Error> {
        let names = self
            .rows(
                "SELECT \"name\" FROM sqlite_master WHERE \"type\" = 'table' AND \"name\" NOT LIKE 'sqlite_%' \
                 ORDER BY \"name\"",
                Vec::new(),
            )
            .await?;
        let mut tables = Vec::new();
        for row in names {
            let name: String = text(&row, "name")?;
            if name == MIGRATIONS_TABLE || !plain_ident(&name) {
                warn_skipped(&name);
                continue;
            }
            let p = || vec![Param::Text(name.clone())];
            let unique: Vec<String> = self
                .rows(
                    "SELECT ii.\"name\" AS \"name\" FROM pragma_index_list(?1) AS il \
                     JOIN pragma_index_info(il.\"name\") AS ii \
                     WHERE il.\"unique\" = 1 AND il.\"origin\" <> 'pk' \
                     AND (SELECT COUNT(*) FROM pragma_index_info(il.\"name\")) = 1",
                    p(),
                )
                .await?
                .iter()
                .map(|r| text(r, "name"))
                .collect::<Result<_, _>>()?;
            let fks = self.rows("SELECT \"from\", \"table\", \"to\" FROM pragma_foreign_key_list(?1)", p()).await?;
            let mut columns = Vec::new();
            for col in self
                .rows("SELECT \"name\", \"type\", \"notnull\", \"pk\" FROM pragma_table_info(?1) ORDER BY \"cid\"", p())
                .await?
            {
                let column: String = text(&col, "name")?;
                let primary_key = int(&col, "pk")? > 0;
                let references = fks.iter().find(|fk| text(fk, "from").is_ok_and(|f| f == column)).and_then(|fk| {
                    let table = text(fk, "table").ok()?;
                    // `REFERENCES t` sem coluna aponta para a chave primária (`id` na DSL).
                    let to = opt_text(fk, "to").ok().flatten().unwrap_or_else(|| "id".to_owned());
                    Some((Cow::Owned(table), Cow::Owned(to)))
                });
                columns.push(ColumnDef {
                    ty: sqlite_type(&text(&col, "type")?),
                    nullable: !primary_key && int(&col, "notnull")? == 0,
                    unique: unique.contains(&column),
                    primary_key,
                    references,
                    name: Cow::Owned(column),
                });
            }
            tables.push(TableDef { name: Cow::Owned(name), columns: Cow::Owned(columns) });
        }
        Ok(tables)
    }

    #[cfg(not(feature = "postgres"))]
    async fn introspect_postgres(&self) -> Result<Vec<TableDef>, sqlx::Error> {
        Ok(Vec::new())
    }

    #[cfg(feature = "postgres")]
    async fn introspect_postgres(&self) -> Result<Vec<TableDef>, sqlx::Error> {
        let names = self
            .rows(
                "SELECT table_name::text AS \"name\" FROM information_schema.tables \
                 WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' ORDER BY table_name",
                Vec::new(),
            )
            .await?;
        let mut tables = Vec::new();
        for row in names {
            let name: String = text(&row, "name")?;
            if name == MIGRATIONS_TABLE || !plain_ident(&name) {
                warn_skipped(&name);
                continue;
            }
            let p = || vec![Param::Text(name.clone())];
            let constraints = self
                .rows(
                    "SELECT c.contype::text AS \"kind\", a.attname::text AS \"col\", \
                            rt.relname::text AS \"ref_table\", ra.attname::text AS \"ref_col\" \
                       FROM pg_constraint c \
                       JOIN pg_class t ON t.oid = c.conrelid \
                       JOIN pg_namespace n ON n.oid = t.relnamespace \
                       JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = c.conkey[1] \
                       LEFT JOIN pg_class rt ON rt.oid = c.confrelid \
                       LEFT JOIN pg_attribute ra ON ra.attrelid = c.confrelid AND ra.attnum = c.confkey[1] \
                      WHERE n.nspname = current_schema() AND t.relname = $1 \
                        AND array_length(c.conkey, 1) = 1 AND c.contype IN ('p', 'f')",
                    p(),
                )
                .await?;
            let unique: Vec<String> = self
                .rows(
                    "SELECT a.attname::text AS \"col\" FROM pg_index i \
                       JOIN pg_class t ON t.oid = i.indrelid \
                       JOIN pg_namespace n ON n.oid = t.relnamespace \
                       JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = i.indkey[0] \
                      WHERE i.indisunique AND NOT i.indisprimary AND i.indnatts = 1 \
                        AND n.nspname = current_schema() AND t.relname = $1",
                    p(),
                )
                .await?
                .iter()
                .map(|r| text(r, "col"))
                .collect::<Result<_, _>>()?;
            let mut columns = Vec::new();
            for col in self
                .rows(
                    "SELECT column_name::text AS \"name\", data_type::text AS \"data_type\", udt_name::text AS \"udt\", \
                            character_maximum_length::int4 AS \"len\", numeric_precision::int4 AS \"prec\", \
                            numeric_scale::int4 AS \"scale\", (is_nullable = 'YES') AS \"nullable\" \
                       FROM information_schema.columns \
                      WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position",
                    p(),
                )
                .await?
            {
                use crate::record::FieldType as _;
                let column: String = text(&col, "name")?;
                let of_kind = |kind: &str| {
                    constraints.iter().find(|c| {
                        text(c, "kind").is_ok_and(|k| k == kind) && text(c, "col").is_ok_and(|n| n == column)
                    })
                };
                let references = of_kind("f").and_then(|fk| {
                    Some((Cow::Owned(opt_text(fk, "ref_table").ok()??), Cow::Owned(opt_text(fk, "ref_col").ok()??)))
                });
                let int4 = |c: &str| Option::<i32>::decode(&col, c);
                columns.push(ColumnDef {
                    ty: postgres_type(
                        &text(&col, "data_type")?,
                        &text(&col, "udt")?,
                        int4("len")?,
                        int4("prec")?,
                        int4("scale")?,
                    ),
                    primary_key: of_kind("p").is_some(),
                    nullable: bool::decode(&col, "nullable")?,
                    unique: unique.contains(&column),
                    references,
                    name: Cow::Owned(column),
                });
            }
            tables.push(TableDef { name: Cow::Owned(name), columns: Cow::Owned(columns) });
        }
        Ok(tables)
    }
}

fn warn_skipped(name: &str) {
    if name != MIGRATIONS_TABLE {
        tracing::warn!(table = name, "tabela fora de snake_case ficou fora de `db/schema.rs`");
    }
}

fn text(row: &Row, column: &str) -> Result<String, sqlx::Error> {
    <String as crate::record::FieldType>::decode(row, column)
}

fn opt_text(row: &Row, column: &str) -> Result<Option<String>, sqlx::Error> {
    <Option<String> as crate::record::FieldType>::decode(row, column)
}

fn int(row: &Row, column: &str) -> Result<i64, sqlx::Error> {
    <i64 as crate::record::FieldType>::decode(row, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_declared_types_map_to_logical_types() {
        assert_eq!(sqlite_type("INTEGER"), SqlType::BigInt);
        assert_eq!(sqlite_type("text"), SqlType::Text);
        assert_eq!(sqlite_type("VARCHAR(120)"), SqlType::Varchar(120));
        assert_eq!(sqlite_type("NUMERIC(12, 2)"), SqlType::Decimal(12, 2));
        assert_eq!(sqlite_type("TIMESTAMP"), SqlType::Timestamp);
        assert_eq!(sqlite_type("BLOB"), SqlType::Binary);
        assert_eq!(sqlite_type("geometry"), SqlType::Other("geometry".into()));
    }

    #[test]
    fn postgres_types_map_to_logical_types() {
        assert_eq!(postgres_type("character varying", "varchar", Some(255), None, None), SqlType::Varchar(255));
        assert_eq!(postgres_type("numeric", "numeric", None, Some(12), Some(2)), SqlType::Decimal(12, 2));
        assert_eq!(postgres_type("timestamp with time zone", "timestamptz", None, None, None), SqlType::Timestamp);
        assert_eq!(postgres_type("USER-DEFINED", "tsvector", None, None, None), SqlType::Other("tsvector".into()));
    }

    #[test]
    fn rendering_is_sorted_and_stable() {
        let col = |name: &'static str, ty: SqlType| ColumnDef {
            name: name.into(),
            ty,
            primary_key: name == "id",
            nullable: false,
            unique: false,
            references: None,
        };
        let schema = Schema {
            tables: Cow::Owned(vec![
                TableDef {
                    name: "posts".into(),
                    columns: Cow::Owned(vec![
                        col("id", SqlType::BigInt),
                        ColumnDef {
                            nullable: true,
                            references: Some(("authors".into(), "id".into())),
                            ..col("author_id", SqlType::BigInt)
                        },
                    ]),
                },
                TableDef {
                    name: "authors".into(),
                    columns: Cow::Owned(vec![ColumnDef { unique: true, ..col("name", SqlType::Varchar(255)) }]),
                },
            ]),
        };
        let out = schema.to_rust(Dialect::Sqlite);
        assert!(out.starts_with("// GERADO por `db migrate` a partir do banco (sqlite)."), "{out}");
        let body = out.split_once("rors::schema! {").map(|(_, b)| b).unwrap_or_default();
        assert_eq!(
            body,
            "\n    authors {\n        name -> Varchar(255) [unique],\n    }\n\n    posts {\n        id -> BigInt \
             [primary_key],\n        author_id -> BigInt [null, references authors(id)],\n    }\n}\n"
        );
        assert!(Schema { tables: Cow::Borrowed(&[]) }.to_rust(Dialect::Postgres).ends_with("rors::schema! {}\n"));
    }

    #[test]
    fn names_from_the_database_never_become_code() {
        let hostile = "x -> Text } } pub fn injected() {} m! { t { y";
        let column = |name: &str| ColumnDef {
            name: Cow::Owned(name.to_owned()),
            ty: SqlType::Text,
            primary_key: false,
            nullable: false,
            unique: false,
            references: Some(("ok".into(), "id } }".into())),
        };
        let schema = Schema {
            tables: Cow::Owned(vec![
                TableDef {
                    name: "t".into(),
                    columns: Cow::Owned(vec![column(hostile), column("Nome Com Espaço"), column("type")]),
                },
                TableDef { name: "bad } }".into(), columns: Cow::Owned(vec![]) },
            ]),
        };
        let out = schema.to_rust(Dialect::Sqlite);
        assert!(
            !out.contains("injected") && !out.contains("bad") && !out.contains("Espaço") && !out.contains("references"),
            "{out}"
        );
        assert!(out.contains("        type -> Text,\n"), "palavras-chave do Rust são nomes válidos: {out}");
    }
}
