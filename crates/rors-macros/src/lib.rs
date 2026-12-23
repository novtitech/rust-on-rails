//! Macros procedurais do Rust on Rails.
//!
//! O código gerado referencia apenas `::rors::__private`, nunca crates internos diretamente,
//! para que o usuário dependa só da crate fachada `rors`.

mod api;
mod contract;
mod db_enum;
mod i18n;
mod job;
mod mail;
mod permission;
mod record;
mod redacted;
mod schema;
mod scopes;
mod sql;
mod subscriber;

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::{ToTokens as _, format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{DeriveInput, Ident, ItemFn, LitBool, LitStr, Token, parse_macro_input};

const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

struct ActionArgs {
    method: Ident,
    path: LitStr,
    name: Option<LitStr>,
    /// `skip_authz = "motivo"`: a action não decide acesso a dados de terceiros
    /// (`rors check authz`).
    skip_authz: Option<LitStr>,
    /// `body_limit = "10MB"`: limite do corpo desta action, em bytes (ADR 0139).
    body_limit: Option<usize>,
    /// `timeout = "60s"`: prazo desta action, em milissegundos (ADR 0140).
    timeout_ms: Option<u64>,
    /// `rate_limit = "5/min"`: limite por IP só nesta action (ADR 0141).
    rate_limit: Option<LitStr>,
    /// `deprecated = "AAAA-MM-DD"`, com `sunset` e `deprecation_link` opcionais (ADR 0334).
    deprecated: Option<LitStr>,
    sunset: Option<LitStr>,
    deprecation_link: Option<LitStr>,
    /// `sensitive`: o `authorize!` registra também a decisão que permite (ADR 0383).
    sensitive: Option<Ident>,
    /// `compress = false`: as respostas desta action saem sem gzip (ADR 0406).
    compress: Option<LitBool>,
    /// `decompress = true|false`: troca `web.request_decompression` só nesta action (ADR 0409).
    decompress: Option<LitBool>,
}

/// Uma data `AAAA-MM-DD` que existe no calendário (anos 1970 a 9999), como as de
/// `[[web.deprecations]]`. A comparação de duas datas válidas pode ser pelo texto.
fn check_date(text: &str) -> Result<(), String> {
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err("use `AAAA-MM-DD`".into());
    };
    if year.len() != 4 || month.len() != 2 || day.len() != 2 || !text.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err("use `AAAA-MM-DD`".into());
    }
    let parse = |s: &str| s.parse::<u32>().map_err(|_| "use `AAAA-MM-DD`".to_owned());
    let (y, m, d) = (parse(year)?, parse(month)?, parse(day)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(format!("o mês {m} não existe")),
    };
    if !(1970..=9999).contains(&y) {
        return Err("o ano vai de 1970 a 9999".into());
    }
    if d == 0 || d > month_days {
        return Err(format!("o dia {d} não existe nesse mês"));
    }
    Ok(())
}

/// A página de migração: `https://` ou `http://`, sem espaços, controles nem `<>"`, que
/// quebrariam o cabeçalho `Link`.
fn check_link(text: &str) -> Result<(), String> {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"));
    if rest.is_none_or(str::is_empty) {
        return Err("use uma URL `https://`".into());
    }
    if text.len() > 2048 || text.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"')) {
        return Err("sem espaços, controles nem `<>\"`, com até 2048 caracteres".into());
    }
    Ok(())
}

/// `N/s`, `N/min`, `N/h` ou `N/d`, com N de 1 a 1.000.000 (a mesma forma de
/// `security.rate_limit.rules`).
fn check_rate_limit(text: &str) -> Result<(), String> {
    let (n, unit) = text.split_once('/').ok_or_else(|| "use `N/s`, `N/min`, `N/h` ou `N/d`".to_owned())?;
    if !matches!(unit, "s" | "min" | "h" | "d") {
        return Err(format!("unidade desconhecida `{unit}`; use s, min, h ou d"));
    }
    match n.parse::<u64>() {
        Ok(n) if (1..=1_000_000).contains(&n) => Ok(()),
        _ => Err("a quantidade precisa ser um inteiro de 1 a 1000000".to_owned()),
    }
}

/// Maior `timeout` aceito: trabalho mais longo vai para um job.
const MAX_TIMEOUT_MS: u64 = 10 * 60 * 1000;

/// `"500ms"`, `"30s"`, `"2m"`: milissegundos, de 1 ms a 10 min.
fn parse_timeout(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let multiplier: u64 = match unit.trim() {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "" => return Err("falta a unidade; use ms, s ou m".to_owned()),
        other => return Err(format!("unidade desconhecida `{other}`; use ms, s ou m")),
    };
    let number: u64 = digits.parse().map_err(|_| "esperado um número inteiro antes da unidade".to_owned())?;
    number
        .checked_mul(multiplier)
        .filter(|ms| (1..=MAX_TIMEOUT_MS).contains(ms))
        .ok_or_else(|| "o prazo precisa estar entre 1ms e 10m; trabalho mais longo vai para um job".to_owned())
}

/// Maior `body_limit` aceito: acima disso, o corpo deve ir por streaming, não para a memória.
const MAX_BODY_LIMIT: u64 = 1 << 30;

/// `"10MB"`, `"512KiB"`, `"1024"`: bytes. `KB`, `MB` e `GB` são potências de 1000; `KiB`,
/// `MiB` e `GiB`, de 1024. Fora de 1 byte a 1 GiB é recusado.
fn parse_body_limit(text: &str) -> Result<usize, String> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let unit = unit.trim();
    let multiplier: u64 = match unit {
        "" | "B" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        other => return Err(format!("unidade desconhecida `{other}`; use B, KB, MB, GB, KiB, MiB ou GiB")),
    };
    let number: u64 = digits.parse().map_err(|_| "esperado um número inteiro antes da unidade".to_owned())?;
    let bytes = number.checked_mul(multiplier).filter(|b| (1..=MAX_BODY_LIMIT).contains(b));
    bytes
        .and_then(|b| usize::try_from(b).ok())
        .ok_or_else(|| "o limite precisa estar entre 1 byte e 1 GiB; para corpos maiores, use streaming".to_owned())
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
        let mut skip_authz = None;
        let mut body_limit = None;
        let mut timeout_ms = None;
        let mut rate_limit = None;
        let mut deprecated: Option<LitStr> = None;
        let mut sunset: Option<LitStr> = None;
        let mut deprecation_link: Option<LitStr> = None;
        let mut sensitive: Option<Ident> = None;
        let mut compress: Option<LitBool> = None;
        let mut decompress: Option<LitBool> = None;
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let key: Ident = input.parse()?;
            if key == "public" {
                return Err(syn::Error::new(
                    key.span(),
                    "`public` não existe; para uma action que não decide acesso a dados de terceiros, \
                     use `skip_authz = \"motivo\"` (ex.: `skip_authz = \"login\"`)",
                ));
            }
            if key == "sensitive" {
                if input.peek(Token![=]) {
                    return Err(syn::Error::new(
                        key.span(),
                        "`sensitive` não recebe valor: `#[action(POST \"/..\", sensitive)]`",
                    ));
                }
                if sensitive.replace(key.clone()).is_some() {
                    return Err(syn::Error::new(key.span(), "`sensitive` repetido"));
                }
                continue;
            }
            input.parse::<Token![=]>()?;
            match key.to_string().as_str() {
                "name" => {
                    let lit: LitStr = input.parse()?;
                    if lit.value().trim().is_empty() {
                        return Err(syn::Error::new(lit.span(), "o nome da rota não pode ser vazio"));
                    }
                    name = Some(lit);
                }
                "skip_authz" => {
                    let lit: LitStr = input.parse()?;
                    let reason = lit.value();
                    if reason.trim().is_empty() || reason.len() > 200 || reason.chars().any(char::is_control) {
                        return Err(syn::Error::new(
                            lit.span(),
                            "`skip_authz` precisa de um motivo de 1 a 200 caracteres (ex.: \"login\", \"própria conta\")",
                        ));
                    }
                    if skip_authz.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), "`skip_authz` repetido"));
                    }
                }
                "body_limit" => {
                    let lit: LitStr = input.parse()?;
                    let bytes = parse_body_limit(&lit.value()).map_err(|e| {
                        syn::Error::new(lit.span(), format!("`body_limit` inválido: {e} (ex.: \"10MB\")"))
                    })?;
                    if body_limit.replace(bytes).is_some() {
                        return Err(syn::Error::new(key.span(), "`body_limit` repetido"));
                    }
                }
                "timeout" => {
                    let lit: LitStr = input.parse()?;
                    let ms = parse_timeout(&lit.value())
                        .map_err(|e| syn::Error::new(lit.span(), format!("`timeout` inválido: {e} (ex.: \"60s\")")))?;
                    if timeout_ms.replace(ms).is_some() {
                        return Err(syn::Error::new(key.span(), "`timeout` repetido"));
                    }
                }
                "rate_limit" => {
                    let lit: LitStr = input.parse()?;
                    check_rate_limit(&lit.value()).map_err(|e| {
                        syn::Error::new(lit.span(), format!("`rate_limit` inválido: {e} (ex.: \"5/min\")"))
                    })?;
                    if rate_limit.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), "`rate_limit` repetido"));
                    }
                }
                "deprecated" | "sunset" => {
                    let lit: LitStr = input.parse()?;
                    check_date(&lit.value()).map_err(|e| {
                        syn::Error::new(lit.span(), format!("`{key}` inválido: {e} (ex.: \"2027-06-30\")"))
                    })?;
                    let slot = if key == "deprecated" { &mut deprecated } else { &mut sunset };
                    if slot.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), format!("`{key}` repetido")));
                    }
                }
                "compress" => {
                    let lit: LitBool = input.parse().map_err(|_| {
                        syn::Error::new(
                            key.span(),
                            "`compress` recebe `false`: `#[action(GET \"/..\", compress = false)]`",
                        )
                    })?;
                    if lit.value {
                        return Err(syn::Error::new(
                            lit.span(),
                            "`compress = true` é o padrão (`web.compression`); declare só `compress = false`",
                        ));
                    }
                    if compress.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), "`compress` repetido"));
                    }
                }
                "decompress" => {
                    let lit: LitBool = input.parse().map_err(|_| {
                        syn::Error::new(
                            key.span(),
                            "`decompress` recebe `true` ou `false`: `#[action(POST \"/..\", decompress = true)]`",
                        )
                    })?;
                    if decompress.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), "`decompress` repetido"));
                    }
                }
                "deprecation_link" => {
                    let lit: LitStr = input.parse()?;
                    check_link(&lit.value())
                        .map_err(|e| syn::Error::new(lit.span(), format!("`deprecation_link` inválido: {e}")))?;
                    if deprecation_link.replace(lit).is_some() {
                        return Err(syn::Error::new(key.span(), "`deprecation_link` repetido"));
                    }
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "argumento desconhecido `{other}`; aceitos nesta versão: name = \"…\", skip_authz = \"motivo\", sensitive, body_limit = \"10MB\", timeout = \"60s\", rate_limit = \"5/min\", compress = false, decompress = true|false, deprecated = \"AAAA-MM-DD\", sunset = \"AAAA-MM-DD\" e deprecation_link = \"https://…\""
                        ),
                    ));
                }
            }
        }
        if deprecated.is_none()
            && let Some(extra) = sunset.as_ref().or(deprecation_link.as_ref())
        {
            return Err(syn::Error::new(
                extra.span(),
                "`sunset` e `deprecation_link` acompanham `deprecated = \"AAAA-MM-DD\"`, a data da depreciação",
            ));
        }
        if let (Some(since), Some(end)) = (&deprecated, &sunset)
            && end.value() < since.value()
        {
            return Err(syn::Error::new(end.span(), "`sunset` não pode vir antes de `deprecated`"));
        }
        Ok(Self {
            method,
            path,
            name,
            skip_authz,
            body_limit,
            timeout_ms,
            rate_limit,
            deprecated,
            sunset,
            deprecation_link,
            sensitive,
            compress,
            decompress,
        })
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
///
/// Autorização (`rors check authz`, ADR 0025): a action cujo corpo tem a instrução
/// `authorize!(..)?;` é marcada como autorizada; qualquer outro uso de `authorize!` no corpo
/// (sem `?`, dentro de closure, como valor) é erro de compilação.
/// `#[action(POST "/session", skip_authz = "login")]` declara, com o motivo, que ela não decide
/// acesso a dados de terceiros. As demais actions de comando são listadas pelo
/// `rors check authz`.
#[proc_macro_attribute]
pub fn action(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(args as ActionArgs);
    let func = parse_macro_input!(item as ItemFn);
    expand_action(args, func).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_action(args: ActionArgs, mut func: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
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

    check_load_has_id(sig, &args.path)?;

    let fn_name = &sig.ident;
    let route_name = args.name.unwrap_or_else(|| LitStr::new(&fn_name.to_string(), fn_name.span()));
    let path = &args.path;
    let method_upper = args.method.to_string();
    let method_variant =
        Ident::new(&(method_upper[..1].to_string() + &method_upper[1..].to_ascii_lowercase()), args.method.span());
    let static_name = format_ident!("__RORS_ACTION_{}", fn_name.to_string().to_ascii_uppercase());
    let route_fn = Ident::new("__rors_route", Span::mixed_site());
    let handler_fn = Ident::new("__rors_handler", Span::mixed_site());
    let mentions = count_authorize_tokens(func.block.to_token_stream());
    let statements = count_authorize_statements(&func.block);
    if mentions > statements {
        return Err(syn::Error::new(
            fn_name.span(),
            "use `authorize!(..)?;` como instrução no corpo da action (fora de closures e funções \
             internas): o `rors check authz` só considera autorizada a decisão que é aplicada com `?`",
        ));
    }
    if let (Some(sensitive), Some(_)) = (&args.sensitive, &args.skip_authz) {
        return Err(syn::Error::new(
            sensitive.span(),
            "`sensitive` audita a decisão do `authorize!`, e `skip_authz` declara que a action não decide \
             acesso: escolha um",
        ));
    }
    let (authz, skip_reason) = match (&args.skip_authz, statements) {
        (Some(reason), 0) => (quote!(Skipped), quote!(::core::option::Option::Some(#reason))),
        (Some(reason), _) => {
            return Err(syn::Error::new(
                reason.span(),
                "a action tem `skip_authz` e também chama `authorize!`: escolha um (tire `skip_authz` se ela decide acesso)",
            ));
        }
        (None, 0) if args.sensitive.is_some() => {
            return Err(syn::Error::new(
                fn_name.span(),
                "uma action `sensitive` decide o acesso com `authorize!(..)?;`, cuja decisão vai para a \
                 auditoria; esta não tem nenhum",
            ));
        }
        (None, 0) if load_param(sig).is_some() => (quote!(Scoped), quote!(::core::option::Option::None)),
        (None, 0) => (quote!(Unchecked), quote!(::core::option::Option::None)),
        (None, _) => (quote!(Authorized), quote!(::core::option::Option::None)),
    };

    let sensitive = args.sensitive.is_some();
    let compress = args.compress.is_none();
    let decompress = match args.decompress {
        Some(lit) => quote!(::core::option::Option::Some(#lit)),
        None => quote!(::core::option::Option::None),
    };
    if sensitive {
        rewrite_sensitive_block(&mut func.block, &route_name);
    }

    let api = api::shape(&func);
    let webhook = match api::webhook_source(&func) {
        Some(source) => quote!(::core::option::Option::Some(<#source as ::rors::WebhookSource>::NAME)),
        None => quote!(::core::option::Option::None),
    };
    let body_limit = match args.body_limit {
        Some(bytes) => quote!(::core::option::Option::Some(#bytes)),
        None => quote!(::core::option::Option::None),
    };
    let rate_limit = match &args.rate_limit {
        Some(limit) => quote!(::core::option::Option::Some(#limit)),
        None => quote!(::core::option::Option::None),
    };
    let timeout = match args.timeout_ms {
        Some(ms) => quote!(::core::option::Option::Some(::core::time::Duration::from_millis(#ms))),
        None => quote!(::core::option::Option::None),
    };
    let optional = |lit: &Option<LitStr>| match lit {
        Some(lit) => quote!(::core::option::Option::Some(#lit)),
        None => quote!(::core::option::Option::None),
    };
    let deprecated = match &args.deprecated {
        Some(since) => {
            let (sunset, link) = (optional(&args.sunset), optional(&args.deprecation_link));
            quote!(::core::option::Option::Some(::rors::__private::ActionDeprecation {
                since: #since,
                sunset: #sunset,
                link: #link,
            }))
        }
        None => quote!(::core::option::Option::None),
    };

    Ok(quote! {
        #func

        #[::rors::__private::linkme::distributed_slice(::rors::__private::ACTIONS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, clippy::needless_borrow)]
        static #static_name: ::rors::__private::ActionDef = ::rors::__private::ActionDef {
            name: #route_name,
            method: ::rors::__private::HttpMethod::#method_variant,
            path: #path,
            handler: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#fn_name)),
            file: ::core::file!(),
            line: ::core::line!(),
            authz: ::rors::__private::Authz::#authz,
            skip_authz: #skip_reason,
            sensitive: #sensitive,
            body_limit: #body_limit,
            timeout: #timeout,
            rate_limit: #rate_limit,
            compress: #compress,
            decompress: #decompress,
            deprecated: #deprecated,
            webhook: #webhook,
            api: #api,
            route: {
                fn #route_fn() -> ::rors::__private::ActionRoute {
                    // Uma função local, sem genéricos, por action: o maquinário do Axum é
                    // instanciado uma vez para todas (ADR 0060).
                    fn #handler_fn(
                        req: ::rors::__private::axum::extract::Request,
                        ctx: ::rors::Ctx,
                    ) -> ::rors::__private::ActionFuture {
                        ::rors::__private::axum::handler::Handler::call(#fn_name, req, ctx)
                    }
                    ::rors::__private::erased_route(::rors::__private::HttpMethod::#method_variant, #handler_fn)
                }
                #route_fn
            },
        };
    })
}

/// Um parâmetro `Load<R, P>` (ADR 0374) lê o `{id}` da rota: sem ele no caminho, a action só
/// falharia na primeira requisição logada, com `500`. Recusa já na compilação (ADR 0375).
fn check_load_has_id(sig: &syn::Signature, path: &LitStr) -> syn::Result<()> {
    if path.value().split('/').any(|segment| segment == "{id}") {
        return Ok(());
    }
    match load_param(sig) {
        Some(ty) => Err(syn::Error::new_spanned(
            ty,
            format!(
                "`Load` lê o parâmetro `{{id}}` da rota, e o caminho \"{}\" não tem um segmento `{{id}}`: \
                 acrescente-o (ex.: \"/posts/{{id}}\") ou leia o registro na action com \
                 `R::query().scoped::<P>(&quem).find(id, &db)`",
                path.value()
            ),
        )),
        None => Ok(()),
    }
}

/// O tipo do parâmetro `Load<R, P>` da action, se houver: o último segmento do caminho do tipo
/// se chama `Load` e tem dois argumentos genéricos (o `rors::record::Load<R>` tem um só).
fn load_param(sig: &syn::Signature) -> Option<&syn::Type> {
    sig.inputs.iter().find_map(|input| {
        let syn::FnArg::Typed(arg) = input else { return None };
        let syn::Type::Path(ty) = &*arg.ty else { return None };
        let last = ty.path.segments.last()?;
        let syn::PathArguments::AngleBracketed(generics) = &last.arguments else { return None };
        (last.ident == "Load" && generics.args.len() == 2).then_some(&*arg.ty)
    })
}

/// Quantas vezes os tokens chamam uma macro de nome `authorize` (`authorize!`,
/// `rors::authorize!`, `outro::authorize!`).
fn count_authorize_tokens(tokens: proc_macro2::TokenStream) -> usize {
    use proc_macro2::TokenTree;
    let mut count = 0;
    let mut previous_was_authorize = false;
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => previous_was_authorize = ident == "authorize",
            // `authorize != x` tem `!` colado ao `=` (`Spacing::Joint`); a macro, não.
            TokenTree::Punct(punct)
                if punct.as_char() == '!'
                    && punct.spacing() == proc_macro2::Spacing::Alone
                    && previous_was_authorize =>
            {
                count += 1;
                previous_was_authorize = false;
            }
            TokenTree::Group(group) => {
                count += count_authorize_tokens(group.stream());
                previous_was_authorize = false;
            }
            _ => previous_was_authorize = false,
        }
    }
    count
}

/// Quantas instruções `authorize!(..)?;` (ou `rors::authorize!(..)?;`) o bloco tem, também
/// dentro de blocos, `if`/`else` e braços de `match`; closures e funções internas não contam.
fn count_authorize_statements(block: &syn::Block) -> usize {
    block.stmts.iter().map(count_in_stmt).sum()
}

fn count_in_stmt(stmt: &syn::Stmt) -> usize {
    match stmt {
        syn::Stmt::Expr(syn::Expr::Try(t), Some(_)) if is_authorize_call(&t.expr) => 1,
        syn::Stmt::Expr(expr, _) => count_in_expr(expr),
        _ => 0,
    }
}

fn count_in_expr(expr: &syn::Expr) -> usize {
    match expr {
        syn::Expr::Block(b) => count_authorize_statements(&b.block),
        syn::Expr::If(i) => {
            count_authorize_statements(&i.then_branch) + i.else_branch.as_ref().map_or(0, |(_, e)| count_in_expr(e))
        }
        syn::Expr::Match(m) => m.arms.iter().map(|arm| count_in_expr(&arm.body)).sum(),
        _ => 0,
    }
}

/// Numa action `sensitive`, troca cada instrução `authorize!(decisão)?;` contada por
/// [`count_authorize_statements`] por `::rors::__authorize_sensitive!("rota", decisão)?;`, que
/// registra também a decisão que permite. Os tokens da decisão passam como vieram, para o nome
/// da policy no log ser o mesmo do `authorize!`; argumentos fora do formato dão o erro de
/// compilação do próprio `authorize!`.
fn rewrite_sensitive_block(block: &mut syn::Block, route: &LitStr) {
    for stmt in &mut block.stmts {
        match stmt {
            syn::Stmt::Expr(syn::Expr::Try(t), Some(_)) if is_authorize_call(&t.expr) => {
                if let syn::Expr::Macro(m) = &mut *t.expr {
                    let decision = std::mem::take(&mut m.mac.tokens);
                    m.mac.path = syn::parse_quote!(::rors::__authorize_sensitive);
                    m.mac.tokens = quote!(#route, #decision);
                }
            }
            syn::Stmt::Expr(expr, _) => rewrite_sensitive_expr(expr, route),
            _ => {}
        }
    }
}

fn rewrite_sensitive_expr(expr: &mut syn::Expr, route: &LitStr) {
    match expr {
        syn::Expr::Block(b) => rewrite_sensitive_block(&mut b.block, route),
        syn::Expr::If(i) => {
            rewrite_sensitive_block(&mut i.then_branch, route);
            if let Some((_, e)) = &mut i.else_branch {
                rewrite_sensitive_expr(e, route);
            }
        }
        syn::Expr::Match(m) => m.arms.iter_mut().for_each(|arm| rewrite_sensitive_expr(&mut arm.body, route)),
        _ => {}
    }
}

fn is_authorize_call(expr: &syn::Expr) -> bool {
    let syn::Expr::Macro(m) = expr else {
        return false;
    };
    let names: Vec<String> = m.mac.path.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(names.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), ["authorize"] | ["rors", "authorize"])
}

/// Registra uma migration de schema, descoberta em tempo de link (sem lista para editar).
///
/// O argumento é o identificador `AAAAMMDDhhmmss_nome_em_snake_case`, validado na
/// compilação; a versão define a ordem de execução. A função recebe `&mut Migration`.
///
/// ```ignore
/// use rors::record::Migration;
///
/// #[rors::migration("20261205120000_create_products")]
/// fn create_products(m: &mut Migration) {
///     m.create_table("products", |t| {
///         t.string("name");
///         t.timestamps();
///     });
/// }
/// ```
#[proc_macro_attribute]
pub fn migration(args: TokenStream, item: TokenStream) -> TokenStream {
    let id = parse_macro_input!(args as LitStr);
    let func = parse_macro_input!(item as ItemFn);
    expand_migration(&id, func).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_migration(id: &LitStr, func: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let (version, name) = parse_migration_id(&id.value()).map_err(|reason| {
        syn::Error::new(
            id.span(),
            format!(
                "[RORS-DB-005] identificador de migration inválido: {reason}. Use \"AAAAMMDDhhmmss_nome_em_snake_case\""
            ),
        )
    })?;
    let sig = &func.sig;
    if sig.asyncness.is_some() {
        return Err(syn::Error::new_spanned(
            sig.asyncness,
            "uma migration é `fn`, não `async fn`: ela só descreve as mudanças",
        ));
    }
    if !sig.generics.params.is_empty() || sig.receiver().is_some() || sig.inputs.len() != 1 {
        return Err(syn::Error::new_spanned(sig, "assinatura esperada: `fn nome(m: &mut Migration)`"));
    }

    let fn_name = &sig.ident;
    let static_name = format_ident!("__RORS_MIGRATION_{}", version.to_string());
    let version = proc_macro2::Literal::i64_unsuffixed(version);
    Ok(quote! {
        #func

        #[::rors::__private::linkme::distributed_slice(::rors::__private::MIGRATIONS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir da versão")]
        static #static_name: ::rors::__private::MigrationDef = ::rors::__private::MigrationDef {
            version: #version,
            name: #name,
            file: ::core::file!(),
            define: #fn_name,
        };
    })
}

/// Liga um struct a uma tabela e gera `find`, `find_by`, `all`, `page`, `count`, `create`,
/// `update`, `reload`, `exists`, `preload`, `delete` e `query`, além do apelido `<Struct>Id` para
/// a chave primária (ADRs 0004, 0005, 0280 e 0281).
///
/// Exige `#[record(table = "...")]` e o campo `id`. Com `#[record(timestamps)]`, os campos
/// `created_at` e `updated_at` são preenchidos pelo framework.
///
/// Gera também, ao lado do struct, um módulo com o nome da tabela e uma coluna tipada por campo
/// (`products::name`), usada no query builder; `#[record(columns = "outro_nome")]` muda o nome
/// do módulo (dois Records da mesma tabela no mesmo módulo). Dentro dele, os tipos dos campos
/// são resolvidos com `use super::*`: escreva-os importados ou com caminho absoluto.
///
/// Associações (ADR 0006) são declaradas no mesmo atributo:
///
/// - `belongs_to(Category)`: chave `category_id` neste Record, do tipo `Id<Category>` ou
///   `Option<Id<Category>>`; gera `p.category(&db).await?`, que devolve `Category` ou
///   `Option<Category>`;
/// - `has_many(Review)`: chave `product_id` em `Review`; gera `p.reviews()`, um
///   `QueryOf<Review>`;
/// - `has_one(Inventory)`: chave `product_id` em `Inventory`; gera
///   `p.inventory(&db).await?`, que devolve `Option<Inventory>`.
///
/// `name = "..."` e `fk = "..."` mudam o nome (padrão: o tipo em snake_case, no plural em
/// `has_many`) e a chave estrangeira. Cada associação gera também um descritor no módulo de
/// colunas (`products::category`), usado em `query().with(..)` e nos filtros `has(..)` e
/// `exists()`. O alvo é o nome do Record ou um caminho `crate::...`, nunca `self::`/`super::`.
///
/// Os métodos são inerentes ao struct, então seus nomes ficam reservados: não defina no
/// mesmo struct `find`, `find_by`, `all`, `page`, `count`, `create`, `update`, `reload`,
/// `exists`, `preload`, `delete`, `query` nem os nomes das associações, e não declare outro
/// item chamado `<Struct>Id` ou com o nome do módulo de colunas no mesmo módulo. Uma associação não pode se chamar como um campo, como
/// outra associação, como esses métodos ou como os de `With` (`record`, `loaded`,
/// `into_parts`).
///
/// ```ignore
/// #[derive(Record, Debug, Clone, Serialize)]
/// #[record(table = "products", timestamps, belongs_to(Category), has_many(Review))]
/// pub struct Product {
///     pub id: ProductId,
///     pub name: String,
///     pub category_id: CategoryId,
///     pub created_at: Timestamp,
///     pub updated_at: Timestamp,
/// }
/// ```
#[proc_macro_derive(Record, attributes(record))]
pub fn derive_record(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_record(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Dados aceitos para criar ou alterar um Record, com validações (ADR 0004).
///
/// `#[changeset(for = Record)]` liga ao Record; cada campo precisa existir nele com o mesmo
/// tipo, salvo os marcados com `#[changeset(skip)]`. Com `#[changeset(for = Record, prepare)]`,
/// o método inerente `fn prepare(&mut self)` roda antes das validações (sem o `prepare` no
/// atributo, o método não é chamado). Validações: `not_blank`, `email`, `length(min, max)`,
/// `range(min, max)` e `custom = função`, onde a função recebe `&T` e devolve
/// `Result<(), String>`. Em campos `Option<T>`, elas valem só para `Some`; o `Option` é
/// reconhecido pela escrita do tipo, então um apelido (`type Talvez = Option<String>`) não
/// é tratado como opcional.
///
/// Uma coluna derivada (preenchida no `prepare`, com `#[serde(skip)]`) pode ter seus erros,
/// de validação e de unicidade, mostrados em outro campo: `#[changeset(errors_on = "name")]`.
///
/// ```ignore
/// #[derive(Changeset, Deserialize)]
/// #[changeset(for = Product)]
/// #[serde(deny_unknown_fields)]
/// pub struct ProductForm {
///     #[validate(not_blank, length(max = 120))]
///     pub name: String,
/// }
/// ```
#[proc_macro_derive(Changeset, attributes(changeset, validate))]
pub fn derive_changeset(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_changeset(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Struct de resultado de `sql!`: cada campo é lido da coluna de mesmo nome (ADR 0008).
///
/// Os tipos de campo são os mesmos dos Records (`String`, inteiros, `f64`, `bool`,
/// `Timestamp`, `Date`, `Id<T>` e `Option<T>`). Uma coluna ausente ou de outro tipo falha na
/// leitura com `RORS-DB-003`, com o struct e a coluna no contexto.
///
/// ```ignore
/// #[derive(Row, Debug, Serialize)]
/// pub struct CategoryCount { pub name: String, pub children: i64 }
///
/// let rows: Vec<CategoryCount> = sql!("SELECT c.name, COUNT(s.id) AS children FROM categories c
///     LEFT JOIN categories s ON s.parent_id = c.id GROUP BY c.name").fetch_all(&ctx.db()).await?;
/// ```
#[proc_macro_derive(Row)]
pub fn derive_row(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    record::expand_row(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Escopos encadeáveis (docs/04 §4.3, ADR 0079): num `impl` do Record, cada função que recebe
/// `QueryOf<Self>` e devolve `QueryOf<Self>` vira também um método de `QueryOf<Record>`, pela
/// trait `<Record>Scopes` gerada ao lado. As demais funções do `impl` ficam como estão.
///
/// ```ignore
/// #[scopes]
/// impl Product {
///     pub fn published(q: QueryOf<Self>) -> QueryOf<Self> {
///         q.filter(products::published.eq(true))
///     }
///     pub fn search(q: QueryOf<Self>, term: &str) -> QueryOf<Self> {
///         q.filter(products::name.icontains(term))
///     }
/// }
///
/// // Em outro módulo, importe a trait: `use crate::features::catalog::ProductScopes;`
/// let found = Product::query().published().search("tênis").all(&db).await?;
/// ```
#[proc_macro_attribute]
pub fn scopes(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        let args = proc_macro2::TokenStream::from(args);
        return syn::Error::new_spanned(args, "`#[scopes]` não recebe argumentos").into_compile_error().into();
    }
    let item = parse_macro_input!(item as syn::ItemImpl);
    scopes::expand(&item).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Um `Debug` que mostra `[FILTERED]` no lugar dos campos sensíveis (ADR 0191), para que um
/// `{:?}` num log não vaze o valor.
///
/// Sai filtrado o campo com `#[sensitive]` e o campo cujo nome contém `password`, `token`,
/// `secret`, `authorization`, `api_key`, `cpf` ou `card_number`; `#[sensitive(false)]` mostra um
/// campo que só parece sensível (`token_count`). Aceita structs com campos nomeados, tuplas e
/// unitárias.
///
/// ```ignore
/// #[derive(RedactedDebug)]
/// pub struct Account {
///     pub email: String,
///     pub password_hash: String, // [FILTERED] pelo nome
///     #[sensitive]
///     pub phone: String,
/// }
/// ```
#[proc_macro_derive(RedactedDebug, attributes(sensitive))]
pub fn derive_redacted_debug(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    redacted::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Enum sem dados gravado como texto numa coluna `string` (ADR 0076): cada variante vira o seu
/// nome em snake_case (`InReview` → `"in_review"`), e o enum vira campo de Record e de changeset.
///
/// Para o JSON ser igual ao banco, use `#[serde(rename_all = "snake_case")]` e nenhum `rename`
/// nas variantes (o derive recusa os outros). Um valor gravado fora da lista é erro de leitura.
///
/// ```ignore
/// #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Contract, DbEnum)]
/// #[serde(rename_all = "snake_case")]
/// pub enum ProductStatus {
///     Draft,
///     Published,
/// }
/// ```
#[proc_macro_derive(DbEnum)]
pub fn derive_db_enum(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    db_enum::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Permissões do RBAC (ADR 0379): um enum sem dados com a chave estável de cada variante,
/// gravada nos papéis, em `#[perm("recurso.acao")]`. A chave é obrigatória, em snake_case
/// minúsculo com dois ou mais trechos separados por ponto, até 100 bytes e sem repetir; tudo
/// conferido na compilação. Gera `rors::policy::Permission` (`ALL`, `key`, `from_key`).
///
/// ```ignore
/// #[derive(Debug, Clone, Copy, PartialEq, Eq, Permission)]
/// pub enum Perm {
///     #[perm("products.create")]
///     ProductsCreate,
///     #[perm("orders.refund")]
///     OrdersRefund,
/// }
///
/// let perms = Permissions::<Perm>::from_keys(chaves_dos_papeis);
/// authorize!(perms.require(Perm::OrdersRefund))?;
/// ```
#[proc_macro_derive(Permission, attributes(perm))]
pub fn derive_permission(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    permission::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Tipo com declaração TypeScript em `contracts.ts` (ADR 0016), como o serde o escreve em JSON.
///
/// Respeita `#[serde(rename, rename_all, skip, skip_serializing, skip_serializing_if)]`;
/// `#[contract(rename = "Nome")]` muda o nome em TypeScript. Structs, newtypes, tuplas, enums
/// sem dados (união de textos) e enums com dados, também com `tag`, `content` ou `untagged`
/// (uma união com uma variante por linha, ADR 0270), são aceitos, assim como
/// `#[serde(flatten)]` numa struct com campos nomeados (uma interseção, ADR 0271; num `Option`,
/// todos os campos ou nenhum, ADR 0296), e tipos genéricos sem limites na definição
/// (`Listing<T>`, ADR 0272), também com lifetimes (ADR 0297); limites e `const` ainda não
/// (`RORS-CONTRACT-005`). Os `///` do tipo, dos campos, das variantes e dos campos de
/// variante viram JSDoc e `description` no JSON Schema (ADR 0294). Um campo que vai sair da
/// API leva `#[contract(deprecated)]` ou `#[contract(deprecated = "nota")]`: `@deprecated` no
/// JSDoc e `deprecated: true` no esquema (ADR 0336).
///
/// ```ignore
/// #[derive(Serialize, Contract)]
/// pub struct ProductCard {
///     pub id: Id<Product>,
///     pub name: String,
///     pub price_cents: i64,
/// }
/// ```
#[proc_macro_derive(Contract, attributes(contract))]
pub fn derive_contract(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    contract::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Job em segundo plano (ADR 0022): implementa `rors::jobs::Job` e registra o tipo para o
/// worker, que o encontra pelo nome gravado na tabela `rors_jobs`.
///
/// Opções em `#[job(..)]`: `queue = "fila"` (padrão `default`), `max_attempts = N` (padrão
/// `5`, de 1 a 100) e `name = "Nome"` (padrão: o nome do tipo; mude-o só sem jobs pendentes).
/// O tipo precisa de `Serialize`, `Deserialize` e de uma implementação de `Perform`.
///
/// ```ignore
/// #[derive(Job, Serialize, Deserialize)]
/// #[job(queue = "mailers", max_attempts = 3)]
/// pub struct SendWelcome {
///     pub user_id: i64,
/// }
///
/// impl Perform for SendWelcome {
///     async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
///         Ok(())
///     }
/// }
/// ```
#[proc_macro_derive(Job, attributes(job))]
pub fn derive_job(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    job::expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Corpos de e-mail em templates Askama conferidos na compilação (ADR 0048).
///
/// Implementa `rors::mailer::MailTemplate`. Os caminhos são relativos ao arquivo `.rs` do struct;
/// o texto (`.txt`) é obrigatório e o HTML (`.html`, com escape) é opcional. Os campos do struct
/// são as variáveis dos templates.
///
/// ```ignore
/// use rors::mailer::{Mail, MailTemplate};
///
/// #[derive(MailTemplate)]
/// #[mail(text = "templates/welcome.txt", html = "templates/welcome.html")]
/// pub struct Welcome<'a> {
///     pub name: &'a str,
/// }
///
/// let mail = Mail::new("ana@exemplo.com", "Bem-vinda").with_template(&Welcome { name: "Ana" })?;
/// ```
#[proc_macro_derive(MailTemplate, attributes(mail))]
pub fn derive_mail_template(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    mail::expand(&input, source_dir().as_deref()).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Registra um preview de e-mail para o painel `/_rors/mail` (ADR 0145).
///
/// A função não recebe argumentos e devolve `Result<Mail, MailError>`, montado com dados
/// fictícios; o painel a chama quando alguém abre o preview e mostra o texto e o HTML sem enviar
/// nada. O nome do preview é o caminho da função (`module_path!()` e o nome), único por
/// construção.
///
/// ```ignore
/// use rors::mailer::{Mail, MailError, mail_preview};
///
/// #[mail_preview]
/// pub fn preview_boas_vindas() -> Result<Mail, MailError> {
///     BoasVindasMail { name: "Ana".to_owned() }.to_mail("ana@example.com")
/// }
/// ```
#[proc_macro_attribute]
pub fn mail_preview(args: TokenStream, item: TokenStream) -> TokenStream {
    let func = parse_macro_input!(item as ItemFn);
    mail::expand_preview(args.into(), func).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Registra a função como assinante de um evento de domínio (ADR 0346).
///
/// A função é `async fn(ctx: Ctx, event: E) -> Result<(), JobError>`, com `E` que implementa
/// `rors::jobs::Event`. Cada `rors::jobs::emit(&evento, &mut tx)` grava uma entrega por assinante
/// do evento, e o worker chama a função com os dados. O nome do assinante, gravado nas entregas,
/// é o caminho da função (`module_path!()` e o nome); `#[subscriber(name = "…")]` fixa outro.
///
/// ```ignore
/// use rors::prelude::*;
///
/// #[subscriber]
/// async fn send_receipt(ctx: Ctx, event: OrderPaid) -> Result<(), JobError> {
///     // …
///     Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn subscriber(args: TokenStream, item: TokenStream) -> TokenStream {
    let func = parse_macro_input!(item as ItemFn);
    subscriber::expand(args.into(), func).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// A pasta do arquivo que chamou a macro, absoluta (o `rustc` recebe caminhos relativos à raiz do
/// workspace, que é a pasta em que roda).
fn source_dir() -> Option<std::path::PathBuf> {
    let file = proc_macro::Span::call_site().local_file()?;
    let dir = file.parent()?.to_path_buf();
    if dir.is_absolute() { Some(dir) } else { std::env::current_dir().ok().map(|cwd| cwd.join(dir)) }
}

/// Schema do banco, como gerado em `db/schema.rs` por `db migrate` (ADR 0008).
///
/// Expande para `pub const SCHEMA: rors::record::Schema`. Não escreva à mão: o arquivo é
/// regenerado a partir do banco por `rors db migrate`, `rors db rollback` e `rors db schema`.
///
/// ```ignore
/// rors::schema! {
///     categories {
///         id -> BigInt [primary_key],
///         name -> Text [unique],
///         parent_id -> BigInt [null, references categories(id)],
///     }
/// }
/// ```
#[proc_macro]
pub fn schema(input: TokenStream) -> TokenStream {
    schema::expand_schema(input.into()).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// SQL livre verificado na compilação contra `db/schema.rs` (nível 3, ADR 0008).
///
/// - `{expressão}` vira parâmetro (`$n` no PostgreSQL, `?` no SQLite), nunca texto. O valor
///   precisa ser de um tipo de campo, `&str` ou `&[u8]`; comparado ou gravado numa coluna, o
///   tipo é conferido contra ela (`RORS-SQL-007`). `{{` e `}}` são chaves literais; dentro
///   de uma string SQL, `{nome}` é erro (`RORS-SQL-006`), porque ali não seria parâmetro.
/// - Aceita uma única instrução `SELECT`/`WITH`, `INSERT`, `UPDATE` ou `DELETE` (`RORS-SQL-003`).
/// - Tabelas (`RORS-SQL-004`) e colunas (`RORS-SQL-005`) precisam existir no schema.
/// - `sql!(unchecked: "…")` pula a validação contra o schema, mantendo os parâmetros e a
///   regra de uma única instrução DML.
///
/// Devolve `rors::record::Sql`; execute com `fetch_all`, `fetch_one`, `fetch_optional`,
/// `fetch_scalar` ou `execute`, passando `&db` ou `&mut tx`.
///
/// ```ignore
/// let total: i64 = sql!("SELECT COUNT(*) FROM categories WHERE parent_id = {id}")
///     .fetch_scalar(&ctx.db())
///     .await?;
/// ```
#[proc_macro]
pub fn sql(input: TokenStream) -> TokenStream {
    sql::expand_sql(input).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Os arquivos `config/locales/<idioma>/*.ftl` do projeto, conferidos e embutidos no binário
/// (ADR 0026): `App::builder().i18n(rors::locales!())`.
///
/// Erro de compilação (`RORS-I18N-004`) sem arquivos, com sintaxe Fluent inválida ou com uma
/// mensagem repetida no mesmo idioma.
#[proc_macro]
pub fn locales(input: TokenStream) -> TokenStream {
    i18n::expand_locales(input.into()).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Mensagem traduzida, conferida na compilação: `t!(locale, "chave", nome = valor)`.
///
/// - `locale` é um `rors::i18n::Locale` (extrator da action ou `ctx.i18n().locale("en")`).
/// - A chave precisa existir em todos os idiomas de `config/locales/` e os argumentos precisam
///   ser exatamente as variáveis que as traduções usam (`RORS-I18N-004`).
/// - Valores: texto (`&str`, `String`) ou número (o número escolhe a forma do plural).
/// - Devolve `String` em texto puro, sem escape: em HTML montado à mão, use
///   `rors::html::escape`. Os argumentos de texto chegam sem controles bidirecionais.
///
/// ```ignore
/// let text = t!(locale, "catalog-product-created", name = &product.name);
/// ```
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    i18n::expand_t(input.into()).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Registra uma migration de dados (ADR 0103), rodada por `db data`, separada das de schema.
///
/// A função processa **um lote** a partir do cursor (`None` no primeiro) e diz onde parou:
/// `DataStep::Next(cursor)` para continuar ou `DataStep::Done`. Cada lote roda numa transação que
/// também grava o cursor, então vale uma vez só; uma falha desfaz só o lote.
///
/// ```ignore
/// use rors::prelude::*;
/// use rors::record::{DataStep, DbError, Id, Tx};
///
/// #[rors::data_migration("20261208120000_backfill_slugs")]
/// async fn backfill_slugs(tx: &mut Tx, after: Option<i64>) -> Result<DataStep, DbError> {
///     let batch = Product::query()
///         .filter(products::id.gt(Id::new(after.unwrap_or(0))))
///         .order(products::id.asc())
///         .limit(500)
///         .all(&mut *tx)
///         .await?;
///     let Some(last) = batch.last().map(|p| p.id.get()) else { return Ok(DataStep::Done) };
///     for product in batch { /* … */ }
///     Ok(DataStep::Next(last))
/// }
/// ```
#[proc_macro_attribute]
pub fn data_migration(args: TokenStream, item: TokenStream) -> TokenStream {
    let id = parse_macro_input!(args as LitStr);
    let func = parse_macro_input!(item as ItemFn);
    expand_data_migration(&id, func).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_data_migration(id: &LitStr, func: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let (version, name) = parse_migration_id(&id.value()).map_err(|reason| {
        syn::Error::new(
            id.span(),
            format!(
                "[RORS-DB-005] identificador de migration de dados inválido: {reason}. Use \"AAAAMMDDhhmmss_nome_em_snake_case\""
            ),
        )
    })?;
    let sig = &func.sig;
    if sig.asyncness.is_none() || !sig.generics.params.is_empty() || sig.receiver().is_some() || sig.inputs.len() != 2 {
        return Err(syn::Error::new_spanned(
            sig,
            "assinatura esperada: `async fn nome(tx: &mut Tx, after: Option<i64>) -> Result<DataStep, DbError>`",
        ));
    }
    let fn_name = &sig.ident;
    let step_name = format_ident!("__rors_data_step_{}", version.to_string());
    let static_name = format_ident!("__RORS_DATA_MIGRATION_{}", version.to_string());
    let version = proc_macro2::Literal::i64_unsuffixed(version);
    Ok(quote! {
        #func

        #[doc(hidden)]
        fn #step_name(
            tx: &mut ::rors::record::Tx,
            after: ::core::option::Option<i64>,
        ) -> ::rors::__private::StepFuture<'_> {
            ::std::boxed::Box::pin(#fn_name(tx, after))
        }

        #[::rors::__private::linkme::distributed_slice(::rors::__private::DATA_MIGRATIONS)]
        #[linkme(crate = ::rors::__private::linkme)]
        #[doc(hidden)]
        #[allow(non_upper_case_globals, reason = "nome gerado a partir da versão")]
        static #static_name: ::rors::__private::DataMigrationDef = ::rors::__private::DataMigrationDef {
            version: #version,
            name: #name,
            file: ::core::file!(),
            step: #step_name,
        };
    })
}

/// Mesmas regras de `rors_record::migration::parse_id`, aplicadas na compilação.
fn parse_migration_id(id: &str) -> Result<(i64, String), &'static str> {
    let (version, name) = id.split_once('_').ok_or("falta o `_` entre a versão e o nome")?;
    if version.len() != 14 || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err("a versão precisa ter 14 dígitos (AAAAMMDDhhmmss)");
    }
    let part = |from: usize, to: usize| version.get(from..to).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let (month, day, hour, minute, second) = (part(4, 6), part(6, 8), part(8, 10), part(10, 12), part(12, 14));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return Err("a versão não é uma data e hora válidas");
    }
    let mut chars = name.chars();
    let valid_name = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid_name {
        return Err("o nome precisa estar em snake_case minúsculo e começar com letra");
    }
    let version = version.parse::<i64>().map_err(|_| "versão fora do intervalo")?;
    Ok((version, name.to_owned()))
}

#[cfg(test)]
mod migration_id_tests {
    use super::parse_migration_id;

    #[test]
    fn same_rules_as_the_runtime_parser() {
        assert_eq!(
            parse_migration_id("20261205120000_create_products"),
            Ok((20261205120000, "create_products".into()))
        );
        for bad in ["x", "2026120512000_x", "20261305120000_x", "20261205120060_x", "20261205120000_X"] {
            assert!(parse_migration_id(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod action_tests {
    use quote::quote;

    use super::{ActionArgs, check_date, check_link, check_rate_limit, expand_action, parse_body_limit, parse_timeout};

    fn expand(args: proc_macro2::TokenStream, body: proc_macro2::TokenStream) -> Result<String, String> {
        let args: ActionArgs = syn::parse2(args).map_err(|e| e.to_string())?;
        let func: syn::ItemFn = syn::parse2(quote!(async fn act() -> Result<u8> #body)).map_err(|e| e.to_string())?;
        expand_action(args, func).map(|t| t.to_string()).map_err(|e| e.to_string())
    }

    fn authz(body: proc_macro2::TokenStream) -> Result<String, String> {
        expand(quote!(POST "/x"), body).map(|out| {
            ["Authorized", "Skipped", "Unchecked"]
                .into_iter()
                .find(|v| out.contains(&format!("Authz :: {v}")))
                .unwrap_or("?")
                .to_owned()
        })
    }

    #[test]
    fn a_load_without_authorize_is_scoped_and_authorize_still_wins() {
        let authz =
            |method: proc_macro2::TokenStream, param: proc_macro2::TokenStream, body: proc_macro2::TokenStream| {
                let args: ActionArgs = syn::parse2(quote!(#method "/posts/{id}")).expect("argumentos");
                let func: syn::ItemFn = syn::parse2(quote!(async fn act(#param) -> Result<u8> #body)).expect("função");
                let out = expand_action(args, func).expect("expande").to_string();
                ["Authorized", "Skipped", "Unchecked", "Scoped"]
                    .into_iter()
                    .find(|v| out.contains(&format!("Authz :: {v}")))
                    .unwrap_or("?")
            };
        let load = quote!(post: Load<Post, PostPolicy>);
        assert_eq!(authz(quote!(GET), load.clone(), quote!({ Ok(1) })), "Scoped");
        assert_eq!(authz(quote!(PUT), load.clone(), quote!({ Ok(1) })), "Scoped", "o `check authz` recusa na escrita");
        assert_eq!(
            authz(
                quote!(PUT),
                load,
                quote!({
                    authorize!(p::update(&post))?;
                    Ok(1)
                })
            ),
            "Authorized"
        );
        assert_eq!(authz(quote!(GET), quote!(id: Path<Id<Post>>), quote!({ Ok(1) })), "Unchecked");
    }

    #[test]
    fn a_sensitive_action_audits_every_authorize_statement() {
        let out = expand(
            quote!(POST "/orders/{id}/refund", name = "orders.refund", sensitive),
            quote!({
                authorize!(perms.require(Perm::OrdersRefund))?;
                if big {
                    rors::authorize!(p::large(&order),)?;
                } else {
                    match x {
                        _ => {
                            authorize!(p::other(&order))?;
                        }
                    }
                }
                Ok(1)
            }),
        )
        .expect("expande");
        assert_eq!(out.matches(":: rors :: __authorize_sensitive !").count(), 3, "{out}");
        assert!(!out.contains(" authorize !"), "nenhum `authorize!` fica sem auditoria: {out}");
        assert!(out.contains(r#"__authorize_sensitive ! ("orders.refund" , perms . require"#), "{out}");
        assert!(out.contains("Authz :: Authorized"), "{out}");

        let plain = expand(
            quote!(POST "/x"),
            quote!({
                authorize!(ok)?;
                Ok(1)
            }),
        )
        .expect("expande");
        assert!(plain.contains("authorize ! (ok)") && !plain.contains("authorize_sensitive"), "{plain}");

        let none = expand(quote!(POST "/x", sensitive), quote!({ Ok(1) })).expect_err("sem decisão");
        assert!(none.contains("`sensitive` decide o acesso com `authorize!(..)?;`"), "{none}");
        let skip = expand(quote!(POST "/x", sensitive, skip_authz = "login"), quote!({ Ok(1) }));
        assert!(skip.is_err(), "`skip_authz` não decide nada para auditar");
        let twice = expand(quote!(POST "/x", sensitive, sensitive), quote!({ Ok(1) })).expect_err("repetido");
        assert!(twice.contains("`sensitive` repetido"), "{twice}");
        let valued = expand(quote!(POST "/x", sensitive = "sim"), quote!({ Ok(1) })).expect_err("com valor");
        assert!(valued.contains("não recebe valor"), "{valued}");
    }

    #[test]
    fn load_requires_an_id_segment_in_the_path() {
        let with = |path: &str, param: proc_macro2::TokenStream| {
            let args: ActionArgs = syn::parse2(quote!(GET #path)).expect("argumentos");
            let func: syn::ItemFn = syn::parse2(quote!(async fn act(#param) -> u8 { 1 })).expect("função");
            expand_action(args, func).map(|_| ()).map_err(|e| e.to_string())
        };
        assert_eq!(with("/posts/{id}", quote!(post: Load<Post, PostPolicy>)), Ok(()));
        assert_eq!(with("/posts/{id}/edit", quote!(post: rors::policy::Load<Post, PostPolicy>)), Ok(()));
        let err = with("/posts/{post_id}", quote!(post: Load<Post, PostPolicy>)).expect_err("sem `{id}`");
        assert!(err.contains("`Load` lê o parâmetro `{id}`") && err.contains("/posts/{post_id}"), "{err}");
        assert!(with("/posts", quote!(post: rors::policy::Load<Post, PostPolicy>)).is_err());
        // outros tipos de nome `Load` (um parâmetro só) e `{id}` como parte de outro segmento
        assert_eq!(with("/posts", quote!(x: Load<Post>)), Ok(()));
        assert!(with("/posts/x{id}", quote!(post: Load<Post, PostPolicy>)).is_err());
    }

    #[test]
    fn only_authorize_applied_with_question_mark_counts() {
        assert_eq!(
            authz(quote!({
                authorize!(p::delete(&s))?;
                Ok(1)
            }))
            .unwrap(),
            "Authorized"
        );
        assert_eq!(
            authz(quote!({
                rors::authorize!(ok)?;
                Ok(1)
            }))
            .unwrap(),
            "Authorized"
        );
        assert_eq!(
            authz(quote!({
                if x {
                    authorize!(a)?;
                } else {
                    authorize!(b)?;
                }
                Ok(1)
            }))
            .unwrap(),
            "Authorized"
        );
        assert_eq!(
            authz(quote!({
                match x {
                    _ => {
                        authorize!(a)?;
                    }
                }
                Ok(1)
            }))
            .unwrap(),
            "Authorized"
        );
        assert_eq!(
            authz(quote!({
                let authorize = 1;
                authorize != 2;
                Ok(1)
            }))
            .unwrap(),
            "Unchecked"
        );
        assert_eq!(
            authz(quote!({
                let s = "authorize!(x)";
                Ok(1)
            }))
            .unwrap(),
            "Unchecked"
        );
    }

    #[test]
    fn body_limit_accepts_decimal_and_binary_units_up_to_one_gib() {
        assert_eq!(parse_body_limit("1024"), Ok(1024));
        assert_eq!(parse_body_limit("10MB"), Ok(10_000_000));
        assert_eq!(parse_body_limit("16KiB"), Ok(16 * 1024));
        assert_eq!(parse_body_limit("1GiB"), Ok(1 << 30));
        for bad in ["0", "2GiB", "10mb", "MB", "1.5MB", "-1", "99999999999999999999GB"] {
            assert!(parse_body_limit(bad).is_err(), "{bad}");
        }
        let out = expand(quote!(POST "/x", body_limit = "2MiB"), quote!({ Ok(1) })).unwrap();
        assert!(out.contains("body_limit : :: core :: option :: Option :: Some (2097152usize)"), "{out}");
        for args in [quote!(POST "/x", body_limit = "1TB"), quote!(POST "/x", body_limit = "1KB", body_limit = "2KB")] {
            let err = expand(args, quote!({ Ok(1) })).unwrap_err();
            assert!(err.contains("body_limit"), "{err}");
        }
    }

    #[test]
    fn timeout_accepts_ms_s_and_m_up_to_ten_minutes() {
        assert_eq!(parse_timeout("500ms"), Ok(500));
        assert_eq!(parse_timeout("60s"), Ok(60_000));
        assert_eq!(parse_timeout("10m"), Ok(600_000));
        for bad in ["0s", "11m", "60", "1h", "1.5s", "s", "99999999999999999999m"] {
            assert!(parse_timeout(bad).is_err(), "{bad}");
        }
        let out = expand(quote!(GET "/x", timeout = "2s"), quote!({ Ok(1) })).unwrap();
        assert!(out.contains("Duration :: from_millis (2000u64)"), "{out}");
        for args in [quote!(GET "/x", timeout = "1h"), quote!(GET "/x", timeout = "1s", timeout = "2s")] {
            let err = expand(args, quote!({ Ok(1) })).unwrap_err();
            assert!(err.contains("timeout"), "{err}");
        }
    }

    #[test]
    fn decompress_takes_true_or_false_once() {
        let body = quote!({ Ok(1) });
        let on = expand(quote!(POST "/x", decompress = true), body.clone()).expect("aceito");
        assert!(on.contains("decompress : :: core :: option :: Option :: Some (true)"), "{on}");
        let off = expand(quote!(POST "/x", decompress = false), body.clone()).expect("aceito");
        assert!(off.contains("decompress : :: core :: option :: Option :: Some (false)"), "{off}");
        let unset = expand(quote!(POST "/x"), body.clone()).expect("aceito");
        assert!(unset.contains("decompress : :: core :: option :: Option :: None"), "{unset}");
        let err = expand(quote!(POST "/x", decompress = "sim"), body.clone()).unwrap_err();
        assert!(err.contains("`decompress` recebe `true` ou `false`"), "{err}");
        let err = expand(quote!(POST "/x", decompress = true, decompress = true), body).unwrap_err();
        assert!(err.contains("`decompress` repetido"), "{err}");
    }

    #[test]
    fn compress_takes_only_false() {
        let body = quote!({ Ok(1) });
        let off = expand(quote!(GET "/x", compress = false), body.clone()).expect("aceito");
        assert!(off.contains("compress : false"), "{off}");
        let on = expand(quote!(GET "/x"), body.clone()).expect("aceito");
        assert!(on.contains("compress : true"), "o padrão comprime: {on}");
        let err = expand(quote!(GET "/x", compress = true), body.clone()).unwrap_err();
        assert!(err.contains("é o padrão"), "{err}");
        let err = expand(quote!(GET "/x", compress = "no"), body.clone()).unwrap_err();
        assert!(err.contains("`compress` recebe `false`"), "{err}");
        let err = expand(quote!(GET "/x", compress = false, compress = false), body).unwrap_err();
        assert!(err.contains("`compress` repetido"), "{err}");
    }

    #[test]
    fn deprecated_takes_calendar_dates_and_an_optional_sunset_and_link() {
        for ok in ["2026-12-01", "2028-02-29", "1970-01-01"] {
            assert_eq!(check_date(ok), Ok(()), "{ok}");
        }
        for bad in [
            "2027-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "26-12-01",
            "2026-1-01",
            "1969-12-31",
            "2026-12-01x",
        ] {
            assert!(check_date(bad).is_err(), "{bad}");
        }
        assert_eq!(check_link("https://exemplo.com/migracao"), Ok(()));
        for bad in ["exemplo.com", "https://", "https://a b", "https://a\">", "javascript:alert(1)"] {
            assert!(check_link(bad).is_err(), "{bad}");
        }
        let out = expand(
            quote!(GET "/x", deprecated = "2026-12-01", sunset = "2027-06-30", deprecation_link = "https://a.test/m"),
            quote!({ Ok(1) }),
        )
        .unwrap();
        assert!(out.contains("ActionDeprecation"), "{out}");
        assert!(out.contains("since : \"2026-12-01\""), "{out}");
        assert!(out.contains("sunset : :: core :: option :: Option :: Some (\"2027-06-30\")"), "{out}");
        let out = expand(quote!(GET "/x"), quote!({ Ok(1) })).unwrap();
        assert!(out.contains("deprecated : :: core :: option :: Option :: None"), "{out}");
        for (args, expected) in [
            (quote!(GET "/x", deprecated = "2026-02-30"), "`deprecated` inválido"),
            (quote!(GET "/x", sunset = "2027-06-30"), "acompanham `deprecated"),
            (quote!(GET "/x", deprecation_link = "https://a.test"), "acompanham `deprecated"),
            (quote!(GET "/x", deprecated = "2026-12-01", sunset = "2026-11-30"), "antes de `deprecated`"),
            (quote!(GET "/x", deprecated = "2026-12-01", deprecated = "2026-12-02"), "`deprecated` repetido"),
            (quote!(GET "/x", deprecated = "2026-12-01", deprecation_link = "ftp://a"), "`deprecation_link` inválido"),
        ] {
            let err = expand(args, quote!({ Ok(1) })).unwrap_err();
            assert!(err.contains(expected), "{expected}: {err}");
        }
    }

    #[test]
    fn rate_limit_accepts_the_same_rates_as_the_configuration() {
        for ok in ["5/min", "1/s", "100/h", "1000000/d"] {
            assert_eq!(check_rate_limit(ok), Ok(()), "{ok}");
        }
        for bad in ["0/min", "5", "5/minute", "5/m", "-1/s", "1000001/d", " 5/min", "5/min "] {
            assert!(check_rate_limit(bad).is_err(), "{bad}");
        }
        let out = expand(quote!(POST "/x", rate_limit = "5/min"), quote!({ Ok(1) })).unwrap();
        assert!(out.contains("rate_limit : :: core :: option :: Option :: Some (\"5/min\")"), "{out}");
        for args in [quote!(POST "/x", rate_limit = "5"), quote!(POST "/x", rate_limit = "1/s", rate_limit = "2/s")] {
            let err = expand(args, quote!({ Ok(1) })).unwrap_err();
            assert!(err.contains("rate_limit"), "{err}");
        }
    }

    #[test]
    fn authorize_that_is_not_applied_is_a_compile_error() {
        for body in [
            quote!({
                let _ = authorize!(p::delete(&s));
                Ok(1)
            }),
            quote!({
                authorize!(x).ok();
                Ok(1)
            }),
            quote!({
                let check = || authorize!(x);
                Ok(1)
            }),
            quote!({
                let check = || {
                    authorize!(x)?;
                    Ok(())
                };
                Ok(1)
            }),
            quote!({
                fn inner() -> Result<()> {
                    authorize!(x)?;
                    Ok(())
                }
                Ok(1)
            }),
            quote!({
                outro::authorize!(x)?;
                Ok(1)
            }),
            quote!({ authorize!(x) }),
        ] {
            let err = authz(body.clone()).unwrap_err();
            assert!(err.contains("como instrução"), "{body}: {err}");
        }
    }

    #[test]
    fn skip_authz_needs_a_reason_and_excludes_authorize() {
        let out = expand(quote!(POST "/x", name = "x.create", skip_authz = "login"), quote!({ Ok(1) })).unwrap();
        assert!(out.contains("Authz :: Skipped") && out.contains("\"login\""), "{out}");
        let err = expand(
            quote!(POST "/x", skip_authz = "login"),
            quote!({
                authorize!(true)?;
                Ok(1)
            }),
        )
        .unwrap_err();
        assert!(err.contains("escolha um"), "{err}");
        for args in [
            quote!(POST "/x", skip_authz = ""),
            quote!(POST "/x", skip_authz = "a", skip_authz = "b"),
            quote!(POST "/x", public),
            quote!(POST "/x", skip_authz),
        ] {
            assert!(expand(args.clone(), quote!({ Ok(1) })).is_err(), "{args}");
        }
        let err = expand(quote!(POST "/x", public), quote!({ Ok(1) })).unwrap_err();
        assert!(err.contains("skip_authz"), "{err}");
    }
}
