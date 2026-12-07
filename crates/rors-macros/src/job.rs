//! `#[derive(Job)]`: implementa `rors::jobs::Job` e registra o job para o worker (ADR 0022).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{DeriveInput, LitInt, LitStr};

struct Opts {
    name: Option<String>,
    queue: String,
    max_attempts: u32,
}

fn opts(input: &DeriveInput) -> syn::Result<Opts> {
    let mut opts = Opts { name: None, queue: "default".into(), max_attempts: 5 };
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("job")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                let value: LitStr = meta.value()?.parse()?;
                let name = value.value();
                if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
                    return Err(meta.error("`name` precisa ter de 1 a 200 caracteres, sem caracteres de controle"));
                }
                opts.name = Some(name);
            } else if meta.path.is_ident("queue") {
                let value: LitStr = meta.value()?.parse()?;
                let queue = value.value();
                let ok = !queue.is_empty()
                    && queue.len() <= 64
                    && queue.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
                if !ok {
                    return Err(syn::Error::new(
                        value.span(),
                        "`queue` precisa ter de 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`",
                    ));
                }
                opts.queue = queue;
            } else if meta.path.is_ident("max_attempts") {
                let value: LitInt = meta.value()?.parse()?;
                let n: u32 = value.base10_parse()?;
                if !(1..=100).contains(&n) {
                    return Err(syn::Error::new(value.span(), "`max_attempts` precisa estar entre 1 e 100"));
                }
                opts.max_attempts = n;
            } else {
                return Err(meta.error("opção desconhecida em `#[job(..)]`; use `name`, `queue` ou `max_attempts`"));
            }
            Ok(())
        })?;
    }
    Ok(opts)
}

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "`#[derive(Job)]` não aceita tipos genéricos: o worker precisa de um tipo concreto para cada nome",
        ));
    }
    let opts = opts(input)?;
    let ident = &input.ident;
    let name = opts.name.unwrap_or_else(|| syn::ext::IdentExt::unraw(ident).to_string());
    let queue = &opts.queue;
    let max_attempts = opts.max_attempts;
    let registry = format_ident!("__RORS_JOB_{}", ident);
    Ok(quote! {
        impl ::rors::__private::jobs::Job for #ident {
            const NAME: &'static str = #name;
            const QUEUE: &'static str = #queue;
            const MAX_ATTEMPTS: u32 = #max_attempts;
        }

        #[::rors::__private::jobs::linkme::distributed_slice(::rors::__private::jobs::JOBS)]
        #[linkme(crate = ::rors::__private::jobs::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir do tipo")]
        static #registry: ::rors::__private::jobs::JobDef = ::rors::__private::jobs::JobDef {
            name: #name,
            queue: #queue,
            perform: ::rors::__private::jobs::__perform::<#ident>,
        };
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_str(src: &str) -> syn::Result<TokenStream> {
        expand(&syn::parse_str(src).unwrap())
    }

    fn err(src: &str) -> String {
        expand_str(src).unwrap_err().to_string()
    }

    #[test]
    fn defaults_are_the_type_name_the_default_queue_and_five_attempts() {
        let out = expand_str("struct SendWelcome { id: i64 }").unwrap().to_string();
        assert!(out.contains("const NAME : & 'static str = \"SendWelcome\""), "{out}");
        assert!(out.contains("const QUEUE : & 'static str = \"default\""), "{out}");
        assert!(out.contains("const MAX_ATTEMPTS : u32 = 5u32"), "{out}");
        assert!(out.contains("__RORS_JOB_SendWelcome"), "{out}");
    }

    #[test]
    fn options_override_the_defaults() {
        let out = expand_str(r#"#[job(name = "mail.welcome", queue = "mailers", max_attempts = 10)] struct W;"#)
            .unwrap()
            .to_string();
        assert!(out.contains("\"mail.welcome\"") && out.contains("\"mailers\"") && out.contains("10u32"), "{out}");
    }

    #[test]
    fn invalid_options_are_errors_in_portuguese() {
        assert!(err(r#"#[job(queue = "Mailers")] struct W;"#).contains("`queue` precisa ter"));
        assert!(err(r#"#[job(queue = "")] struct W;"#).contains("`queue` precisa ter"));
        assert!(err(r#"#[job(name = "")] struct W;"#).contains("`name` precisa ter"));
        assert!(err("#[job(max_attempts = 0)] struct W;").contains("entre 1 e 100"));
        assert!(err("#[job(max_attempts = 101)] struct W;").contains("entre 1 e 100"));
        assert!(err("#[job(retries = 3)] struct W;").contains("opção desconhecida em `#[job(..)]`"));
        assert!(err("struct W<T> { t: T }").contains("genéricos"));
    }
}
