//! Macros procedurais do Rust on Rails.
//!
//! O código gerado referencia apenas `::rors::__private`, nunca crates internos diretamente,
//! para que o usuário dependa só da crate fachada `rors`.

mod contract;
mod job;
mod record;
mod schema;
mod sql;

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{DeriveInput, Ident, ItemFn, LitStr, Token, parse_macro_input};

const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

struct ActionArgs {
    method: Ident,
    path: LitStr,
    name: Option<LitStr>,
}

impl Parse for ActionArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let method: Ident = input.parse().map_err(|e| {
            syn::Error::new(
                e.span(),
                "uso: #[action(GET \"/caminho\")] ou #[action(POST \"/caminho\", name = \"recurso.acao\")]",
            )
        })?;
        if !METHODS.contains(&method.to_string().as_str()) {
            return Err(syn::Error::new(
                method.span(),
                format!("método HTTP desconhecido `{method}`; use um de: {}", METHODS.join(", ")),
            ));
        }
        let path: LitStr = input
            .parse()
            .map_err(|e| syn::Error::new(e.span(), "esperado o path da rota entre aspas, ex.: \"/products/{id}\""))?;
        let value = path.value();
        if !value.starts_with('/') {
            return Err(syn::Error::new(path.span(), "o path deve começar com `/`"));
        }
        if value.split('/').any(|s| s.starts_with(':') || s.starts_with('*')) {
            return Err(syn::Error::new(
                path.span(),
                "sintaxe de parâmetro antiga; use `{param}` ou `{*resto}` (ex.: \"/products/{id}\")",
            ));
        }

        let mut name = None;
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let key: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            match key.to_string().as_str() {
                "name" => {
                    let lit: LitStr = input.parse()?;
                    if lit.value().trim().is_empty() {
                        return Err(syn::Error::new(lit.span(), "o nome da rota não pode ser vazio"));
                    }
                    name = Some(lit);
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!("argumento desconhecido `{other}`; aceitos nesta versão: name"),
                    ));
                }
            }
        }
        Ok(Self { method, path, name })
    }
}

/// Declara uma action: uma função assíncrona que atende a uma rota HTTP.
///
/// ```ignore
/// use rors::prelude::*;
///
/// #[action(GET "/products/{id}", name = "products.show")]
/// pub async fn show_product(ctx: Ctx, Path(id): Path<u64>) -> Result<Json<Product>> {
///     // …
/// }
/// ```
///
/// A rota é registrada automaticamente em tempo de link: não é preciso listá-la em lugar
/// nenhum. Sem `name`, o nome da rota é o nome da função.
#[proc_macro_attribute]
pub fn action(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(args as ActionArgs);
    let func = parse_macro_input!(item as ItemFn);
    expand_action(args, func).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_action(args: ActionArgs, func: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let sig = &func.sig;
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(sig.fn_token, "uma action deve ser `async fn`"));
    }
    if !sig.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&sig.generics, "actions não podem ter parâmetros genéricos"));
    }
    if sig.receiver().is_some() {
        return Err(syn::Error::new_spanned(sig, "actions são funções livres, sem `self`"));
    }

    let fn_name = &sig.ident;
    let route_name = args.name.unwrap_or_else(|| LitStr::new(&fn_name.to_string(), fn_name.span()));
    let path = &args.path;
    let method_upper = args.method.to_string();
    let method_variant =
        Ident::new(&(method_upper[..1].to_string() + &method_upper[1..].to_ascii_lowercase()), args.method.span());
    let routing_fn = Ident::new(&method_upper.to_ascii_lowercase(), args.method.span());
    let static_name = format_ident!("__RORS_ACTION_{}", fn_name.to_string().to_ascii_uppercase());
    let route_fn = Ident::new("__rors_route", Span::mixed_site());

    Ok(quote! {
        #func

        #[::rors::__private::linkme::distributed_slice(::rors::__private::ACTIONS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        static #static_name: ::rors::__private::ActionDef = ::rors::__private::ActionDef {
            name: #route_name,
            method: ::rors::__private::HttpMethod::#method_variant,
            path: #path,
            handler: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#fn_name)),
            file: ::core::file!(),
            line: ::core::line!(),
            route: {
                fn #route_fn() -> ::rors::__private::ActionRoute {
                    ::rors::__private::axum::routing::#routing_fn(#fn_name)
                }
                #route_fn
            },
        };
    })
}

/// Registra uma migration de schema, descoberta em tempo de link (sem lista para editar).
///
/// O argumento é o identificador `AAAAMMDDhhmmss_nome_em_snake_case`, validado na
/// compilação; a versão define a ordem de execução. A função recebe `&mut Migration`.
///
/// ```ignore
/// use rors::record::Migration;
///
/// #[rors::migration("20261205120000_create_products")]
/// fn create_products(m: &mut Migration) {
///     m.create_table("products", |t| {
///         t.string("name");
///         t.timestamps();
///     });
/// }
/// ```
#[proc_macro_attribute]
pub fn migration(args: TokenStream, item: TokenStream) -> TokenStream {
    let id = parse_macro_input!(args as LitStr);
    let func = parse_macro_input!(item as ItemFn);
    expand_migration(&id, func).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_migration(id: &LitStr, func: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let (version, name) = parse_migration_id(&id.value()).map_err(|reason| {
        syn::Error::new(
            id.span(),
            format!(
                "[RORS-DB-005] identificador de migration inválido: {reason}. Use \"AAAAMMDDhhmmss_nome_em_snake_case\""
            ),
        )
    })?;
    let sig = &func.sig;
    if sig.asyncness.is_some() {
        return Err(syn::Error::new_spanned(
            sig.asyncness,
            "uma migration é `fn`, não `async fn`: ela só descreve as mudanças",
        ));
    }
    if !sig.generics.params.is_empty() || sig.receiver().is_some() || sig.inputs.len() != 1 {
        return Err(syn::Error::new_spanned(sig, "assinatura esperada: `fn nome(m: &mut Migration)`"));
    }

    let fn_name = &sig.ident;
    let static_name = format_ident!("__RORS_MIGRATION_{}", version.to_string());
    let version = proc_macro2::Literal::i64_unsuffixed(version);
    Ok(quote! {
        #func

        #[::rors::__private::linkme::distributed_slice(::rors::__private::MIGRATIONS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir da versão")]
        static #static_name: ::rors::__private::MigrationDef = ::rors::__private::MigrationDef {
            version: #version,
            name: #name,
            file: ::core::file!(),
            define: #fn_name,
        };
    })
}

/// Liga um struct a uma tabela e gera `find`, `find_by`, `all`, `page`, `count`, `create`,
/// `update`, `delete` e `query`, além do apelido `<Struct>Id` para a chave primária (ADRs 0004
/// e 0005).
///
/// Exige `#[record(table = "...")]` e o campo `id`. Com `#[record(timestamps)]`, os campos
/// `created_at` e `updated_at` são preenchidos pelo framework.
///
/// Gera também, ao lado do struct, um módulo com o nome da tabela e uma coluna tipada por campo
/// (`products::name`), usada no query builder; `#[record(columns = "outro_nome")]` muda o nome
/// do módulo (dois Records da mesma tabela no mesmo módulo). Dentro dele, os tipos dos campos
/// são resolvidos com `use super::*`: escreva-os importados ou com caminho absoluto.
///
/// Associações (ADR 0006) são declaradas no mesmo atributo:
///
/// - `belongs_to(Category)`: chave `category_id` neste Record, do tipo `Id<Category>` ou
///   `Option<Id<Category>>`; gera `p.category(&db).await?`, que devolve `Category` ou
///   `Option<Category>`;
/// - `has_many(Review)`: chave `product_id` em `Review`; gera `p.reviews()`, um
///   `QueryOf<Review>`;
/// - `has_one(Inventory)`: chave `product_id` em `Inventory`; gera
///   `p.inventory(&db).await?`, que devolve `Option<Inventory>`.
///
/// `name = "..."` e `fk = "..."` mudam o nome (padrão: o tipo em snake_case, no plural em
/// `has_many`) e a chave estrangeira. Cada associação gera também um descritor no módulo de
/// colunas (`products::category`), usado em `query().with(..)` e nos filtros `has(..)` e
/// `exists()`. O alvo é o nome do Record ou um caminho `crate::...`, nunca `self::`/`super::`.
///
/// Os métodos são inerentes ao struct, então seus nomes ficam reservados: não defina no
/// mesmo struct `find`, `find_by`, `all`, `page`, `count`, `create`, `update`, `delete`,
/// `query`, os nomes previstos para os próximos marcos (`reload`, `exists`, `preload`) nem os
/// nomes das associações, e não declare outro item chamado `<Struct>Id` ou com o nome do
/// módulo de colunas no mesmo módulo. Uma associação não pode se chamar como um campo, como
/// outra associação, como esses métodos ou como os de `With` (`record`, `loaded`,
/// `into_parts`).
///
/// ```ignore
/// #[derive(Record, Debug, Clone, Serialize)]
/// #[record(table = "products", timestamps, belongs_to(Category), has_many(Review))]
/// pub struct Product {
///     pub id: ProductId,
///     pub name: String,
///     pub category_id: CategoryId,
///     pub created_at: Timestamp,
///     pub updated_at: Timestamp,
/// }
/// ```
#[proc_macro_derive(Record, attributes(record))]
pub fn derive_record(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_record(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Dados aceitos para criar ou alterar um Record, com validações (ADR 0004).
///
/// `#[changeset(for = Record)]` liga ao Record; cada campo precisa existir nele com o mesmo
/// tipo, salvo os marcados com `#[changeset(skip)]`. Com `#[changeset(for = Record, prepare)]`,
/// o método inerente `fn prepare(&mut self)` roda antes das validações (sem o `prepare` no
/// atributo, o método não é chamado). Validações: `not_blank`, `email`, `length(min, max)`,
/// `range(min, max)` e `custom = função`, onde a função recebe `&T` e devolve
/// `Result<(), String>`. Em campos `Option<T>`, elas valem só para `Some`; o `Option` é
/// reconhecido pela escrita do tipo, então um apelido (`type Talvez = Option<String>`) não
/// é tratado como opcional.
///
/// Uma coluna derivada (preenchida no `prepare`, com `#[serde(skip)]`) pode ter seus erros,
/// de validação e de unicidade, mostrados em outro campo: `#[changeset(errors_on = "name")]`.
///
/// ```ignore
/// #[derive(Changeset, Deserialize)]
/// #[changeset(for = Product)]
/// #[serde(deny_unknown_fields)]
/// pub struct ProductForm {
///     #[validate(not_blank, length(max = 120))]
///     pub name: String,
/// }
/// ```
#[proc_macro_derive(Changeset, attributes(changeset, validate))]
pub fn derive_changeset(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_changeset(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Struct de resultado de `sql!`: cada campo é lido da coluna de mesmo nome (ADR 0008).
///
/// Os tipos de campo são os mesmos dos Records (`String`, inteiros, `f64`, `bool`,
/// `Timestamp`, `Date`, `Id<T>` e `Option<T>`). Uma coluna ausente ou de outro tipo falha na
/// leitura com `RORS-DB-003`, com o struct e a coluna no contexto.
///
/// ```ignore
/// #[derive(Row, Debug, Serialize)]
/// pub struct CategoryCount { pub name: String, pub children: i64 }
///
/// let rows: Vec<CategoryCount> = sql!("SELECT c.name, COUNT(s.id) AS children FROM categories c
///     LEFT JOIN categories s ON s.parent_id = c.id GROUP BY c.name").fetch_all(&ctx.db()).await?;
/// ```
#[proc_macro_derive(Row)]
pub fn derive_row(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_row(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Tipo com declaração TypeScript em `contracts.ts` (ADR 0016), como o serde o escreve em JSON.
///
/// Respeita `#[serde(rename, rename_all, skip, skip_serializing, skip_serializing_if)]`;
/// `#[contract(rename = "Nome")]` muda o nome em TypeScript. Structs, newtypes, tuplas e enums
/// sem dados (união de textos) são aceitos; genéricos, `flatten` e enums com dados ainda não
/// (`RORS-CONTRACT-005`). Os `///` viram JSDoc.
///
/// ```ignore
/// #[derive(Serialize, Contract)]
/// pub struct ProductCard {
///     pub id: Id<Product>,
///     pub name: String,
///     pub price_cents: i64,
/// }
/// ```
#[proc_macro_derive(Contract, attributes(contract))]
pub fn derive_contract(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    contract::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Job em segundo plano (ADR 0022): implementa `rors::jobs::Job` e registra o tipo para o
/// worker, que o encontra pelo nome gravado na tabela `rors_jobs`.
///
/// Opções em `#[job(..)]`: `queue = "fila"` (padrão `default`), `max_attempts = N` (padrão
/// `5`, de 1 a 100) e `name = "Nome"` (padrão: o nome do tipo; mude-o só sem jobs pendentes).
/// O tipo precisa de `Serialize`, `Deserialize` e de uma implementação de `Perform`.
///
/// ```ignore
/// #[derive(Job, Serialize, Deserialize)]
/// #[job(queue = "mailers", max_attempts = 3)]
/// pub struct SendWelcome {
///     pub user_id: i64,
/// }
///
/// impl Perform for SendWelcome {
///     async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
///         Ok(())
///     }
/// }
/// ```
#[proc_macro_derive(Job, attributes(job))]
pub fn derive_job(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    job::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Schema do banco, como gerado em `db/schema.rs` por `db migrate` (ADR 0008).
///
/// Expande para `pub const SCHEMA: rors::record::Schema`. Não escreva à mão: o arquivo é
/// regenerado a partir do banco por `rors db migrate`, `rors db rollback` e `rors db schema`.
///
/// ```ignore
/// rors::schema! {
///     categories {
///         id -> BigInt [primary_key],
///         name -> Text [unique],
///         parent_id -> BigInt [null, references categories(id)],
///     }
/// }
/// ```
#[proc_macro]
pub fn schema(input: TokenStream) -> TokenStream {
    schema::expand_schema(input.into()).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// SQL livre verificado na compilação contra `db/schema.rs` (nível 3, ADR 0008).
///
/// - `{expressão}` vira parâmetro (`$n` no PostgreSQL, `?` no SQLite), nunca texto. O valor
///   precisa ser de um tipo de campo, `&str` ou `&[u8]`; comparado ou gravado numa coluna, o
///   tipo é conferido contra ela (`RORS-SQL-007`). `{{` e `}}` são chaves literais; dentro
///   de uma string SQL, `{nome}` é erro (`RORS-SQL-006`), porque ali não seria parâmetro.
/// - Aceita uma única instrução `SELECT`/`WITH`, `INSERT`, `UPDATE` ou `DELETE` (`RORS-SQL-003`).
/// - Tabelas (`RORS-SQL-004`) e colunas (`RORS-SQL-005`) precisam existir no schema.
/// - `sql!(unchecked: "…")` pula a validação contra o schema, mantendo os parâmetros e a
///   regra de uma única instrução DML.
///
/// Devolve `rors::record::Sql`; execute com `fetch_all`, `fetch_one`, `fetch_optional`,
/// `fetch_scalar` ou `execute`, passando `&db` ou `&mut tx`.
///
/// ```ignore
/// let total: i64 = sql!("SELECT COUNT(*) FROM categories WHERE parent_id = {id}")
///     .fetch_scalar(&ctx.db())
///     .await?;
/// ```
#[proc_macro]
pub fn sql(input: TokenStream) -> TokenStream {
    sql::expand_sql(input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Mesmas regras de `rors_record::migration::parse_id`, aplicadas na compilação.
fn parse_migration_id(id: &str) -> Result<(i64, String), &'static str> {
    let (version, name) = id.split_once('_').ok_or("falta o `_` entre a versão e o nome")?;
    if version.len() != 14 || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err("a versão precisa ter 14 dígitos (AAAAMMDDhhmmss)");
    }
    let part = |from: usize, to: usize| version.get(from..to).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let (month, day, hour, minute, second) = (part(4, 6), part(6, 8), part(8, 10), part(10, 12), part(12, 14));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return Err("a versão não é uma data e hora válidas");
    }
    let mut chars = name.chars();
    let valid_name = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid_name {
        return Err("o nome precisa estar em snake_case minúsculo e começar com letra");
    }
    let version = version.parse::<i64>().map_err(|_| "versão fora do intervalo")?;
    Ok((version, name.to_owned()))
}

#[cfg(test)]
mod migration_id_tests {
    use super::parse_migration_id;

    #[test]
    fn same_rules_as_the_runtime_parser() {
        assert_eq!(
            parse_migration_id("20261205120000_create_products"),
            Ok((20261205120000, "create_products".into()))
        );
        for bad in ["x", "2026120512000_x", "20261305120000_x", "20261205120060_x", "20261205120000_X"] {
            assert!(parse_migration_id(bad).is_err(), "{bad}");
        }
    }
}
