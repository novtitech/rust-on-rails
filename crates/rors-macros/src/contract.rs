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
}

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            format!(
                "{UNSUPPORTED} `#[derive(Contract)]` ainda não aceita tipos genéricos: declare um tipo concreto para as props"
            ),
        ));
    }
    let container = container_opts(&input.attrs)?;
    let ident = &input.ident;
    let plain = syn::ext::IdentExt::unraw(ident).to_string();
    let name = container.ts_name.clone().unwrap_or_else(|| plain.clone());
    let docs = doc_comment(&input.attrs, "");
    let description = opt_str(doc_text(&input.attrs));
    let (body, schema) = match &input.data {
        Data::Struct(data) => {
            (struct_body(&name, &data.fields, &container, &docs)?, struct_schema(&data.fields, &container)?)
        }
        Data::Enum(data) => {
            let mut variants = Vec::new();
            let mut values = Vec::new();
            for v in &data.variants {
                if !matches!(v.fields, Fields::Unit) {
                    return Err(syn::Error::new_spanned(
                        v,
                        format!(
                            "{UNSUPPORTED} `#[derive(Contract)]` só aceita enums sem dados (viram uma união de textos); variantes com campos são planejadas"
                        ),
                    ));
                }
                let opts = field_opts(&v.attrs, Place::Variant)?;
                if opts.skip {
                    continue;
                }
                let variant = syn::ext::IdentExt::unraw(&v.ident).to_string();
                let rendered = opts.rename.unwrap_or_else(|| rename_variant(&variant, container.rename_all.as_deref()));
                variants.push(ts_string(&rendered));
                values.push(rendered);
            }
            let union = if variants.is_empty() { "never".to_owned() } else { variants.join(" | ") };
            let decl = format!("{docs}export type {name} = {union};");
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
    // Sem trocar a caixa: `Foo` e `FOO` no mesmo módulo geram statics diferentes.
    let static_name = format_ident!("__RORS_CONTRACT_{}", plain);
    let ident_str = plain;
    Ok(quote! {
        impl ::rors::__private::contract::TsType for #ident {
            fn ts_type() -> ::std::string::String {
                ::std::borrow::ToOwned::to_owned(#name)
            }

            fn json_schema() -> ::rors::__private::contract::serde_json::Value {
                ::rors::__private::contract::schema::reference(#name)
            }
        }

        impl ::rors::__private::contract::Contract for #ident {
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
            declaration: <#ident as ::rors::__private::contract::Contract>::declaration,
            schema: <#ident as ::rors::__private::contract::Contract>::schema,
        };
    })
}

/// A expressão (`serde_json::Value`) que monta o JSON Schema de uma struct, como o serde a escreve.
fn struct_schema(fields: &Fields, container: &Container) -> syn::Result<TokenStream> {
    let schema_of = |ty: &syn::Type| quote! { <#ty as ::rors::__private::contract::TsType>::json_schema() };
    let mut kept = Vec::new();
    for field in fields {
        let opts = field_opts(&field.attrs, Place::Field)?;
        if !opts.skip {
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
                let schema = schema_of(&field.ty);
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
            quote! { ::rors::__private::contract::schema::object(::std::vec![#(#props),*], ::core::option::Option::None) }
        }
    })
}

/// A expressão (`String`) que monta a declaração de uma struct.
fn struct_body(name: &str, fields: &Fields, container: &Container, docs: &str) -> syn::Result<TokenStream> {
    if container.transparent {
        // `#[serde(transparent)]`: o JSON é o do único campo não pulado.
        let mut kept = Vec::new();
        for field in fields {
            if !field_opts(&field.attrs, Place::Field)?.skip {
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
                if !field_opts(&f.attrs, Place::Field)?.skip {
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
            for field in &named.named {
                let opts = field_opts(&field.attrs, Place::Field)?;
                if opts.skip {
                    continue;
                }
                let Some(ident) = &field.ident else { continue };
                let raw = syn::ext::IdentExt::unraw(ident).to_string();
                let key = opts.rename.unwrap_or_else(|| rename_field(&raw, container.rename_all.as_deref()));
                let doc = doc_comment(&field.attrs, "  ");
                let head = format!("{doc}  {}{}: ", ts_key(&key), if opts.optional { "?" } else { "" });
                let ty = &field.ty;
                lines.push(quote! {
                    out.push_str(#head);
                    out.push_str(&<#ty as ::rors::__private::contract::TsType>::ts_type());
                    out.push_str(";\n");
                });
            }
            let open = format!("{docs}export interface {name} {{\n");
            Ok(quote! {{
                let mut out = ::std::string::String::from(#open);
                #(#lines)*
                out.push('}');
                out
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
            } else if is_any(&meta, ignored) {
                skip_value(&meta)?;
            } else {
                return Err(unsupported(&meta, where_));
            }
            Ok(())
        })?;
    }
    Ok(f)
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

/// Os `///` do item como JSDoc.
fn doc_comment(attrs: &[Attribute], indent: &str) -> String {
    let lines: Vec<String> = attrs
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

    #[test]
    fn unsupported_shapes_are_compile_errors_with_a_code() {
        for src in [
            "struct Page<T> { items: Vec<T> }",
            "struct A { #[serde(flatten)] b: B }",
            "enum E { A(u32) }",
            "#[serde(tag = \"type\")] enum E { A }",
            "union U { a: u32 }",
        ] {
            assert!(error_of(src).contains("RORS-CONTRACT-005"), "{src}: {}", error_of(src));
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
