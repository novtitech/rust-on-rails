//! `#[subscriber]`: registra uma função como assinante de um evento de domínio (ADR 0346).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{FnArg, ItemFn, LitStr};

/// Maior nome de assinante, em bytes.
const MAX_NAME: usize = 128;

pub(crate) fn expand(args: TokenStream, func: ItemFn) -> syn::Result<TokenStream> {
    let Args { name, queue } = args_of(args)?;
    let queue = queue.map_or_else(|| "default".to_owned(), |q| q.value());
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
            queue: #queue,
            handle: |ctx, data| ::rors::__private::jobs::__deliver::<#ty, _, _>(ctx, data, #fn_name),
        };
    })
}

struct Args {
    name: Option<LitStr>,
    queue: Option<LitStr>,
}

/// `#[subscriber]`, `#[subscriber(name = "…")]`, `#[subscriber(queue = "…")]` ou os dois.
fn args_of(args: TokenStream) -> syn::Result<Args> {
    let mut out = Args { name: None, queue: None };
    if args.is_empty() {
        return Ok(out);
    }
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let lit = meta.value()?.parse::<LitStr>()?;
            let value = lit.value();
            let ok = !value.is_empty() && value.len() <= MAX_NAME && value.bytes().all(|b| b.is_ascii_graphic());
            if !ok {
                return Err(syn::Error::new(
                    lit.span(),
                    format!("nome de assinante inválido: use de 1 a {MAX_NAME} caracteres ASCII visíveis, sem espaços"),
                ));
            }
            out.name = Some(lit);
            Ok(())
        } else if meta.path.is_ident("queue") {
            let lit = meta.value()?.parse::<LitStr>()?;
            let value = lit.value();
            let ok = !value.is_empty()
                && value.len() <= 64
                && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
            if !ok {
                return Err(syn::Error::new(
                    lit.span(),
                    "`queue` precisa ter de 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`",
                ));
            }
            out.queue = Some(lit);
            Ok(())
        } else {
            Err(meta.error("opção desconhecida em `#[subscriber(..)]`: use `name = \"…\"` ou `queue = \"…\"`"))
        }
    });
    syn::parse::Parser::parse2(parser, args)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_str(args: &str, item: &str) -> syn::Result<TokenStream> {
        expand(syn::parse_str(args).unwrap(), syn::parse_str(item).unwrap())
    }

    const ITEM: &str = "async fn on_paid(ctx: Ctx, event: OrderPaid) -> Result<(), JobError> { Ok(()) }";

    #[test]
    fn deliveries_go_to_the_default_queue_unless_the_subscriber_names_one() {
        let out = expand_str("", ITEM).unwrap().to_string();
        assert!(out.contains(r#"queue : "default""#), "{out}");
        let out = expand_str(r#"queue = "billing""#, ITEM).unwrap().to_string();
        assert!(out.contains(r#"queue : "billing""#), "{out}");
        let out = expand_str(r#"name = "billing.on_paid", queue = "billing""#, ITEM).unwrap().to_string();
        assert!(out.contains(r#"name : "billing.on_paid""#) && out.contains(r#"queue : "billing""#), "{out}");
    }

    #[test]
    fn invalid_options_point_to_the_fix() {
        let err = |args: &str| expand_str(args, ITEM).unwrap_err().to_string();
        assert!(err(r#"queue = "Billing""#).contains("`queue` precisa ter"));
        assert!(err(r#"queue = """#).contains("`queue` precisa ter"));
        assert!(err(r#"name = "com espaço""#).contains("nome de assinante inválido"));
        assert!(err(r#"priority = "1""#).contains("use `name"));
    }
}
