//! `#[derive(Contract)]`: a declaração TypeScript do tipo, como o serde o escreve em JSON
//! (ADR 0016).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DeriveInput, Fields, LitStr};

const UNSUPPORTED: &str = "[RORS-CONTRACT-005]";

/// Opções do serde (e de `#[contract]`) que mudam o JSON.
#[derive(Default)]
struct Container {
    rename_all: Option<String>,
    ts_name: Option<String>,
    transparent: bool,
    /// `#[serde(tag = "..")]`: o nome do campo com a variante (enum com etiqueta interna).
    tag: Option<String>,
    /// `#[serde(content = "..")]`: o nome do campo com os dados (etiqueta adjacente).
    content: Option<String>,
    /// `#[serde(untagged)]`: só os dados da variante, sem o nome dela.
    untagged: bool,
}

/// Como o serde escreve uma variante de enum no JSON.
enum Tagging<'a> {
    /// O padrão: `"A"` sem dados, `{ "A": dados }` com dados.
    External,
    /// `tag = "t"`: `{ "t": "A", ..campos }`.
    Internal(&'a str),
    /// `tag = "t", content = "c"`: `{ "t": "A", "c": dados }`.
    Adjacent(&'a str, &'a str),
    /// `untagged`: só os dados.
    Untagged,
}

/// Onde o atributo do serde está: cada lugar tem a própria lista de opções aceitas.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Field,
    Variant,
}

/// Opções do serde que não mudam o JSON escrito (só a leitura, ou nada): aceitas e ignoradas.
const CONTAINER_IGNORED: &[&str] =
    &["deny_unknown_fields", "default", "bound", "crate", "expecting", "from", "try_from", "rename"];
const FIELD_IGNORED: &[&str] = &["default", "alias", "skip_deserializing", "deserialize_with", "bound", "borrow"];
const VARIANT_IGNORED: &[&str] = &["alias", "skip_deserializing", "deserialize_with", "bound", "borrow", "other"];

#[derive(Default)]
struct FieldOpts {
    rename: Option<String>,
    skip: bool,
    optional: bool,
    /// `#[serde(flatten)]`: os campos do tipo entram no objeto de fora (ADR 0271).
    flatten: bool,
    /// `#[contract(deprecated)]` ou `#[contract(deprecated = "texto")]` (ADR 0336): o texto,
    /// vazio sem nota.
    deprecated: Option<String>,
    /// Onde está o `#[contract(deprecated)]`, para apontar o erro de um lugar que não o aceita.
    deprecated_span: Option<proc_macro2::Span>,
}

/// O que identifica o contrato: o tipo Rust, o nome TypeScript e os parâmetros genéricos.
struct Meta<'a> {
    ident: &'a syn::Ident,
    /// O nome TypeScript, sem parâmetros (`Contract::NAME`).
    name: String,
    /// O início da declaração: `Nome` ou `Nome<T, U>` (ADR 0272).
    header: String,
    /// O nome Rust, sem `r#`.
    plain: String,
    params: Vec<&'a syn::Ident>,
    /// Os lifetimes (ADR 0297); no registro, cada um vira `'static`. Os limites entre eles
    /// (`'b: 'a`) ficam na definição: o Rust os deduz no `impl`.
    lifetimes: Vec<&'a syn::Lifetime>,
    description: TokenStream,
}

/// Os parâmetros de tipo e os lifetimes de `generics` (ADRs 0272 e 0297). Só parâmetros de tipo
/// sem limites nem padrão: o registro do contrato usa um tipo marcador no lugar de cada um, e um
/// limite na definição (`T: Clone`) exigiria que o marcador o cumprisse. Os limites ficam nos
/// `impl`. Um lifetime não muda o JSON: o registro usa `'static`, que cumpre qualquer limite
/// entre lifetimes (`'b: 'a`), e um parâmetro de tipo com lifetime (`T: 'a`) fica recusado.
fn type_params(generics: &syn::Generics) -> syn::Result<(Vec<&syn::Ident>, Vec<&syn::Lifetime>)> {
    let refuse = |span: &dyn quote::ToTokens| {
        syn::Error::new_spanned(
            span,
            format!(
                "{UNSUPPORTED} `#[derive(Contract)]` aceita só lifetimes e parâmetros de tipo sem limites (`struct Page<'a, T>`), sem `const`; ponha os limites (`T: Serialize`) nos `impl`, não na definição"
            ),
        )
    };
    if let Some(clause) = &generics.where_clause {
        return Err(refuse(clause));
    }
    let mut params = Vec::new();
    let mut lifetimes = Vec::new();
    for param in &generics.params {
        match param {
            syn::GenericParam::Type(t) if t.bounds.is_empty() && t.default.is_none() => params.push(&t.ident),
            syn::GenericParam::Lifetime(l) => lifetimes.push(&l.lifetime),
            other => return Err(refuse(other)),
        }
    }
    Ok((params, lifetimes))
}

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let (params, lifetimes) = type_params(&input.generics)?;
    let container = container_opts(&input.attrs)?;
    let ident = &input.ident;
    let plain = syn::ext::IdentExt::unraw(ident).to_string();
    let name = container.ts_name.clone().unwrap_or_else(|| plain.clone());
    let header = if params.is_empty() {
        name.clone()
    } else {
        let list: Vec<String> = params.iter().map(|p| syn::ext::IdentExt::unraw(*p).to_string()).collect();
        format!("{name}<{}>", list.join(", "))
    };
    let docs = doc_comment(&input.attrs, "", None);
    let meta = Meta { ident, name, header, plain, params, lifetimes, description: opt_str(doc_text(&input.attrs)) };
    let (body, schema) = match &input.data {
        Data::Struct(data) => {
            if container.tag.is_some() || container.content.is_some() || container.untagged {
                return Err(syn::Error::new_spanned(
                    ident,
                    format!(
                        "{UNSUPPORTED} `#[serde(tag)]`, `content` e `untagged` numa struct ainda não são traduzidos para TypeScript; use-os num enum"
                    ),
                ));
            }
            (struct_body(&meta.header, &data.fields, &container, &docs)?, struct_schema(&data.fields, &container)?)
        }
        Data::Enum(data) => {
            let tagging = match (&container.tag, &container.content, container.untagged) {
                (None, None, false) => Tagging::External,
                (Some(tag), None, false) => Tagging::Internal(tag),
                (Some(tag), Some(content), false) => Tagging::Adjacent(tag, content),
                (None, None, true) => Tagging::Untagged,
                _ => {
                    return Err(syn::Error::new_spanned(
                        ident,
                        "`content` exige `tag`, e `untagged` não se combina com `tag` nem com `content` (como no serde)",
                    ));
                }
            };
            let all_unit = data.variants.iter().all(|v| matches!(v.fields, Fields::Unit));
            if !(all_unit && matches!(tagging, Tagging::External)) {
                return enum_with_data(&meta, data, &container, &tagging, &docs);
            }
            let mut variants = Vec::new();
            let mut values = Vec::new();
            let mut variant_docs = Vec::new();
            for v in &data.variants {
                let opts = field_opts(&v.attrs, Place::Variant)?;
                if opts.skip {
                    continue;
                }
                let variant = syn::ext::IdentExt::unraw(&v.ident).to_string();
                let rendered = opts.rename.unwrap_or_else(|| rename_variant(&variant, container.rename_all.as_deref()));
                variants.push(ts_string(&rendered));
                variant_docs.push(doc_comment(&v.attrs, "  ", None));
                values.push(rendered);
            }
            let decl = if variant_docs.iter().all(String::is_empty) {
                let union = if variants.is_empty() { "never".to_owned() } else { variants.join(" | ") };
                format!("{docs}export type {} = {union};", meta.header)
            } else {
                // Uma variante documentada (ADR 0294): uma linha por variante, com o JSDoc acima.
                let lines: String =
                    variants.iter().zip(&variant_docs).map(|(v, doc)| format!("\n{doc}  | {v}")).collect();
                format!("{docs}export type {} ={lines};", meta.header)
            };
            let schema = if values.is_empty() {
                quote! { ::rors::__private::contract::serde_json::json!({ "not": {} }) }
            } else {
                quote! { ::rors::__private::contract::schema::string_enum(&[#(#values),*]) }
            };
            (quote! { #decl.to_owned() }, schema)
        }
        Data::Union(u) => {
            return Err(syn::Error::new_spanned(
                u.union_token,
                format!("{UNSUPPORTED} `#[derive(Contract)]` não aceita `union`"),
            ));
        }
    };
    Ok(finish(&meta, &body, &schema))
}

/// Os `impl` de `TsType` e `Contract` e o registro no slice `CONTRACTS`.
///
/// Num tipo genérico (ADR 0272), `ts_type` leva os argumentos (`Page<Product>`) e o JSON Schema
/// vem inline, com o esquema de cada argumento: os `components` do OpenAPI não têm genéricos.
/// O registro usa um marcador por parâmetro, cujo TypeScript é o próprio nome (`T`), e a
/// declaração sai como `export interface Page<T>`.
fn finish(meta: &Meta<'_>, body: &TokenStream, schema: &TokenStream) -> TokenStream {
    let Meta { ident, name, plain, params, lifetimes, description, .. } = meta;
    // Sem trocar a caixa: `Foo` e `FOO` no mesmo módulo geram statics diferentes.
    let static_name = format_ident!("__RORS_CONTRACT_{}", plain);
    let ident_str = plain;
    let markers: Vec<syn::Ident> = params
        .iter()
        .map(|p| format_ident!("__RorsContractParam_{}_{}", plain, syn::ext::IdentExt::unraw(*p).to_string()))
        .collect();
    let marker_names: Vec<String> = params.iter().map(|p| syn::ext::IdentExt::unraw(*p).to_string()).collect();
    let names = lifetimes;
    let statics = names.iter().map(|_| quote! { 'static });
    let (impl_generics, ty_generics, registered, ts_type, json_schema) = if params.is_empty() {
        let (impl_generics, ty_generics, registered) = if names.is_empty() {
            (quote! {}, quote! {}, quote! { #ident })
        } else {
            (quote! { <#(#names),*> }, quote! { <#(#names),*> }, quote! { #ident<#(#statics),*> })
        };
        (
            impl_generics,
            ty_generics,
            registered,
            quote! { ::std::borrow::ToOwned::to_owned(#name) },
            quote! { ::rors::__private::contract::schema::reference(#name) },
        )
    } else {
        (
            quote! { <#(#names,)* #(#params: ::rors::__private::contract::TsType),*> },
            quote! { <#(#names,)* #(#params),*> },
            quote! { #ident<#(#statics,)* #(#markers),*> },
            quote! {
                ::std::format!(
                    "{}<{}>",
                    #name,
                    [#(<#params as ::rors::__private::contract::TsType>::ts_type()),*].join(", ")
                )
            },
            quote! { <Self as ::rors::__private::contract::Contract>::schema() },
        )
    };
    quote! {
        #(
            #[doc(hidden)]
            #[allow(non_camel_case_types, reason = "marcador gerado para o parâmetro do tipo genérico")]
            struct #markers;

            impl ::rors::__private::contract::TsType for #markers {
                fn ts_type() -> ::std::string::String {
                    ::std::borrow::ToOwned::to_owned(#marker_names)
                }

                fn json_schema() -> ::rors::__private::contract::serde_json::Value {
                    ::rors::__private::contract::serde_json::json!({})
                }
            }
        )*

        impl #impl_generics ::rors::__private::contract::TsType for #ident #ty_generics {
            fn ts_type() -> ::std::string::String {
                #ts_type
            }

            fn json_schema() -> ::rors::__private::contract::serde_json::Value {
                #json_schema
            }
        }

        impl #impl_generics ::rors::__private::contract::Contract for #ident #ty_generics {
            const NAME: &'static str = #name;

            fn declaration() -> ::std::string::String {
                #body
            }

            fn schema() -> ::rors::__private::contract::serde_json::Value {
                let schema = #schema;
                match #description {
                    ::core::option::Option::Some(text) => ::rors::__private::contract::schema::describe(schema, text),
                    ::core::option::Option::None => schema,
                }
            }
        }

        #[::rors::__private::contract::linkme::distributed_slice(::rors::__private::contract::CONTRACTS)]
        #[linkme(crate = ::rors::__private::contract::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir do tipo")]
        static #static_name: ::rors::__private::contract::ContractDef = ::rors::__private::contract::ContractDef {
            name: #name,
            rust_path: ::core::concat!(::core::module_path!(), "::", #ident_str),
            declaration: <#registered as ::rors::__private::contract::Contract>::declaration,
            schema: <#registered as ::rors::__private::contract::Contract>::schema,
        };
    }
}

/// Um enum com dados (ou com etiqueta): uma união TypeScript com uma linha por variante e o
/// `oneOf` (`anyOf` no `untagged`) do JSON Schema, como o serde escreve cada variante.
fn enum_with_data(
    meta: &Meta<'_>,
    data: &syn::DataEnum,
    container: &Container,
    tagging: &Tagging<'_>,
    docs: &str,
) -> syn::Result<TokenStream> {
    let ts_of = |ty: &syn::Type| quote! { <#ty as ::rors::__private::contract::TsType>::ts_type() };
    let schema_of = |ty: &syn::Type| quote! { <#ty as ::rors::__private::contract::TsType>::json_schema() };
    let mut ts = Vec::new();
    let mut schemas = Vec::new();
    // O JSDoc de cada variante, acima da sua linha na união (ADR 0294).
    let mut docs_of_variants: Vec<String> = Vec::new();
    for v in &data.variants {
        let opts = field_opts(&v.attrs, Place::Variant)?;
        if opts.skip {
            continue;
        }
        let raw = syn::ext::IdentExt::unraw(&v.ident).to_string();
        let variant = opts.rename.unwrap_or_else(|| rename_variant(&raw, container.rename_all.as_deref()));
        let variant_ts = ts_string(&variant);
        // Os dados da variante: o TypeScript (expressão `String`) e o esquema.
        let mut members: Vec<(String, TokenStream, TokenStream)> = Vec::new();
        let payload = match &v.fields {
            Fields::Unit => None,
            Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                let ty = f.unnamed.first().map(|f| &f.ty);
                ty.map(|ty| (ts_of(ty), schema_of(ty), true))
            }
            Fields::Unnamed(f) => {
                if matches!(tagging, Tagging::Internal(_)) {
                    return Err(syn::Error::new_spanned(
                        v,
                        "o serde não aceita variante de tupla num enum com `tag` sem `content`",
                    ));
                }
                let types: Vec<&syn::Type> = f.unnamed.iter().map(|f| &f.ty).collect();
                let parts = types.iter().map(|t| ts_of(t));
                let items = types.iter().map(|t| schema_of(t));
                Some((
                    quote! { ::std::format!("[{}]", [#(#parts),*].join(", ")) },
                    quote! { ::rors::__private::contract::schema::tuple(::std::vec![#(#items),*]) },
                    false,
                ))
            }
            Fields::Named(f) => {
                for field in &f.named {
                    let fopts = field_opts(&field.attrs, Place::Field)?;
                    check_flatten(field, &fopts, false)?;
                    check_deprecated(&fopts, true)?;
                    if fopts.skip {
                        continue;
                    }
                    let Some(fident) = &field.ident else { continue };
                    let key = fopts.rename.unwrap_or_else(|| syn::ext::IdentExt::unraw(fident).to_string());
                    let head = format!(
                        "{}{}{}: ",
                        inline_doc(&field.attrs, fopts.deprecated.as_deref()),
                        ts_key(&key),
                        if fopts.optional { "?" } else { "" }
                    );
                    let ty_ts = ts_of(&field.ty);
                    let ty_schema = deprecate(schema_of(&field.ty), fopts.deprecated.is_some());
                    let required = !fopts.optional;
                    let description = opt_str(doc_text(&field.attrs));
                    members.push((
                        key.clone(),
                        quote! { ::std::format!("{}{}", #head, #ty_ts) },
                        quote! {
                            ::rors::__private::contract::schema::Property {
                                name: #key,
                                schema: #ty_schema,
                                required: #required,
                                description: #description,
                            }
                        },
                    ));
                }
                None
            }
        };
        let named = matches!(v.fields, Fields::Named(_));
        let member_ts: Vec<&TokenStream> = members.iter().map(|(_, t, _)| t).collect();
        let member_props: Vec<&TokenStream> = members.iter().map(|(_, _, p)| p).collect();
        // Objeto inline com os campos, depois de `lead` (a etiqueta, se houver).
        let object_ts = |lead: Option<String>| {
            let lead = lead.into_iter();
            quote! {{
                let parts: ::std::vec::Vec<::std::string::String> =
                    ::std::vec![#(::std::borrow::ToOwned::to_owned(#lead),)* #(#member_ts),*];
                if parts.is_empty() { ::std::string::String::from("{}") } else { ::std::format!("{{ {} }}", parts.join("; ")) }
            }}
        };
        let object_schema = |lead: Option<TokenStream>| {
            let lead = lead.into_iter();
            quote! {
                ::rors::__private::contract::schema::object(
                    ::std::vec![#(#lead,)* #(#member_props),*],
                    ::core::option::Option::None,
                )
            }
        };
        let tag_prop = |tag: &str| {
            let schema = quote! { ::rors::__private::contract::schema::const_string(#variant) };
            quote! {
                ::rors::__private::contract::schema::Property {
                    name: #tag,
                    schema: #schema,
                    required: true,
                    description: ::core::option::Option::None,
                }
            }
        };
        // Os dados como valor (sem etiqueta): objeto, newtype, tupla ou nada.
        let data_value = |payload: &Option<(TokenStream, TokenStream, bool)>| match payload {
            Some((t, sc, _)) => Some((t.clone(), sc.clone())),
            None if named => Some((object_ts(None), object_schema(None))),
            None => None,
        };
        let (variant_ts_expr, variant_schema) = match tagging {
            Tagging::External => match data_value(&payload) {
                None => (
                    quote! { ::std::borrow::ToOwned::to_owned(#variant_ts) },
                    quote! { ::rors::__private::contract::schema::const_string(#variant) },
                ),
                Some((t, sc)) => {
                    let head = format!("{{ {}: ", ts_key(&variant));
                    (
                        quote! { ::std::format!("{}{} }}", #head, #t) },
                        quote! {
                            ::rors::__private::contract::schema::object(
                                ::std::vec![::rors::__private::contract::schema::Property {
                                    name: #variant,
                                    schema: #sc,
                                    required: true,
                                    description: ::core::option::Option::None,
                                }],
                                ::core::option::Option::None,
                            )
                        },
                    )
                }
            },
            Tagging::Internal(tag) => {
                let lead = format!("{}: {variant_ts}", ts_key(tag));
                match &payload {
                    // Newtype: os campos do tipo de dentro ao lado da etiqueta.
                    Some((t, sc, true)) => {
                        let head = format!("{{ {lead} }} & ");
                        let tag_only = object_schema_tag_only(tag_prop(tag));
                        (
                            quote! { ::std::format!("({}{})", #head, #t) },
                            quote! { ::rors::__private::contract::schema::all_of(::std::vec![#tag_only, #sc]) },
                        )
                    }
                    _ => (object_ts(Some(lead)), object_schema(Some(tag_prop(tag)))),
                }
            }
            Tagging::Adjacent(tag, content) => {
                let lead = format!("{}: {variant_ts}", ts_key(tag));
                match data_value(&payload) {
                    None => {
                        let text = format!("{{ {lead} }}");
                        (quote! { ::std::borrow::ToOwned::to_owned(#text) }, object_schema_tag_only(tag_prop(tag)))
                    }
                    Some((t, sc)) => {
                        let head = format!("{{ {lead}; {}: ", ts_key(content));
                        let content_prop = quote! {
                            ::rors::__private::contract::schema::Property {
                                name: #content,
                                schema: #sc,
                                required: true,
                                description: ::core::option::Option::None,
                            }
                        };
                        let tp = tag_prop(tag);
                        (
                            quote! { ::std::format!("{}{} }}", #head, #t) },
                            quote! {
                                ::rors::__private::contract::schema::object(
                                    ::std::vec![#tp, #content_prop],
                                    ::core::option::Option::None,
                                )
                            },
                        )
                    }
                }
            }
            Tagging::Untagged => match data_value(&payload) {
                None => (
                    quote! { ::std::borrow::ToOwned::to_owned("null") },
                    quote! { ::rors::__private::contract::serde_json::json!({ "type": "null" }) },
                ),
                Some((t, sc)) => (t, sc),
            },
        };
        ts.push(variant_ts_expr);
        docs_of_variants.push(doc_comment(&v.attrs, "  ", None));
        schemas.push(match doc_text(&v.attrs) {
            Some(text) => quote! { ::rors::__private::contract::schema::describe(#variant_schema, #text) },
            None => variant_schema,
        });
    }
    let prefix = format!("{docs}export type {} =", meta.header);
    let count = docs_of_variants.len();
    let body = quote! {{
        let variants: ::std::vec::Vec<::std::string::String> = ::std::vec![#(#ts),*];
        let docs: [&str; #count] = [#(#docs_of_variants),*];
        if variants.is_empty() {
            ::std::format!("{} never;", #prefix)
        } else {
            let lines: ::std::vec::Vec<::std::string::String> =
                variants.iter().zip(docs).map(|(v, doc)| ::std::format!("\n{doc}  | {v}")).collect();
            ::std::format!("{}{};", #prefix, lines.concat())
        }
    }};
    let combine = if matches!(tagging, Tagging::Untagged) {
        quote! { any_of }
    } else {
        quote! { one_of }
    };
    let schema = if schemas.is_empty() {
        quote! { ::rors::__private::contract::serde_json::json!({ "not": {} }) }
    } else {
        quote! { ::rors::__private::contract::schema::#combine(::std::vec![#(#schemas),*]) }
    };
    Ok(finish(meta, &body, &schema))
}

/// Objeto só com a etiqueta.
fn object_schema_tag_only(tag_prop: TokenStream) -> TokenStream {
    quote! { ::rors::__private::contract::schema::object(::std::vec![#tag_prop], ::core::option::Option::None) }
}

/// A expressão (`serde_json::Value`) que monta o JSON Schema de uma struct, como o serde a escreve.
fn struct_schema(fields: &Fields, container: &Container) -> syn::Result<TokenStream> {
    let schema_of = |ty: &syn::Type| quote! { <#ty as ::rors::__private::contract::TsType>::json_schema() };
    let mut kept = Vec::new();
    let mut flat = Vec::new();
    for field in fields {
        let opts = field_opts(&field.attrs, Place::Field)?;
        if opts.skip {
            continue;
        }
        if opts.flatten {
            flat.push(flat_schema(&field.ty));
        } else {
            kept.push((field, opts));
        }
    }
    let tuple = |types: Vec<&syn::Type>| {
        let schemas = types.into_iter().map(schema_of);
        quote! { ::rors::__private::contract::schema::tuple(::std::vec![#(#schemas),*]) }
    };
    Ok(match fields {
        // O erro de `transparent` com mais de um campo sai do `struct_body`.
        _ if container.transparent => match kept.as_slice() {
            [(field, _)] => schema_of(&field.ty),
            _ => quote! { ::rors::__private::contract::serde_json::json!({}) },
        },
        Fields::Unit => quote! { ::rors::__private::contract::serde_json::json!({ "type": "null" }) },
        Fields::Unnamed(_) => match kept.as_slice() {
            [(field, _)] => schema_of(&field.ty),
            _ => tuple(kept.iter().map(|(f, _)| &f.ty).collect()),
        },
        Fields::Named(_) => {
            let mut props = Vec::new();
            for (field, opts) in kept {
                let Some(ident) = &field.ident else { continue };
                let raw = syn::ext::IdentExt::unraw(ident).to_string();
                let key = opts.rename.clone().unwrap_or_else(|| rename_field(&raw, container.rename_all.as_deref()));
                let schema = deprecate(schema_of(&field.ty), opts.deprecated.is_some());
                let required = !opts.optional;
                let description = opt_str(doc_text(&field.attrs));
                props.push(quote! {
                    ::rors::__private::contract::schema::Property {
                        name: #key,
                        schema: #schema,
                        required: #required,
                        description: #description,
                    }
                });
            }
            let own = quote! {
                ::rors::__private::contract::schema::object(::std::vec![#(#props),*], ::core::option::Option::None)
            };
            if flat.is_empty() {
                own
            } else {
                // `flatten`: os próprios campos e os de cada tipo achatado, ao mesmo tempo.
                quote! { ::rors::__private::contract::schema::all_of(::std::vec![#own, #(#flat),*]) }
            }
        }
    })
}

/// A expressão (`String`) que monta a declaração de uma struct.
fn struct_body(name: &str, fields: &Fields, container: &Container, docs: &str) -> syn::Result<TokenStream> {
    if container.transparent {
        // `#[serde(transparent)]`: o JSON é o do único campo não pulado.
        let mut kept = Vec::new();
        for field in fields {
            let opts = field_opts(&field.attrs, Place::Field)?;
            check_flatten(field, &opts, false)?;
            check_deprecated(&opts, false)?;
            if !opts.skip {
                kept.push(&field.ty);
            }
        }
        let [ty] = kept.as_slice() else {
            return Err(syn::Error::new_spanned(
                fields,
                "`#[serde(transparent)]` exige exatamente um campo serializado",
            ));
        };
        let prefix = format!("{docs}export type {name} = ");
        return Ok(
            quote! { ::std::format!("{}{};", #prefix, <#ty as ::rors::__private::contract::TsType>::ts_type()) },
        );
    }
    match fields {
        Fields::Unit => {
            let decl = format!("{docs}export type {name} = null;");
            Ok(quote! { #decl.to_owned() })
        }
        Fields::Unnamed(unnamed) => {
            let mut types = Vec::new();
            for f in &unnamed.unnamed {
                let opts = field_opts(&f.attrs, Place::Field)?;
                check_flatten(f, &opts, false)?;
                check_deprecated(&opts, false)?;
                if !opts.skip {
                    types.push(&f.ty);
                }
            }
            let prefix = format!("{docs}export type {name} = ");
            if let [ty] = types.as_slice() {
                // Newtype: o serde escreve só o valor de dentro.
                Ok(quote! { ::std::format!("{}{};", #prefix, <#ty as ::rors::__private::contract::TsType>::ts_type()) })
            } else {
                Ok(quote! {
                    ::std::format!(
                        "{}[{}];",
                        #prefix,
                        [#(<#types as ::rors::__private::contract::TsType>::ts_type()),*].join(", ")
                    )
                })
            }
        }
        Fields::Named(named) => {
            let mut lines = Vec::new();
            let mut flat = Vec::new();
            for field in &named.named {
                let opts = field_opts(&field.attrs, Place::Field)?;
                check_flatten(field, &opts, true)?;
                check_deprecated(&opts, true)?;
                if opts.skip {
                    continue;
                }
                if opts.flatten {
                    flat.push(flat_ts(&field.ty));
                    continue;
                }
                let Some(ident) = &field.ident else { continue };
                let raw = syn::ext::IdentExt::unraw(ident).to_string();
                let key = opts.rename.unwrap_or_else(|| rename_field(&raw, container.rename_all.as_deref()));
                let doc = doc_comment(&field.attrs, "  ", opts.deprecated.as_deref());
                let head = format!("{doc}  {}{}: ", ts_key(&key), if opts.optional { "?" } else { "" });
                let ty = &field.ty;
                lines.push(quote! {
                    out.push_str(#head);
                    out.push_str(&<#ty as ::rors::__private::contract::TsType>::ts_type());
                    out.push_str(";\n");
                });
            }
            if flat.is_empty() {
                let open = format!("{docs}export interface {name} {{\n");
                return Ok(quote! {{
                    let mut out = ::std::string::String::from(#open);
                    #(#lines)*
                    out.push('}');
                    out
                }});
            }
            // `flatten` (ADR 0271): uma interseção dos próprios campos com cada tipo achatado.
            let head = format!("{docs}export type {name} = ");
            let own = if lines.is_empty() {
                quote! { ::std::vec::Vec::<::std::string::String>::new() }
            } else {
                quote! {{
                    let mut out = ::std::string::String::from("{\n");
                    #(#lines)*
                    out.push('}');
                    ::std::vec![out]
                }}
            };
            Ok(quote! {{
                let mut parts: ::std::vec::Vec<::std::string::String> = #own;
                #(parts.push(#flat);)*
                ::std::format!("{}{};", #head, parts.join(" & "))
            }})
        }
    }
}

fn unsupported(meta: &syn::meta::ParseNestedMeta<'_>, place: &str) -> syn::Error {
    let name = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
    meta.error(format!(
        "{UNSUPPORTED} `#[serde({name})]` {place} muda o JSON de um jeito que `#[derive(Contract)]` ainda não traduz para TypeScript; remova o atributo ou declare um tipo de props sem ele"
    ))
}

fn is_any(meta: &syn::meta::ParseNestedMeta<'_>, names: &[&str]) -> bool {
    names.iter().any(|n| meta.path.is_ident(n))
}

fn container_opts(attrs: &[Attribute]) -> syn::Result<Container> {
    let mut c = Container::default();
    for attr in attrs {
        if attr.path().is_ident("serde") {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("rename_all") {
                    c.rename_all = serialize_value(&meta)?;
                } else if meta.path.is_ident("transparent") {
                    c.transparent = true;
                } else if meta.path.is_ident("tag") {
                    c.tag = Some(meta.value()?.parse::<LitStr>()?.value());
                } else if meta.path.is_ident("content") {
                    c.content = Some(meta.value()?.parse::<LitStr>()?.value());
                } else if meta.path.is_ident("untagged") {
                    c.untagged = true;
                } else if is_any(&meta, CONTAINER_IGNORED) {
                    skip_value(&meta)?;
                } else {
                    return Err(unsupported(&meta, "no tipo"));
                }
                Ok(())
            })?;
        } else if attr.path().is_ident("contract") {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("rename") {
                    let value: LitStr = meta.value()?.parse()?;
                    let name = value.value();
                    if !is_ts_ident(&name) {
                        return Err(syn::Error::new_spanned(value, "o nome TypeScript precisa ser um identificador"));
                    }
                    c.ts_name = Some(name);
                    Ok(())
                } else {
                    Err(meta.error("opção desconhecida em `#[contract(...)]`; use `rename = \"Nome\"`"))
                }
            })?;
        }
    }
    Ok(c)
}

/// Opções de um campo (ou de uma variante). Só o que está numa lista conhecida é aceito: um
/// atributo novo do serde não pode mudar o JSON sem o TypeScript acompanhar.
fn field_opts(attrs: &[Attribute], place: Place) -> syn::Result<FieldOpts> {
    let mut f = FieldOpts::default();
    let ignored = if place == Place::Field { FIELD_IGNORED } else { VARIANT_IGNORED };
    let where_ = if place == Place::Field { "no campo" } else { "na variante" };
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                if let Some(name) = serialize_value(&meta)? {
                    f.rename = Some(name);
                }
            } else if meta.path.is_ident("skip") || meta.path.is_ident("skip_serializing") {
                f.skip = true;
            } else if place == Place::Field && meta.path.is_ident("skip_serializing_if") {
                f.optional = true;
                skip_value(&meta)?;
            } else if place == Place::Field && meta.path.is_ident("flatten") {
                f.flatten = true;
            } else if is_any(&meta, ignored) {
                skip_value(&meta)?;
            } else {
                return Err(unsupported(&meta, where_));
            }
            Ok(())
        })?;
    }
    for attr in attrs.iter().filter(|a| a.path().is_ident("contract")) {
        if place == Place::Variant {
            return Err(syn::Error::new_spanned(
                attr,
                "`#[contract(...)]` numa variante não tem efeito; `deprecated` vai num campo (ADR 0336) e `rename` no tipo",
            ));
        }
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("deprecated") {
                return Err(meta.error(
                    "opção desconhecida em `#[contract(...)]` de um campo; use `deprecated` ou `deprecated = \"o que usar no lugar\"`",
                ));
            }
            if f.deprecated.is_some() {
                return Err(meta.error("`deprecated` repetido"));
            }
            let text = if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<LitStr>()?.value()
            } else {
                String::new()
            };
            f.deprecated = Some(text);
            f.deprecated_span = Some(syn::spanned::Spanned::span(&meta.path));
            Ok(())
        })?;
    }
    Ok(f)
}

/// `#[contract(deprecated)]` só num campo nomeado que aparece no JSON: numa tupla, num
/// newtype, num `transparent`, num campo pulado ou achatado não há chave para marcar.
fn check_deprecated(opts: &FieldOpts, named: bool) -> syn::Result<()> {
    let Some(span) = opts.deprecated_span else { return Ok(()) };
    let reason = if !named {
        Some("numa tupla, num newtype ou num `#[serde(transparent)]`")
    } else if opts.skip {
        Some("num campo com `#[serde(skip)]`, que não aparece no JSON")
    } else if opts.flatten {
        Some("num campo com `#[serde(flatten)]`; marque os campos do tipo achatado")
    } else {
        None
    };
    match reason {
        Some(text) => Err(syn::Error::new(span, format!("`#[contract(deprecated)]` não se aplica {text}"))),
        None => Ok(()),
    }
}

/// Confere um campo com `#[serde(flatten)]` (ADR 0271). Só numa struct com campos nomeados, sem
/// `skip_serializing_if` (que some com todos os campos sem o tipo dizer quando) e sem mapa. Um
/// `Option<T>` é aceito (ADR 0296): vira "todos os campos de `T` ou nenhum".
fn check_flatten(field: &syn::Field, opts: &FieldOpts, named_struct: bool) -> syn::Result<()> {
    if !opts.flatten || opts.skip {
        return Ok(());
    }
    let message = if !named_struct {
        Some("só numa struct com campos nomeados (não numa tupla, num newtype ou numa variante de enum)")
    } else if opts.optional {
        Some("junto de `skip_serializing_if`")
    } else if last_segment_is(&field.ty, "Option") && option_inner(&field.ty).is_none() {
        Some("num `Option` sem o tipo de dentro; escreva `Option<Tipo>`")
    } else if ["HashMap", "BTreeMap", "IndexMap"].iter().any(|m| last_segment_is(&field.ty, m)) {
        Some("num mapa: as chaves livres conflitariam, no TypeScript, com o tipo dos outros campos")
    } else {
        None
    };
    match message {
        Some(text) => Err(syn::Error::new_spanned(
            field,
            format!("{UNSUPPORTED} `#[serde(flatten)]` é traduzido para TypeScript {text}"),
        )),
        None => Ok(()),
    }
}

/// Se o último segmento do caminho do tipo é `name` (`Option`, `std::option::Option`).
/// O `T` de um `Option<T>` (pelo nome, como em [`last_segment_is`]).
fn option_inner(ty: &syn::Type) -> Option<&syn::Type> {
    let syn::Type::Path(p) = ty else { return None };
    let last = p.path.segments.last().filter(|s| s.ident == "Option")?;
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else { return None };
    match args.args.first() {
        Some(syn::GenericArgument::Type(inner)) if args.args.len() == 1 => Some(inner),
        _ => None,
    }
}

/// O TypeScript de um tipo achatado: num `Option<T>` (ADR 0296), ou todos os campos de `T` ou
/// nenhum, como o serde escreve.
fn flat_ts(ty: &syn::Type) -> TokenStream {
    match option_inner(ty) {
        Some(inner) => quote! {{
            let inner = <#inner as ::rors::__private::contract::TsType>::ts_type();
            ::std::format!("({inner} | {{ [K in keyof {inner}]?: never }})")
        }},
        None => quote! { <#ty as ::rors::__private::contract::TsType>::ts_type() },
    }
}

/// O JSON Schema de um tipo achatado: num `Option<T>`, o de `T` ou nenhum campo dele, que o
/// JSON Schema não sabe dizer sem conhecer os campos; fica o `anyOf` com o esquema vazio.
fn flat_schema(ty: &syn::Type) -> TokenStream {
    match option_inner(ty) {
        Some(inner) => quote! {
            ::rors::__private::contract::schema::any_of(::std::vec![
                <#inner as ::rors::__private::contract::TsType>::json_schema(),
                ::rors::__private::contract::serde_json::json!({}),
            ])
        },
        None => quote! { <#ty as ::rors::__private::contract::TsType>::json_schema() },
    }
}

fn last_segment_is(ty: &syn::Type, name: &str) -> bool {
    match ty {
        syn::Type::Path(p) => p.path.segments.last().is_some_and(|s| s.ident == name),
        _ => false,
    }
}

/// `rename = "x"` ou `rename(serialize = "x", deserialize = "y")`: o nome usado ao
/// serializar; `None` se só a leitura for renomeada.
fn serialize_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<Option<String>> {
    if meta.input.peek(syn::Token![=]) {
        let value: LitStr = meta.value()?.parse()?;
        return Ok(Some(value.value()));
    }
    let mut found = None;
    meta.parse_nested_meta(|inner| {
        let value: LitStr = inner.value()?.parse()?;
        if inner.path.is_ident("serialize") {
            found = Some(value.value());
        }
        Ok(())
    })?;
    Ok(found)
}

/// Consome o valor de uma opção do serde que não muda o JSON gerado.
fn skip_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _: syn::Expr = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let content;
        syn::parenthesized!(content in meta.input);
        let _: TokenStream = content.parse()?;
    }
    Ok(())
}

/// Os `///` do item como JSDoc, com `@deprecated` no fim quando `deprecated` é `Some`
/// (ADR 0336).
fn doc_comment(attrs: &[Attribute], indent: &str, deprecated: Option<&str>) -> String {
    let mut lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => {
                    Some(s.value().trim().replace("*/", "*\\/"))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    if let Some(text) = deprecated {
        lines.push(deprecated_tag(text));
    }
    if lines.iter().all(String::is_empty) {
        return String::new();
    }
    let mut out = format!("{indent}/**\n");
    for line in lines {
        out.push_str(&format!("{indent} *{}{line}\n", if line.is_empty() { "" } else { " " }));
    }
    out.push_str(&format!("{indent} */\n"));
    out
}

/// Os `///` de um campo dentro de um objeto inline, numa linha só (`/** texto */ `), ou nada.
fn inline_doc(attrs: &[Attribute], deprecated: Option<&str>) -> String {
    let text = doc_text(attrs).unwrap_or_default();
    let mut line: Vec<String> =
        text.split('\n').map(str::trim).filter(|l| !l.is_empty()).map(|l| l.replace("*/", "*\\/")).collect();
    if let Some(note) = deprecated {
        line.push(deprecated_tag(note));
    }
    if line.is_empty() {
        return String::new();
    }
    format!("/** {} */ ", line.join(" "))
}

/// `@deprecated` com a nota numa linha só, sem um `*/` que fecharia o comentário.
fn deprecated_tag(note: &str) -> String {
    let note: Vec<&str> = note.split(char::is_control).map(str::trim).filter(|s| !s.is_empty()).collect();
    if note.is_empty() {
        "@deprecated".to_owned()
    } else {
        format!("@deprecated {}", note.join(" ").replace("*/", "*\\/"))
    }
}

/// O texto da documentação (`///`), para o `description` do JSON Schema.
pub(crate) fn doc_text(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let text = lines.join("\n").trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// O esquema com `deprecated: true` quando o campo é depreciado (ADR 0336).
fn deprecate(schema: TokenStream, deprecated: bool) -> TokenStream {
    if deprecated {
        quote! { ::rors::__private::contract::schema::deprecated(#schema) }
    } else {
        schema
    }
}

/// `Some("texto")` ou `None`, como expressão.
fn opt_str(text: Option<String>) -> TokenStream {
    match text {
        Some(t) => quote! { ::core::option::Option::Some(#t) },
        None => quote! { ::core::option::Option::None },
    }
}

fn is_ts_ident(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn ts_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn ts_key(name: &str) -> String {
    if is_ts_ident(name) { name.to_owned() } else { ts_string(name) }
}

/// `rename_all` do serde aplicado a um campo (escrito em snake_case).
fn rename_field(field: &str, rule: Option<&str>) -> String {
    let pascal = || {
        field
            .split('_')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            })
            .collect::<String>()
    };
    match rule {
        Some("UPPERCASE" | "SCREAMING_SNAKE_CASE") => field.to_ascii_uppercase(),
        Some("PascalCase") => pascal(),
        Some("camelCase") => {
            let p = pascal();
            let mut c = p.chars();
            c.next().map(|f| f.to_ascii_lowercase().to_string() + c.as_str()).unwrap_or_default()
        }
        Some("kebab-case") => field.replace('_', "-"),
        Some("SCREAMING-KEBAB-CASE") => field.to_ascii_uppercase().replace('_', "-"),
        _ => field.to_owned(),
    }
}

/// `rename_all` do serde aplicado a uma variante (escrita em PascalCase).
fn rename_variant(variant: &str, rule: Option<&str>) -> String {
    let snake = || {
        let mut out = String::new();
        for (i, c) in variant.chars().enumerate() {
            // Como o serde: qualquer maiúscula (inclusive acentuada) separa palavras.
            if c.is_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    };
    match rule {
        Some("lowercase") => variant.to_ascii_lowercase(),
        Some("UPPERCASE") => variant.to_ascii_uppercase(),
        Some("camelCase") => {
            let mut c = variant.chars();
            c.next().map(|f| f.to_ascii_lowercase().to_string() + c.as_str()).unwrap_or_default()
        }
        Some("snake_case") => snake(),
        Some("SCREAMING_SNAKE_CASE") => snake().to_ascii_uppercase(),
        Some("kebab-case") => snake().replace('_', "-"),
        Some("SCREAMING-KEBAB-CASE") => snake().to_ascii_uppercase().replace('_', "-"),
        _ => variant.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(src: &str) -> String {
        let input: DeriveInput = syn::parse_str(src).unwrap();
        expand(&input).err().map(|e| e.to_string()).unwrap_or_default()
    }

    /// ADR 0336: `#[contract(deprecated)]` só num campo nomeado que aparece no JSON, uma vez, sem
    /// outras opções; numa variante, nada.
    #[test]
    fn contract_deprecated_is_accepted_only_on_named_fields_in_the_json() {
        assert_eq!(error_of("struct A { #[contract(deprecated)] a: u32, #[contract(deprecated = \"x\")] b: u32 }"), "");
        assert_eq!(error_of("enum E { V { #[contract(deprecated)] a: u32 } }"), "");
        for (src, expected) in [
            ("struct A(#[contract(deprecated)] u32);", "numa tupla"),
            ("struct A(u32, #[contract(deprecated)] u32);", "numa tupla"),
            ("#[serde(transparent)] struct A { #[contract(deprecated)] a: u32 }", "transparent"),
            ("struct A { #[serde(skip)] #[contract(deprecated)] a: u32 }", "skip"),
            ("struct A { #[serde(flatten)] #[contract(deprecated)] a: B }", "flatten"),
            ("struct A { #[contract(deprecated, deprecated)] a: u32 }", "repetido"),
            ("struct A { #[contract(rename = \"b\")] a: u32 }", "opção desconhecida"),
            ("enum E { #[contract(deprecated)] V }", "numa variante"),
        ] {
            assert!(error_of(src).contains(expected), "{src}: {}", error_of(src));
        }
    }

    #[test]
    fn deprecated_tags_stay_on_one_line_without_closing_the_comment() {
        assert_eq!(deprecated_tag(""), "@deprecated");
        assert_eq!(deprecated_tag("Use `b`.\nSai */ logo"), "@deprecated Use `b`. Sai *\\/ logo");
        let attrs: Vec<Attribute> = vec![syn::parse_quote!(#[doc = " Valor."])];
        assert_eq!(inline_doc(&attrs, Some("x")), "/** Valor. @deprecated x */ ");
        assert_eq!(inline_doc(&[], Some("")), "/** @deprecated */ ");
        assert_eq!(doc_comment(&[], "  ", Some("")), "  /**\n   * @deprecated\n   */\n");
    }

    #[test]
    fn unsupported_shapes_are_compile_errors_with_a_code() {
        for src in [
            "union U { a: u32 }",
            "#[serde(tag = \"type\")] struct A { a: u32 }",
            "#[serde(untagged)] struct A { a: u32 }",
        ] {
            assert!(error_of(src).contains("RORS-CONTRACT-005"), "{src}: {}", error_of(src));
        }
        // Enums com dados, nas quatro formas do serde (ADR 0270).
        for src in [
            "enum E { A(u32), B { x: u32 }, C(u32, String), D }",
            "#[serde(tag = \"type\")] enum E { A, B { x: u32 }, C(Inner) }",
            "#[serde(tag = \"t\", content = \"c\")] enum E { A, B(u32, u32), C { x: u32 } }",
            "#[serde(untagged)] enum E { A(u32), B { x: u32 }, C }",
        ] {
            assert!(error_of(src).is_empty(), "{src}: {}", error_of(src));
        }
        // `flatten` (ADR 0271): aceito numa struct com campos nomeados, com um tipo que sempre
        // escreve os próprios campos.
        assert!(error_of("struct A { a: u32, #[serde(flatten)] b: B, #[serde(flatten)] c: C }").is_empty());
        assert!(error_of("struct A { #[serde(flatten, skip)] b: Option<B> }").is_empty(), "pulado");
        for (src, expected) in [
            ("struct A { #[serde(flatten)] b: Option }", "num `Option` sem o tipo"),
            ("struct A { #[serde(flatten)] b: std::collections::BTreeMap<String, u32> }", "num mapa"),
            ("struct A { #[serde(flatten)] b: HashMap<String, u32> }", "num mapa"),
            ("struct A { #[serde(flatten, skip_serializing_if = \"x\")] b: B }", "skip_serializing_if"),
            ("struct A(#[serde(flatten)] B);", "campos nomeados"),
            ("enum E { A { #[serde(flatten)] b: B } }", "campos nomeados"),
        ] {
            let error = error_of(src);
            assert!(error.contains("RORS-CONTRACT-005") && error.contains(expected), "{src}: {error}");
        }
        // Genéricos (ADR 0272): só parâmetros de tipo sem limites na definição.
        assert!(error_of("struct Page<T> { items: Vec<T>, total: u64 }").is_empty());
        assert!(error_of("#[serde(tag = \"t\")] enum E<A, B> { X { a: A }, Y { b: B } }").is_empty());
        // Lifetimes (ADR 0297), também com limite entre eles e junto de um parâmetro de tipo.
        assert!(error_of("struct A<'a> { a: &'a str }").is_empty());
        assert!(error_of("struct A<'a, 'b: 'a, T> { a: &'a str, b: &'b T }").is_empty());
        for src in [
            "struct A<T: Clone> { a: T }",
            "struct A<T> where T: Clone { a: T }",
            "struct A<'a, T: 'a> { a: &'a T }",
            "struct A<const N: usize> { a: [u8; N] }",
            "struct A<T = u32> { a: T }",
        ] {
            let error = error_of(src);
            assert!(error.contains("RORS-CONTRACT-005") && error.contains("sem limites"), "{src}: {error}");
        }
        // Combinações que o serde também recusa.
        for (src, expected) in [
            ("#[serde(content = \"c\")] enum E { A(u32) }", "`content` exige `tag`"),
            ("#[serde(tag = \"t\", untagged)] enum E { A(u32) }", "`untagged` não se combina"),
            ("#[serde(tag = \"t\")] enum E { A(u32, u32) }", "variante de tupla"),
        ] {
            assert!(error_of(src).contains(expected), "{src}: {}", error_of(src));
        }
        assert!(error_of("#[contract(rename = \"não-é-ident\")] struct A;").contains("identificador"));
        assert!(error_of("#[contract(outro)] struct A;").contains("opção desconhecida"));
        assert!(error_of("#[serde(rename_all = \"camelCase\", deny_unknown_fields)] struct A { #[serde(default, rename(serialize = \"b\", deserialize = \"c\"))] a: u32 }").is_empty());
        // Atributos que mudam o JSON e ainda não são traduzidos: erro, nunca TypeScript errado.
        for src in [
            "#[serde(into = \"String\")] struct A { a: u32 }",
            "#[serde(remote = \"X\")] struct A { a: u32 }",
            "struct A { #[serde(serialize_with = \"f\")] a: u32 }",
            "struct A { #[serde(with = \"m\")] a: u32 }",
            "struct A { #[serde(getter = \"f\")] a: u32 }",
            "enum E { #[serde(untagged)] A }",
            "struct A { #[serde(atributo_futuro)] a: u32 }",
        ] {
            assert!(error_of(src).contains("RORS-CONTRACT-005"), "{src}: {}", error_of(src));
        }
        assert!(
            error_of("#[serde(rename(deserialize = \"x\"))] struct A { #[serde(rename(deserialize = \"y\"))] a: u32 }")
                .is_empty()
        );
        assert!(error_of("#[serde(transparent)] struct A { a: u32 }").is_empty());
        assert!(error_of("#[serde(transparent)] struct A { a: u32, b: u32 }").contains("exatamente um campo"));
        assert!(error_of("struct r#Tipo { r#type: u32 }").is_empty(), "identificador bruto");
    }

    #[test]
    fn inline_docs_join_the_lines_and_cannot_close_the_comment() {
        let attrs: Vec<Attribute> = vec![
            syn::parse_quote!(#[doc = " Primeira linha"]),
            syn::parse_quote!(#[doc = ""]),
            syn::parse_quote!(#[doc = " fecha */ cedo"]),
        ];
        assert_eq!(inline_doc(&attrs, None), "/** Primeira linha fecha *\\/ cedo */ ");
        assert_eq!(inline_doc(&[], None), "");
    }

    #[test]
    fn serde_rename_rules_match() {
        assert_eq!(rename_field("total_pages", Some("camelCase")), "totalPages");
        assert_eq!(rename_field("total_pages", Some("PascalCase")), "TotalPages");
        assert_eq!(rename_field("total_pages", Some("kebab-case")), "total-pages");
        assert_eq!(rename_field("total_pages", None), "total_pages");
        assert_eq!(rename_variant("InStock", Some("snake_case")), "in_stock");
        assert_eq!(rename_variant("InStock", Some("SCREAMING_SNAKE_CASE")), "IN_STOCK");
        assert_eq!(rename_variant("InStock", Some("camelCase")), "inStock");
        assert_eq!(rename_variant("InStock", Some("lowercase")), "instock");
        // Igual ao serde: `É` separa palavras, e só ASCII muda de caixa.
        assert_eq!(rename_variant("NãoÉ", Some("snake_case")), "não_É");
        assert_eq!(ts_key("a-b"), "\"a-b\"");
        assert_eq!(ts_string("a\"b\u{2028}"), "\"a\\\"b\\u2028\"");
    }
}
