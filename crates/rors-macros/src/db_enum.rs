//! `#[derive(DbEnum)]` (ADR 0076): enum sem dados gravado como texto, o nome de cada variante
//! em snake_case.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields};

/// Os nomes que o `serde` aceita em `rename_all` e que mantêm o JSON igual ao banco.
const SAME_AS_DB: &str = "snake_case";

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(name, "`#[derive(DbEnum)]` vale só para enums sem dados"));
    };
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "`#[derive(DbEnum)]` não aceita genéricos"));
    }
    if data.variants.is_empty() {
        return Err(syn::Error::new_spanned(name, "o enum precisa de pelo menos uma variante"));
    }
    check_serde(&input.attrs, true)?;
    let mut idents = Vec::new();
    let mut values = Vec::new();
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(syn::Error::new_spanned(
                variant,
                "`#[derive(DbEnum)]` grava o nome da variante: use variantes sem dados",
            ));
        }
        check_serde(&variant.attrs, false)?;
        idents.push(&variant.ident);
        values.push(snake_case(&syn::ext::IdentExt::unraw(&variant.ident).to_string()));
    }
    let p = quote!(::rors::__private::record);
    Ok(quote! {
        impl #p::DbEnum for #name {
            const VALUES: &'static [&'static str] = &[#(#values),*];

            fn as_str(&self) -> &'static str {
                match self {
                    #(Self::#idents => #values,)*
                }
            }

            fn from_db_str(value: &str) -> ::core::option::Option<Self> {
                match value {
                    #(#values => ::core::option::Option::Some(Self::#idents),)*
                    _ => ::core::option::Option::None,
                }
            }
        }

        impl #p::enum_field::Sealed for #name {}

        impl #p::FieldType for #name {
            type Base = Self;
            const KIND: #p::enum_field::Kind = #p::enum_field::Kind::Text;

            fn into_param(self) -> #p::Param {
                #p::enum_field::param(&self)
            }

            fn decode(row: &#p::Row, column: &str) -> ::core::result::Result<Self, #p::enum_field::DecodeError> {
                #p::enum_field::decode(row, column)
            }
        }

        impl #p::ToParam for #name {
            fn to_param(&self) -> #p::Param {
                #p::enum_field::param(self)
            }
        }
    })
}

/// O JSON precisa ser igual ao banco: no enum, só `#[serde(rename_all = "snake_case")]`; nas
/// variantes, nenhum `rename`.
fn check_serde(attrs: &[syn::Attribute], container: bool) -> syn::Result<()> {
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        attr.parse_nested_meta(|meta| {
            if container && meta.path.is_ident("rename_all") {
                let value: syn::LitStr = meta.value()?.parse()?;
                if value.value() != SAME_AS_DB {
                    return Err(syn::Error::new(
                        value.span(),
                        format!("`#[derive(DbEnum)]` grava em snake_case: use `rename_all = \"{SAME_AS_DB}\"` para o JSON ser igual ao banco"),
                    ));
                }
            } else if meta.path.is_ident("rename") || meta.path.is_ident("alias") || meta.path.is_ident("rename_all") {
                return Err(meta.error("`#[derive(DbEnum)]` grava o nome da variante em snake_case: tire o `rename` para o JSON ser igual ao banco"));
            } else if meta.input.peek(syn::Token![=]) {
                let _: syn::Expr = meta.value()?.parse()?;
            } else if meta.input.peek(syn::token::Paren) {
                meta.parse_nested_meta(|inner| {
                    if inner.input.peek(syn::Token![=]) {
                        let _: syn::Expr = inner.value()?.parse()?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// `InReview` → `in_review`, `HTTPError` → `http_error`.
fn snake_case(ident: &str) -> String {
    let chars: Vec<char> = ident.chars().collect();
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j));
            let next = chars.get(i + 1);
            let boundary = prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit())
                || (prev.is_some_and(|p| p.is_uppercase()) && next.is_some_and(|n| n.is_lowercase()));
            if boundary {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(*c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(src: &str) -> String {
        let input: DeriveInput = syn::parse_str(src).expect("item");
        expand(&input).err().map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn variant_names_become_snake_case() {
        assert_eq!(snake_case("Draft"), "draft");
        assert_eq!(snake_case("InReview"), "in_review");
        assert_eq!(snake_case("HTTPError"), "http_error");
        assert_eq!(snake_case("V2Beta"), "v2_beta");
    }

    #[test]
    fn shapes_that_break_the_text_are_compile_errors() {
        for (src, needle) in [
            ("struct S;", "só para enums"),
            ("enum E {}", "pelo menos uma"),
            ("enum E { A(u8) }", "variantes sem dados"),
            ("enum E<T> { A }", "genéricos"),
            ("#[serde(rename_all = \"camelCase\")] enum E { A }", "snake_case"),
            ("enum E { #[serde(rename = \"x\")] A }", "tire o `rename`"),
        ] {
            assert!(error_of(src).contains(needle), "{src}: {}", error_of(src));
        }
        assert_eq!(error_of("#[serde(rename_all = \"snake_case\", deny_unknown_fields)] enum E { A }"), "");
    }
}
