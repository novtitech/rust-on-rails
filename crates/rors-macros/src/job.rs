//! `#[derive(Job)]`: implementa `rors::jobs::Job` e registra o job para o worker (ADR 0022).

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::{DeriveInput, LitInt, LitStr};

struct Opts {
    name: Option<String>,
    queue: String,
    max_attempts: u32,
    /// `unique_for`, em segundos.
    unique_for: Option<u64>,
    /// `cron`, já conferido.
    cron: Option<LitStr>,
    /// `priority`, de -100 a 100.
    priority: i16,
}

/// Maior `unique_for`: 30 dias.
const MAX_UNIQUE_FOR_SECS: u64 = 30 * 24 * 3600;

/// `"30s"`, `"10m"`, `"2h"`, `"1d"` → segundos, de 1 s a 30 dias.
fn parse_unique_for(text: &str) -> Option<u64> {
    let unit = match text.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    };
    let digits = text.get(..text.len().checked_sub(1)?)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = digits.parse::<u64>().ok()?.checked_mul(unit)?;
    (1..=MAX_UNIQUE_FOR_SECS).contains(&secs).then_some(secs)
}

/// Um literal inteiro, com sinal de menos opcional.
fn priority(expr: &syn::Expr) -> Option<i16> {
    match expr {
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(n), .. }) => n.base10_parse::<i16>().ok(),
        syn::Expr::Unary(syn::ExprUnary { op: syn::UnOp::Neg(_), expr, .. }) => priority(expr)?.checked_neg(),
        _ => None,
    }
}

fn opts(input: &DeriveInput) -> syn::Result<Opts> {
    let mut opts =
        Opts { name: None, queue: "default".into(), max_attempts: 5, unique_for: None, cron: None, priority: 0 };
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
            } else if meta.path.is_ident("unique_for") {
                let value: LitStr = meta.value()?.parse()?;
                let Some(secs) = parse_unique_for(&value.value()) else {
                    return Err(syn::Error::new(
                        value.span(),
                        "`unique_for` é uma duração de 1 s a 30 dias, com número inteiro e unidade `s`, `m`, `h` ou `d` (ex.: \"10m\")",
                    ));
                };
                opts.unique_for = Some(secs);
            } else if meta.path.is_ident("priority") {
                let value: syn::Expr = meta.value()?.parse()?;
                let n = priority(&value).filter(|n| (-100..=100).contains(n)).ok_or_else(|| {
                    syn::Error::new_spanned(&value, "`priority` é um inteiro de -100 a 100 (maior roda antes; padrão 0)")
                })?;
                opts.priority = n;
            } else if meta.path.is_ident("cron") {
                let value: LitStr = meta.value()?.parse()?;
                if let Err(e) = rors_cron::Schedule::parse(&value.value()) {
                    return Err(syn::Error::new(value.span(), format!("[RORS-JOB-006] `cron`: {e}")));
                }
                opts.cron = Some(value);
            } else {
                return Err(meta.error(
                    "opção desconhecida em `#[job(..)]`; use `name`, `queue`, `max_attempts`, `unique_for`, `priority` ou `cron`",
                ));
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
    let priority = opts.priority;
    let priority_const = (priority != 0).then(|| quote! { const PRIORITY: i16 = #priority; });
    let unique_for = opts.unique_for.map(|secs| {
        quote! { const UNIQUE_FOR: ::core::option::Option<::core::time::Duration> =
        ::core::option::Option::Some(::core::time::Duration::from_secs(#secs)); }
    });
    let registry = format_ident!("__RORS_JOB_{}", ident);
    let (recurring, needs_default) = match &opts.cron {
        Some(cron) => (
            quote! {
                ::core::option::Option::Some(::rors::__private::jobs::Recurring {
                    cron: #cron,
                    enqueue: ::rors::__private::jobs::__enqueue_default::<#ident>,
                })
            },
            // O agendador enfileira `Default::default()`: o erro aponta para o `cron`.
            quote_spanned! {cron.span()=>
                const _: fn() = || {
                    fn job_with_cron_needs_default<T: ::core::default::Default>() {}
                    job_with_cron_needs_default::<#ident>();
                };
            },
        ),
        None => (quote! { ::core::option::Option::None }, quote! {}),
    };
    Ok(quote! {
        impl ::rors::__private::jobs::Job for #ident {
            const NAME: &'static str = #name;
            const QUEUE: &'static str = #queue;
            const MAX_ATTEMPTS: u32 = #max_attempts;
            #unique_for
            #priority_const
        }

        #[::rors::__private::jobs::linkme::distributed_slice(::rors::__private::jobs::JOBS)]
        #[linkme(crate = ::rors::__private::jobs::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir do tipo")]
        static #registry: ::rors::__private::jobs::JobDef = ::rors::__private::jobs::JobDef {
            name: #name,
            queue: #queue,
            perform: ::rors::__private::jobs::__perform::<#ident>,
            priority: #priority,
            recurring: #recurring,
        };

        #needs_default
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
        assert!(!out.contains("UNIQUE_FOR"), "{out}");
        assert!(out.contains("recurring : :: core :: option :: Option :: None"), "{out}");
    }

    #[test]
    fn priority_is_a_small_signed_integer() {
        let out = expand_str("#[job(priority = -20)] struct Cleanup;").unwrap().to_string();
        assert!(out.contains("const PRIORITY : i16 = - 20i16"), "{out}");
        assert!(out.contains("priority : - 20i16"), "{out}");
        let out = expand_str("#[job(priority = 100)] struct Urgent;").unwrap().to_string();
        assert!(out.contains("const PRIORITY : i16 = 100i16"), "{out}");
        assert!(!expand_str("struct Plain;").unwrap().to_string().contains("const PRIORITY"));
        for bad in ["101", "-101", "\"alta\"", "1.5", "99999999"] {
            let e = err(&format!("#[job(priority = {bad})] struct W;"));
            assert!(e.contains("`priority` é um inteiro de -100 a 100"), "{bad}: {e}");
        }
    }

    #[test]
    fn cron_registers_the_schedule_and_requires_default() {
        let out = expand_str(r#"#[job(cron = "30 3 * * *")] struct Nightly;"#).unwrap().to_string();
        assert!(out.contains("cron : \"30 3 * * *\""), "{out}");
        assert!(out.contains("__enqueue_default :: < Nightly >"), "{out}");
        assert!(out.contains("job_with_cron_needs_default :: < Nightly >"), "{out}");
    }

    #[test]
    fn unique_for_becomes_a_duration_in_seconds() {
        let out = expand_str(r#"#[job(unique_for = "10m")] struct W;"#).unwrap().to_string();
        assert!(out.contains("const UNIQUE_FOR"), "{out}");
        assert!(out.contains("from_secs (600u64)"), "{out}");
        assert_eq!(parse_unique_for("30s"), Some(30));
        assert_eq!(parse_unique_for("2h"), Some(7200));
        assert_eq!(parse_unique_for("30d"), Some(MAX_UNIQUE_FOR_SECS));
        for bad in ["", "m", "0s", "31d", "1.5h", "-1m", "10", "10 m", "1w", "+5s", "99999999999999999999d"] {
            assert_eq!(parse_unique_for(bad), None, "{bad}");
        }
        assert!(err(r#"#[job(unique_for = "1w")] struct W;"#).contains("`unique_for` é uma duração"));
        assert!(err("#[job(unique_for = 10)] struct W;").contains("expected string literal"));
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
        assert!(err("#[job(unique = true)] struct W;").contains("`cron`"));
        assert!(err(r#"#[job(cron = "* * *")] struct W;"#).contains("[RORS-JOB-006] `cron`: `* * *` tem 3 campo(s)"));
        assert!(err(r#"#[job(cron = "0 0 30 2 *")] struct W;"#).contains("nunca acontece"));
        assert!(err("struct W<T> { t: T }").contains("genéricos"));
    }
}
