//! `#[derive(Permission)]` (ADR 0379): enum sem dados com a chave estável de cada permissão em
//! `#[perm("orders.refund")]`, conferida na compilação.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, LitStr};

/// Maior chave aceita, em bytes: cabe numa coluna `string` sem surpresa.
const MAX_KEY_BYTES: usize = 100;

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(name, "`#[derive(Permission)]` vale só para enums sem dados"));
    };
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "`#[derive(Permission)]` não aceita genéricos"));
    }
    if data.variants.is_empty() {
        return Err(syn::Error::new_spanned(name, "o enum precisa de pelo menos uma permissão"));
    }
    let mut idents = Vec::new();
    let mut keys: Vec<LitStr> = Vec::new();
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(syn::Error::new_spanned(variant, "uma permissão é uma variante sem dados"));
        }
        let key = perm_key(variant)?;
        if let Some(first) = keys.iter().find(|k| k.value() == key.value()) {
            let mut err = syn::Error::new(key.span(), format!("a chave \"{}\" já foi usada", key.value()));
            err.combine(syn::Error::new(first.span(), "primeiro uso aqui"));
            return Err(err);
        }
        idents.push(&variant.ident);
        keys.push(key);
    }
    let indexes = 0..idents.len();
    Ok(quote! {
        impl ::rors::policy::Permission for #name {
            const ALL: &'static [Self] = &[#(Self::#idents),*];

            fn key(self) -> &'static str {
                match self {
                    #(Self::#idents => #keys,)*
                }
            }

            fn from_key(key: &str) -> ::core::option::Option<Self> {
                match key {
                    #(#keys => ::core::option::Option::Some(Self::#idents),)*
                    _ => ::core::option::Option::None,
                }
            }

            fn index(self) -> usize {
                match self {
                    #(Self::#idents => #indexes,)*
                }
            }
        }
    })
}

/// A chave de `#[perm("…")]`, obrigatória: o nome da variante pode mudar, a chave gravada no
/// banco não.
fn perm_key(variant: &syn::Variant) -> syn::Result<LitStr> {
    let mut found = None;
    for attr in variant.attrs.iter().filter(|a| a.path().is_ident("perm")) {
        if found.is_some() {
            return Err(syn::Error::new_spanned(attr, "`#[perm(..)]` repetido"));
        }
        let key: LitStr = attr
            .parse_args()
            .map_err(|e| syn::Error::new(e.span(), "esperado `#[perm(\"recurso.acao\")]`, com a chave entre aspas"))?;
        check_key(&key.value()).map_err(|msg| syn::Error::new(key.span(), msg))?;
        found = Some(key);
    }
    found.ok_or_else(|| {
        syn::Error::new_spanned(
            &variant.ident,
            format!(
                "falta a chave da permissão: `#[perm(\"recurso.acao\")]` em `{}`. A chave é o que fica gravado \
                 nos papéis; o nome da variante pode mudar, ela não",
                variant.ident
            ),
        )
    })
}

/// `recurso.acao`: dois ou mais trechos em snake_case minúsculo separados por ponto.
fn check_key(key: &str) -> Result<(), String> {
    if key.len() > MAX_KEY_BYTES {
        return Err(format!("a chave tem mais de {MAX_KEY_BYTES} bytes"));
    }
    let segments: Vec<&str> = key.split('.').collect();
    let valid = |s: &&str| {
        s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    if segments.len() < 2 || !segments.iter().all(valid) {
        return Err(format!(
            "chave de permissão inválida \"{key}\": use `recurso.acao`, trechos em snake_case minúsculo separados \
             por ponto (ex.: \"orders.refund\")"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::expand;

    fn run(input: proc_macro2::TokenStream) -> Result<String, String> {
        let input = syn::parse2(input).map_err(|e| e.to_string())?;
        expand(&input).map(|t| t.to_string()).map_err(|e| e.to_string())
    }

    #[test]
    fn keys_are_required_checked_and_unique() {
        let out = run(quote! {
            enum Perm {
                #[perm("orders.refund")]
                OrdersRefund,
                #[perm("admin.users_2.delete")]
                DeleteUsers,
            }
        })
        .expect("expande");
        assert!(
            out.contains("\"orders.refund\" => :: core :: option :: Option :: Some (Self :: OrdersRefund)"),
            "{out}"
        );
        assert!(out.contains("Self :: DeleteUsers => 1usize"), "{out}");

        let err = run(quote!(
            enum Perm {
                OrdersRefund,
            }
        ))
        .expect_err("sem chave");
        assert!(err.contains("falta a chave da permissão"), "{err}");
        for bad in ["orders", "Orders.refund", "orders..refund", "orders.refund-all", ".orders", "orders.1st", ""] {
            let err = run(quote!(
                enum Perm {
                    #[perm(#bad)]
                    A,
                }
            ))
            .expect_err(bad);
            assert!(err.contains("chave de permissão inválida"), "{bad}: {err}");
        }
        let long = format!("a.{}", "b".repeat(100));
        assert!(
            run(quote!(
                enum Perm {
                    #[perm(#long)]
                    A,
                }
            ))
            .expect_err("longa")
            .contains("mais de 100 bytes")
        );
        let err = run(quote!(
            enum Perm {
                #[perm("a.b")]
                A,
                #[perm("a.b")]
                B,
            }
        ))
        .expect_err("repetida");
        assert!(err.contains("já foi usada"), "{err}");
        let err = run(quote!(
            enum Perm {
                #[perm("a.b")]
                #[perm("a.c")]
                A,
            }
        ))
        .expect_err("dois atributos");
        assert!(err.contains("repetido"), "{err}");
        assert!(
            run(quote!(
                enum Perm {
                    #[perm("a.b")]
                    A(u8),
                }
            ))
            .expect_err("com dados")
            .contains("sem dados")
        );
        assert!(
            run(quote!(
                struct Perm;
            ))
            .expect_err("struct")
            .contains("só para enums")
        );
        assert!(
            run(quote!(
                enum Perm {}
            ))
            .expect_err("vazio")
            .contains("pelo menos uma")
        );
        assert!(
            run(quote!(
                enum Perm<T> {
                    #[perm("a.b")]
                    A,
                }
            ))
            .expect_err("genérico")
            .contains("genéricos")
        );
    }
}
