//! `#[derive(RedactedDebug)]` (ADR 0191): um `Debug` que mostra `[FILTERED]` no lugar dos
//! campos sensíveis.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, Meta, parse_quote};

/// Partes do nome que marcam um campo como sensível sem `#[sensitive]` (docs/10 §10.2).
const SENSITIVE_NAMES: &[&str] = &["password", "token", "secret", "authorization", "api_key", "cpf", "card_number"];

/// Se o campo sai como `[FILTERED]`: `#[sensitive]`, ou um nome da lista sem
/// `#[sensitive(false)]`.
fn is_sensitive(field: &syn::Field) -> syn::Result<bool> {
    if let Some(attr) = field.attrs.iter().find(|a| a.path().is_ident("sensitive")) {
        return match &attr.meta {
            Meta::Path(_) => Ok(true),
            Meta::List(list) => match list.parse_args::<syn::LitBool>() {
                Ok(lit) => Ok(lit.value),
                Err(_) => Err(syn::Error::new_spanned(
                    attr,
                    "use `#[sensitive]` para esconder o campo ou `#[sensitive(false)]` para mostrá-lo",
                )),
            },
            Meta::NameValue(_) => Err(syn::Error::new_spanned(
                attr,
                "use `#[sensitive]` para esconder o campo ou `#[sensitive(false)]` para mostrá-lo",
            )),
        };
    }
    let name = field.ident.as_ref().map(ToString::to_string).unwrap_or_default().to_ascii_lowercase();
    Ok(SENSITIVE_NAMES.iter().any(|s| name.contains(s)))
}

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`#[derive(RedactedDebug)]` aceita structs; para um enum, escreva o `Debug` à mão",
        ));
    };
    let name = &input.ident;
    let label = name.to_string();
    let mut generics = input.generics.clone();
    for param in generics.type_params_mut() {
        param.bounds.push(parse_quote!(::core::fmt::Debug));
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let filtered = quote! { &::core::format_args!("[FILTERED]") };
    let body = match &data.fields {
        Fields::Named(fields) => {
            let mut entries = Vec::new();
            for field in &fields.named {
                let ident = field.ident.as_ref().ok_or_else(|| syn::Error::new_spanned(field, "campo sem nome"))?;
                let key = ident.to_string();
                let value = if is_sensitive(field)? {
                    filtered.clone()
                } else {
                    quote! { &self.#ident }
                };
                entries.push(quote! { .field(#key, #value) });
            }
            quote! { f.debug_struct(#label) #(#entries)* .finish() }
        }
        Fields::Unnamed(fields) => {
            let mut entries = Vec::new();
            for (i, field) in fields.unnamed.iter().enumerate() {
                let index = syn::Index::from(i);
                let value = if is_sensitive(field)? {
                    filtered.clone()
                } else {
                    quote! { &self.#index }
                };
                entries.push(quote! { .field(#value) });
            }
            quote! { f.debug_tuple(#label) #(#entries)* .finish() }
        }
        Fields::Unit => quote! { f.write_str(#label) },
    };
    Ok(quote! {
        impl #impl_generics ::core::fmt::Debug for #name #ty_generics #where_clause {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                #body
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_str(src: &str) -> String {
        let input: DeriveInput = syn::parse_str(src).expect("struct");
        expand(&input).map(|t| t.to_string()).unwrap_or_else(|e| format!("ERRO: {e}"))
    }

    #[test]
    fn sensitive_fields_and_names_are_filtered() {
        let out = expand_str(
            "struct User { email: String, password_hash: String, #[sensitive] phone: String, #[sensitive(false)] token_count: u32 }",
        );
        assert!(out.contains("field (\"email\" , & self . email)"), "{out}");
        assert!(out.contains("field (\"password_hash\" , & :: core :: format_args ! (\"[FILTERED]\"))"), "{out}");
        assert!(out.contains("field (\"phone\" , & :: core :: format_args ! (\"[FILTERED]\"))"), "{out}");
        assert!(out.contains("field (\"token_count\" , & self . token_count)"), "{out}");
    }

    #[test]
    fn tuples_generics_and_errors() {
        let out = expand_str("struct Cpf(#[sensitive] String);");
        assert!(out.contains("debug_tuple (\"Cpf\") . field (& :: core :: format_args ! (\"[FILTERED]\"))"), "{out}");
        let generic = expand_str("struct Wrap<T> { value: T }");
        assert!(generic.contains("T : :: core :: fmt :: Debug"), "{generic}");
        assert!(expand_str("enum E { A }").starts_with("ERRO: `#[derive(RedactedDebug)]` aceita structs"));
        assert!(expand_str("struct S { #[sensitive = \"x\"] a: u8 }").contains("`#[sensitive(false)]`"));
    }
}
