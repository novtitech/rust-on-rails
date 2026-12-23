//! `rors::schema! { … }` (conteúdo de `db/schema.rs`) e a leitura do mesmo arquivo por `sql!`
//! (ADR 0008).

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::ext::IdentExt as _;
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitInt, LitStr, Token, braced, bracketed, parenthesized};

/// Tipo lógico de uma coluna, como escrito em `db/schema.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ColType {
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
    Other(String),
}

impl ColType {
    /// Marcador de `::rors::__private::record::sql::types` que confere parâmetros, ou `None` se
    /// o RoRs ainda não tem tipo de campo para a coluna (o parâmetro passa sem conferência).
    pub(crate) fn marker(&self) -> Option<&'static str> {
        Some(match self {
            ColType::SmallInt => "SmallInt",
            ColType::Integer => "Integer",
            ColType::BigInt => "BigInt",
            ColType::Float => "Float",
            ColType::Bool => "Bool",
            ColType::Text | ColType::Varchar(_) => "Text",
            ColType::Json => "Json",
            ColType::Date => "Date",
            ColType::Timestamp => "Timestamp",
            ColType::Binary => "Binary",
            ColType::Uuid => "Uuid",
            ColType::Decimal(..) | ColType::Other(_) => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Col {
    pub(crate) name: String,
    pub(crate) ty: ColType,
    pub(crate) primary_key: bool,
    pub(crate) nullable: bool,
    pub(crate) unique: bool,
    pub(crate) references: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub(crate) name: String,
    pub(crate) columns: Vec<Col>,
}

impl Table {
    pub(crate) fn column(&self, name: &str) -> Option<&Col> {
        self.columns.iter().find(|c| c.name == name)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaDef {
    pub(crate) tables: Vec<Table>,
}

impl SchemaDef {
    pub(crate) fn table(&self, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name == name)
    }
}

fn parse_type(input: ParseStream<'_>) -> syn::Result<ColType> {
    let name: Ident = input.parse()?;
    let args = |input: ParseStream<'_>| -> syn::Result<Vec<LitInt>> {
        let content;
        parenthesized!(content in input);
        Ok(content.parse_terminated(LitInt::parse, Token![,])?.into_iter().collect())
    };
    Ok(match name.to_string().as_str() {
        "SmallInt" => ColType::SmallInt,
        "Integer" => ColType::Integer,
        "BigInt" => ColType::BigInt,
        "Float" => ColType::Float,
        "Bool" => ColType::Bool,
        "Text" => ColType::Text,
        "Date" => ColType::Date,
        "Timestamp" => ColType::Timestamp,
        "Uuid" => ColType::Uuid,
        "Json" => ColType::Json,
        "Binary" => ColType::Binary,
        "Varchar" => {
            let a = args(input)?;
            match a.as_slice() {
                [n] => ColType::Varchar(n.base10_parse()?),
                _ => return Err(syn::Error::new(name.span(), "use `Varchar(n)`")),
            }
        }
        "Decimal" => {
            let a = args(input)?;
            match a.as_slice() {
                [p, s] => ColType::Decimal(p.base10_parse()?, s.base10_parse()?),
                _ => return Err(syn::Error::new(name.span(), "use `Decimal(precisão, escala)`")),
            }
        }
        "Other" => {
            let content;
            parenthesized!(content in input);
            ColType::Other(content.parse::<LitStr>()?.value())
        }
        other => {
            return Err(syn::Error::new(
                name.span(),
                format!(
                    "tipo desconhecido `{other}`; use SmallInt, Integer, BigInt, Float, Decimal(p, s), Bool, Text, \
                     Varchar(n), Date, Timestamp, Uuid, Json, Binary ou Other(\"tipo\")"
                ),
            ));
        }
    })
}

fn parse_column(input: ParseStream<'_>) -> syn::Result<Col> {
    let name = Ident::parse_any(input)?;
    input.parse::<Token![->]>()?;
    let ty = parse_type(input)?;
    let mut col =
        Col { name: name.to_string(), ty, primary_key: false, nullable: false, unique: false, references: None };
    if input.peek(syn::token::Bracket) {
        let content;
        bracketed!(content in input);
        while !content.is_empty() {
            let m: Ident = content.call(syn::ext::IdentExt::parse_any)?;
            match m.to_string().as_str() {
                "primary_key" => col.primary_key = true,
                "null" => col.nullable = true,
                "unique" => col.unique = true,
                "references" => {
                    let table = Ident::parse_any(&content)?;
                    let inner;
                    parenthesized!(inner in content);
                    let column = Ident::parse_any(&inner)?;
                    col.references = Some((table.to_string(), column.to_string()));
                }
                other => {
                    return Err(syn::Error::new(
                        m.span(),
                        format!("modificador desconhecido `{other}`; use primary_key, null, unique ou references t(c)"),
                    ));
                }
            }
            if !content.is_empty() {
                content.parse::<Token![,]>()?;
            }
        }
    }
    Ok(col)
}

impl Parse for SchemaDef {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut tables: Vec<Table> = Vec::new();
        while !input.is_empty() {
            let name = Ident::parse_any(input)?;
            if tables.iter().any(|t| name == t.name) {
                return Err(syn::Error::new(name.span(), format!("tabela `{name}` repetida")));
            }
            let content;
            braced!(content in input);
            let columns = content.parse_terminated(parse_column, Token![,])?.into_iter().collect();
            tables.push(Table { name: name.to_string(), columns });
        }
        Ok(SchemaDef { tables })
    }
}

/// Expande `schema! { … }` para `pub const SCHEMA: ::rors::record::Schema`.
pub(crate) fn expand_schema(input: TokenStream) -> syn::Result<TokenStream> {
    let schema: SchemaDef = syn::parse2(input)?;
    let cow = quote! { ::std::borrow::Cow::Borrowed };
    let tables = schema.tables.iter().map(|t| {
        let name = &t.name;
        let columns = t.columns.iter().map(|c| {
            let (col, pk, null, unique) = (&c.name, c.primary_key, c.nullable, c.unique);
            let ty = match &c.ty {
                ColType::Decimal(p, s) => quote! { Decimal(#p, #s) },
                ColType::Varchar(n) => quote! { Varchar(#n) },
                ColType::Other(o) => quote! { Other(#cow(#o)) },
                simple => {
                    let ident = Ident::new(&format!("{simple:?}"), Span::call_site());
                    quote! { #ident }
                }
            };
            let references = match &c.references {
                Some((t, c)) => quote! { ::core::option::Option::Some((#cow(#t), #cow(#c))) },
                None => quote! { ::core::option::Option::None },
            };
            quote! {
                ::rors::record::ColumnDef {
                    name: #cow(#col),
                    ty: ::rors::record::SqlType::#ty,
                    primary_key: #pk,
                    nullable: #null,
                    unique: #unique,
                    references: #references,
                }
            }
        });
        quote! { ::rors::record::TableDef { name: #cow(#name), columns: #cow(&[#(#columns),*]) } }
    });
    Ok(quote! {
        /// Schema do banco lido de `db/schema.rs` (gerado por `db migrate`).
        pub const SCHEMA: ::rors::record::Schema = ::rors::record::Schema { tables: #cow(&[#(#tables),*]) };
    })
}

/// Lê `db/schema.rs` do crate que está sendo compilado.
///
/// # Errors
///
/// Mensagem `RORS-SQL-001` com o motivo (arquivo ausente, ilegível ou sem `schema!`).
pub(crate) fn load(manifest_dir: &str) -> Result<SchemaDef, String> {
    let path = std::path::Path::new(manifest_dir).join("db").join("schema.rs");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "[RORS-SQL-001] não foi possível ler `db/schema.rs` ({e}); rode `rors db migrate` (ou `rors db schema`) \
             para gerá-lo, ou use `sql!(unchecked: \"…\")`"
        )
    })?;
    parse_file(&text)
}

pub(crate) fn parse_file(text: &str) -> Result<SchemaDef, String> {
    let invalid = |e: &dyn std::fmt::Display| {
        format!("[RORS-SQL-001] `db/schema.rs` inválido ({e}); regenere com `rors db schema`")
    };
    let file = syn::parse_file(text).map_err(|e| invalid(&e))?;
    // O arquivo é gerado e compilado como módulo: só pode conter o `schema!`. Qualquer outro
    // item (por exemplo, vindo de um nome de coluna malicioso no banco) é recusado.
    let [syn::Item::Macro(m)] = file.items.as_slice() else {
        return Err(invalid(&"o arquivo deve conter só `rors::schema! { … }`"));
    };
    if !m.mac.path.segments.last().is_some_and(|s| s.ident == "schema") {
        return Err(invalid(&"falta `rors::schema! { … }`"));
    }
    let mac = &m.mac;
    syn::parse2(mac.tokens.clone()).map_err(|e| invalid(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
// GERADO
rors::schema! {
    categories {
        id -> BigInt [primary_key],
        name -> Varchar(255) [unique],
        price -> Decimal(12, 2),
        parent_id -> BigInt [null, references categories(id)],
        doc -> Other("tsvector"),
    }
}
"#;

    #[test]
    fn parses_the_generated_file() {
        let schema = parse_file(FILE).unwrap();
        let t = schema.table("categories").unwrap();
        assert_eq!(t.columns.len(), 5);
        let parent = t.column("parent_id").unwrap();
        assert!(parent.nullable && !parent.primary_key);
        assert_eq!(parent.references, Some(("categories".into(), "id".into())));
        assert_eq!(t.column("name").unwrap().ty, ColType::Varchar(255));
        assert_eq!(t.column("price").unwrap().ty, ColType::Decimal(12, 2));
        assert_eq!(t.column("doc").unwrap().ty, ColType::Other("tsvector".into()));
        // `Uuid` confere o parâmetro do `sql!` (ADR 0417); `Decimal` e `Other` ainda não têm tipo de campo.
        assert_eq!(ColType::Uuid.marker(), Some("Uuid"));
        assert_eq!(ColType::Decimal(12, 2).marker(), None);
        assert!(parse_file("rors::schema! {}").unwrap().tables.is_empty());
        // palavras-chave do Rust são nomes comuns de coluna e de tabela
        let kw = parse_file("rors::schema! { type { type -> Text, ref -> BigInt [references match(in)] } }").unwrap();
        let t = kw.table("type").unwrap();
        assert_eq!(t.column("ref").unwrap().references, Some(("match".into(), "in".into())));
    }

    #[test]
    fn invalid_files_are_reported_with_the_code() {
        for bad in [
            "fn x() {}",
            "rors::schema! { t { a -> Nope } }",
            "rors::schema! { t {} t {} }",
            "não é rust",
            "rors::schema! { t { a -> Text } } pub fn injected() {}",
        ] {
            let err = parse_file(bad).unwrap_err();
            assert!(err.starts_with("[RORS-SQL-001]"), "{bad}: {err}");
        }
    }

    #[test]
    fn expansion_builds_a_const_schema() {
        let out = expand_schema(quote! { t { id -> BigInt [primary_key], n -> Other("x") } }).unwrap().to_string();
        assert!(out.contains("pub const SCHEMA : :: rors :: record :: Schema"), "{out}");
        assert!(out.contains("SqlType :: BigInt"), "{out}");
        assert!(out.contains("Other (:: std :: borrow :: Cow :: Borrowed (\"x\"))"), "{out}");
    }
}
