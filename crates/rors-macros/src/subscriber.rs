//! `#[subscriber]`: registra uma função como assinante de um evento de domínio (ADR 0346).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{FnArg, ItemFn, LitStr};

/// Maior nome de assinante, em bytes.
const MAX_NAME: usize = 128;

pub(crate) fn expand(args: TokenStream, func: ItemFn) -> syn::Result<TokenStream> {
    let name = name_arg(args)?;
    let sig = &func.sig;
    if sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(sig.fn_token, "um assinante deve ser `async fn`"));
    }
    if !sig.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&sig.generics, "um assinante não pode ser genérico"));
    }
    let mut inputs = sig.inputs.iter();
    let (Some(FnArg::Typed(_)), Some(FnArg::Typed(event)), None) = (inputs.next(), inputs.next(), inputs.next()) else {
        return Err(syn::Error::new_spanned(
            &sig.inputs,
            "assinatura esperada: `async fn nome(ctx: Ctx, event: MeuEvento) -> Result<(), JobError>`",
        ));
    };
    let ty = &event.ty;
    let fn_name = &sig.ident;
    let name = match name {
        Some(lit) => quote! { #lit },
        None => {
            let ident = fn_name.to_string();
            quote! { ::core::concat!(::core::module_path!(), "::", #ident) }
        }
    };
    let static_name = format_ident!("__RORS_SUBSCRIBER_{}", fn_name.to_string().to_uppercase());
    Ok(quote! {
        #func

        #[::rors::__private::jobs::linkme::distributed_slice(::rors::__private::jobs::SUBSCRIBERS)]
        #[linkme(crate = ::rors::__private::jobs::linkme)]
        #[doc(hidden)]
        static #static_name: ::rors::__private::jobs::SubscriberDef = ::rors::__private::jobs::SubscriberDef {
            name: #name,
            event: <#ty as ::rors::__private::jobs::Event>::NAME,
            handle: |ctx, data| ::rors::__private::jobs::__deliver::<#ty, _, _>(ctx, data, #fn_name),
        };
    })
}

/// `#[subscriber]` ou `#[subscriber(name = "…")]`.
fn name_arg(args: TokenStream) -> syn::Result<Option<LitStr>> {
    if args.is_empty() {
        return Ok(None);
    }
    let mut name = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            name = Some(meta.value()?.parse::<LitStr>()?);
            Ok(())
        } else {
            Err(meta.error("opção desconhecida em `#[subscriber(..)]`: use `name = \"…\"`"))
        }
    });
    syn::parse::Parser::parse2(parser, args)?;
    if let Some(lit) = &name {
        let value = lit.value();
        let ok = !value.is_empty() && value.len() <= MAX_NAME && value.bytes().all(|b| b.is_ascii_graphic());
        if !ok {
            return Err(syn::Error::new(
                lit.span(),
                format!("nome de assinante inválido: use de 1 a {MAX_NAME} caracteres ASCII visíveis, sem espaços"),
            ));
        }
    }
    Ok(name)
}
