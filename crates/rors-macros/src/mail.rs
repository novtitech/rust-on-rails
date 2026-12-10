//! `#[derive(MailTemplate)]`: corpos de e-mail em templates Askama conferidos na compilação
//! (ADR 0048).
//!
//! Os caminhos de `#[mail(text = "…", html = "…")]` são relativos ao arquivo `.rs` que declara o
//! struct: os templates ficam na fatia (`src/slices/accounts/templates/`). O texto é `.txt`, sem
//! escape; o HTML é `.html`, com os valores escapados pelo Askama. O código gerado chama o runtime
//! do Askama por `::rors::__private::askama`: o projeto não depende do `askama`.

use std::path::{Path, PathBuf};

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{DeriveInput, GenericParam, Lifetime, LifetimeParam, LitStr};

/// `#[mail_preview]`: mantém a função e a registra em `MAIL_PREVIEWS` (ADR 0145).
pub(crate) fn expand_preview(args: TokenStream, func: syn::ItemFn) -> syn::Result<TokenStream> {
    if !args.is_empty() {
        return Err(syn::Error::new_spanned(args, "`#[mail_preview]` não recebe argumentos"));
    }
    let sig = &func.sig;
    if sig.asyncness.is_some() {
        return Err(syn::Error::new_spanned(sig.asyncness, "um preview é `fn`, não `async fn`: ele só monta o `Mail`"));
    }
    if !sig.generics.params.is_empty() || !sig.inputs.is_empty() {
        return Err(syn::Error::new_spanned(
            sig,
            "assinatura esperada: `fn nome() -> Result<Mail, MailError>`, sem argumentos",
        ));
    }
    let fn_name = &sig.ident;
    let name = fn_name.to_string();
    let static_name = format_ident!("__RORS_MAIL_PREVIEW_{}", name.to_uppercase());
    Ok(quote! {
        #func

        #[::rors::__private::mailer::linkme::distributed_slice(::rors::__private::mailer::MAIL_PREVIEWS)]
        #[linkme(crate = ::rors::__private::mailer::linkme)]
        #[doc(hidden)]
        static #static_name: ::rors::__private::mailer::MailPreviewDef = ::rors::__private::mailer::MailPreviewDef {
            name: ::core::concat!(::core::module_path!(), "::", #name),
            file: ::core::file!(),
            line: ::core::line!(),
            build: #fn_name,
        };
    })
}

struct Opts {
    text: LitStr,
    html: Option<LitStr>,
}

fn opts(input: &DeriveInput) -> syn::Result<Opts> {
    let mut text = None;
    let mut html = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("mail")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("text") {
                text = Some(meta.value()?.parse::<LitStr>()?);
            } else if meta.path.is_ident("html") {
                html = Some(meta.value()?.parse::<LitStr>()?);
            } else {
                return Err(
                    meta.error("opção desconhecida em `#[mail(..)]`: use `text = \"….txt\"` e `html = \"….html\"`")
                );
            }
            Ok(())
        })?;
    }
    let text = text.ok_or_else(|| {
        syn::Error::new(
            input.ident.span(),
            "falta o template de texto: #[mail(text = \"templates/nome.txt\", html = \"templates/nome.html\")] \
             (o texto é obrigatório; o HTML é opcional)",
        )
    })?;
    check_extension(&text, "txt", "o template de texto termina em `.txt` (sem escape)")?;
    if let Some(html) = &html {
        check_extension(html, "html", "o template de HTML termina em `.html` (o Askama escapa os valores)")?;
    }
    Ok(Opts { text, html })
}

fn check_extension(lit: &LitStr, ext: &str, message: &str) -> syn::Result<()> {
    if Path::new(&lit.value()).extension().is_some_and(|e| e == ext) {
        Ok(())
    } else {
        Err(syn::Error::new(lit.span(), message))
    }
}

/// O template ao lado do arquivo-fonte, que precisa existir.
fn resolve(dir: Option<&Path>, lit: &LitStr) -> syn::Result<PathBuf> {
    let Some(dir) = dir else {
        return Err(syn::Error::new(
            lit.span(),
            "não foi possível saber em que arquivo está o struct, e os caminhos de `#[mail]` são \
             relativos a ele; compile com o `cargo`",
        ));
    };
    let relative = lit.value();
    if Path::new(&relative).is_absolute() {
        return Err(syn::Error::new(lit.span(), "use um caminho relativo ao arquivo `.rs` do struct"));
    }
    let path = dir.join(&relative);
    if !path.is_file() {
        return Err(syn::Error::new(
            lit.span(),
            format!("template `{relative}` não encontrado ao lado deste arquivo (procurado em `{}`)", path.display()),
        ));
    }
    Ok(path)
}

/// `dir`: a pasta do arquivo-fonte do struct (`None` fora do `cargo`).
pub(crate) fn expand(input: &DeriveInput, dir: Option<&Path>) -> syn::Result<TokenStream> {
    if !matches!(input.data, syn::Data::Struct(_)) {
        return Err(syn::Error::new(input.ident.span(), "`#[derive(MailTemplate)]` vale para structs"));
    }
    let opts = opts(input)?;
    let text_path = resolve(dir, &opts.text)?;
    let html_path = opts.html.as_ref().map(|lit| resolve(dir, lit)).transpose()?;

    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    // Um invólucro por template, com `Deref` para o struct: `{{ campo }}` no template vira
    // `self.campo` no invólucro, que chega ao campo do struct.
    let mut wrapper_generics = input.generics.clone();
    let lifetime = Lifetime::new("'__rors_mail", Span::call_site());
    wrapper_generics.params.insert(0, GenericParam::Lifetime(LifetimeParam::new(lifetime.clone())));
    let (w_impl, w_ty, w_where) = wrapper_generics.split_for_impl();

    let wrapper = |ident: &syn::Ident, path: &Path| -> TokenStream {
        let path = path.to_string_lossy().into_owned();
        let definition = quote! {
            #[template(path = #path)]
            struct #ident #w_impl (&#lifetime #name #ty_generics) #w_where;
        };
        let template = askama_derive::derive_template(definition.clone(), import_askama);
        // O atributo `template` só é lido pelo derive acima; a definição sai sem ele.
        quote! {
            struct #ident #w_impl (&#lifetime #name #ty_generics) #w_where;
            impl #w_impl ::core::ops::Deref for #ident #w_ty #w_where {
                type Target = #name #ty_generics;
                fn deref(&self) -> &Self::Target {
                    self.0
                }
            }
            #template
        }
    };

    let text_ident = format_ident!("__{}MailText", name);
    let text_wrapper = wrapper(&text_ident, &text_path);
    let (html_wrapper, render_html) = match &html_path {
        Some(path) => {
            let html_ident = format_ident!("__{}MailHtml", name);
            let html_wrapper = wrapper(&html_ident, path);
            let render = quote! {
                ::rors::__private::askama::Template::render(&#html_ident(self))
                    .map(::core::option::Option::Some)
                    .map_err(|err| ::rors::mailer::MailError::Render(::std::string::ToString::to_string(&err)))
            };
            (html_wrapper, render)
        }
        None => (TokenStream::new(), quote!(::core::result::Result::Ok(::core::option::Option::None))),
    };

    Ok(quote! {
        const _: () = {
            #text_wrapper
            #html_wrapper

            impl #impl_generics ::rors::mailer::MailTemplate for #name #ty_generics #where_clause {
                fn render_text(&self) -> ::core::result::Result<::std::string::String, ::rors::mailer::MailError> {
                    ::rors::__private::askama::Template::render(&#text_ident(self))
                        .map_err(|err| ::rors::mailer::MailError::Render(::std::string::ToString::to_string(&err)))
                }

                fn render_html(
                    &self,
                ) -> ::core::result::Result<::core::option::Option<::std::string::String>, ::rors::mailer::MailError> {
                    #render_html
                }
            }
        };
    })
}

/// Como o código gerado pelo Askama encontra o runtime dele.
fn import_askama() -> TokenStream {
    quote!(
        use ::rors::__private::askama;
    )
}

#[cfg(test)]
mod preview_tests {
    use quote::quote;

    use super::expand_preview;

    fn expand(args: proc_macro2::TokenStream, item: proc_macro2::TokenStream) -> Result<String, String> {
        let func = syn::parse2(item).unwrap();
        expand_preview(args, func).map(|t| t.to_string()).map_err(|e| e.to_string())
    }

    #[test]
    fn registers_the_function_under_its_module_path() {
        let out = expand(
            quote!(),
            quote!(
                pub fn preview_oi() -> Result<Mail, MailError> {
                    todo!()
                }
            ),
        )
        .unwrap();
        assert!(out.contains("MAIL_PREVIEWS") && out.contains("__RORS_MAIL_PREVIEW_PREVIEW_OI"), "{out}");
        assert!(
            out.contains("module_path") && out.contains("\"preview_oi\"") && out.contains("build : preview_oi"),
            "{out}"
        );
    }

    #[test]
    fn refuses_arguments_async_and_parameters() {
        assert!(
            expand(
                quote!(x),
                quote!(
                    fn p() {}
                )
            )
            .unwrap_err()
            .contains("não recebe argumentos")
        );
        assert!(
            expand(
                quote!(),
                quote!(
                    async fn p() {}
                )
            )
            .unwrap_err()
            .contains("async fn")
        );
        assert!(
            expand(
                quote!(),
                quote!(
                    fn p(x: u8) {}
                )
            )
            .unwrap_err()
            .contains("sem argumentos")
        );
        assert!(
            expand(
                quote!(),
                quote!(
                    fn p<T>() {}
                )
            )
            .unwrap_err()
            .contains("sem argumentos")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(source: &str, dir: Option<&Path>) -> String {
        let input: DeriveInput = syn::parse_str(source).unwrap();
        expand(&input, dir).unwrap_err().to_string()
    }

    #[test]
    fn the_text_template_is_required_and_extensions_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let dir = Some(dir.path());
        assert!(err("#[mail(html = \"a.html\")] struct M;", dir).contains("falta o template de texto"));
        assert!(err("#[mail(text = \"a.html\")] struct M;", dir).contains("`.txt`"));
        assert!(err("#[mail(text = \"a.txt\", html = \"a.htm\")] struct M;", dir).contains("`.html`"));
        assert!(err("#[mail(text = \"a.txt\", css = \"a.css\")] struct M;", dir).contains("opção desconhecida"));
        assert!(err("#[mail(text = \"a.txt\")] enum M { A }", dir).contains("structs"));
    }

    #[test]
    fn templates_are_found_next_to_the_source_file() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(err("#[mail(text = \"templates/a.txt\")] struct M;", Some(tmp.path())).contains("não encontrado"));
        assert!(err("#[mail(text = \"a.txt\")] struct M;", None).contains("compile com o `cargo`"));
        let absolute = tmp.path().join("a.txt");
        std::fs::write(&absolute, "x").unwrap();
        let source = format!("#[mail(text = {:?})] struct M;", absolute.display().to_string());
        assert!(err(&source, Some(tmp.path())).contains("caminho relativo"));

        std::fs::create_dir(tmp.path().join("templates")).unwrap();
        std::fs::write(tmp.path().join("templates/a.txt"), "Olá, {{ name }}!").unwrap();
        std::fs::write(tmp.path().join("templates/a.html"), "<p>{{ name }}</p>").unwrap();
        let input: DeriveInput = syn::parse_str(
            "#[mail(text = \"templates/a.txt\", html = \"templates/a.html\")] struct M<'a> { name: &'a str }",
        )
        .unwrap();
        let out = expand(&input, Some(tmp.path())).unwrap().to_string();
        assert!(out.contains("MailTemplate for M"), "{out}");
        assert!(out.contains("__MMailHtml"), "{out}");
        assert!(!out.contains("compile_error"), "{out}");
    }
}
