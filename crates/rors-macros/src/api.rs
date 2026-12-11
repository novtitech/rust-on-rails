//! A [`Shape`](rors_contract::openapi::Shape) de uma action, lida da assinatura (ADR 0075):
//! `Json<T>`/`Body<T>`, `Query<T>`, `Path<T>`, `BearerToken`, a sessão e o tipo de retorno.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{FnArg, GenericArgument, ItemFn, PathArguments, ReturnType, Type};

/// A expressão `::rors::__private::contract::openapi::Shape { .. }` da action.
pub(crate) fn shape(func: &ItemFn) -> TokenStream {
    let mut body = None;
    let mut query = None;
    let mut path = None;
    let mut filter = None;
    let mut bearer = false;
    let mut cookies = false;
    let mut fields = false;
    let mut sort = false;
    let mut idempotency_key = quote! { ::core::option::Option::None };
    for input in &func.sig.inputs {
        let FnArg::Typed(arg) = input else { continue };
        let ty = &*arg.ty;
        match last(ty) {
            Some(("Json" | "Body", Some(inner))) => body = Some(inner),
            Some(("Query", Some(inner))) => query = Some(inner),
            Some(("Path", Some(inner))) => path = Some(inner),
            Some(("Filter", Some(inner))) => filter = Some(inner),
            Some(("BearerToken", _)) => bearer = true,
            Some(("Option", Some(inner))) if matches!(last(inner), Some(("BearerToken", _))) => bearer = true,
            // `Current<T>` e `MaybeCurrent<T>` podem ler a sessão (ADR 0201): contam como cookie,
            // para o `RORS-SEC-001` recusar uma isenção de CSRF sobre a action.
            Some(("Session" | "CsrfField" | "Current" | "MaybeCurrent", _)) => cookies = true,
            Some(("Fields", _)) => fields = true,
            Some(("Sorting", _)) => sort = true,
            Some(("IdempotencyKey", _)) => {
                idempotency_key = quote! {
                    ::core::option::Option::Some(::rors::__private::contract::openapi::Requirement::Required)
                }
            }
            Some(("Option", Some(inner))) if matches!(last(inner), Some(("IdempotencyKey", _))) => {
                idempotency_key = quote! {
                    ::core::option::Option::Some(::rors::__private::contract::openapi::Requirement::Optional)
                }
            }
            Some(("Option", Some(inner))) if matches!(last(inner), Some(("Session" | "CsrfField", _))) => {
                cookies = true
            }
            _ => {}
        }
    }
    let (status, response) = response(&func.sig.output);
    let links = returns_page_links(&func.sig.output);
    let summary = match crate::contract::doc_text(&func.attrs).as_deref().and_then(first_line) {
        Some(text) => quote! { ::core::option::Option::Some(#text) },
        None => quote! { ::core::option::Option::None },
    };
    let (body_ts, query_ts, response_ts) = (ts_fn(body), ts_fn(query), ts_fn(response));
    let body = schema_fn(body);
    let query = schema_fn(query);
    let path = schema_fn(path);
    let filter = schema_fn(filter);
    let response = schema_fn(response);
    quote! {
        ::rors::__private::contract::openapi::Shape {
            summary: #summary,
            body: #body,
            query: #query,
            path: #path,
            filter: #filter,
            status: #status,
            response: #response,
            bearer: #bearer,
            cookies: #cookies,
            fields: #fields,
            sort: #sort,
            idempotency_key: #idempotency_key,
            links: #links,
            body_ts: #body_ts,
            query_ts: #query_ts,
            response_ts: #response_ts,
        }
    }
}

/// O tipo `S` de um argumento `Webhook<S>` (ADR 0361), cuja fonte o boot confere.
pub(crate) fn webhook_source(func: &ItemFn) -> Option<&Type> {
    func.sig.inputs.iter().find_map(|input| {
        let FnArg::Typed(arg) = input else { return None };
        let Type::Path(p) = &*arg.ty else { return None };
        let seg = p.path.segments.last()?;
        if seg.ident != "Webhook" {
            return None;
        }
        let PathArguments::AngleBracketed(args) = &seg.arguments else { return None };
        args.args.iter().find_map(|a| match a {
            GenericArgument::Type(t) => Some(t),
            _ => None,
        })
    })
}

/// O status e o corpo da resposta: `Json<T>` é `200`; `(StatusCode, .., Json<T>)` e
/// `StatusCode` são `2XX`, porque a action escolhe o status; o resto é `200` sem corpo descrito.
fn response(output: &ReturnType) -> (&'static str, Option<&Type>) {
    let ReturnType::Type(_, ty) = output else { return ("200", None) };
    let ty = match last(ty) {
        Some(("Result", Some(ok))) => ok,
        _ => &**ty,
    };
    match ty {
        Type::Tuple(tuple) => {
            let elems: Vec<&Type> = tuple.elems.iter().collect();
            let Some((body, parts)) = elems.split_last() else { return ("200", None) };
            // Só partes da resposta antes do corpo (`(PageLinks, Json<T>)`): o status é o do
            // corpo (ADR 0187). Um `StatusCode` na tupla deixa a action escolher: `2XX`.
            if parts.iter().all(|t| matches!(last(t), Some(("PageLinks" | "ETag" | "LastModified" | "Cookie", _)))) {
                return single(body);
            }
            let json = match last(body) {
                Some(("Json", inner)) => inner,
                _ => None,
            };
            ("2XX", json)
        }
        _ => single(ty),
    }
}

/// O status e o corpo de um tipo de resposta que não é tupla.
fn single(ty: &Type) -> (&'static str, Option<&Type>) {
    match last(ty) {
        Some(("Json" | "Sparse", inner)) => ("200", inner),
        Some(("StatusCode", _)) => ("2XX", None),
        Some(("Created", inner)) => ("201", inner),
        Some(("Accepted", inner)) => ("202", inner),
        Some(("NoContent", _)) => ("204", None),
        _ => ("200", None),
    }
}

/// O nome do último segmento do tipo (`rors::Json<T>` dá `Json`) e o primeiro tipo genérico.
fn last(ty: &Type) -> Option<(&str, Option<&Type>)> {
    let Type::Path(p) = ty else { return None };
    let seg = p.path.segments.last()?;
    let inner = match &seg.arguments {
        PathArguments::AngleBracketed(args) => args.args.iter().find_map(|a| match a {
            GenericArgument::Type(t) => Some(t),
            _ => None,
        }),
        _ => None,
    };
    // `Ident` não empresta `&str`; os nomes que importam são poucos e fixos.
    let name = [
        "Json",
        "Sparse",
        "Fields",
        "IdempotencyKey",
        "Sorting",
        "Filter",
        "Created",
        "Accepted",
        "PageLinks",
        "ETag",
        "LastModified",
        "Cookie",
        "NoContent",
        "Body",
        "Query",
        "Path",
        "BearerToken",
        "Session",
        "CsrfField",
        "Current",
        "MaybeCurrent",
        "Option",
        "Result",
        "StatusCode",
    ]
    .into_iter()
    .find(|n| seg.ident == n)?;
    Some((name, inner))
}

/// Se o retorno (dentro de um `Result`) é uma tupla com `PageLinks`, que põe o `Link`.
fn returns_page_links(output: &ReturnType) -> bool {
    let ReturnType::Type(_, ty) = output else { return false };
    let ty = match last(ty) {
        Some(("Result", Some(ok))) => ok,
        _ => &**ty,
    };
    let Type::Tuple(tuple) = ty else { return false };
    tuple.elems.iter().any(|t| matches!(last(t), Some(("PageLinks", _))))
}

/// `Some(|| esquema de T, se T tiver um)` ou `None`.
fn schema_fn(ty: Option<&Type>) -> TokenStream {
    match ty {
        Some(ty) => quote! {
            ::core::option::Option::Some(|| {
                use ::rors::__private::contract::openapi::{WithSchema as _, WithoutSchema as _};
                (&&::rors::__private::contract::openapi::Probe::<#ty>::NEW).schema_or_none()
            })
        },
        None => quote! { ::core::option::Option::None },
    }
}

/// `Some(|| tipo TypeScript de T, se T tiver um)` ou `None` (ADR 0196).
fn ts_fn(ty: Option<&Type>) -> TokenStream {
    match ty {
        Some(ty) => quote! {
            ::core::option::Option::Some(|| {
                use ::rors::__private::contract::openapi::{WithSchema as _, WithoutSchema as _};
                (&&::rors::__private::contract::openapi::Probe::<#ty>::NEW).ts_or_none()
            })
        },
        None => quote! { ::core::option::Option::None },
    }
}

/// A primeira linha do `///`, que vira o `summary` da operação.
fn first_line(text: &str) -> Option<String> {
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape_of(src: &str) -> String {
        let func: ItemFn = syn::parse_str(src).expect("função");
        shape(&func).to_string()
    }

    #[test]
    fn the_signature_gives_body_query_path_token_and_response() {
        let out = shape_of(
            "/// Atualiza um produto.\n/// Mais texto.\nasync fn f(token: Option<BearerToken>, Path(id): Path<ProductId>, Query(q): Query<ListParams>, body: Body<ProductInput>) -> Result<Json<ProductResource>> {}",
        );
        assert!(out.contains("Some (\"Atualiza um produto.\")"), "{out}");
        assert!(out.contains("Probe :: < ProductInput >"), "{out}");
        assert!(out.contains("Probe :: < ListParams >"), "{out}");
        assert!(out.contains("Probe :: < ProductId >"), "{out}");
        assert!(out.contains("Probe :: < ProductResource >"), "{out}");
        assert!(out.contains("status : \"200\""), "{out}");
        assert!(out.contains("bearer : true"), "{out}");
    }

    #[test]
    fn rest_responses_give_their_own_status() {
        let created = shape_of("async fn f() -> Result<rors::Created<Item>> {}");
        assert!(created.contains("status : \"201\"") && created.contains("Probe :: < Item >"), "{created}");
        let accepted = shape_of("async fn f() -> Accepted<Job> {}");
        assert!(accepted.contains("status : \"202\"") && accepted.contains("Probe :: < Job >"), "{accepted}");
        let deleted = shape_of("async fn f() -> Result<NoContent> {}");
        assert!(
            deleted.contains("status : \"204\"") && deleted.contains("response : :: core :: option :: Option :: None"),
            "{deleted}"
        );
    }

    #[test]
    fn a_sparse_response_documents_the_full_type() {
        let out = shape_of("async fn f(fields: Fields) -> Result<rors::Sparse<Paginated<Item>>> {}");
        assert!(out.contains("Probe :: < Paginated < Item > >"), "{out}");
        assert!(out.contains("fields : true"), "{out}");
        assert!(out.contains("sort : false"), "{out}");
        let filtered = shape_of("async fn f(Filter(f): Filter<ItemFilter>) -> Json<Vec<Item>> {}");
        assert!(
            filtered.contains("filter : :: core :: option :: Option :: Some")
                && filtered.contains("Probe :: < ItemFilter >"),
            "{filtered}"
        );
        let sorted = shape_of("async fn f(sorting: rors::Sorting) -> Json<Vec<Item>> {}");
        assert!(sorted.contains("sort : true"), "{sorted}");
        assert!(out.contains("status : \"200\""), "{out}");
    }

    #[test]
    fn the_idempotency_key_extractor_documents_the_header() {
        let required = shape_of("async fn f(key: IdempotencyKey) -> Accepted<Job> {}");
        assert!(required.contains("Requirement :: Required"), "{required}");
        let optional = shape_of("async fn f(key: Option<rors::IdempotencyKey>) -> Accepted<Job> {}");
        assert!(optional.contains("Requirement :: Optional"), "{optional}");
        let none = shape_of("async fn f() -> Accepted<Job> {}");
        assert!(none.contains("idempotency_key : :: core :: option :: Option :: None"), "{none}");
    }

    #[test]
    fn a_status_chosen_by_the_action_is_2xx() {
        let created = shape_of("async fn f(Json(b): rors::Json<A>) -> rors::Result<(StatusCode, Json<B>)> {}");
        assert!(created.contains("status : \"2XX\""), "{created}");
        assert!(created.contains("Probe :: < A >") && created.contains("Probe :: < B >"), "{created}");
        let deleted = shape_of("async fn f() -> Result<StatusCode, AppError> {}");
        assert!(
            deleted.contains("status : \"2XX\"") && deleted.contains("response : :: core :: option :: Option :: None"),
            "{deleted}"
        );
    }

    #[test]
    fn page_links_in_the_response_document_the_link_header() {
        let paged = shape_of("async fn f(links: PageLinks) -> Result<(rors::PageLinks, Json<CursorPage<Item>>)> {}");
        assert!(paged.contains("links : true"), "{paged}");
        assert!(paged.contains("status : \"200\"") && paged.contains("Probe :: < CursorPage < Item > >"), "{paged}");
        let tagged = shape_of("async fn f() -> Result<(ETag, Cookie, Created<Item>)> {}");
        assert!(tagged.contains("status : \"201\"") && tagged.contains("links : false"), "{tagged}");
        let dated = shape_of("async fn f() -> Result<(LastModified, Json<Item>)> {}");
        assert!(dated.contains("status : \"200\"") && dated.contains("Probe :: < Item >"), "ADR 0330: {dated}");
        let plain = shape_of("async fn f(links: PageLinks) -> Result<Json<Vec<Item>>> {}");
        assert!(plain.contains("links : false"), "só o extrator não põe o cabeçalho: {plain}");
    }

    #[test]
    fn a_page_has_nothing_to_describe() {
        let out = shape_of("async fn f(ctx: Ctx) -> Page {}");
        assert!(out.contains("body : :: core :: option :: Option :: None"), "{out}");
        assert!(
            out.contains("bearer : false") && out.contains("summary : :: core :: option :: Option :: None"),
            "{out}"
        );
    }

    #[test]
    fn the_session_and_the_csrf_field_are_cookie_credentials() {
        assert!(shape_of("async fn f(session: Session) -> Page {}").contains("cookies : true"));
        assert!(shape_of("async fn f(form: rors::CsrfField) -> Page {}").contains("cookies : true"));
        assert!(shape_of("async fn f(s: Option<rors::Session>) -> Page {}").contains("cookies : true"));
        assert!(shape_of("async fn f(Current(u): Current<User>) -> Page {}").contains("cookies : true"));
        assert!(shape_of("async fn f(u: rors::MaybeCurrent<User>) -> Page {}").contains("cookies : true"));
        assert!(shape_of("async fn f(t: BearerToken) -> Page {}").contains("cookies : false"));
    }
}
