//! `#[derive(Record)]` e `#[derive(Changeset)]` (ADR 0004).
//!
//! O código gerado usa `::rors::record` (API pública) e `::rors::__private::record` (detalhes
//! de implementação). Não há `#[cfg]` no que é gerado: o dialeto é resolvido no `rors-record`.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::{Data, DeriveInput, Expr, Fields, Ident, LitStr, Path, Type};

/// Atributos de `#[record(...)]` previstos para marcos seguintes: erro claro em vez de
/// serem ignorados (a macro não mente sobre o que faz).
const PLANNED: &[(&str, &str)] = &[("database", "múltiplos bancos ainda não estão disponíveis")];

/// Nome SQL válido: `[a-z_][a-z0-9_]*`, até 63 caracteres (as mesmas regras das migrations).
fn check_sql_name(name: &str, span: Span, what: &str) -> syn::Result<()> {
    let mut chars = name.chars();
    let valid = name.len() <= 63
        && chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(syn::Error::new(
            span,
            format!("{what} `{name}` inválido: use snake_case minúsculo (`[a-z_][a-z0-9_]*`, até 63 caracteres)"),
        ))
    }
}

struct NamedField<'a> {
    ident: &'a Ident,
    column: String,
    ty: &'a Type,
    attrs: &'a [syn::Attribute],
}

fn named_fields<'a>(input: &'a DeriveInput, derive: &str) -> syn::Result<Vec<NamedField<'a>>> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            format!("`#[derive({derive})]` não aceita parâmetros genéricos"),
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(&input.ident, format!("`#[derive({derive})]` só se aplica a structs")));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(&input.ident, format!("`#[derive({derive})]` exige campos nomeados")));
    };
    fields
        .named
        .iter()
        .map(|f| {
            let ident = f.ident.as_ref().ok_or_else(|| syn::Error::new(f.span(), "campo sem nome"))?;
            let column = ident.unraw().to_string();
            check_sql_name(&column, ident.span(), "nome de coluna")?;
            Ok(NamedField { ident, column, ty: &f.ty, attrs: &f.attrs })
        })
        .collect()
}

// -------------------------------------------------------------------------------------------
// Associações (ADR 0006)
// -------------------------------------------------------------------------------------------

/// Métodos que o `#[derive(Record)]` gera (`reload` desde o ADR 0280, `exists` e `preload`
/// desde o ADR 0281), e os métodos de `With` (`record`, `loaded`, `into_parts`),
/// que esconderiam a navegação de mesmo nome num Record carregado: uma associação não pode
/// ter esses nomes.
const RESERVED_METHODS: &[&str] = &[
    "find",
    "query",
    "find_by",
    "all",
    "page",
    "count",
    "create",
    "create_nested",
    "update",
    "update_nested",
    "delete",
    "id",
    "reload",
    "exists",
    "preload",
    "record",
    "loaded",
    "into_parts",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AssocKind {
    BelongsTo,
    HasMany,
    HasOne,
    ManyToMany,
}

impl AssocKind {
    fn label(self) -> &'static str {
        match self {
            Self::BelongsTo => "belongs_to",
            Self::HasMany => "has_many",
            Self::HasOne => "has_one",
            Self::ManyToMany => "many_to_many",
        }
    }
}

struct Assoc {
    kind: AssocKind,
    target: Path,
    name: String,
    name_span: Span,
    fk: String,
    fk_span: Span,
    /// `through = J` (só `has_many`): o Record de junção e a chave nele que aponta para o alvo.
    through: Option<Through>,
    /// `join_table = ".."` (só `many_to_many`): a tabela de junção e a chave nela que aponta
    /// para o alvo.
    join: Option<(String, String)>,
    /// `scope = "fn"` (só `has_many`/`has_one`): função `fn(QueryOf<Alvo>) -> QueryOf<Alvo>` do alvo.
    scope: Option<(Ident, Span)>,
    /// `order = "coluna [asc|desc], .."` (só `has_many`/`has_one`).
    order: Vec<(Ident, bool)>,
}

struct Through {
    join: Path,
    target_fk: String,
    target_fk_span: Span,
}

/// `OrderItem` → `order_item` (siglas viram letra a letra: use `name` e `fk`).
fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Plural regular do inglês (`category` → `categories`); irregulares usam `name = "..."`.
fn plural(word: &str) -> String {
    if let Some(stem) = word.strip_suffix('y')
        && !stem.is_empty()
        && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
    {
        return format!("{stem}ies");
    }
    if ["s", "x", "z", "ch", "sh"].iter().any(|end| word.ends_with(end)) {
        return format!("{word}es");
    }
    format!("{word}s")
}

/// Identificador Rust para um nome SQL já validado (`r#type` se for palavra reservada).
fn rust_ident(name: &str, span: Span, what: &str) -> syn::Result<Ident> {
    if matches!(name, "_" | "self" | "super" | "crate" | "Self") {
        return Err(syn::Error::new(span, format!("`{name}` não pode ser {what}")));
    }
    let mut ident = syn::parse_str::<Ident>(name).unwrap_or_else(|_| Ident::new_raw(name, span));
    ident.set_span(span);
    Ok(ident)
}

/// `belongs_to(Category)`, `has_many(Review, name = "reviews", fk = "product_id")`.
fn parse_assoc(meta: &syn::meta::ParseNestedMeta<'_>, kind: AssocKind, record: &Ident) -> syn::Result<Assoc> {
    let usage = format!("use `{}(OutroRecord)`, com `name = \"...\"` e `fk = \"...\"` opcionais", kind.label());
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(usage));
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let target: Path = content.parse().map_err(|e| syn::Error::new(e.span(), &usage))?;
    // O descritor fica no módulo de colunas (filho do módulo do Record): lá, `self::` e
    // `super::` apontariam para outro lugar.
    if let Some(first) = target.segments.first()
        && (first.ident == "self" || first.ident == "super")
    {
        return Err(syn::Error::new(
            first.ident.span(),
            format!("use o nome do Record (importado com `use`) ou um caminho `crate::...`, não `{}::`", first.ident),
        ));
    }
    let (mut name, mut fk, mut target_fk): (Option<LitStr>, Option<LitStr>, Option<LitStr>) = (None, None, None);
    let mut join_table: Option<LitStr> = None;
    let mut through: Option<Path> = None;
    let (mut scope, mut order): (Option<LitStr>, Option<LitStr>) = (None, None);
    while !content.is_empty() {
        content.parse::<syn::Token![,]>()?;
        if content.is_empty() {
            break;
        }
        let key = content.call(Ident::parse_any)?;
        let option = key.to_string();
        if option == "optional" {
            return Err(syn::Error::new(
                key.span(),
                "a opcionalidade vem do tipo da chave: declare o campo como `Option<Id<...>>`",
            ));
        }
        content.parse::<syn::Token![=]>()?;
        if option == "through" {
            if kind != AssocKind::HasMany {
                return Err(syn::Error::new(key.span(), "`through` só vale em `has_many(..)`"));
            }
            let join: Path = content.parse()?;
            if let Some(first) = join.segments.first()
                && (first.ident == "self" || first.ident == "super")
            {
                return Err(syn::Error::new(
                    first.ident.span(),
                    format!(
                        "use o nome do Record de junção (importado com `use`) ou um caminho `crate::...`, não `{}::`",
                        first.ident
                    ),
                ));
            }
            through = Some(join);
            continue;
        }
        let value: LitStr = content.parse()?;
        match option.as_str() {
            "name" => name = Some(value),
            "fk" => fk = Some(value),
            "target_fk" => target_fk = Some(value),
            "join_table" if kind == AssocKind::ManyToMany => join_table = Some(value),
            "join_table" => {
                return Err(syn::Error::new(
                    key.span(),
                    "`join_table` só vale em `many_to_many(..)`; com um Record de junção, use `has_many(.., through = Juncao)`",
                ));
            }
            "scope" | "order" if matches!(kind, AssocKind::BelongsTo | AssocKind::ManyToMany) => {
                return Err(syn::Error::new(
                    key.span(),
                    format!("`{option}` só vale em `has_many(..)` e `has_one(..)`"),
                ));
            }
            "scope" => scope = Some(value),
            "order" => order = Some(value),
            "as" => return Err(syn::Error::new(key.span(), "use `name = \"...\"` para dar outro nome à associação")),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "opção desconhecida `{other}` em `{}(...)`; use `name = \"...\"`, `fk = \"...\"`, em `has_many`, `through = Juncao` com `target_fk = \"...\"` e, em `many_to_many`, `join_table = \"...\"` com `target_fk = \"...\"`",
                        kind.label()
                    ),
                ));
            }
        }
    }
    let type_name = target.segments.last().map(|s| snake_case(&s.ident.unraw().to_string())).unwrap_or_default();
    let target_key = format!("{type_name}_id");
    let target_span = target.span();
    let (name, name_span) = match name {
        Some(lit) => (lit.value(), lit.span()),
        None if matches!(kind, AssocKind::HasMany | AssocKind::ManyToMany) => (plural(&type_name), target_span),
        None => (type_name, target_span),
    };
    check_sql_name(&name, name_span, "nome de associação")?;
    let (fk, fk_span) = match fk {
        Some(lit) => (lit.value(), lit.span()),
        None if kind == AssocKind::BelongsTo => (format!("{name}_id"), target_span),
        None => (format!("{}_id", snake_case(&record.unraw().to_string())), target_span),
    };
    check_sql_name(&fk, fk_span, "nome de chave estrangeira")?;
    let join = if kind == AssocKind::ManyToMany {
        let Some(table) = join_table else {
            return Err(syn::Error::new(
                target_span,
                "`many_to_many` exige a tabela de junção: `many_to_many(Alvo, join_table = \"...\")`",
            ));
        };
        check_sql_name(&table.value(), table.span(), "nome de tabela")?;
        let (target_fk, target_fk_span) = match target_fk.take() {
            Some(lit) => (lit.value(), lit.span()),
            None => (target_key.clone(), target_span),
        };
        check_sql_name(&target_fk, target_fk_span, "nome de chave estrangeira")?;
        if target_fk == fk {
            return Err(syn::Error::new(
                target_fk_span,
                format!("`fk` e `target_fk` são a mesma coluna (`{fk}`): indique as duas chaves da junção"),
            ));
        }
        Some((table.value(), target_fk))
    } else {
        None
    };
    let through = match (through, target_fk) {
        (None, Some(lit)) => {
            return Err(syn::Error::new(
                lit.span(),
                "`target_fk` só vale com `through = Juncao` ou em `many_to_many(..)`",
            ));
        }
        (None, None) => None,
        (Some(join), target_fk) => {
            let (target_fk, target_fk_span) = match target_fk {
                Some(lit) => (lit.value(), lit.span()),
                None => (target_key, target_span),
            };
            check_sql_name(&target_fk, target_fk_span, "nome de chave estrangeira")?;
            if target_fk == fk {
                return Err(syn::Error::new(
                    target_fk_span,
                    format!("`fk` e `target_fk` são a mesma coluna (`{fk}`): indique as duas chaves da junção"),
                ));
            }
            Some(Through { join, target_fk, target_fk_span })
        }
    };
    if through.is_some()
        && let Some(lit) = scope.as_ref().or(order.as_ref())
    {
        return Err(syn::Error::new(lit.span(), "`scope` e `order` ainda não valem com `through`"));
    }
    let scope = match scope {
        Some(lit) => {
            let text = lit.value();
            check_sql_name(&text, lit.span(), "nome de escopo")?;
            Some((rust_ident(&text, lit.span(), "nome de escopo")?, lit.span()))
        }
        None => None,
    };
    let order = match order {
        Some(lit) => parse_order(&lit)?,
        None => Vec::new(),
    };
    Ok(Assoc { kind, target, name, name_span, fk, fk_span, through, join, scope, order })
}

/// `order = "created_at desc, id"`: colunas do alvo, cada uma com `asc` (padrão) ou `desc`.
fn parse_order(lit: &LitStr) -> syn::Result<Vec<(Ident, bool)>> {
    let usage = "`order` é uma lista de colunas do alvo, cada uma com `asc` ou `desc` (ex.: \"created_at desc, id\")";
    let mut out = Vec::new();
    for part in lit.value().split(',') {
        let words: Vec<&str> = part.split_whitespace().collect();
        let (column, desc) = match words.as_slice() {
            [column] => (*column, false),
            [column, dir] if dir.eq_ignore_ascii_case("asc") => (*column, false),
            [column, dir] if dir.eq_ignore_ascii_case("desc") => (*column, true),
            _ => return Err(syn::Error::new(lit.span(), usage)),
        };
        check_sql_name(column, lit.span(), "coluna de `order`")?;
        out.push((rust_ident(column, lit.span(), "coluna de `order`")?, desc));
    }
    if out.is_empty() || out.len() > 8 {
        return Err(syn::Error::new(lit.span(), usage));
    }
    Ok(out)
}

/// `Some(função)` com o `scope` e o `order` da associação, aplicados à consulta do alvo.
fn refine(assoc: &Assoc) -> (TokenStream, TokenStream) {
    let target = &assoc.target;
    if assoc.scope.is_none() && assoc.order.is_empty() {
        return (quote! {}, quote! { ::core::option::Option::None });
    }
    let fn_name = format_ident!("__refine_{}", assoc.name);
    let scoped = match &assoc.scope {
        Some((scope, span)) => quote_spanned! {*span=> <#target>::#scope(query) },
        None => quote! { query },
    };
    let orders = assoc.order.iter().map(|(column, desc)| {
        let dir = if *desc {
            quote! { desc }
        } else {
            quote! { asc }
        };
        quote_spanned! {column.span()=> .order(<#target>::__COLUMNS.#column.#dir()) }
    });
    let item = quote! {
        #[doc(hidden)]
        fn #fn_name(query: ::rors::record::QueryOf<#target>) -> ::rors::record::QueryOf<#target> {
            #scoped #(#orders)*
        }
    };
    (item, quote! { ::core::option::Option::Some(#fn_name as ::rors::__private::record::Refine<#target>) })
}

/// Descritor (no módulo de colunas) e método de navegação (no Record) de uma associação.
fn expand_assoc(
    assoc: &Assoc,
    record: &Ident,
    module: &Ident,
    fields: &[NamedField<'_>],
) -> syn::Result<(TokenStream, TokenStream)> {
    let name = rust_ident(&assoc.name, assoc.name_span, "nome de associação")?;
    let name_str = &assoc.name;
    let target = &assoc.target;
    let span = assoc.target.span();
    let fk = &assoc.fk;
    match assoc.kind {
        AssocKind::BelongsTo => {
            let Some(key) = fields.iter().find(|f| f.column == *fk) else {
                return Err(syn::Error::new(
                    assoc.fk_span,
                    format!(
                        "`belongs_to` usa a chave `{fk}`, que não é campo de `{record}`: declare o campo \
                         (ex.: `{fk}: Option<Id<...>>`) ou indique a chave com `fk = \"...\"`"
                    ),
                ));
            };
            if key.column == "id" {
                return Err(syn::Error::new(assoc.fk_span, "a chave de `belongs_to` não pode ser o `id`"));
            }
            let (key_ident, key_ty) = (key.ident, key.ty);
            let doc = format!("Associação `belongs_to`: `{fk}` aponta para o Record do tipo indicado.");
            let descriptor = quote_spanned! {span=>
                #[doc = #doc]
                pub const #name: ::rors::record::BelongsTo<super::#record, #target, #key_ty> =
                    ::rors::__private::record::belongs_to::<super::#record, #target, #key_ty>(#name_str, #key_ident);
            };
            let doc = format!("Navega pela chave `{fk}` (uma consulta).");
            let method = quote_spanned! {span=>
                #[doc = #doc]
                ///
                /// # Errors
                ///
                /// `RORS-DB-012` (`404`) se a chave apontar para uma linha que não existe;
                /// `RORS-DB-003` em falha do banco.
                pub async fn #name<'e>(
                    &self,
                    exec: impl ::rors::record::Executor<'e>,
                ) -> ::core::result::Result<
                    <#key_ty as ::rors::record::References<#target>>::Loaded,
                    ::rors::record::DbError,
                > {
                    ::rors::__private::record::parent::<#target, #key_ty>(self.#key_ident, exec).await
                }
            };
            Ok((descriptor, method))
        }
        AssocKind::ManyToMany => {
            let (table, target_fk) = assoc
                .join
                .as_ref()
                .ok_or_else(|| syn::Error::new(span, "`many_to_many` sem `join_table` (invariante da macro)"))?;
            let doc = format!(
                "Associação `many_to_many`: a tabela `{table}` liga este Record (`{fk}`) ao alvo (`{target_fk}`)."
            );
            let descriptor = quote_spanned! {span=>
                #[doc = #doc]
                pub const #name: ::rors::record::ManyToMany<super::#record, #target> =
                    ::rors::__private::record::many_to_many::<super::#record, #target>(
                        #name_str,
                        #table,
                        #fk,
                        #target_fk
                    );
            };
            let doc = format!(
                "Consulta dos alvos ligados a este Record pela tabela `{table}`, cada um uma vez, na ordem de `id`."
            );
            let method = quote_spanned! {span=>
                #[doc = #doc]
                pub fn #name(&self) -> ::rors::record::QueryOf<#target> {
                    ::rors::__private::record::linked(#module::#name, ::rors::record::Record::id(self))
                }
            };
            Ok((descriptor, method))
        }
        AssocKind::HasMany | AssocKind::HasOne => {
            let fk_ident = rust_ident(fk, assoc.fk_span, "nome de chave estrangeira")?;
            let fk_ident = quote_spanned! {assoc.fk_span=> #fk_ident};
            let (descriptor, method) = if let Some(through) = &assoc.through {
                let join = &through.join;
                let target_fk = &through.target_fk;
                let target_ident = rust_ident(target_fk, through.target_fk_span, "nome de chave estrangeira")?;
                let target_ident = quote_spanned! {through.target_fk_span=> #target_ident};
                let doc = format!(
                    "Associação `has_many` por junção: as chaves `{fk}` e `{target_fk}` do Record de junção ligam este Record ao alvo."
                );
                let descriptor = quote_spanned! {span=>
                    #[doc = #doc]
                    pub const #name: ::rors::record::HasManyThrough<super::#record, #target, #join> =
                        ::rors::__private::record::has_many_through::<super::#record, #target, #join, _, _>(
                            #name_str,
                            <#join>::__COLUMNS.#fk_ident,
                            <#join>::__COLUMNS.#target_ident
                        );
                };
                let doc = format!(
                    "Consulta dos alvos ligados a este Record pela junção (`{fk}` → `{target_fk}`), cada um uma vez."
                );
                let method = quote_spanned! {span=>
                    #[doc = #doc]
                    pub fn #name(&self) -> ::rors::record::QueryOf<#target> {
                        ::rors::__private::record::through(#module::#name, ::rors::record::Record::id(self))
                    }
                };
                (descriptor, method)
            } else if assoc.kind == AssocKind::HasMany {
                let doc = format!("Associação `has_many`: a chave `{fk}` do outro Record aponta para este.");
                let (refine_item, refine) = refine(assoc);
                let descriptor = quote_spanned! {span=>
                    #refine_item
                    #[doc = #doc]
                    pub const #name: ::rors::record::HasMany<super::#record, #target> =
                        ::rors::__private::record::has_many::<super::#record, #target, _>(
                            #name_str,
                            <#target>::__COLUMNS.#fk_ident,
                            #refine
                        );
                };
                let doc = format!("Consulta das linhas cuja chave `{fk}` aponta para este Record.");
                let method = quote_spanned! {span=>
                    #[doc = #doc]
                    pub fn #name(&self) -> ::rors::record::QueryOf<#target> {
                        ::rors::__private::record::children(#module::#name, ::rors::record::Record::id(self))
                    }
                };
                (descriptor, method)
            } else {
                let doc = format!("Associação `has_one`: a chave `{fk}` do outro Record aponta para este.");
                let (refine_item, refine) = refine(assoc);
                let descriptor = quote_spanned! {span=>
                    #refine_item
                    #[doc = #doc]
                    pub const #name: ::rors::record::HasOne<super::#record, #target> =
                        ::rors::__private::record::has_one::<super::#record, #target, _>(
                            #name_str,
                            <#target>::__COLUMNS.#fk_ident,
                            #refine
                        );
                };
                let doc = format!(
                    "A linha cuja chave `{fk}` aponta para este Record (a primeira na ordem de `order`, ou de `id`)."
                );
                let method = quote_spanned! {span=>
                    #[doc = #doc]
                    ///
                    /// # Errors
                    ///
                    /// `RORS-DB-003` em falha do banco.
                    pub async fn #name<'e>(
                        &self,
                        exec: impl ::rors::record::Executor<'e>,
                    ) -> ::core::result::Result<::core::option::Option<#target>, ::rors::record::DbError> {
                        ::rors::__private::record::child(#module::#name, ::rors::record::Record::id(self), exec).await
                    }
                };
                (descriptor, method)
            };
            Ok((descriptor, method))
        }
    }
}

/// `belongs_to_poly(commentable: [Product, Order])` (ADR 0154).
struct Poly {
    name: String,
    name_span: Span,
    targets: Vec<Path>,
}

/// `commentable` → `Commentable`, `parent_item` → `ParentItem`.
fn camel_case(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
        })
        .collect()
}

fn parse_poly(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<Poly> {
    let usage = "use `belongs_to_poly(nome: [RecordA, RecordB])`";
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(usage));
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let name: Ident = content.call(Ident::parse_any).map_err(|e| syn::Error::new(e.span(), usage))?;
    content.parse::<syn::Token![:]>().map_err(|e| syn::Error::new(e.span(), usage))?;
    let list;
    syn::bracketed!(list in content);
    let targets: Vec<Path> =
        syn::punctuated::Punctuated::<Path, syn::Token![,]>::parse_terminated(&list)?.into_iter().collect();
    if !content.is_empty() {
        return Err(content.error(format!("depois da lista de alvos não há opções; {usage}")));
    }
    let name_text = name.unraw().to_string();
    check_sql_name(&name_text, name.span(), "nome de associação")?;
    if targets.is_empty() {
        return Err(syn::Error::new(name.span(), format!("a lista de alvos está vazia; {usage}")));
    }
    let mut seen: Vec<String> = Vec::new();
    for target in &targets {
        let Some(last) = target.segments.last() else {
            return Err(syn::Error::new(target.span(), usage));
        };
        if let Some(first) = target.segments.first()
            && (first.ident == "self" || first.ident == "super")
        {
            return Err(syn::Error::new(
                first.ident.span(),
                format!(
                    "use o nome do Record (importado com `use`) ou um caminho `crate::...`, não `{}::`",
                    first.ident
                ),
            ));
        }
        let variant = last.ident.unraw().to_string();
        if seen.contains(&variant) {
            return Err(syn::Error::new(last.ident.span(), format!("o alvo `{variant}` aparece duas vezes")));
        }
        seen.push(variant);
    }
    Ok(Poly { name: name_text, name_span: name.span(), targets })
}

/// O que um `belongs_to_poly` gera: o descritor (no módulo de colunas), o enum e as marcas de
/// alvo (ao lado do Record), a navegação (no Record) e a checagem dos tipos das colunas.
struct PolyItems {
    descriptor: TokenStream,
    items: TokenStream,
    method: TokenStream,
    check: TokenStream,
}

fn expand_poly(
    poly: &Poly,
    record: &Ident,
    vis: &syn::Visibility,
    fields: &[NamedField<'_>],
) -> syn::Result<PolyItems> {
    let name = rust_ident(&poly.name, poly.name_span, "nome de associação")?;
    let name_str = &poly.name;
    let (type_col, id_col) = (format!("{}_type", poly.name), format!("{}_id", poly.name));
    let field = |column: &str, ty: &str| {
        fields.iter().find(|f| f.column == column).map(|f| f.ident).ok_or_else(|| {
            syn::Error::new(
                poly.name_span,
                format!(
                    "`belongs_to_poly({name_str}: ..)` usa o campo `{column}: {ty}`, que não existe em `{record}`: \
                     declare `{name_str}_type: String` (a tabela do alvo) e `{name_str}_id: i64`"
                ),
            )
        })
    };
    let type_field = field(&type_col, "String")?;
    let id_field = field(&id_col, "i64")?;
    let enum_ident = Ident::new(&camel_case(&poly.name), poly.name_span);
    let variants: Vec<Ident> = poly
        .targets
        .iter()
        .filter_map(|t| t.segments.last().map(|s| Ident::new(&s.ident.unraw().to_string(), s.ident.span())))
        .collect();
    let targets = &poly.targets;

    let doc = format!(
        "Associação `belongs_to_poly`: `{type_col}` (a tabela do alvo) e `{id_col}` apontam para um dos alvos de [`{enum_ident}`]."
    );
    let descriptor = quote_spanned! {poly.name_span=>
        #[doc = #doc]
        pub const #name: ::rors::record::BelongsToPoly<super::#record, super::#enum_ident> =
            ::rors::__private::record::belongs_to_poly::<super::#record, super::#enum_ident>(#name_str, #type_col, #id_col);
    };
    let enum_doc = format!("O alvo de `{record}::{name_str}`: um dos Records de `belongs_to_poly` (ADR 0154).");
    let items = quote_spanned! {poly.name_span=>
        #[doc = #enum_doc]
        #[derive(Debug, Clone)]
        #vis enum #enum_ident {
            #(
                #[allow(missing_docs, reason = "uma variante por alvo, com o nome do Record")]
                #variants(#targets),
            )*
        }

        #(impl ::rors::record::PolyTarget<#targets> for #enum_ident {})*

        impl #enum_ident {
            /// A tabela e o `id` do alvo, os valores das colunas `_type` e `_id`.
            pub fn key(&self) -> (&'static str, i64) {
                match self {
                    #(Self::#variants(target) => (
                        <#targets as ::rors::record::Record>::TABLE,
                        ::rors::record::Record::id(target).get(),
                    ),)*
                }
            }
        }
    };
    let doc = format!(
        "Navega pelo par `{type_col}`/`{id_col}` até o alvo (uma consulta), como uma variante de [`{enum_ident}`]."
    );
    let method = quote_spanned! {poly.name_span=>
        #[doc = #doc]
        ///
        /// # Errors
        ///
        /// `RORS-DB-012` (`404`) se a linha do alvo não existir ou se o tipo não for de nenhum
        /// alvo; `RORS-DB-003` em falha do banco.
        pub async fn #name<'e>(
            &self,
            exec: impl ::rors::record::Executor<'e>,
        ) -> ::core::result::Result<#enum_ident, ::rors::record::DbError> {
            let id = self.#id_field;
            let kind = self.#type_field.as_str();
            #(
                if kind == <#targets as ::rors::record::Record>::TABLE {
                    let found = ::rors::__private::record::find::<#targets>(::rors::record::Id::new(id), exec).await?;
                    return ::core::result::Result::Ok(#enum_ident::#variants(found));
                }
            )*
            ::core::result::Result::Err(::rors::__private::record::poly_unknown(#name_str, id))
        }
    };
    let check = quote! {
        let _: fn(&Self) -> (&::std::string::String, &i64) = |r| (&r.#type_field, &r.#id_field);
    };
    Ok(PolyItems { descriptor, items, method, check })
}

/// Nomes de associação únicos, sem coincidir com campos nem com os métodos gerados.
fn check_assoc_names(assocs: &[Assoc], fields: &[NamedField<'_>]) -> syn::Result<()> {
    for (i, assoc) in assocs.iter().enumerate() {
        let name = assoc.name.as_str();
        let clash = if assocs.iter().take(i).any(|a| a.name == name) {
            Some("outra associação")
        } else if fields.iter().any(|f| f.column == name) {
            Some("um campo")
        } else if RESERVED_METHODS.contains(&name) {
            Some("um método gerado ou reservado pelo `#[derive(Record)]`")
        } else {
            None
        };
        if let Some(what) = clash {
            return Err(syn::Error::new(
                assoc.name_span,
                format!("a associação `{name}` tem o mesmo nome que {what}: dê outro nome com `name = \"...\"`"),
            ));
        }
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------
// #[derive(Record)]
// -------------------------------------------------------------------------------------------

/// Módulo das colunas tipadas: o nome da tabela ou o de `columns = "..."` (`r#match` se for
/// palavra reservada).
fn columns_module(name: &LitStr) -> syn::Result<Ident> {
    let text = name.value();
    check_sql_name(&text, name.span(), "nome do módulo de colunas")?;
    if matches!(text.as_str(), "_" | "self" | "super" | "crate") {
        return Err(syn::Error::new(
            name.span(),
            format!("`{text}` não pode ser o módulo das colunas tipadas: use `#[record(columns = \"outro_nome\")]`"),
        ));
    }
    let mut ident = syn::parse_str::<Ident>(&text).unwrap_or_else(|_| Ident::new_raw(&text, name.span()));
    ident.set_span(name.span());
    Ok(ident)
}

/// `#[derive(Row)]`: lê cada campo da coluna de mesmo nome (resultado de `sql!`).
pub(crate) fn expand_row(input: &DeriveInput) -> syn::Result<TokenStream> {
    let fields = named_fields(input, "Row")?;
    let name = &input.ident;
    let label = name.to_string();
    let decode = fields.iter().map(|f| {
        let (ident, column) = (f.ident, &f.column);
        quote_spanned! {f.ty.span()=> #ident: row.get(#label, #column)? }
    });
    Ok(quote! {
        impl ::rors::record::FromRow for #name {
            fn __from_row(row: &::rors::__private::record::Row) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::core::result::Result::Ok(Self { #(#decode),* })
            }
        }
    })
}

/// Tipo como escrito no código, sem os espaços que o `quote` insere (`Option<String>`).
fn type_text(ty: &Type) -> String {
    let text = quote!(#ty).to_string();
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' ' {
            // Mantém o espaço entre palavras (`dyn Trait`) e depois da vírgula.
            let prev = out.chars().last();
            let prev_word = prev.is_some_and(|p: char| p.is_alphanumeric() || p == '_');
            let next_word = chars.peek().is_some_and(|n| n.is_alphanumeric() || *n == '_');
            if (prev_word && next_word) || prev == Some(',') {
                out.push(' ');
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// As marcas de expand/contract do Record: `dual_write` (ADR 0350) e `deprecated_column` (ADR 0369),
/// e a coluna do tenant (ADR 0387), lida pelo `check tenant` (ADR 0391).
#[derive(Clone, Copy)]
struct ExpandContract<'a> {
    dual_writes: &'a [(String, String)],
    deprecated: &'a [String],
    tenant: Option<&'a LitStr>,
}

/// Entrada do Record no slice `RECORDS`, lida por `explain model` (ADR 0054).
fn registry_entry(
    name: &Ident,
    table: &LitStr,
    fields: &[NamedField<'_>],
    timestamps: bool,
    assocs: &[Assoc],
    polys: &[Poly],
    phases: ExpandContract<'_>,
) -> TokenStream {
    let ExpandContract { dual_writes: dual_pairs, deprecated, tenant } = phases;
    let tenant = match tenant {
        Some(column) => quote!(::core::option::Option::Some(#column)),
        None => quote!(::core::option::Option::None),
    };
    let static_name = format_ident!("__RORS_RECORD_{}", name);
    let dual_writes = dual_pairs.iter().map(|(s, t)| quote! { (#s, #t) });
    let name_text = name.to_string();
    let columns = fields.iter().map(|f| {
        let (column, ty) = (&f.column, type_text(f.ty));
        quote! { (#column, #ty) }
    });
    let associations = assocs.iter().map(|a| {
        // `has_many(.., through = J)`: a chave é a de `J` que aponta para este Record.
        // `many_to_many`: a chave é a da tabela de junção que aponta para este Record.
        let kind = if a.through.is_some() { "has_many_through" } else { a.kind.label() };
        let target = a.target.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        let (assoc_name, fk) = (&a.name, &a.fk);
        quote! { (#kind, #assoc_name, #target, #fk) }
    });
    // `belongs_to_poly`: os alvos separados por `|`, e a chave é a coluna `_id`.
    let polys = polys.iter().map(|p| {
        let targets: Vec<String> =
            p.targets.iter().filter_map(|t| t.segments.last().map(|s| s.ident.to_string())).collect();
        let (assoc_name, target, fk) = (&p.name, targets.join("|"), format!("{}_id", p.name));
        quote! { ("belongs_to_poly", #assoc_name, #target, #fk) }
    });
    let associations = associations.chain(polys);
    quote! {
        #[::rors::__private::linkme::distributed_slice(::rors::__private::RECORDS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir do Record")]
        static #static_name: ::rors::__private::RecordDef = ::rors::__private::RecordDef {
            name: #name_text,
            table: #table,
            columns: &[#(#columns),*],
            timestamps: #timestamps,
            associations: &[#(#associations),*],
            dual_writes: &[#(#dual_writes),*],
            deprecated_columns: &[#(#deprecated),*],
            tenant: #tenant,
            file: ::core::file!(),
            line: ::core::line!(),
        };
    }
}

/// `#[record(deprecated_column = "coluna")]` (ADR 0369): a coluna que o Record deixou de ler na
/// fase "switch" do expand/contract. Ela não pode ser um campo nem destino de `dual_write`.
fn deprecated_names(
    columns: &[LitStr],
    fields: &[NamedField<'_>],
    dual_pairs: &[(String, String)],
) -> syn::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for lit in columns {
        let name = lit.value();
        check_sql_name(&name, lit.span(), "coluna de `deprecated_column`")?;
        if fields.iter().any(|f| f.column == name) || dual_pairs.iter().any(|(_, t)| *t == name) {
            return Err(syn::Error::new(
                lit.span(),
                format!(
                    "`deprecated_column = \"{name}\"`: o Record ainda lê ou grava `{name}`; na fase \"switch\" tire o \
                     campo (ou o `dual_write`) do Record e deixe só a marca"
                ),
            ));
        }
        if names.contains(&name) {
            return Err(syn::Error::new(lit.span(), format!("`deprecated_column`: `{name}` aparece mais de uma vez")));
        }
        names.push(name);
    }
    Ok(names)
}

pub(crate) fn expand_record(input: &DeriveInput) -> syn::Result<TokenStream> {
    let mut table: Option<LitStr> = None;
    let mut columns_name: Option<LitStr> = None;
    let mut timestamps = false;
    let mut soft_delete = false;
    let mut audited = false;
    let mut tenant: Option<LitStr> = None;
    let mut dual_writes: Vec<(syn::Ident, LitStr)> = Vec::new();
    let mut deprecated_columns: Vec<LitStr> = Vec::new();
    let mut assocs: Vec<Assoc> = Vec::new();
    let mut polys: Vec<Poly> = Vec::new();
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("record")) {
        attr.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
            match key.as_str() {
                "table" => {
                    table = Some(meta.value()?.parse()?);
                    Ok(())
                }
                "timestamps" => {
                    timestamps = true;
                    Ok(())
                }
                "soft_delete" => {
                    soft_delete = true;
                    Ok(())
                }
                "audited" => {
                    audited = true;
                    Ok(())
                }
                "tenant" => {
                    if tenant.replace(meta.value()?.parse()?).is_some() {
                        return Err(meta.error("`tenant` repetido: um Record tem uma coluna de tenant"));
                    }
                    Ok(())
                }
                "dual_write" => meta.parse_nested_meta(|pair| {
                    let Some(field) = pair.path.get_ident().cloned() else {
                        return Err(pair.error("use `dual_write(campo = \"coluna_nova\")`"));
                    };
                    dual_writes.push((field, pair.value()?.parse()?));
                    Ok(())
                }),
                "deprecated_column" => {
                    deprecated_columns.push(meta.value()?.parse()?);
                    Ok(())
                }
                "columns" => {
                    columns_name = Some(meta.value()?.parse()?);
                    Ok(())
                }
                "belongs_to_poly" => {
                    polys.push(parse_poly(&meta)?);
                    Ok(())
                }
                "belongs_to" | "has_many" | "has_one" | "many_to_many" => {
                    let kind = match key.as_str() {
                        "belongs_to" => AssocKind::BelongsTo,
                        "has_many" => AssocKind::HasMany,
                        "many_to_many" => AssocKind::ManyToMany,
                        _ => AssocKind::HasOne,
                    };
                    assocs.push(parse_assoc(&meta, kind, &input.ident)?);
                    Ok(())
                }
                other => match PLANNED.iter().find(|(k, _)| *k == other) {
                    Some((_, when)) => Err(meta.error(format!("`{other}` está planejado: {when}"))),
                    None => Err(meta.error(format!(
                        "atributo desconhecido `{other}` em `#[record(...)]`; use `table = \"...\"`, `timestamps`, \
                         `soft_delete`, `audited`, `tenant = \"...\"`, `dual_write(...)`, `deprecated_column = \"...\"`, `columns = \"...\"`, `belongs_to(...)`, `has_many(...)`, `has_one(...)`, \
                         `many_to_many(...)` e `belongs_to_poly(...)`"
                    ))),
                },
            }
        })?;
    }
    let table = table.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "falta `#[record(table = \"nome_da_tabela\")]` (ex.: `#[record(table = \"products\")]`)",
        )
    })?;
    check_sql_name(&table.value(), table.span(), "nome de tabela")?;

    let fields = named_fields(input, "Record")?;
    for f in &fields {
        if let Some(attr) = f.attrs.iter().find(|a| a.path().is_ident("record")) {
            return Err(syn::Error::new_spanned(
                attr,
                "`#[record(...)]` não se aplica a campos: declare associações no atributo do struct \
                 (ex.: `#[record(table = \"posts\", belongs_to(Author))]`)",
            ));
        }
    }
    let Some(id_field) = fields.iter().find(|f| f.column == "id") else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("um Record precisa do campo `id: {}Id` (chave primária gerada pelo banco)", input.ident),
        ));
    };
    if timestamps {
        for needed in ["created_at", "updated_at"] {
            if !fields.iter().any(|f| f.column == needed) {
                return Err(syn::Error::new_spanned(
                    &input.ident,
                    format!("`#[record(timestamps)]` exige o campo `{needed}: Timestamp`"),
                ));
            }
        }
    }

    if soft_delete && !fields.iter().any(|f| f.column == "deleted_at") {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`#[record(soft_delete)]` exige o campo `deleted_at: Option<Timestamp>` (e a coluna, com \
             `t.timestamp(\"deleted_at\").nullable()` na migration)",
        ));
    }

    let mut dual_pairs: Vec<(String, String)> = Vec::new();
    for (field, target) in &dual_writes {
        let source = field.to_string();
        let to = target.value();
        if source == "id" || !fields.iter().any(|f| f.column == source) {
            return Err(syn::Error::new_spanned(
                field,
                format!("`dual_write({source} = ..)`: `{source}` precisa ser um campo do Record, fora o `id`"),
            ));
        }
        check_sql_name(&to, target.span(), "coluna de `dual_write`")?;
        if fields.iter().any(|f| f.column == to) || dual_pairs.iter().any(|(_, t)| *t == to) {
            return Err(syn::Error::new(
                target.span(),
                format!(
                    "`dual_write`: a coluna `{to}` já é um campo do Record ou outro destino; o destino é a \
                     coluna nova, que o Record ainda não lê (expand/contract)"
                ),
            ));
        }
        if dual_pairs.iter().any(|(s, _)| *s == source) {
            return Err(syn::Error::new_spanned(field, format!("`dual_write`: `{source}` aparece mais de uma vez")));
        }
        dual_pairs.push((source, to));
    }
    let dual_entries = dual_pairs.iter().map(|(s, t)| quote! { (#s, #t) });
    let deprecated = deprecated_names(&deprecated_columns, &fields, &dual_pairs)?;

    let name = &input.ident;
    let vis = &input.vis;
    let alias = format_ident!("{}Id", name);
    let columns: Vec<&str> = fields.iter().map(|f| f.column.as_str()).collect();
    let decode = fields.iter().map(|f| {
        let (ident, column) = (f.ident, &f.column);
        quote_spanned! {f.ty.span()=> #ident: row.get(<Self as ::rors::record::Record>::TABLE, #column)? }
    });
    // O `id` precisa ser `Id<Self>` (ou o apelido `<Struct>Id`); o erro aponta para o tipo.
    let id_ty = id_field.ty;
    let id_check = quote_spanned! {id_ty.span()=> let _: fn(&Self) -> &::rors::record::Id<Self> = |r| &r.id; };
    let timestamp_checks = if timestamps {
        quote! {
            let _: fn(&Self) -> &::rors::record::Timestamp = |r| &r.created_at;
            let _: fn(&Self) -> &::rors::record::Timestamp = |r| &r.updated_at;
        }
    } else {
        quote! {}
    };
    // A coluna do tenant é um campo do Record que vira `i64` (um `Id<..>` ou `i64`), e não o `id`.
    let tenant_check = match &tenant {
        Some(column) => {
            let name = column.value();
            let field = fields.iter().find(|f| f.column == name && name != "id").ok_or_else(|| {
                syn::Error::new_spanned(
                    column,
                    format!(
                        "`tenant = \"{name}\"` precisa de um campo `{name}` no Record (um `Id<..>` ou `i64`, como \
                         `account_id: AccountId`), diferente do `id`"
                    ),
                )
            })?;
            let ident = field.ident;
            quote! { let _: i64 = ::core::convert::From::from(self.#ident); }
        }
        None => quote! {},
    };
    let tenant_const = match &tenant {
        Some(column) => quote!(::core::option::Option::Some(#column)),
        None => quote!(::core::option::Option::None),
    };
    let soft_delete_check = if soft_delete {
        quote! { let _: fn(&Self) -> &::core::option::Option<::rors::record::Timestamp> = |r| &r.deleted_at; }
    } else {
        quote! {}
    };
    let soft_delete_methods = if soft_delete {
        quote! {
            /// Desfaz o soft delete: `deleted_at` volta a `NULL`, e a linha aparece de novo nas
            /// consultas (ADR 0148).
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se a linha não existir ou não estiver apagada; `RORS-DB-003`
            /// em falha do banco.
            pub async fn restore<'e>(
                self,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::rors::__private::record::restore(::rors::record::Record::id(&self), exec).await
            }

            /// Apaga a linha de vez, sem soft delete (ADR 0148).
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se ela já não existir; `RORS-DB-014` (`409`) se ainda for
            /// referenciada; `RORS-DB-003` em falha do banco.
            pub async fn hard_delete<'e>(
                self,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError> {
                ::rors::__private::record::hard_delete(::rors::record::Record::id(&self), exec).await
            }
        }
    } else {
        quote! {}
    };
    let delete_doc = if soft_delete {
        "Soft delete: marca `deleted_at` com o instante atual, e a linha some das consultas \
         (`with_deleted()` a inclui). Para apagar de vez, use `hard_delete` (ADR 0148)."
    } else {
        "Remove a linha."
    };
    let doc_alias = format!("Chave primária de [`{name}`].");

    let module = columns_module(columns_name.as_ref().unwrap_or(&table))?;
    let doc_module = format!(
        "Colunas tipadas de [`{name}`] (tabela `{}`), para o query builder: `{name}::query().filter({module}::coluna.eq(..))`.",
        table.value()
    );
    check_assoc_names(&assocs, &fields)?;
    let mut descriptors = Vec::new();
    let mut nav_methods = Vec::new();
    for assoc in &assocs {
        let (descriptor, method) = expand_assoc(assoc, name, &module, &fields)?;
        descriptors.push(descriptor);
        nav_methods.push(method);
    }
    let mut poly_items = Vec::new();
    let mut poly_checks = Vec::new();
    for (i, poly) in polys.iter().enumerate() {
        let clash = if polys.iter().take(i).any(|p| p.name == poly.name) || assocs.iter().any(|a| a.name == poly.name) {
            Some("outra associação")
        } else if fields.iter().any(|f| f.column == poly.name) {
            Some("um campo")
        } else if RESERVED_METHODS.contains(&poly.name.as_str()) {
            Some("um método gerado ou reservado pelo `#[derive(Record)]`")
        } else {
            None
        };
        if let Some(what) = clash {
            return Err(syn::Error::new(
                poly.name_span,
                format!("a associação `{}` tem o mesmo nome que {what}", poly.name),
            ));
        }
        let PolyItems { descriptor, items, method, check } = expand_poly(poly, name, vis, &fields)?;
        descriptors.push(descriptor);
        nav_methods.push(method);
        poly_items.push(items);
        poly_checks.push(check);
    }
    let field_idents: Vec<&Ident> = fields.iter().map(|f| f.ident).collect();
    let field_tys: Vec<&Type> = fields.iter().map(|f| f.ty).collect();
    let keys = fields.iter().map(|f| {
        let (ident, column) = (f.ident, &f.column);
        quote! { #column => ::rors::record::FieldType::__as_key(&self.#ident) }
    });
    let column_consts = fields.iter().map(|f| {
        let (ident, column, ty) = (f.ident, &f.column, f.ty);
        let doc = format!("Coluna `{column}`.");
        quote_spanned! {ty.span()=>
            #[doc = #doc]
            pub const #ident: ::rors::record::TypedColumn<super::#name, #ty> = ::rors::__private::record::column(#column);
        }
    });

    let registry = registry_entry(
        name,
        &table,
        &fields,
        timestamps,
        &assocs,
        &polys,
        ExpandContract { dual_writes: &dual_pairs, deprecated: &deprecated, tenant: tenant.as_ref() },
    );

    Ok(quote! {
        #registry

        #(#poly_items)*

        #[doc = #doc_alias]
        #vis type #alias = ::rors::record::Id<#name>;

        #[doc = #doc_module]
        #[allow(non_upper_case_globals, reason = "uma constante por coluna, com o nome da coluna")]
        #[allow(dead_code, reason = "colunas geradas por `#[derive(Record)]`; nem todas são usadas")]
        #vis mod #module {
            #[allow(unused_imports, reason = "os tipos dos campos são escritos como no módulo do Record")]
            use super::*;

            #(#column_consts)*

            #(#descriptors)*

            /// Colunas por nome de campo, para as associações de outros Records.
            #[doc(hidden)]
            pub struct __Columns {
                #(pub #field_idents: ::rors::record::TypedColumn<super::#name, #field_tys>,)*
            }
        }

        impl ::rors::record::Record for #name {
            const TABLE: &'static str = #table;
            const COLUMNS: &'static [&'static str] = &[#(#columns),*];
            const TIMESTAMPS: bool = #timestamps;
            const SOFT_DELETE: bool = #soft_delete;
            const AUDITED: bool = #audited;
            const DUAL_WRITES: &'static [(&'static str, &'static str)] = &[#(#dual_entries),*];
            const TENANT: ::core::option::Option<&'static str> = #tenant_const;

            fn id(&self) -> ::rors::record::Id<Self> {
                #id_check
                #timestamp_checks
                #soft_delete_check
                #tenant_check
                #(#poly_checks)*
                self.id
            }

            fn __decode(row: &::rors::__private::record::Row) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::core::result::Result::Ok(Self { #(#decode),* })
            }

            fn __key(&self, column: &str) -> ::core::option::Option<i64> {
                match column {
                    #(#keys,)*
                    _ => ::core::option::Option::None,
                }
            }
        }

        impl ::rors::record::FromRow for #name {
            fn __from_row(row: &::rors::__private::record::Row) -> ::core::result::Result<Self, ::rors::record::DbError> {
                <Self as ::rors::record::Record>::__decode(row)
            }
        }

        #[allow(dead_code, reason = "métodos gerados por `#[derive(Record)]`; nem todos são usados")]
        impl #name {
            #[doc(hidden)]
            pub const __COLUMNS: #module::__Columns = #module::__Columns {
                #(#field_idents: #module::#field_idents,)*
            };

            #(#nav_methods)*

            /// Busca pela chave primária.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se não existir; `RORS-DB-003` em falha do banco.
            pub async fn find<'e>(
                id: ::rors::record::Id<Self>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::rors::__private::record::find(id, exec).await
            }

            /// Consulta tipada sobre a tabela, com as colunas do módulo de mesmo nome dela.
            pub fn query() -> ::rors::record::QueryOf<Self> {
                ::rors::__private::record::query()
            }

            /// A primeira linha (em ordem de `id`) que passa na condição.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se nenhuma passar; `RORS-DB-003` em falha do banco.
            pub async fn find_by<'e>(
                condition: ::rors::record::Expr<Self>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::rors::__private::record::find_by(condition, exec).await
            }

            /// Todas as linhas, em ordem de `id`. Sem limite: para tabelas grandes, use `page`.
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn all<'e>(
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<::std::vec::Vec<Self>, ::rors::record::DbError> {
                ::rors::__private::record::all(exec).await
            }

            /// Uma página (a partir de 1), em ordem de `id`. O tamanho fica entre 1 e
            /// `MAX_PAGE_SIZE` (1000).
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn page<'e>(
                number: u32,
                size: u32,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<::std::vec::Vec<Self>, ::rors::record::DbError> {
                ::rors::__private::record::page(number, size, exec).await
            }

            /// Número de linhas da tabela.
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn count<'e>(
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<i64, ::rors::record::DbError> {
                ::rors::__private::record::count::<Self>(exec).await
            }

            /// Normaliza (`prepare`), valida e insere; devolve a linha gravada.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`) se o changeset for inválido ou violar uma coluna única;
            /// `RORS-DB-003` em falha do banco.
            pub async fn create<'e, C>(
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                ::rors::__private::record::create(changeset, exec).await
            }

            /// Grava o changeset e os de dentro (`#[changeset(nested(foreign_key = ..))]`) num
            /// passo só (ADR 0162): `prepare` e `validate` no conjunto, depois este Record e os
            /// de dentro com a chave dele, na mesma transação (aberta aqui quando `exec` é o
            /// pool). Devolve este Record; os de dentro ficam nas associações.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`) se algum changeset for inválido (nada é gravado), com os
            /// erros dos de dentro sob o campo (`posts.1.title`); `RORS-DB-003` em falha do banco.
            pub async fn create_nested<'e, C>(
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError>
            where
                C: ::rors::record::WritesNested<Record = Self>,
            {
                ::rors::__private::record::create_nested(changeset, exec).await
            }

            /// Inclui todos os changesets num só comando por lote, validados antes; com o pool,
            /// tudo ou nada (ADR 0089). Os erros de validação vêm por posição (`"2.email"`).
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`) se algum changeset for inválido (nada é gravado) ou
            /// violar uma coluna única; `RORS-DB-003` em falha do banco.
            pub async fn insert_all<'e, C>(
                changesets: impl ::core::iter::IntoIterator<Item = C>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<::std::vec::Vec<Self>, ::rors::record::DbError>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                ::rors::__private::record::insert_all(changesets, exec).await
            }

            /// Inclui ou, se a chave de `on_conflict` já existe, altera num só comando
            /// (`INSERT … ON CONFLICT … DO UPDATE`), com o changeset validado (ADR 0088).
            pub fn upsert<C>(changeset: C) -> ::rors::record::Upsert<C>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                ::rors::__private::record::upsert(changeset)
            }

            /// Normaliza, valida e grava só os campos do changeset (e `updated_at`); em caso de
            /// sucesso, `self` passa a ser a linha gravada. Em caso de erro, `self` não muda.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`), `RORS-DB-012` (`404`) se a linha não existir mais, ou
            /// `RORS-DB-003`.
            pub async fn update<'e, C>(
                &mut self,
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                *self = ::rors::__private::record::update(::rors::record::Record::id(self), changeset, exec).await?;
                ::core::result::Result::Ok(())
            }

            /// Como o `update`, mas com os changesets de dentro
            /// (`#[changeset(nested(foreign_key = ..))]`, ADR 0210): as linhas de dentro desta
            /// (pela chave) são trocadas pelas do changeset, na mesma transação (aberta aqui
            /// quando `exec` é o pool). Um campo vazio apaga as de dentro dele. Em caso de erro,
            /// nada é gravado e `self` não muda.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`) se algum changeset for inválido, com os erros dos de
            /// dentro sob o campo (`posts.1.title`); `RORS-DB-012` (`404`) se a linha não
            /// existir mais; `RORS-DB-014` (`409`) se uma linha de dentro ainda for referenciada;
            /// `RORS-DB-003` em falha do banco.
            pub async fn update_nested<'e, C>(
                &mut self,
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError>
            where
                C: ::rors::record::WritesNested<Record = Self>,
            {
                *self = ::rors::__private::record::update_nested(::rors::record::Record::id(self), changeset, exec).await?;
                ::core::result::Result::Ok(())
            }

            /// Se a linha `id` existe (ADR 0281), sem ler as colunas. Com `#[record(soft_delete)]`,
            /// uma linha marcada como apagada não existe.
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn exists<'e>(
                id: ::rors::record::Id<Self>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<bool, ::rors::record::DbError> {
                ::rors::__private::record::exists(id, exec).await
            }

            /// Carrega associações para este Record, já lido (ADR 0281): `post.preload(posts::author, &db)`
            /// devolve o mesmo `With` do `query().with(..)`, com uma consulta por associação. Para
            /// uma lista de Records, use `rors::record::preload(records, ..)`, que não faz uma
            /// consulta por Record.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se um `belongs_to` obrigatório apontar para uma linha que não
            /// existe; `RORS-DB-003` em falha do banco.
            pub async fn preload<'e, L>(
                self,
                associations: L,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<
                ::rors::record::With<Self, <L as ::rors::record::Load<Self>>::Output>,
                ::rors::record::DbError,
            >
            where
                L: ::rors::record::Load<Self>,
            {
                ::rors::__private::record::preload_one(self, associations, exec).await
            }

            /// Relê a linha do banco (ADR 0280): `self` passa a ser o que está gravado agora, com
            /// o que outra requisição, um job ou um `update_all` mudaram. Em caso de erro, `self`
            /// não muda.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se a linha não existir mais (também se foi apagada por soft
            /// delete); `RORS-DB-003` em falha do banco.
            pub async fn reload<'e>(
                &mut self,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError> {
                *self = ::rors::__private::record::find(::rors::record::Record::id(self), exec).await?;
                ::core::result::Result::Ok(())
            }

            #[doc = #delete_doc]
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se ela já não existir; `RORS-DB-003` em falha do banco.
            pub async fn delete<'e>(
                self,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError> {
                ::rors::__private::record::delete(::rors::record::Record::id(&self), exec).await
            }

            #soft_delete_methods
        }
    })
}

// -------------------------------------------------------------------------------------------
// #[derive(Changeset)]
// -------------------------------------------------------------------------------------------

enum Rule {
    NotBlank,
    Email,
    Length(Option<Expr>, Option<Expr>),
    Range(Option<Expr>, Option<Expr>),
    Custom(Path),
}

fn parse_bounds(meta: &syn::meta::ParseNestedMeta<'_>, rule: &str) -> syn::Result<(Option<Expr>, Option<Expr>)> {
    let usage = format!("`{rule}` precisa de `min`, `max` ou ambos (ex.: `{rule}(max = 120)`)");
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(usage));
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let pairs = syn::punctuated::Punctuated::<syn::MetaNameValue, syn::Token![,]>::parse_terminated(&content)?;
    let (mut min, mut max) = (None, None);
    for pair in pairs {
        if pair.path.is_ident("min") {
            min = Some(pair.value);
        } else if pair.path.is_ident("max") {
            max = Some(pair.value);
        } else {
            return Err(syn::Error::new_spanned(pair.path, format!("`{rule}` aceita `min = ...` e `max = ...`")));
        }
    }
    if min.is_none() && max.is_none() {
        return Err(meta.error(usage));
    }
    Ok((min, max))
}

fn parse_rules(attrs: &[syn::Attribute]) -> syn::Result<Vec<Rule>> {
    let mut rules = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("validate")) {
        attr.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
            let rule = match key.as_str() {
                "not_blank" => Rule::NotBlank,
                "email" => Rule::Email,
                "length" => {
                    let (min, max) = parse_bounds(&meta, "length")?;
                    Rule::Length(min, max)
                }
                "range" => {
                    let (min, max) = parse_bounds(&meta, "range")?;
                    Rule::Range(min, max)
                }
                "custom" => Rule::Custom(meta.value()?.parse()?),
                other => {
                    return Err(meta.error(format!(
                        "validação desconhecida `{other}`; use `not_blank`, `email`, `length(min, max)`, \
                         `range(min, max)` ou `custom = função`"
                    )));
                }
            };
            rules.push(rule);
            Ok(())
        })?;
    }
    Ok(rules)
}

/// `Option<T>` escrito como `Option<...>` (o último segmento do caminho).
fn is_option(ty: &Type) -> bool {
    matches!(ty, Type::Path(p) if p.qself.is_none() && p.path.segments.last().is_some_and(|s| s.ident == "Option"))
}

fn opt(expr: Option<&Expr>) -> TokenStream {
    match expr {
        Some(e) => quote! { ::core::option::Option::Some(#e) },
        None => quote! { ::core::option::Option::None },
    }
}

pub(crate) fn expand_changeset(input: &DeriveInput) -> syn::Result<TokenStream> {
    let mut target: Option<Path> = None;
    let mut prepare: Option<Span> = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("changeset")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("for") {
                target = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("prepare") {
                prepare = Some(meta.path.span());
            } else {
                return Err(meta.error("use `#[changeset(for = Record)]` e, opcionalmente, `prepare`"));
            }
            Ok(())
        })?;
    }
    let target = target.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "falta `#[changeset(for = NomeDoRecord)]` (ex.: `#[changeset(for = Product)]`)",
        )
    })?;

    let mut validations = Vec::new();
    let mut params = Vec::new();
    let mut checks = Vec::new();
    let mut errors_on: Vec<(String, LitStr)> = Vec::new();
    let mut written: Vec<&str> = Vec::new();
    let mut nested_prepares = Vec::new();
    // Por campo `nested`: como gravá-lo no `create_nested`, se declarou a `foreign_key`.
    let mut nested_writes: Vec<Option<proc_macro2::TokenStream>> = Vec::new();
    let fields = named_fields(input, "Changeset")?;
    for f in &fields {
        let mut skip = false;
        let mut nested = false;
        let mut foreign_key: Option<Ident> = None;
        let mut error_key: Option<String> = None;
        for attr in f.attrs.iter().filter(|a| a.path().is_ident("changeset")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip") {
                    skip = true;
                } else if meta.path.is_ident("nested") {
                    nested = true;
                    if meta.input.peek(syn::token::Paren) {
                        meta.parse_nested_meta(|inner| {
                            if inner.path.is_ident("foreign_key") {
                                foreign_key = Some(inner.value()?.parse()?);
                                Ok(())
                            } else {
                                Err(inner.error("`nested(...)` aceita `foreign_key = <campo do changeset de dentro>`"))
                            }
                        })?;
                    }
                } else if meta.path.is_ident("errors_on") {
                    let target: LitStr = meta.value()?.parse()?;
                    error_key = Some(target.value());
                    errors_on.push((f.column.clone(), target));
                } else {
                    return Err(
                        meta.error("em campos, `#[changeset(...)]` aceita `skip`, `nested` e `errors_on = \"campo\"`")
                    );
                }
                Ok(())
            })?;
        }
        if nested && error_key.is_some() {
            return Err(syn::Error::new_spanned(
                f.ident,
                "um campo `nested` guarda os erros dos changesets de dentro com o próprio nome; tire o `errors_on`",
            ));
        }
        if nested {
            // Fora das colunas: os changesets de dentro são gravados à parte (ADR 0158).
            skip = true;
            let (ident, key) = (f.ident, &f.column);
            validations.push(quote_spanned! {f.ty.span()=>
                ::rors::__private::record::validate::Nested::__validate_nested(&self.#ident, &mut __errors, #key);
            });
            nested_prepares.push(quote_spanned! {f.ty.span()=>
                ::rors::__private::record::validate::Nested::__prepare_nested(&mut self.#ident);
            });
            // A chave é um `Id` do Record de fora: outro tipo não compila, no span da chave.
            nested_writes.push(foreign_key.map(|fk| {
                // A coluna é o nome do campo do changeset de dentro (sem `r#`).
                let fk_column = fk.unraw().to_string();
                quote_spanned! {fk.span()=>
                    ::rors::__private::record::nested_rows(#key, self.#ident, #fk_column, |__item, __parent| {
                        let __fk: &mut ::rors::record::Id<#target> = &mut __item.#fk;
                        *__fk = ::rors::record::Id::new(__parent);
                    })
                }
            }));
        }
        if f.column == "id" && !skip {
            return Err(syn::Error::new_spanned(f.ident, "o `id` é gerado pelo banco: remova-o do changeset"));
        }

        let (ident, column, ty) = (f.ident, &f.column, f.ty);
        // Os erros de validação também vão para o campo de `errors_on`, como os do banco.
        let key = error_key.as_deref().unwrap_or(column);
        let rules = parse_rules(f.attrs)?;
        if !rules.is_empty() {
            let calls = rules.iter().map(|rule| match rule {
                Rule::NotBlank => quote! { __v::not_blank(&mut __errors, #key, value); },
                Rule::Email => quote! { __v::email(&mut __errors, #key, value); },
                Rule::Length(min, max) => {
                    let (min, max) = (opt(min.as_ref()), opt(max.as_ref()));
                    quote! { __v::length(&mut __errors, #key, value, #min, #max); }
                }
                Rule::Range(min, max) => {
                    let (min, max) = (opt(min.as_ref()), opt(max.as_ref()));
                    quote! { __v::range(&mut __errors, #key, value, #min, #max); }
                }
                Rule::Custom(path) => {
                    quote_spanned! {path.span()=> __v::custom(&mut __errors, #key, #path(value)); }
                }
            });
            validations.push(if is_option(ty) {
                quote! { if let ::core::option::Option::Some(value) = &self.#ident { #(#calls)* } }
            } else {
                quote! { { let value = &self.#ident; #(#calls)* } }
            });
        }
        if !skip {
            written.push(column);
            params.push(quote! { (#column, ::rors::record::FieldType::into_param(self.#ident)) });
            // O campo existe no Record, com o mesmo tipo.
            checks.push(quote_spanned! {ty.span()=> let _: fn(&#target) -> &#ty = |r| &r.#ident; });
        }
    }

    for (_, target) in &errors_on {
        if !fields.iter().any(|f| f.column == target.value()) {
            return Err(syn::Error::new(
                target.span(),
                format!("`errors_on` aponta para `{}`, que não é campo deste changeset", target.value()),
            ));
        }
    }
    let errors_on = errors_on.iter().map(|(column, target)| quote! { (#column, #target) });

    let name = &input.ident;
    // `create_nested` só quando todo campo `nested` diz a chave (ADR 0162); senão, o
    // `on_unimplemented` de `WritesNested` explica o que falta.
    let writes: Option<Vec<_>> = nested_writes.into_iter().collect();
    let writes_any = matches!(&writes, Some(w) if !w.is_empty());
    // Um changeset de dentro que também grava os dele: o de fora desce por ele (ADR 0273).
    let nested_parts_fn = if writes_any {
        quote! {
            fn __into_nested_parts(
                self,
            ) -> ::core::result::Result<::rors::__private::record::NestedParts, Self> {
                ::core::result::Result::Ok(<Self as ::rors::record::WritesNested>::__into_nested(self))
            }
        }
    } else {
        quote! {}
    };
    let writes_nested = match writes {
        Some(writes) if !writes.is_empty() => quote! {
            impl ::rors::record::WritesNested for #name {
                fn __into_nested(self) -> ::rors::__private::record::NestedParts {
                    let __nested = ::std::vec![#(#writes),*];
                    (::std::vec![#(#params),*], __nested)
                }
            }
        },
        _ => quote! {},
    };
    // O erro de assinatura aponta para o `prepare` do atributo, com o formato esperado.
    // Os changesets de dentro são preparados antes do `prepare` de fora, que pode usá-los.
    let prepare_fn = match prepare {
        Some(span) => quote_spanned! {span=>
            fn __prepare(&mut self) {
                #(#nested_prepares)*
                let prepare: fn(&mut Self) = Self::prepare;
                prepare(self)
            }
        },
        None if !nested_prepares.is_empty() => quote! {
            fn __prepare(&mut self) {
                #(#nested_prepares)*
            }
        },
        None => quote! {},
    };

    Ok(quote! {
        impl ::rors::record::Changeset for #name {
            type Record = #target;

            const __ERRORS_ON: &'static [(&'static str, &'static str)] = &[#(#errors_on),*];
            const __FIELDS: &'static [&'static str] = &[#(#written),*];

            fn validate(&self) -> ::core::result::Result<(), ::rors::record::DbError> {
                use ::rors::__private::record::validate as __v;
                #[allow(unused_mut, reason = "changeset sem validações declaradas")]
                let mut __errors = ::rors::__private::record::FieldErrors::new();
                #(#validations)*
                __v::finish(__errors)
            }

            #prepare_fn

            fn __into_params(self) -> ::std::vec::Vec<(&'static str, ::rors::__private::record::Param)> {
                #(#checks)*
                ::std::vec![#(#params),*]
            }

            #nested_parts_fn
        }

        #writes_nested
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_err(src: &str) -> String {
        expand_record(&syn::parse_str(src).unwrap()).unwrap_err().to_string()
    }

    fn changeset_err(src: &str) -> String {
        expand_changeset(&syn::parse_str(src).unwrap()).unwrap_err().to_string()
    }

    #[test]
    fn record_requires_a_valid_table_and_an_id() {
        assert!(record_err("struct P { id: PId }").contains("falta `#[record(table"));
        assert!(
            record_err("#[record(table = \"Products\")] struct P { id: PId }").contains("nome de tabela `Products`")
        );
        assert!(record_err("#[record(table = \"p\")] struct P { name: String }").contains("campo `id: PId`"));
        assert!(
            record_err("#[record(table = \"p\", timestamps)] struct P { id: PId }").contains("`created_at: Timestamp`")
        );
        assert!(record_err("#[record(table = \"p\")] struct P<T> { id: T }").contains("genéricos"));
        assert!(record_err("#[record(table = \"p\")] struct P(i64);").contains("campos nomeados"));
    }

    #[test]
    fn belongs_to_poly_generates_the_enum_descriptor_navigation_and_checks() {
        let src = "#[record(table = \"comments\", belongs_to_poly(commentable: [Product, crate::Order]))] \
                   pub struct Comment { id: CommentId, commentable_type: String, commentable_id: i64 }";
        let out = expand_record(&syn::parse_str(src).unwrap()).unwrap().to_string();
        assert!(out.contains("pub enum Commentable { # [allow"), "{out}");
        assert!(out.contains("Product (Product)") && out.contains("Order (crate :: Order)"), "{out}");
        assert!(out.contains("impl :: rors :: record :: PolyTarget < crate :: Order > for Commentable { }"), "{out}");
        assert!(out.contains("belongs_to_poly :: < super :: Comment , super :: Commentable > (\"commentable\" , \"commentable_type\" , \"commentable_id\")"), "{out}");
        assert!(out.contains("pub async fn commentable < 'e >"), "{out}");
        assert!(
            out.contains("(\"belongs_to_poly\" , \"commentable\" , \"Product|Order\" , \"commentable_id\")"),
            "{out}"
        );

        let err = |src: &str| record_err(src);
        let e = err(
            "#[record(table = \"c\", belongs_to_poly(commentable: [P]))] struct C { id: CId, commentable_id: i64 }",
        );
        assert!(e.contains("usa o campo `commentable_type: String`"), "{e}");
        let e = err("#[record(table = \"c\", belongs_to_poly(commentable: []))] struct C { id: CId }");
        assert!(e.contains("lista de alvos está vazia"), "{e}");
        let e = err("#[record(table = \"c\", belongs_to_poly(commentable: [P, x::P]))] struct C { id: CId }");
        assert!(e.contains("aparece duas vezes"), "{e}");
        let e = err("#[record(table = \"c\", belongs_to_poly(commentable: [super::P]))] struct C { id: CId }");
        assert!(e.contains("não `super::`"), "{e}");
        let e = err("#[record(table = \"c\", belongs_to_poly(commentable))] struct C { id: CId }");
        assert!(e.contains("use `belongs_to_poly(nome: [RecordA, RecordB])`"), "{e}");
        let e = err(
            "#[record(table = \"c\", belongs_to_poly(find: [P]))] struct C { id: CId, find_type: String, find_id: i64 }",
        );
        assert!(e.contains("mesmo nome que um método gerado"), "{e}");
        assert_eq!(camel_case("parent_item"), "ParentItem");
    }

    #[test]
    fn many_to_many_generates_the_descriptor_navigation_and_registry_entry() {
        let src =
            "#[record(table = \"posts\", many_to_many(Tag, join_table = \"post_tags\"))] struct Post { id: PostId }";
        let out = expand_record(&syn::parse_str(src).unwrap()).unwrap().to_string();
        let descriptor =
            "many_to_many :: < super :: Post , Tag > (\"tags\" , \"post_tags\" , \"post_id\" , \"tag_id\")";
        assert!(out.contains(descriptor), "{out}");
        assert!(out.contains("pub fn tags (& self) -> :: rors :: record :: QueryOf < Tag >"), "{out}");
        assert!(out.contains("(\"many_to_many\" , \"tags\" , \"Tag\" , \"post_id\")"), "{out}");
    }

    #[test]
    fn tenant_names_a_field_other_than_the_id_and_appears_once() {
        let src = "#[record(table = \"t\", tenant = \"account_id\")] struct T { id: TId, account_id: AccountId }";
        let out = expand_record(&syn::parse_str(src).unwrap()).unwrap().to_string();
        assert!(out.contains("const TENANT : :: core :: option :: Option < & 'static str > = :: core :: option :: Option :: Some (\"account_id\")"), "{out}");
        assert!(out.contains("let _ : i64 = :: core :: convert :: From :: from (self . account_id)"), "{out}");
        assert!(out.contains("tenant : :: core :: option :: Option :: Some (\"account_id\")"), "{out}");
        let missing = record_err("#[record(table = \"t\", tenant = \"org_id\")] struct T { id: TId }");
        assert!(missing.contains("precisa de um campo `org_id`"), "{missing}");
        assert!(
            record_err("#[record(table = \"t\", tenant = \"id\")] struct T { id: TId }").contains("diferente do `id`")
        );
        let twice =
            record_err("#[record(table = \"t\", tenant = \"a\", tenant = \"b\")] struct T { id: TId, a: i64, b: i64 }");
        assert!(twice.contains("`tenant` repetido"), "{twice}");
        let plain = expand_record(&syn::parse_str("#[record(table = \"t\")] struct T { id: TId }").unwrap()).unwrap();
        assert!(plain.to_string().contains("Option :: None"), "sem `tenant`, nenhum");
    }

    #[test]
    fn dual_write_copies_a_field_to_a_new_column_and_rejects_the_rest() {
        let out = expand_record(
            &syn::parse_str(
                "#[record(table = \"p\", dual_write(stock = \"quantity\"))] struct P { id: PId, stock: i32 }",
            )
            .unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(
            out.contains(r#"DUAL_WRITES : & 'static [(& 'static str , & 'static str)] = & [("stock" , "quantity")]"#),
            "{out}"
        );
        let e =
            record_err("#[record(table = \"p\", dual_write(estoque = \"quantity\"))] struct P { id: PId, stock: i32 }");
        assert!(e.contains("`estoque` precisa ser um campo do Record"), "{e}");
        let e = record_err("#[record(table = \"p\", dual_write(stock = \"id\"))] struct P { id: PId, stock: i32 }");
        assert!(e.contains("já é um campo do Record"), "{e}");
        let e = record_err("#[record(table = \"p\", dual_write(stock = \"Qtd\"))] struct P { id: PId, stock: i32 }");
        assert!(e.contains("coluna de `dual_write`"), "{e}");
    }

    #[test]
    fn a_deprecated_column_is_registered_and_cannot_be_a_field() {
        let out = expand_record(
            &syn::parse_str(
                "#[record(table = \"p\", deprecated_column = \"stock\")] struct P { id: PId, quantity: i32 }",
            )
            .unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains(r#"deprecated_columns : & ["stock"]"#), "{out}");
        let e = record_err("#[record(table = \"p\", deprecated_column = \"stock\")] struct P { id: PId, stock: i32 }");
        assert!(e.contains("o Record ainda lê ou grava `stock`"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", dual_write(stock = \"quantity\"), deprecated_column = \"quantity\")] \
             struct P { id: PId, stock: i32 }",
        );
        assert!(e.contains("o Record ainda lê ou grava `quantity`"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", deprecated_column = \"old\", deprecated_column = \"old\")] struct P { id: PId }",
        );
        assert!(e.contains("aparece mais de uma vez"), "{e}");
        let e = record_err("#[record(table = \"p\", deprecated_column = \"Old\")] struct P { id: PId }");
        assert!(e.contains("coluna de `deprecated_column`"), "{e}");
    }

    #[test]
    fn planned_and_unknown_attributes_are_errors() {
        assert!(record_err("#[record(table = \"p\", database = \"x\")] struct P { id: PId }").contains("planejado"));
        let e = record_err("#[record(table = \"p\", soft_delete)] struct P { id: PId }");
        assert!(e.contains("exige o campo `deleted_at"), "{e}");
        assert!(record_err("#[record(table = \"p\", tabel = \"x\")] struct P { id: PId }").contains(
            "desconhecido `tabel` em `#[record(...)]`; use `table = \"...\"`, `timestamps`, `soft_delete`, `audited`, `tenant = \"...\"`, `dual_write(...)`, \
             `deprecated_column = \"...\"`, `columns = \"...\"`, `belongs_to(...)`, `has_many(...)`, `has_one(...)`, `many_to_many(...)` e `belongs_to_poly(...)`"
        ));
        let e = record_err("#[record(table = \"p\")] struct P { id: PId, #[record(assoc)] c: C }");
        assert!(e.contains("não se aplica a campos"), "{e}");
    }

    #[test]
    fn association_names_and_keys_follow_conventions() {
        assert_eq!(snake_case("OrderItem"), "order_item");
        assert_eq!(snake_case("Category"), "category");
        for (word, expected) in
            [("category", "categories"), ("key", "keys"), ("box", "boxes"), ("status", "statuses"), ("post", "posts")]
        {
            assert_eq!(plural(word), expected);
        }
        let out = expand_record(
            &syn::parse_str(
                "#[record(table = \"order_items\", belongs_to(Order), belongs_to(User, name = \"buyer\"))] \
                 struct OrderItem { id: OrderItemId, order_id: OrderId, buyer_id: Option<UserId> }",
            )
            .unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(
            out.contains("pub const order : :: rors :: record :: BelongsTo < super :: OrderItem , Order , OrderId >"),
            "{out}"
        );
        assert!(
            out.contains("belongs_to :: < super :: OrderItem , User , Option < UserId > > (\"buyer\" , buyer_id)"),
            "{out}"
        );
        assert!(out.contains("pub async fn buyer < 'e >"), "{out}");
        let out = expand_record(
            &syn::parse_str(
                "#[record(table = \"orders\", has_many(OrderItem), has_one(Invoice))] struct Order { id: OrderId }",
            )
            .unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains("has_many :: < super :: Order , OrderItem , _ > (\"order_items\" , < OrderItem > :: __COLUMNS . order_id , :: core :: option :: Option :: None)"), "{out}");
        assert!(
            out.contains(
                "has_one :: < super :: Order , Invoice , _ > (\"invoice\" , < Invoice > :: __COLUMNS . order_id , :: core :: option :: Option :: None)"
            ),
            "{out}"
        );
        assert!(out.contains("pub fn order_items (& self) -> :: rors :: record :: QueryOf < OrderItem >"), "{out}");
    }

    #[test]
    fn association_mistakes_are_compile_errors() {
        let e = record_err("#[record(table = \"p\", belongs_to(Category))] struct P { id: PId }");
        assert!(e.contains("`belongs_to` usa a chave `category_id`, que não é campo de `P`"), "{e}");
        let e = record_err("#[record(table = \"p\", belongs_to(C, fk = \"id\"))] struct P { id: PId }");
        assert!(e.contains("não pode ser o `id`"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", belongs_to(U, name = \"a\"), belongs_to(U, name = \"a\", fk = \"b_id\"))] \
             struct P { id: PId, a_id: UId, b_id: UId }",
        );
        assert!(e.contains("mesmo nome que outra associação"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(Count, name = \"count\"))] struct P { id: PId }");
        assert!(e.contains("método gerado"), "{e}");
        let e = record_err("#[record(table = \"p\", has_one(Name))] struct P { id: PId, name: String }");
        assert!(e.contains("mesmo nome que um campo"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(C, as = \"cs\"))] struct P { id: PId }");
        assert!(e.contains("use `name = \"...\"`"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(C, fk = \"Bad\"))] struct P { id: PId }");
        assert!(e.contains("nome de chave estrangeira `Bad`"), "{e}");
        assert!(
            record_err("#[record(table = \"p\", has_many)] struct P { id: PId }").contains("has_many(OutroRecord)")
        );
        let e = record_err("#[record(table = \"p\", has_many(super::C))] struct P { id: PId }");
        assert!(e.contains("caminho `crate::...`, não `super::`"), "{e}");
        let e = record_err("#[record(table = \"p\", belongs_to(B, optional))] struct P { id: PId, b_id: BId }");
        assert!(e.contains("`Option<Id<...>>`"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(T, join_table = \"x\"))] struct P { id: PId }");
        assert!(e.contains("`join_table` só vale em `many_to_many(..)`"), "{e}");
        let e = record_err("#[record(table = \"p\", many_to_many(T))] struct P { id: PId }");
        assert!(e.contains("exige a tabela de junção"), "{e}");
        let e = record_err("#[record(table = \"p\", many_to_many(T, join_table = \"P T\"))] struct P { id: PId }");
        assert!(e.contains("nome de tabela `P T` inválido"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", many_to_many(T, join_table = \"pt\", fk = \"x_id\", target_fk = \"x_id\"))] struct P { id: PId }",
        );
        assert!(e.contains("são a mesma coluna"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", many_to_many(T, join_table = \"pt\", order = \"id\"))] struct P { id: PId }",
        );
        assert!(e.contains("só vale em `has_many(..)` e `has_one(..)`"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", many_to_many(T, join_table = \"pt\", through = PT))] struct P { id: PId }",
        );
        assert!(e.contains("`through` só vale em `has_many(..)`"), "{e}");
        let e = record_err("#[record(table = \"p\", belongs_to(T, order = \"id\"))] struct P { id: PId, t_id: TId }");
        assert!(e.contains("`order` só vale em `has_many(..)` e `has_one(..)`"), "{e}");
        for bad in ["", "created_at sideways", "a desc desc", "Bad"] {
            let src = format!("#[record(table = \"p\", has_many(T, order = \"{bad}\"))] struct P {{ id: PId }}");
            let e = record_err(&src);
            assert!(e.contains("`order`") || e.contains("coluna de `order`"), "{bad}: {e}");
        }
        let e = record_err("#[record(table = \"p\", has_many(T, scope = \"Not Valid\"))] struct P { id: PId }");
        assert!(e.contains("nome de escopo"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(T, through = PT, order = \"id\"))] struct P { id: PId }");
        assert!(e.contains("ainda não valem com `through`"), "{e}");
        let e = record_err("#[record(table = \"p\", has_one(T, through = PT))] struct P { id: PId }");
        assert!(e.contains("`through` só vale em `has_many(..)`"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(T, target_fk = \"t_id\"))] struct P { id: PId }");
        assert!(e.contains("`target_fk` só vale com `through"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", has_many(T, through = PT, fk = \"x_id\", target_fk = \"x_id\"))] struct P { id: PId }",
        );
        assert!(e.contains("a mesma coluna"), "{e}");
        let e = record_err("#[record(table = \"p\", has_many(T, through = super::PT))] struct P { id: PId }");
        assert!(e.contains("Record de junção"), "{e}");
        let e = record_err(
            "#[record(table = \"p\", belongs_to(R, name = \"record\"))] struct P { id: PId, record_id: RId }",
        );
        assert!(e.contains("método gerado ou reservado"), "{e}");
    }

    #[test]
    fn nested_changeset_fields_are_validated_prepared_and_not_written() {
        let src = "#[changeset(for = A)] struct F { name: String, #[changeset(nested)] posts: Vec<P> }";
        let out = expand_changeset(&syn::parse_str(src).unwrap()).unwrap().to_string();
        assert!(out.contains("Nested :: __validate_nested (& self . posts , & mut __errors , \"posts\")"), "{out}");
        assert!(out.contains("Nested :: __prepare_nested (& mut self . posts)"), "{out}");
        assert!(out.contains("const __FIELDS : & 'static [& 'static str] = & [\"name\"]"), "{out}");

        let e = changeset_err(
            "#[changeset(for = A)] struct F { #[changeset(nested, errors_on = \"name\")] posts: Vec<P>, name: String }",
        );
        assert!(e.contains("tire o `errors_on`"), "{e}");
        let e = changeset_err("#[changeset(for = A)] struct F { #[changeset(nest)] posts: Vec<P> }");
        assert!(e.contains("`skip`, `nested` e `errors_on"), "{e}");
    }

    #[test]
    fn create_nested_is_implemented_only_when_every_nested_field_names_its_foreign_key() {
        let expand = |src: &str| expand_changeset(&syn::parse_str(src).unwrap()).unwrap().to_string();
        // Sem `foreign_key`, nada de `WritesNested`: o `create_nested` não compila.
        let out = expand("#[changeset(for = A)] struct F { name: String, #[changeset(nested)] posts: Vec<P> }");
        assert!(!out.contains("WritesNested"), "{out}");

        let out = expand(
            "#[changeset(for = A)] struct F { name: String, #[changeset(nested(foreign_key = a_id))] posts: Vec<P> }",
        );
        assert!(out.contains("impl :: rors :: record :: WritesNested for F"), "{out}");
        assert!(out.contains("nested_rows (\"posts\" , self . posts , \"a_id\""), "{out}");
        assert!(
            out.contains("& mut :: rors :: record :: Id < A > = & mut __item . a_id"),
            "a chave é um Id do de fora: {out}"
        );
        assert!(out.contains("const __FIELDS : & 'static [& 'static str] = & [\"name\"]"), "{out}");

        // Um campo com a chave e outro sem: também não.
        let out = expand(
            "#[changeset(for = A)] struct F { #[changeset(nested(foreign_key = a_id))] posts: Vec<P>, \
             #[changeset(nested)] pinned: Option<P> }",
        );
        assert!(!out.contains("WritesNested"), "{out}");

        let e = changeset_err("#[changeset(for = A)] struct F { #[changeset(nested(fk = a_id))] posts: Vec<P> }");
        assert!(e.contains("`nested(...)` aceita `foreign_key"), "{e}");
    }

    #[test]
    fn changeset_rules_are_checked() {
        assert!(changeset_err("struct F { name: String }").contains("falta `#[changeset(for"));
        assert!(changeset_err("#[changeset(for = P)] struct F { id: PId }").contains("gerado pelo banco"));
        assert!(
            changeset_err("#[changeset(for = P)] struct F { #[validate(lenght(max = 3))] n: String }")
                .contains("validação desconhecida `lenght`")
        );
        let e = changeset_err("#[changeset(for = P)] struct F { #[changeset(errors_on = \"nome\")] slug: String }");
        assert!(e.contains("não é campo deste changeset"), "{e}");
        let e = changeset_err("#[changeset(for = P)] struct F { #[validate(length())] n: String }");
        assert!(e.contains("precisa de `min`"), "{e}");
        assert!(
            changeset_err("#[changeset(for = P)] struct F { #[changeset(rename = \"x\")] n: String }")
                .contains("aceita `skip`, `nested` e `errors_on")
        );
    }

    #[test]
    fn errors_on_also_redirects_validation_errors_and_skipped_fields_are_not_written() {
        let src = r#"#[changeset(for = P)] struct F {
            name: String,
            #[changeset(errors_on = "name")] #[validate(not_blank)] slug: String,
            #[changeset(skip)] terms: bool,
        }"#;
        let out = expand_changeset(&syn::parse_str(src).unwrap()).unwrap().to_string();
        assert!(out.contains(r#"not_blank (& mut __errors , "name" , value)"#), "{out}");
        assert!(out.contains(r#"__FIELDS : & 'static [& 'static str] = & ["name" , "slug"]"#), "{out}");
    }

    #[test]
    fn the_columns_module_is_named_after_the_table() {
        let out = expand_record(
            &syn::parse_str("#[record(table = \"match\")] struct M { id: MId, r#type: String }").unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains("mod r#match"), "{out}");
        assert!(out.contains("pub const r#type : :: rors :: record :: TypedColumn < super :: M , String >"), "{out}");
        assert!(record_err("#[record(table = \"self\")] struct S { id: SId }").contains("columns = \"outro_nome"));
        let out = expand_record(
            &syn::parse_str("#[record(table = \"authors\", columns = \"author_rows\")] struct A { id: AId }").unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains("mod author_rows"), "{out}");
        assert!(
            record_err("#[record(table = \"a\", columns = \"Bad\")] struct A { id: AId }")
                .contains("módulo de colunas")
        );
    }

    #[test]
    fn raw_identifiers_become_plain_column_names() {
        let out =
            expand_record(&syn::parse_str("#[record(table = \"t\")] struct T { id: TId, r#type: String }").unwrap())
                .unwrap()
                .to_string();
        assert!(out.contains("\"type\""), "{out}");
    }

    #[test]
    fn type_text_drops_the_spaces_quote_inserts() {
        let ty = |src: &str| type_text(&syn::parse_str::<Type>(src).unwrap());
        assert_eq!(ty("Option<CategoryId>"), "Option<CategoryId>");
        assert_eq!(ty("rors::record::Id<Self>"), "rors::record::Id<Self>");
        assert_eq!(ty("Vec<(i64, String)>"), "Vec<(i64, String)>");
        assert_eq!(ty("Box<dyn Error>"), "Box<dyn Error>");
    }
}
