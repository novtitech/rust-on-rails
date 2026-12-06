//! `#[derive(Record)]` e `#[derive(Changeset)]` (ADR 0004).
//!
//! O código gerado usa `::rors::record` (API pública) e `::rors::__private::record` (detalhes
//! de implementação). Não há `#[cfg]` no que é gerado: o dialeto é resolvido no `rors-record`.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::{Data, DeriveInput, Expr, Fields, Ident, LitStr, Path, Type};

/// Atributos de `#[record(...)]` previstos para marcos seguintes: erro claro em vez de
/// serem ignorados (a macro não mente sobre o que faz).
const PLANNED: &[(&str, &str)] = &[
    ("belongs_to", "associações chegam no M2.4"),
    ("has_many", "associações chegam no M2.4"),
    ("has_one", "associações chegam no M2.4"),
    ("soft_delete", "soft delete ainda não está disponível"),
    ("audited", "auditoria ainda não está disponível"),
    ("database", "múltiplos bancos ainda não estão disponíveis"),
];

/// Nome SQL válido: `[a-z_][a-z0-9_]*`, até 63 caracteres (as mesmas regras das migrations).
fn check_sql_name(name: &str, span: Span, what: &str) -> syn::Result<()> {
    let mut chars = name.chars();
    let valid = name.len() <= 63
        && chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(syn::Error::new(
            span,
            format!("{what} `{name}` inválido: use snake_case minúsculo (`[a-z_][a-z0-9_]*`, até 63 caracteres)"),
        ))
    }
}

struct NamedField<'a> {
    ident: &'a Ident,
    column: String,
    ty: &'a Type,
    attrs: &'a [syn::Attribute],
}

fn named_fields<'a>(input: &'a DeriveInput, derive: &str) -> syn::Result<Vec<NamedField<'a>>> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            format!("`#[derive({derive})]` não aceita parâmetros genéricos"),
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(&input.ident, format!("`#[derive({derive})]` só se aplica a structs")));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(&input.ident, format!("`#[derive({derive})]` exige campos nomeados")));
    };
    fields
        .named
        .iter()
        .map(|f| {
            let ident = f.ident.as_ref().ok_or_else(|| syn::Error::new(f.span(), "campo sem nome"))?;
            let column = ident.unraw().to_string();
            check_sql_name(&column, ident.span(), "nome de coluna")?;
            Ok(NamedField { ident, column, ty: &f.ty, attrs: &f.attrs })
        })
        .collect()
}

// -------------------------------------------------------------------------------------------
// #[derive(Record)]
// -------------------------------------------------------------------------------------------

/// Módulo das colunas tipadas: o nome da tabela ou o de `columns = "..."` (`r#match` se for
/// palavra reservada).
fn columns_module(name: &LitStr) -> syn::Result<Ident> {
    let text = name.value();
    check_sql_name(&text, name.span(), "nome do módulo de colunas")?;
    if matches!(text.as_str(), "_" | "self" | "super" | "crate") {
        return Err(syn::Error::new(
            name.span(),
            format!("`{text}` não pode ser o módulo das colunas tipadas: use `#[record(columns = \"outro_nome\")]`"),
        ));
    }
    let mut ident = syn::parse_str::<Ident>(&text).unwrap_or_else(|_| Ident::new_raw(&text, name.span()));
    ident.set_span(name.span());
    Ok(ident)
}

pub(crate) fn expand_record(input: &DeriveInput) -> syn::Result<TokenStream> {
    let mut table: Option<LitStr> = None;
    let mut columns_name: Option<LitStr> = None;
    let mut timestamps = false;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("record")) {
        attr.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
            match key.as_str() {
                "table" => {
                    table = Some(meta.value()?.parse()?);
                    Ok(())
                }
                "timestamps" => {
                    timestamps = true;
                    Ok(())
                }
                "columns" => {
                    columns_name = Some(meta.value()?.parse()?);
                    Ok(())
                }
                other => match PLANNED.iter().find(|(k, _)| *k == other) {
                    Some((_, when)) => Err(meta.error(format!("`{other}` está planejado: {when}"))),
                    None => Err(meta.error(format!(
                        "atributo desconhecido `{other}` em `#[record(...)]`; use `table = \"...\"`, `timestamps` e `columns = \"...\"`"
                    ))),
                },
            }
        })?;
    }
    let table = table.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "falta `#[record(table = \"nome_da_tabela\")]` (ex.: `#[record(table = \"products\")]`)",
        )
    })?;
    check_sql_name(&table.value(), table.span(), "nome de tabela")?;

    let fields = named_fields(input, "Record")?;
    for f in &fields {
        if let Some(attr) = f.attrs.iter().find(|a| a.path().is_ident("record")) {
            return Err(syn::Error::new_spanned(attr, "`#[record(...)]` em campos (associações) chega no M2.4"));
        }
    }
    let Some(id_field) = fields.iter().find(|f| f.column == "id") else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("um Record precisa do campo `id: {}Id` (chave primária gerada pelo banco)", input.ident),
        ));
    };
    if timestamps {
        for needed in ["created_at", "updated_at"] {
            if !fields.iter().any(|f| f.column == needed) {
                return Err(syn::Error::new_spanned(
                    &input.ident,
                    format!("`#[record(timestamps)]` exige o campo `{needed}: Timestamp`"),
                ));
            }
        }
    }

    let name = &input.ident;
    let vis = &input.vis;
    let alias = format_ident!("{}Id", name);
    let columns: Vec<&str> = fields.iter().map(|f| f.column.as_str()).collect();
    let decode = fields.iter().map(|f| {
        let (ident, column) = (f.ident, &f.column);
        quote_spanned! {f.ty.span()=> #ident: row.get(<Self as ::rors::record::Record>::TABLE, #column)? }
    });
    // O `id` precisa ser `Id<Self>` (ou o apelido `<Struct>Id`); o erro aponta para o tipo.
    let id_ty = id_field.ty;
    let id_check = quote_spanned! {id_ty.span()=> let _: fn(&Self) -> &::rors::record::Id<Self> = |r| &r.id; };
    let timestamp_checks = if timestamps {
        quote! {
            let _: fn(&Self) -> &::rors::record::Timestamp = |r| &r.created_at;
            let _: fn(&Self) -> &::rors::record::Timestamp = |r| &r.updated_at;
        }
    } else {
        quote! {}
    };
    let doc_alias = format!("Chave primária de [`{name}`].");

    let module = columns_module(columns_name.as_ref().unwrap_or(&table))?;
    let doc_module = format!(
        "Colunas tipadas de [`{name}`] (tabela `{}`), para o query builder: `{name}::query().filter({module}::coluna.eq(..))`.",
        table.value()
    );
    let column_consts = fields.iter().map(|f| {
        let (ident, column, ty) = (f.ident, &f.column, f.ty);
        let doc = format!("Coluna `{column}`.");
        quote_spanned! {ty.span()=>
            #[doc = #doc]
            pub const #ident: ::rors::record::TypedColumn<super::#name, #ty> = ::rors::__private::record::column(#column);
        }
    });

    Ok(quote! {
        #[doc = #doc_alias]
        #vis type #alias = ::rors::record::Id<#name>;

        #[doc = #doc_module]
        #[allow(non_upper_case_globals, reason = "uma constante por coluna, com o nome da coluna")]
        #[allow(dead_code, reason = "colunas geradas por `#[derive(Record)]`; nem todas são usadas")]
        #vis mod #module {
            #[allow(unused_imports, reason = "os tipos dos campos são escritos como no módulo do Record")]
            use super::*;

            #(#column_consts)*
        }

        impl ::rors::record::Record for #name {
            const TABLE: &'static str = #table;
            const COLUMNS: &'static [&'static str] = &[#(#columns),*];
            const TIMESTAMPS: bool = #timestamps;

            fn id(&self) -> ::rors::record::Id<Self> {
                #id_check
                #timestamp_checks
                self.id
            }

            fn __decode(row: &::rors::__private::record::Row) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::core::result::Result::Ok(Self { #(#decode),* })
            }
        }

        #[allow(dead_code, reason = "métodos gerados por `#[derive(Record)]`; nem todos são usados")]
        impl #name {
            /// Busca pela chave primária.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se não existir; `RORS-DB-003` em falha do banco.
            pub async fn find<'e>(
                id: ::rors::record::Id<Self>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::rors::__private::record::find(id, exec).await
            }

            /// Consulta tipada sobre a tabela, com as colunas do módulo de mesmo nome dela.
            pub fn query() -> ::rors::record::QueryOf<Self> {
                ::rors::__private::record::query()
            }

            /// A primeira linha (em ordem de `id`) que passa na condição.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se nenhuma passar; `RORS-DB-003` em falha do banco.
            pub async fn find_by<'e>(
                condition: ::rors::record::Expr<Self>,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError> {
                ::rors::__private::record::find_by(condition, exec).await
            }

            /// Todas as linhas, em ordem de `id`. Sem limite: para tabelas grandes, use `page`.
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn all<'e>(
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<::std::vec::Vec<Self>, ::rors::record::DbError> {
                ::rors::__private::record::all(exec).await
            }

            /// Uma página (a partir de 1), em ordem de `id`. O tamanho fica entre 1 e
            /// `MAX_PAGE_SIZE` (1000).
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn page<'e>(
                number: u32,
                size: u32,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<::std::vec::Vec<Self>, ::rors::record::DbError> {
                ::rors::__private::record::page(number, size, exec).await
            }

            /// Número de linhas da tabela.
            ///
            /// # Errors
            ///
            /// `RORS-DB-003` em falha do banco.
            pub async fn count<'e>(
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<i64, ::rors::record::DbError> {
                ::rors::__private::record::count::<Self>(exec).await
            }

            /// Normaliza (`prepare`), valida e insere; devolve a linha gravada.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`) se o changeset for inválido ou violar uma coluna única;
            /// `RORS-DB-003` em falha do banco.
            pub async fn create<'e, C>(
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<Self, ::rors::record::DbError>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                ::rors::__private::record::create(changeset, exec).await
            }

            /// Normaliza, valida e grava só os campos do changeset (e `updated_at`); em caso de
            /// sucesso, `self` passa a ser a linha gravada. Em caso de erro, `self` não muda.
            ///
            /// # Errors
            ///
            /// `RORS-VAL-001` (`422`), `RORS-DB-012` (`404`) se a linha não existir mais, ou
            /// `RORS-DB-003`.
            pub async fn update<'e, C>(
                &mut self,
                changeset: C,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError>
            where
                C: ::rors::record::Changeset<Record = Self>,
            {
                *self = ::rors::__private::record::update(::rors::record::Record::id(self), changeset, exec).await?;
                ::core::result::Result::Ok(())
            }

            /// Remove a linha.
            ///
            /// # Errors
            ///
            /// `RORS-DB-012` (`404`) se ela já não existir; `RORS-DB-003` em falha do banco.
            pub async fn delete<'e>(
                self,
                exec: impl ::rors::record::Executor<'e>,
            ) -> ::core::result::Result<(), ::rors::record::DbError> {
                ::rors::__private::record::delete(::rors::record::Record::id(&self), exec).await
            }
        }
    })
}

// -------------------------------------------------------------------------------------------
// #[derive(Changeset)]
// -------------------------------------------------------------------------------------------

enum Rule {
    NotBlank,
    Email,
    Length(Option<Expr>, Option<Expr>),
    Range(Option<Expr>, Option<Expr>),
    Custom(Path),
}

fn parse_bounds(meta: &syn::meta::ParseNestedMeta<'_>, rule: &str) -> syn::Result<(Option<Expr>, Option<Expr>)> {
    let usage = format!("`{rule}` precisa de `min`, `max` ou ambos (ex.: `{rule}(max = 120)`)");
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(usage));
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let pairs = syn::punctuated::Punctuated::<syn::MetaNameValue, syn::Token![,]>::parse_terminated(&content)?;
    let (mut min, mut max) = (None, None);
    for pair in pairs {
        if pair.path.is_ident("min") {
            min = Some(pair.value);
        } else if pair.path.is_ident("max") {
            max = Some(pair.value);
        } else {
            return Err(syn::Error::new_spanned(pair.path, format!("`{rule}` aceita `min = ...` e `max = ...`")));
        }
    }
    if min.is_none() && max.is_none() {
        return Err(meta.error(usage));
    }
    Ok((min, max))
}

fn parse_rules(attrs: &[syn::Attribute]) -> syn::Result<Vec<Rule>> {
    let mut rules = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("validate")) {
        attr.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
            let rule = match key.as_str() {
                "not_blank" => Rule::NotBlank,
                "email" => Rule::Email,
                "length" => {
                    let (min, max) = parse_bounds(&meta, "length")?;
                    Rule::Length(min, max)
                }
                "range" => {
                    let (min, max) = parse_bounds(&meta, "range")?;
                    Rule::Range(min, max)
                }
                "custom" => Rule::Custom(meta.value()?.parse()?),
                other => {
                    return Err(meta.error(format!(
                        "validação desconhecida `{other}`; use `not_blank`, `email`, `length(min, max)`, \
                         `range(min, max)` ou `custom = função`"
                    )));
                }
            };
            rules.push(rule);
            Ok(())
        })?;
    }
    Ok(rules)
}

/// `Option<T>` escrito como `Option<...>` (o último segmento do caminho).
fn is_option(ty: &Type) -> bool {
    matches!(ty, Type::Path(p) if p.qself.is_none() && p.path.segments.last().is_some_and(|s| s.ident == "Option"))
}

fn opt(expr: Option<&Expr>) -> TokenStream {
    match expr {
        Some(e) => quote! { ::core::option::Option::Some(#e) },
        None => quote! { ::core::option::Option::None },
    }
}

pub(crate) fn expand_changeset(input: &DeriveInput) -> syn::Result<TokenStream> {
    let mut target: Option<Path> = None;
    let mut prepare: Option<Span> = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("changeset")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("for") {
                target = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("prepare") {
                prepare = Some(meta.path.span());
            } else {
                return Err(meta.error("use `#[changeset(for = Record)]` e, opcionalmente, `prepare`"));
            }
            Ok(())
        })?;
    }
    let target = target.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "falta `#[changeset(for = NomeDoRecord)]` (ex.: `#[changeset(for = Product)]`)",
        )
    })?;

    let mut validations = Vec::new();
    let mut params = Vec::new();
    let mut checks = Vec::new();
    let mut errors_on: Vec<(String, LitStr)> = Vec::new();
    let mut written: Vec<&str> = Vec::new();
    let fields = named_fields(input, "Changeset")?;
    for f in &fields {
        let mut skip = false;
        let mut error_key: Option<String> = None;
        for attr in f.attrs.iter().filter(|a| a.path().is_ident("changeset")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip") {
                    skip = true;
                } else if meta.path.is_ident("errors_on") {
                    let target: LitStr = meta.value()?.parse()?;
                    error_key = Some(target.value());
                    errors_on.push((f.column.clone(), target));
                } else {
                    return Err(meta.error("em campos, `#[changeset(...)]` aceita `skip` e `errors_on = \"campo\"`"));
                }
                Ok(())
            })?;
        }
        if f.column == "id" && !skip {
            return Err(syn::Error::new_spanned(f.ident, "o `id` é gerado pelo banco: remova-o do changeset"));
        }

        let (ident, column, ty) = (f.ident, &f.column, f.ty);
        // Os erros de validação também vão para o campo de `errors_on`, como os do banco.
        let key = error_key.as_deref().unwrap_or(column);
        let rules = parse_rules(f.attrs)?;
        if !rules.is_empty() {
            let calls = rules.iter().map(|rule| match rule {
                Rule::NotBlank => quote! { __v::not_blank(&mut __errors, #key, value); },
                Rule::Email => quote! { __v::email(&mut __errors, #key, value); },
                Rule::Length(min, max) => {
                    let (min, max) = (opt(min.as_ref()), opt(max.as_ref()));
                    quote! { __v::length(&mut __errors, #key, value, #min, #max); }
                }
                Rule::Range(min, max) => {
                    let (min, max) = (opt(min.as_ref()), opt(max.as_ref()));
                    quote! { __v::range(&mut __errors, #key, value, #min, #max); }
                }
                Rule::Custom(path) => {
                    quote_spanned! {path.span()=> __v::custom(&mut __errors, #key, #path(value)); }
                }
            });
            validations.push(if is_option(ty) {
                quote! { if let ::core::option::Option::Some(value) = &self.#ident { #(#calls)* } }
            } else {
                quote! { { let value = &self.#ident; #(#calls)* } }
            });
        }
        if !skip {
            written.push(column);
            params.push(quote! { (#column, ::rors::record::FieldType::into_param(self.#ident)) });
            // O campo existe no Record, com o mesmo tipo.
            checks.push(quote_spanned! {ty.span()=> let _: fn(&#target) -> &#ty = |r| &r.#ident; });
        }
    }

    for (_, target) in &errors_on {
        if !fields.iter().any(|f| f.column == target.value()) {
            return Err(syn::Error::new(
                target.span(),
                format!("`errors_on` aponta para `{}`, que não é campo deste changeset", target.value()),
            ));
        }
    }
    let errors_on = errors_on.iter().map(|(column, target)| quote! { (#column, #target) });

    let name = &input.ident;
    // O erro de assinatura aponta para o `prepare` do atributo, com o formato esperado.
    let prepare_fn = match prepare {
        Some(span) => quote_spanned! {span=>
            fn __prepare(&mut self) {
                let prepare: fn(&mut Self) = Self::prepare;
                prepare(self)
            }
        },
        None => quote! {},
    };

    Ok(quote! {
        impl ::rors::record::Changeset for #name {
            type Record = #target;

            const __ERRORS_ON: &'static [(&'static str, &'static str)] = &[#(#errors_on),*];
            const __FIELDS: &'static [&'static str] = &[#(#written),*];

            fn validate(&self) -> ::core::result::Result<(), ::rors::record::DbError> {
                use ::rors::__private::record::validate as __v;
                #[allow(unused_mut, reason = "changeset sem validações declaradas")]
                let mut __errors = ::rors::__private::record::FieldErrors::new();
                #(#validations)*
                __v::finish(__errors)
            }

            #prepare_fn

            fn __into_params(self) -> ::std::vec::Vec<(&'static str, ::rors::__private::record::Param)> {
                #(#checks)*
                ::std::vec![#(#params),*]
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_err(src: &str) -> String {
        expand_record(&syn::parse_str(src).unwrap()).unwrap_err().to_string()
    }

    fn changeset_err(src: &str) -> String {
        expand_changeset(&syn::parse_str(src).unwrap()).unwrap_err().to_string()
    }

    #[test]
    fn record_requires_a_valid_table_and_an_id() {
        assert!(record_err("struct P { id: PId }").contains("falta `#[record(table"));
        assert!(
            record_err("#[record(table = \"Products\")] struct P { id: PId }").contains("nome de tabela `Products`")
        );
        assert!(record_err("#[record(table = \"p\")] struct P { name: String }").contains("campo `id: PId`"));
        assert!(
            record_err("#[record(table = \"p\", timestamps)] struct P { id: PId }").contains("`created_at: Timestamp`")
        );
        assert!(record_err("#[record(table = \"p\")] struct P<T> { id: T }").contains("genéricos"));
        assert!(record_err("#[record(table = \"p\")] struct P(i64);").contains("campos nomeados"));
    }

    #[test]
    fn planned_and_unknown_attributes_are_errors() {
        assert!(record_err("#[record(table = \"p\", belongs_to(C))] struct P { id: PId }").contains("M2.4"));
        assert!(record_err("#[record(table = \"p\", tabel = \"x\")] struct P { id: PId }").contains(
            "desconhecido `tabel` em `#[record(...)]`; use `table = \"...\"`, `timestamps` e `columns = \"...\"`"
        ));
        assert!(record_err("#[record(table = \"p\")] struct P { id: PId, #[record(assoc)] c: C }").contains("M2.4"));
    }

    #[test]
    fn changeset_rules_are_checked() {
        assert!(changeset_err("struct F { name: String }").contains("falta `#[changeset(for"));
        assert!(changeset_err("#[changeset(for = P)] struct F { id: PId }").contains("gerado pelo banco"));
        assert!(
            changeset_err("#[changeset(for = P)] struct F { #[validate(lenght(max = 3))] n: String }")
                .contains("validação desconhecida `lenght`")
        );
        let e = changeset_err("#[changeset(for = P)] struct F { #[changeset(errors_on = \"nome\")] slug: String }");
        assert!(e.contains("não é campo deste changeset"), "{e}");
        let e = changeset_err("#[changeset(for = P)] struct F { #[validate(length())] n: String }");
        assert!(e.contains("precisa de `min`"), "{e}");
        assert!(
            changeset_err("#[changeset(for = P)] struct F { #[changeset(rename = \"x\")] n: String }")
                .contains("aceita `skip` e `errors_on")
        );
    }

    #[test]
    fn errors_on_also_redirects_validation_errors_and_skipped_fields_are_not_written() {
        let src = r#"#[changeset(for = P)] struct F {
            name: String,
            #[changeset(errors_on = "name")] #[validate(not_blank)] slug: String,
            #[changeset(skip)] terms: bool,
        }"#;
        let out = expand_changeset(&syn::parse_str(src).unwrap()).unwrap().to_string();
        assert!(out.contains(r#"not_blank (& mut __errors , "name" , value)"#), "{out}");
        assert!(out.contains(r#"__FIELDS : & 'static [& 'static str] = & ["name" , "slug"]"#), "{out}");
    }

    #[test]
    fn the_columns_module_is_named_after_the_table() {
        let out = expand_record(
            &syn::parse_str("#[record(table = \"match\")] struct M { id: MId, r#type: String }").unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains("mod r#match"), "{out}");
        assert!(out.contains("pub const r#type : :: rors :: record :: TypedColumn < super :: M , String >"), "{out}");
        assert!(record_err("#[record(table = \"self\")] struct S { id: SId }").contains("columns = \"outro_nome"));
        let out = expand_record(
            &syn::parse_str("#[record(table = \"authors\", columns = \"author_rows\")] struct A { id: AId }").unwrap(),
        )
        .unwrap()
        .to_string();
        assert!(out.contains("mod author_rows"), "{out}");
        assert!(
            record_err("#[record(table = \"a\", columns = \"Bad\")] struct A { id: AId }")
                .contains("módulo de colunas")
        );
    }

    #[test]
    fn raw_identifiers_become_plain_column_names() {
        let out =
            expand_record(&syn::parse_str("#[record(table = \"t\")] struct T { id: TId, r#type: String }").unwrap())
                .unwrap()
                .to_string();
        assert!(out.contains("\"type\""), "{out}");
    }
}
