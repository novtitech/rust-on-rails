//! Macros procedurais do Rust on Rails.
//!
//! O código gerado referencia apenas `::rors::__private`, nunca crates internos diretamente,
//! para que o usuário dependa só da crate fachada `rors`.

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{Ident, ItemFn, LitStr, Token, parse_macro_input};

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
