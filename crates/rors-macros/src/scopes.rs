//! `#[scopes]` (docs/04 §4.3, ADR 0079): as funções de escopo de um `impl` viram métodos
//! encadeáveis de `QueryOf<Record>`, por uma trait `<Record>Scopes` gerada ao lado.
//!
//! Um escopo é uma função associada cujo primeiro argumento é `QueryOf<Self>` e que devolve
//! `QueryOf<Self>`. As demais funções do `impl` ficam como estão.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::spanned::Spanned as _;
use syn::{FnArg, ImplItem, ItemImpl, Pat, ReturnType, Type};

pub(crate) fn expand(item: &ItemImpl) -> syn::Result<TokenStream> {
    if let Some((path, _)) = &item.trait_ {
        return Err(syn::Error::new_spanned(path, "`#[scopes]` vai num `impl Record { .. }` sem trait"));
    }
    if !item.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&item.generics, "`#[scopes]` não aceita `impl` genérico"));
    }
    let self_ty = &item.self_ty;
    let Type::Path(path) = &**self_ty else {
        return Err(syn::Error::new_spanned(self_ty, "`#[scopes]` vai no `impl` do Record (`impl Product { .. }`)"));
    };
    let Some(last) = path.path.segments.last() else {
        return Err(syn::Error::new_spanned(self_ty, "tipo sem nome"));
    };
    let trait_name = format_ident!("{}Scopes", last.ident);

    let mut decls = Vec::new();
    let mut impls = Vec::new();
    for impl_item in &item.items {
        let ImplItem::Fn(func) = impl_item else { continue };
        let sig = &func.sig;
        let mut inputs = sig.inputs.iter();
        let Some(FnArg::Typed(first)) = inputs.next() else { continue };
        if !is_query_of_self(&first.ty) {
            continue;
        }
        if !matches!(&sig.output, ReturnType::Type(_, ty) if is_query_of_self(ty)) {
            return Err(syn::Error::new(
                sig.output.span(),
                "um escopo recebe `QueryOf<Self>` e devolve `QueryOf<Self>`; mude o retorno ou o primeiro argumento",
            ));
        }
        if sig.asyncness.is_some() || sig.constness.is_some() || matches!(sig.safety, syn::Safety::Unsafe(_)) {
            return Err(syn::Error::new_spanned(
                &sig.ident,
                "um escopo é uma função comum, sem `async`, `const` ou `unsafe`",
            ));
        }
        let name = &sig.ident;
        let generics = &sig.generics;
        let where_clause = &sig.generics.where_clause;
        let mut params = Vec::new();
        let mut args = Vec::new();
        for (index, arg) in inputs.enumerate() {
            let FnArg::Typed(arg) = arg else { continue };
            let ident = match &*arg.pat {
                Pat::Ident(p) => p.ident.clone(),
                _ => format_ident!("arg{index}"),
            };
            // No impl da trait, `Self` é o `QueryOf<..>`: troque pelo Record.
            let arg_ty = &arg.ty;
            let ty = replace_self(quote! { #arg_ty }, self_ty);
            params.push(quote! { #ident: #ty });
            args.push(ident);
        }
        let docs = func.attrs.iter().filter(|a| a.path().is_ident("doc"));
        decls.push(quote! {
            #(#docs)*
            fn #name #generics (self, #(#params),*) -> Self #where_clause;
        });
        impls.push(quote! {
            fn #name #generics (self, #(#params),*) -> Self #where_clause {
                <#self_ty>::#name(self, #(#args),*)
            }
        });
    }
    if decls.is_empty() {
        return Err(syn::Error::new_spanned(
            self_ty,
            "`#[scopes]` sem escopos: declare `pub fn nome(q: QueryOf<Self>, ..) -> QueryOf<Self>`",
        ));
    }
    let doc = format!(
        "Escopos de [`{0}`] encadeáveis em `{0}::query()`, gerados por `#[scopes]`; importe a trait para usá-los.",
        last.ident
    );
    Ok(quote! {
        #item

        #[doc = #doc]
        pub trait #trait_name: ::core::marker::Sized {
            #(#decls)*
        }

        impl #trait_name for ::rors::record::QueryOf<#self_ty> {
            #(#impls)*
        }
    })
}

/// `QueryOf<Self>` (com qualquer caminho antes de `QueryOf`).
fn is_query_of_self(ty: &Type) -> bool {
    let Type::Path(path) = ty else { return false };
    let Some(last) = path.path.segments.last() else { return false };
    if last.ident != "QueryOf" {
        return false;
    }
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else { return false };
    matches!(args.args.first(), Some(syn::GenericArgument::Type(Type::Path(p))) if args.args.len() == 1 && p.path.is_ident("Self"))
}

fn replace_self(tokens: TokenStream, self_ty: &Type) -> TokenStream {
    tokens
        .into_iter()
        .map(|tree| match tree {
            TokenTree::Ident(ident) if ident == "Self" => quote! { #self_ty },
            TokenTree::Group(group) => {
                let mut new = proc_macro2::Group::new(group.delimiter(), replace_self(group.stream(), self_ty));
                new.set_span(group.span());
                TokenTree::Group(new).into()
            }
            other => other.into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_str(src: &str) -> Result<String, String> {
        let item: ItemImpl = syn::parse_str(src).map_err(|e| e.to_string())?;
        expand(&item).map(|t| t.to_string()).map_err(|e| e.to_string())
    }

    #[test]
    fn scopes_become_trait_methods_on_the_query() {
        let out = expand_str(
            "impl Product {
                /// Só os publicados.
                pub fn published(q: QueryOf<Self>) -> QueryOf<Self> { q }
                pub fn search(q: QueryOf<Self>, term: &str, near: Option<Id<Self>>) -> QueryOf<Self> { q }
                pub fn helper() -> i32 { 1 }
            }",
        )
        .unwrap();
        assert!(out.contains("pub trait ProductScopes"), "{out}");
        assert!(out.contains("impl ProductScopes for :: rors :: record :: QueryOf < Product >"), "{out}");
        assert!(out.contains("fn search (self , term : & str , near : Option < Id < Product > >) -> Self"), "{out}");
        assert!(out.contains("< Product > :: published (self ,)"), "{out}");
        assert!(out.contains("Só os publicados."), "{out}");
        assert!(!out.contains("fn helper (self"), "{out}");
    }

    #[test]
    fn mistakes_are_explained() {
        for (src, needle) in [
            ("impl Product { pub fn count(q: QueryOf<Self>) -> i64 { 0 } }", "devolve `QueryOf<Self>`"),
            ("impl Product { pub fn helper() -> i32 { 1 } }", "sem escopos"),
            ("impl Scope for Product { fn x(q: QueryOf<Self>) -> QueryOf<Self> { q } }", "sem trait"),
            ("impl<T> Wrap<T> { fn x(q: QueryOf<Self>) -> QueryOf<Self> { q } }", "genérico"),
            ("impl Product { async fn x(q: QueryOf<Self>) -> QueryOf<Self> { q } }", "sem `async`"),
            (
                "impl Product { unsafe fn x(q: QueryOf<Self>) -> QueryOf<Self> { q } }",
                "sem `async`, `const` ou `unsafe`",
            ),
        ] {
            let e = expand_str(src).unwrap_err();
            assert!(e.contains(needle), "{src}: {e}");
        }
    }
}
