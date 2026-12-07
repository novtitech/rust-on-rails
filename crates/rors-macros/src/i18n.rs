//! `locales!()` e `t!(..)` (ADR 0026): leem `config/locales/<idioma>/*.ftl` na compilação.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fluent_syntax::ast;
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Expr, Ident, LitStr, Token};

const LOCALES_DIR: &str = "config/locales";
/// Maior `.ftl` aceito: arquivos de mensagens, não dados.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_FILES: usize = 1000;
/// Profundidade máxima de `{ outra-mensagem }` ao juntar as variáveis.
const MAX_REFERENCE_DEPTH: usize = 16;
/// Funções do Fluent registradas no `rors-i18n` (`add_builtins`).
const FUNCTIONS: &[&str] = &["NUMBER"];

struct File {
    locale: String,
    /// Relativo à raiz do projeto, com `/`.
    path: String,
    source: String,
}

fn err(span: Span, msg: impl std::fmt::Display) -> syn::Error {
    syn::Error::new(span, format!("[RORS-I18N-004] {msg}"))
}

/// Os `.ftl` em ordem (idioma, arquivo). Sem a pasta, lista vazia.
fn read_files(span: Span) -> syn::Result<Vec<File>> {
    let root = std::env::var("CARGO_MANIFEST_DIR").map_err(|_| err(span, "CARGO_MANIFEST_DIR ausente"))?;
    let dir = Path::new(&root).join(LOCALES_DIR);
    // Links simbólicos são recusados: o conteúdo vai para o binário, e um link poderia
    // embutir um arquivo de fora do projeto.
    let is_link = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    if is_link(&dir) {
        return Err(err(span, format!("{LOCALES_DIR} é um link simbólico; use uma pasta comum")));
    }
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let sorted = |path: &Path| -> syn::Result<Vec<PathBuf>> {
        let entries =
            std::fs::read_dir(path).map_err(|e| err(span, format!("não foi possível ler {}: {e}", path.display())))?;
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        Ok(paths)
    };
    let relative = |path: &Path| path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let mut files = Vec::new();
    for locale_dir in sorted(&dir)? {
        if is_link(&locale_dir) {
            return Err(err(span, format!("{} é um link simbólico; use uma pasta comum", relative(&locale_dir))));
        }
        if !locale_dir.is_dir() {
            continue;
        }
        let Some(locale) = locale_dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if locale.is_empty() || !locale.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(err(span, format!("a pasta `{LOCALES_DIR}/{locale}` não é um identificador de idioma")));
        }
        for path in sorted(&locale_dir)? {
            if path.extension().and_then(|e| e.to_str()) != Some("ftl") {
                continue;
            }
            if is_link(&path) {
                return Err(err(span, format!("{} é um link simbólico; use um arquivo comum", relative(&path))));
            }
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                return Err(err(
                    span,
                    format!("nome de arquivo inválido em {LOCALES_DIR}/{locale}: use letras, números, `-` e `_`"),
                ));
            }
            if files.len() >= MAX_FILES {
                return Err(err(span, format!("mais de {MAX_FILES} arquivos em {LOCALES_DIR}")));
            }
            let rel = format!("{LOCALES_DIR}/{locale}/{name}");
            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if len > MAX_FILE_BYTES {
                return Err(err(span, format!("{rel} passa de 1 MiB")));
            }
            let source =
                std::fs::read_to_string(&path).map_err(|e| err(span, format!("não foi possível ler {rel}: {e}")))?;
            files.push(File { locale: locale.clone(), path: rel, source });
        }
    }
    Ok(files)
}

fn line_of(source: &str, offset: usize) -> usize {
    source.get(..offset).map_or(1, |s| s.matches('\n').count() + 1)
}

fn parse(span: Span, file: &File) -> syn::Result<ast::Resource<&str>> {
    fluent_syntax::parser::parse(file.source.as_str()).map_err(|(_, errors)| {
        let first = errors
            .first()
            .map(|e| format!(" (primeiro na linha {}: {})", line_of(&file.source, e.pos.start), e.kind))
            .unwrap_or_default();
        err(span, format!("{} tem {} erro(s) de sintaxe Fluent{first}", file.path, errors.len()))
    })
}

/// `rors::locales!()`: os `.ftl` do projeto, conferidos e embutidos no binário.
pub fn expand_locales(input: TokenStream) -> syn::Result<TokenStream> {
    let span = Span::call_site();
    if !input.is_empty() {
        return Err(syn::Error::new_spanned(input, "[RORS-I18N-004] `locales!()` não recebe argumentos"));
    }
    let files = read_files(span)?;
    if files.is_empty() {
        return Err(err(
            span,
            format!("nenhum `.ftl` em {LOCALES_DIR}/<idioma>/: crie, por exemplo, {LOCALES_DIR}/pt-BR/app.ftl"),
        ));
    }
    let mut items = Vec::new();
    let mut seen: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let resources: Vec<ast::Resource<&str>> = files.iter().map(|f| parse(span, f)).collect::<syn::Result<_>>()?;
    for (file, resource) in files.iter().zip(&resources) {
        let seen = seen.entry(file.locale.as_str()).or_default();
        check_functions(span, file, resource)?;
        for entry in &resource.body {
            if let ast::Entry::Message(message) = entry
                && !seen.insert(message.id.name)
            {
                return Err(err(
                    span,
                    format!("{}: a mensagem `{}` já foi definida em `{}`", file.path, message.id.name, file.locale),
                ));
            }
        }
        let (locale, path) = (&file.locale, &file.path);
        let include = format!("/{path}");
        items.push(quote! {
            ::rors::__private::i18n::LocaleFile {
                locale: #locale,
                path: #path,
                source: ::core::include_str!(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), #include)),
            }
        });
    }
    Ok(quote! {{
        const FILES: &[::rors::__private::i18n::LocaleFile] = &[#(#items),*];
        FILES
    }})
}

/// `t!(locale, "chave", nome = valor, ..)`.
struct TInput {
    locale: Expr,
    key: LitStr,
    args: Vec<(Ident, Expr)>,
}

impl Parse for TInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let locale: Expr = input.parse()?;
        input.parse::<Token![,]>()?;
        let key: LitStr = input.parse()?;
        let mut args = Vec::new();
        if input.parse::<Option<Token![,]>>()?.is_some() {
            let pairs = Punctuated::<(Ident, Expr), Token![,]>::parse_terminated_with(input, |input| {
                let name: Ident = input.parse()?;
                input.parse::<Token![=]>()?;
                Ok((name, input.parse()?))
            })?;
            args = pairs.into_iter().collect();
        }
        Ok(Self { locale, key, args })
    }
}

type Messages<'s> = BTreeMap<&'s str, &'s ast::Message<&'s str>>;

pub fn expand_t(input: TokenStream) -> syn::Result<TokenStream> {
    let TInput { locale, key, args } = syn::parse2(input)?;
    let span = key.span();
    let key_name = key.value();
    let files = read_files(span)?;
    if files.is_empty() {
        return Err(err(span, format!("nenhum `.ftl` em {LOCALES_DIR}/<idioma>/")));
    }
    let names: Vec<&Ident> = args.iter().map(|(name, _)| name).collect();
    check_message(&files, &key_name, span, &names)?;
    // Recompila quem usa `t!` quando um `.ftl` muda.
    let track = files.iter().map(|f| {
        let include = format!("/{}", f.path);
        quote! { const _: &[u8] = ::core::include_bytes!(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), #include)); }
    });
    let pairs = args.iter().map(|(name, value)| {
        let name = name.to_string();
        quote! { (#name, ::rors::__private::i18n::Arg::from(#value)) }
    });
    Ok(quote! {{
        #(#track)*
        ::rors::__private::i18n::Locale::__t(&#locale, #key, &[#(#pairs),*])
    }})
}

/// A chave existe em todos os idiomas e `args` são exatamente as variáveis usadas.
fn check_message(files: &[File], key_name: &str, span: Span, args: &[&Ident]) -> syn::Result<()> {
    let resources: Vec<(&File, ast::Resource<&str>)> =
        files.iter().map(|f| parse(span, f).map(|r| (f, r))).collect::<syn::Result<_>>()?;
    let mut by_locale: BTreeMap<&str, Messages<'_>> = BTreeMap::new();
    for (file, resource) in &resources {
        let messages = by_locale.entry(file.locale.as_str()).or_default();
        for entry in &resource.body {
            if let ast::Entry::Message(message) = entry {
                messages.insert(message.id.name, message);
            }
        }
    }
    let mut expected = BTreeSet::new();
    for (locale_name, messages) in &by_locale {
        let Some(message) = messages.get(key_name) else {
            return Err(err(
                span,
                format!(
                    "a chave `{key_name}` não existe em {LOCALES_DIR}/{locale_name}/: adicione-a em todos os idiomas"
                ),
            ));
        };
        let Some(value) = &message.value else {
            return Err(err(span, format!("`{key_name}` em `{locale_name}` não tem valor, só atributos")));
        };
        collect_pattern(value, messages, 0, &mut expected);
    }
    let mut given = BTreeSet::new();
    for name in args {
        let name_str = name.to_string();
        if !given.insert(name_str.clone()) {
            return Err(syn::Error::new(
                name.span(),
                format!("[RORS-I18N-004] o argumento `{name_str}` aparece duas vezes"),
            ));
        }
        if !expected.contains(name_str.as_str()) {
            return Err(syn::Error::new(
                name.span(),
                format!("[RORS-I18N-004] `{key_name}` não usa `${name_str}` em nenhum idioma; remova o argumento"),
            ));
        }
    }
    let missing: Vec<String> = expected.iter().filter(|v| !given.contains(**v)).map(|v| format!("{v} = …")).collect();
    if !missing.is_empty() {
        return Err(err(span, format!("`{key_name}` precisa dos argumentos: {}", missing.join(", "))));
    }
    Ok(())
}

/// Só as funções de [`FUNCTIONS`]: outra falharia ao formatar, em tempo de execução.
fn check_functions(span: Span, file: &File, resource: &ast::Resource<&str>) -> syn::Result<()> {
    let mut found = Vec::new();
    for entry in &resource.body {
        let (value, attributes) = match entry {
            ast::Entry::Message(m) => (m.value.as_ref(), &m.attributes),
            ast::Entry::Term(t) => (Some(&t.value), &t.attributes),
            _ => continue,
        };
        for pattern in value.into_iter().chain(attributes.iter().map(|a| &a.value)) {
            functions_in_pattern(pattern, &mut found);
        }
    }
    match found.into_iter().find(|f| !FUNCTIONS.contains(f)) {
        Some(name) => {
            Err(err(span, format!("{}: a função `{name}` não existe; use uma de: {}", file.path, FUNCTIONS.join(", "))))
        }
        None => Ok(()),
    }
}

fn functions_in_pattern<'s>(pattern: &ast::Pattern<&'s str>, out: &mut Vec<&'s str>) {
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            functions_in_expression(expression, out);
        }
    }
}

fn functions_in_expression<'s>(expr: &ast::Expression<&'s str>, out: &mut Vec<&'s str>) {
    match expr {
        ast::Expression::Select { selector, variants } => {
            functions_in_inline(selector, out);
            for variant in variants {
                functions_in_pattern(&variant.value, out);
            }
        }
        ast::Expression::Inline(inline) => functions_in_inline(inline, out),
    }
}

fn functions_in_inline<'s>(expr: &ast::InlineExpression<&'s str>, out: &mut Vec<&'s str>) {
    match expr {
        ast::InlineExpression::FunctionReference { id, arguments } => {
            out.push(id.name);
            arguments.positional.iter().for_each(|a| functions_in_inline(a, out));
            arguments.named.iter().for_each(|a| functions_in_inline(&a.value, out));
        }
        ast::InlineExpression::TermReference { arguments: Some(arguments), .. } => {
            arguments.positional.iter().for_each(|a| functions_in_inline(a, out));
            arguments.named.iter().for_each(|a| functions_in_inline(&a.value, out));
        }
        ast::InlineExpression::Placeable { expression } => functions_in_expression(expression, out),
        _ => {}
    }
}

fn collect_pattern<'s>(
    pattern: &ast::Pattern<&'s str>,
    messages: &Messages<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            collect_expression(expression, messages, depth, out);
        }
    }
}

fn collect_expression<'s>(
    expr: &ast::Expression<&'s str>,
    messages: &Messages<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    match expr {
        ast::Expression::Select { selector, variants } => {
            collect_inline(selector, messages, depth, out);
            for variant in variants {
                collect_pattern(&variant.value, messages, depth, out);
            }
        }
        ast::Expression::Inline(inline) => collect_inline(inline, messages, depth, out),
    }
}

fn collect_inline<'s>(
    expr: &ast::InlineExpression<&'s str>,
    messages: &Messages<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    match expr {
        ast::InlineExpression::VariableReference { id } => {
            out.insert(id.name);
        }
        ast::InlineExpression::FunctionReference { arguments, .. } => {
            for arg in &arguments.positional {
                collect_inline(arg, messages, depth, out);
            }
            for arg in &arguments.named {
                collect_inline(&arg.value, messages, depth, out);
            }
        }
        // Uma mensagem referenciada recebe os mesmos argumentos; um termo tem os seus próprios.
        ast::InlineExpression::MessageReference { id, attribute } if depth < MAX_REFERENCE_DEPTH => {
            if let Some(message) = messages.get(id.name) {
                let pattern = match attribute {
                    Some(attr) => message.attributes.iter().find(|a| a.id.name == attr.name).map(|a| &a.value),
                    None => message.value.as_ref(),
                };
                if let Some(pattern) = pattern {
                    collect_pattern(pattern, messages, depth + 1, out);
                }
            }
        }
        ast::InlineExpression::Placeable { expression } => collect_expression(expression, messages, depth, out),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(source: &str, key: &str) -> BTreeSet<String> {
        let resource = fluent_syntax::parser::parse(source).unwrap();
        let messages: Messages<'_> = resource
            .body
            .iter()
            .filter_map(|e| match e {
                ast::Entry::Message(m) => Some((m.id.name, m)),
                _ => None,
            })
            .collect();
        let mut out = BTreeSet::new();
        collect_pattern(messages[key].value.as_ref().unwrap(), &messages, 0, &mut out);
        out.into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn collects_variables_from_selects_functions_and_references() {
        let src = "brand = Loja { $store }\nloop-a = { loop-b }\nloop-b = { loop-a } { $x }\n\
                   msg = { $count ->\n    [one] { brand } tem { NUMBER($count) } item de { $owner }\n   *[other] { -term(case: \"x\") } { $count }\n}\n\
                   -term = termo { $case }\n";
        let got = vars(src, "msg");
        assert_eq!(got, ["count", "owner", "store"].into_iter().map(str::to_owned).collect());
        assert_eq!(vars(src, "loop-a"), ["x".to_owned()].into_iter().collect(), "referência circular termina");
    }

    fn file(locale: &str, source: &str) -> File {
        File { locale: locale.into(), path: format!("config/locales/{locale}/app.ftl"), source: source.into() }
    }

    fn check(files: &[File], key: &str, args: &[&str]) -> Result<(), String> {
        let idents: Vec<Ident> = args.iter().map(|a| Ident::new(a, Span::call_site())).collect();
        let refs: Vec<&Ident> = idents.iter().collect();
        check_message(files, key, Span::call_site(), &refs).map_err(|e| e.to_string())
    }

    #[test]
    fn t_requires_the_key_in_every_locale_and_the_exact_arguments() {
        let files = [
            file("en", "deleted = Deleted\nonly-en = x\nattrs =\n    .title = T\n"),
            file("pt-BR", "deleted = { $name } excluído\nattrs = a\n"),
        ];
        assert_eq!(check(&files, "deleted", &["name"]), Ok(()), "a união das variáveis dos idiomas");
        let e = check(&files, "deleted", &[]).unwrap_err();
        assert!(e.contains("RORS-I18N-004") && e.contains("name = …"), "{e}");
        let e = check(&files, "deleted", &["name", "extra"]).unwrap_err();
        assert!(e.contains("não usa `$extra`"), "{e}");
        let e = check(&files, "deleted", &["name", "name"]).unwrap_err();
        assert!(e.contains("duas vezes"), "{e}");
        let e = check(&files, "only-en", &[]).unwrap_err();
        assert!(e.contains("não existe em config/locales/pt-BR/"), "{e}");
        let e = check(&files, "attrs", &[]).unwrap_err();
        assert!(e.contains("só atributos"), "{e}");
        let bad = [file("en", "= sem chave\n")];
        let e = check(&bad, "x", &[]).unwrap_err();
        assert!(e.contains("erro(s) de sintaxe Fluent") && e.contains("linha 1"), "{e}");
    }

    #[test]
    fn only_registered_functions_are_accepted() {
        let ok = file("en", "a = { NUMBER($n, type: \"ordinal\") ->\n   *[other] x\n}\n");
        assert!(
            check_functions(Span::call_site(), &ok, &fluent_syntax::parser::parse(ok.source.as_str()).unwrap()).is_ok()
        );
        let bad = file("en", "-t = { FOO(1) }\na = { $x ->\n   *[other] { DATETIME($d) }\n}\n");
        let e = check_functions(Span::call_site(), &bad, &fluent_syntax::parser::parse(bad.source.as_str()).unwrap())
            .unwrap_err()
            .to_string();
        assert!(e.contains("RORS-I18N-004") && e.contains("`FOO`"), "{e}");
    }

    #[test]
    fn line_of_counts_newlines() {
        assert_eq!(line_of("a\nb\nc", 4), 3);
        assert_eq!(line_of("abc", 99), 1);
    }
}
