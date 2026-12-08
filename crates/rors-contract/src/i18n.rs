//! `i18n.ts` (ADR 0047): as mensagens dos `.ftl` compiladas para funções TypeScript, com as
//! chaves e os argumentos tipados e as mesmas regras de formatação do servidor.
//!
//! Cada mensagem vira uma função que monta o texto: variáveis, literais, `NUMBER`, referências a
//! mensagens e termos e seleções (`{ $count -> [one] … *[other] … }`, pelo `Intl.PluralRules` do
//! navegador). O navegador não precisa de um runtime Fluent.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fluent_syntax::ast;
use unic_langid::LanguageIdentifier;

/// Profundidade máxima de referências entre mensagens no TypeScript (contra ciclos).
const MAX_DEPTH: usize = 16;

/// Mensagens e termos de um idioma.
#[derive(Default)]
struct Catalog<'s> {
    messages: BTreeMap<&'s str, &'s ast::Message<&'s str>>,
    terms: BTreeMap<&'s str, &'s ast::Term<&'s str>>,
}

/// Um arquivo `.ftl`: a pasta do idioma, o caminho (para as mensagens) e o conteúdo.
#[derive(Debug, Clone, Copy)]
pub struct FtlSource<'a> {
    /// Pasta do idioma (`pt-BR`).
    pub locale: &'a str,
    /// Caminho relativo à raiz do projeto.
    pub path: &'a str,
    pub source: &'a str,
}

/// O `i18n.ts`: as chaves dos `.ftl` com os argumentos tipados e as mensagens compiladas para
/// TypeScript, com `t`, `setLocale`, `getLocale` e `negotiate`.
///
/// # Errors
///
/// Um `.ftl` com erro de sintaxe, uma pasta de idioma inválida ou `default_locale` sem arquivos
/// (o boot da aplicação já recusa os três).
pub fn i18n_ts(files: &[FtlSource<'_>], default_locale: &str) -> Result<String, String> {
    let mut resources = Vec::new();
    for file in files {
        resources.push((canonical(file.locale)?, parse(file)?));
    }
    let mut catalogs: BTreeMap<String, Catalog<'_>> = BTreeMap::new();
    for (tag, resource) in &resources {
        let catalog = catalogs.entry(tag.clone()).or_default();
        for entry in &resource.body {
            match entry {
                ast::Entry::Message(m) => {
                    catalog.messages.insert(m.id.name, m);
                }
                ast::Entry::Term(t) => {
                    catalog.terms.insert(t.id.name, t);
                }
                _ => {}
            }
        }
    }
    let default = canonical(default_locale)?;
    if !catalogs.contains_key(&default) {
        return Err(format!("`i18n.default_locale` é `{default_locale}`, mas não há arquivos desse idioma"));
    }

    // As chaves com valor e as variáveis que cada uma usa em algum idioma.
    let mut keys: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for catalog in catalogs.values() {
        for (name, message) in &catalog.messages {
            if let Some(value) = &message.value {
                let vars = keys.entry(name).or_default();
                vars_in_pattern(value, catalog, 0, vars);
            }
        }
    }

    let mut out = String::new();
    out.push_str(HEADER);
    let tags: Vec<String> = catalogs.keys().map(|t| js_str(t)).collect();
    let _ = writeln!(out, "export const locales = [{}] as const;", tags.join(", "));
    out.push_str("export type Locale = (typeof locales)[number];\n");
    let _ = writeln!(out, "export const defaultLocale: Locale = {};\n", js_str(&default));
    out.push_str("/** Os argumentos de cada mensagem. */\nexport type Messages = {\n");
    for (key, vars) in &keys {
        if vars.is_empty() {
            let _ = writeln!(out, "  {}: Record<string, never>;", js_str(key));
        } else {
            let fields: Vec<String> = vars.iter().map(|v| format!("readonly {}: Value", js_str(v))).collect();
            let _ = writeln!(out, "  {}: {{ {} }};", js_str(key), fields.join("; "));
        }
    }
    out.push_str("};\nexport type MessageKey = keyof Messages;\n\n");
    out.push_str(RUNTIME);
    for (index, (tag, catalog)) in catalogs.iter().enumerate() {
        let _ = writeln!(out, "\nfunction catalog{index}(): Catalog {{");
        let _ = writeln!(out, "  const loc = {};", js_str(tag));
        out.push_str("  const m: Catalog = {};\n  const tm: Catalog = {};\n");
        for (name, message) in &catalog.messages {
            if let Some(value) = &message.value {
                let _ = writeln!(out, "  m[{}] = (_a, _d) => {};", js_str(name), pattern(value));
            }
            for attribute in &message.attributes {
                let key = format!("{name}.{}", attribute.id.name);
                let _ = writeln!(out, "  m[{}] = (_a, _d) => {};", js_str(&key), pattern(&attribute.value));
            }
        }
        for (name, term) in &catalog.terms {
            let _ = writeln!(out, "  tm[{}] = (_a, _d) => {};", js_str(name), pattern(&term.value));
            for attribute in &term.attributes {
                let key = format!("{name}.{}", attribute.id.name);
                let _ = writeln!(out, "  tm[{}] = (_a, _d) => {};", js_str(&key), pattern(&attribute.value));
            }
        }
        out.push_str("  void loc;\n  void tm;\n  return m;\n}\n");
    }
    out.push_str("\nconst catalogs: Record<Locale, Catalog> = {\n");
    for (index, tag) in catalogs.keys().enumerate() {
        let _ = writeln!(out, "  {}: catalog{index}(),", js_str(tag));
    }
    out.push_str("};\n");
    out.push_str(API);
    Ok(out)
}

/// `pt-br` → `pt-BR`, como o servidor compara os idiomas.
/// As chaves de cada idioma e as mensagens citadas por outras, para o `rors check i18n`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FtlCatalog {
    /// As mensagens (sem os termos `-nome`) de cada idioma, pelo identificador canônico.
    pub keys: BTreeMap<String, BTreeSet<String>>,
    /// Mensagens citadas dentro de outra (`{ outra-chave }`) em algum idioma.
    pub referenced: BTreeSet<String>,
}

/// Lê os `.ftl` sem formatar nada: as chaves de cada idioma e as referências entre mensagens.
///
/// # Errors
///
/// Um `.ftl` com erro de sintaxe (com a linha do primeiro) ou uma pasta de idioma inválida.
pub fn ftl_catalog(files: &[FtlSource<'_>]) -> Result<FtlCatalog, String> {
    let mut catalog = FtlCatalog::default();
    for file in files {
        let tag = canonical(file.locale)?;
        let resource = parse(file)?;
        let keys = catalog.keys.entry(tag).or_default();
        let mut patterns: Vec<&ast::Pattern<&str>> = Vec::new();
        for entry in &resource.body {
            match entry {
                ast::Entry::Message(m) => {
                    keys.insert(m.id.name.to_owned());
                    patterns.extend(m.value.as_ref());
                    patterns.extend(m.attributes.iter().map(|a| &a.value));
                }
                ast::Entry::Term(t) => {
                    patterns.push(&t.value);
                    patterns.extend(t.attributes.iter().map(|a| &a.value));
                }
                _ => {}
            }
        }
        for pattern in patterns {
            references_in_pattern(pattern, 0, &mut catalog.referenced);
        }
    }
    Ok(catalog)
}

fn parse<'s>(file: &FtlSource<'s>) -> Result<ast::Resource<&'s str>, String> {
    fluent_syntax::parser::parse(file.source).map_err(|(_, errors)| {
        let line = errors
            .first()
            .map_or(0, |e| file.source.get(..e.pos.start).map_or(0, |before| before.matches('\n').count()) + 1);
        format!("{} tem {} erro(s) de sintaxe Fluent (o primeiro na linha {line})", file.path, errors.len())
    })
}

/// As mensagens citadas num padrão; `depth` limita os placeables aninhados.
fn references_in_pattern(pattern: &ast::Pattern<&str>, depth: usize, out: &mut BTreeSet<String>) {
    if depth > MAX_DEPTH {
        return;
    }
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            references_in_expression(expression, depth, out);
        }
    }
}

fn references_in_expression(expr: &ast::Expression<&str>, depth: usize, out: &mut BTreeSet<String>) {
    let inline = match expr {
        ast::Expression::Select { selector, variants } => {
            for variant in variants {
                references_in_pattern(&variant.value, depth + 1, out);
            }
            selector
        }
        ast::Expression::Inline(inline) => inline,
    };
    match inline {
        ast::InlineExpression::MessageReference { id, .. } => {
            out.insert(id.name.to_owned());
        }
        ast::InlineExpression::Placeable { expression } if depth < MAX_DEPTH => {
            references_in_expression(expression, depth + 1, out);
        }
        _ => {}
    }
}

fn canonical(tag: &str) -> Result<String, String> {
    tag.parse::<LanguageIdentifier>()
        .map(|id| id.to_string())
        .map_err(|_| format!("`{tag}` não é um identificador de idioma"))
}

const HEADER: &str = "// GERADO por `rors contracts` (Rust on Rails) a partir de config/locales/*/*.ftl: não edite.\n\
// Mude os `.ftl` e gere de novo. `t(\"chave\", { arg })` formata como o `t!` do servidor.\n\n";

/// Funções de apoio usadas pelas mensagens compiladas.
const RUNTIME: &str = r#"export type Value = string | number;
type Args = Readonly<Record<string, Value | undefined>>;
type Formatter = (a: Args, d: number) => string;
type Catalog = Record<string, Formatter>;

// Controles bidirecionais explícitos: removidos dos argumentos de texto, como no servidor.
const BIDI = /[\u202A-\u202E\u2066-\u2069\u200E\u200F\u061C]/g;

function v(a: Args, name: string): string {
  const x = a[name];
  if (x === undefined) return "{$" + name + "}";
  return typeof x === "number" ? String(x) : x.replace(BIDI, "");
}

function num(x: Value | undefined, minFraction: number | undefined): string {
  const n = typeof x === "string" ? Number(x) : x;
  if (n === undefined || !Number.isFinite(n)) return "{NUMBER()}";
  let text = String(n);
  if (minFraction !== undefined) {
    const dot = text.indexOf(".");
    const have = dot < 0 ? 0 : text.length - dot - 1;
    if (have < minFraction) text += (dot < 0 ? "." : "") + "0".repeat(minFraction - have);
  }
  return text;
}

function r(catalog: Catalog, key: string, a: Args, d: number, missing: string): string {
  const f = catalog[key];
  return f && d < MAX_DEPTH ? f(a, d + 1) : missing;
}

const MAX_DEPTH = 16;

const plurals = new Map<string, Intl.PluralRules>();
const CATEGORIES = new Set(["zero", "one", "two", "few", "many", "other"]);

function category(loc: string, type: Intl.PluralRuleType, n: number): string {
  const id = loc + "/" + type;
  let rules = plurals.get(id);
  if (!rules) {
    rules = new Intl.PluralRules(loc, { type });
    plurals.set(id, rules);
  }
  return rules.select(n);
}

// A primeira variante que combina, na ordem do `.ftl`; senão, a padrão (`*[…]`).
function sel(
  loc: string,
  value: Value | undefined,
  type: Intl.PluralRuleType,
  exact: boolean,
  keys: readonly Value[],
  variants: readonly (() => string)[],
  fallback: number,
): string {
  let index = fallback;
  if (value !== undefined) {
    const found = keys.findIndex((k) =>
      typeof value === "number"
        ? typeof k === "number"
          ? exact && k === value
          : CATEGORIES.has(k) && category(loc, type, value) === k
        : typeof k === "string" && k === value,
    );
    if (found >= 0) index = found;
  }
  const f = variants[index];
  return f ? f() : "";
}

// Usadas ou não pelas mensagens deste projeto (`noUnusedLocals`).
void [v, num, r, sel];
"#;

/// `t`, `setLocale`, `getLocale` e `negotiate`.
const API: &str = r#"
function find(tag: string): Locale | undefined {
  const wanted = tag.trim().toLowerCase();
  const exact = locales.find((l) => l.toLowerCase() === wanted);
  if (exact) return exact;
  const language = wanted.split("-")[0];
  return locales.find((l) => l.toLowerCase().split("-")[0] === language);
}

/** O idioma disponível para as preferências dadas (`navigator.languages`), ou o padrão. */
export function negotiate(preferred: readonly string[]): Locale {
  for (const tag of preferred) {
    const found = find(tag);
    if (found) return found;
  }
  return defaultLocale;
}

let current: Locale = typeof navigator === "undefined" ? defaultLocale : negotiate(navigator.languages ?? []);

/** Troca o idioma de `t` (`"en"`, `"pt-br"`; sem correspondência, o padrão). */
export function setLocale(tag: string): Locale {
  current = find(tag) ?? defaultLocale;
  return current;
}

/** O idioma em uso por `t`. */
export function getLocale(): Locale {
  return current;
}

/**
 * A mensagem `key` no idioma em uso, com os argumentos que ela pede. Sem a mensagem no idioma,
 * usa o padrão, como o servidor.
 */
export function t<K extends MessageKey>(
  key: K,
  ...args: Messages[K] extends Record<string, never> ? [] : [Messages[K]]
): string {
  const a: Args = args[0] ?? {};
  const f = catalogs[current][key] ?? catalogs[defaultLocale][key];
  return f ? f(a, 0) : key;
}
"#;

/// Literal de string do JavaScript, com escape do que não pode aparecer cru.
fn js_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// O texto de um literal do Fluent: `\"`, `\\`, `\uXXXX` e `\UXXXXXX`.
fn unescape(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('u') => out.push(hex(&mut chars, 4)),
            Some('U') => out.push(hex(&mut chars, 6)),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn hex(chars: &mut std::str::Chars<'_>, len: usize) -> char {
    let digits: String = chars.by_ref().take(len).collect();
    u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}')
}

/// Um número literal como o Fluent o mostra: o valor, com as casas decimais escritas.
fn number_text(literal: &str) -> String {
    let Ok(value) = literal.parse::<f64>() else {
        return literal.to_owned();
    };
    let mut text = value.to_string();
    if let Some(pos) = literal.find('.') {
        let wanted = literal.len() - pos - 1;
        let have = text.find('.').map_or(0, |p| text.len() - p - 1);
        if have < wanted {
            if have == 0 {
                text.push('.');
            }
            text.push_str(&"0".repeat(wanted - have));
        }
    }
    text
}

/// O padrão como uma expressão TypeScript que devolve `string`.
fn pattern(pattern: &ast::Pattern<&str>) -> String {
    let parts: Vec<String> = pattern
        .elements
        .iter()
        .map(|element| match element {
            ast::PatternElement::TextElement { value } => js_str(value),
            ast::PatternElement::Placeable { expression } => expression_text(expression),
        })
        .collect();
    if parts.is_empty() { "\"\"".to_owned() } else { parts.join(" + ") }
}

fn expression_text(expr: &ast::Expression<&str>) -> String {
    match expr {
        ast::Expression::Inline(inline) => inline_text(inline),
        ast::Expression::Select { selector, variants } => {
            let (value, kind, exact) = selector_value(selector);
            let keys: Vec<String> = variants
                .iter()
                .map(|v| match &v.key {
                    ast::VariantKey::Identifier { name } => js_str(name),
                    ast::VariantKey::NumberLiteral { value } => {
                        value.parse::<f64>().map_or_else(|_| js_str(value), |n| format!("{n:?}"))
                    }
                })
                .collect();
            let bodies: Vec<String> = variants.iter().map(|v| format!("() => {}", pattern(&v.value))).collect();
            let fallback = variants.iter().position(|v| v.default).unwrap_or(0);
            format!(
                "sel(loc, {value}, {}, {exact}, [{}], [{}], {fallback})",
                js_str(kind),
                keys.join(", "),
                bodies.join(", ")
            )
        }
    }
}

/// `type: "ordinal"` de um `NUMBER(..)`, ou `cardinal`.
fn plural_type(arguments: &ast::CallArguments<&str>) -> &'static str {
    let ordinal = arguments.named.iter().any(|a| {
        a.name.name == "type"
            && matches!(&a.value, ast::InlineExpression::StringLiteral { value } if *value == "ordinal")
    });
    if ordinal { "ordinal" } else { "cardinal" }
}

/// O valor do seletor (`Value | undefined`), o tipo de plural e se chaves numéricas valem.
fn selector_value(selector: &ast::InlineExpression<&str>) -> (String, &'static str, bool) {
    match selector {
        ast::InlineExpression::VariableReference { id } => (format!("_a[{}]", js_str(id.name)), "cardinal", true),
        ast::InlineExpression::NumberLiteral { value } => {
            (value.parse::<f64>().map_or_else(|_| js_str(value), |n| format!("{n:?}")), "cardinal", true)
        }
        ast::InlineExpression::FunctionReference { id, arguments } if id.name == "NUMBER" => {
            let value = arguments.positional.first().map_or_else(|| "undefined".to_owned(), raw_value);
            // Com opções, o número do `NUMBER` não é igual ao da chave numérica (como no Rust).
            (
                format!("(typeof ({value}) === \"string\" ? Number({value}) : {value})"),
                plural_type(arguments),
                arguments.named.is_empty(),
            )
        }
        other => (inline_text(other), "cardinal", true),
    }
}

/// Uma expressão como valor (`Value | undefined`), para o `NUMBER` e os seletores.
fn raw_value(expr: &ast::InlineExpression<&str>) -> String {
    match expr {
        ast::InlineExpression::VariableReference { id } => format!("_a[{}]", js_str(id.name)),
        ast::InlineExpression::NumberLiteral { value } => {
            value.parse::<f64>().map_or_else(|_| js_str(value), |n| format!("{n:?}"))
        }
        other => inline_text(other),
    }
}

fn inline_text(expr: &ast::InlineExpression<&str>) -> String {
    match expr {
        ast::InlineExpression::StringLiteral { value } => js_str(&unescape(value)),
        ast::InlineExpression::NumberLiteral { value } => js_str(&number_text(value)),
        ast::InlineExpression::VariableReference { id } => format!("v(_a, {})", js_str(id.name)),
        ast::InlineExpression::FunctionReference { id, arguments } if id.name == "NUMBER" => {
            let value = arguments.positional.first().map_or_else(|| "undefined".to_owned(), raw_value);
            let min = arguments
                .named
                .iter()
                .find(|a| a.name.name == "minimumFractionDigits")
                .and_then(|a| match &a.value {
                    ast::InlineExpression::NumberLiteral { value } => value.parse::<u32>().ok(),
                    _ => None,
                })
                .map_or_else(|| "undefined".to_owned(), |n| n.to_string());
            format!("num({value}, {min})")
        }
        // O `t!` só aceita `NUMBER`; outra função não formata no servidor.
        ast::InlineExpression::FunctionReference { id, .. } => js_str(&format!("{{{}()}}", id.name)),
        ast::InlineExpression::MessageReference { id, attribute } => {
            let key = attribute.as_ref().map_or_else(|| id.name.to_owned(), |a| format!("{}.{}", id.name, a.name));
            format!("r(m, {}, _a, _d, {})", js_str(&key), js_str(&format!("{{{key}}}")))
        }
        ast::InlineExpression::TermReference { id, attribute, arguments } => {
            let key = attribute.as_ref().map_or_else(|| id.name.to_owned(), |a| format!("{}.{}", id.name, a.name));
            // Um termo só enxerga os próprios argumentos, que são literais.
            let named: Vec<String> = arguments
                .iter()
                .flat_map(|args| &args.named)
                .map(|arg| format!("{}: {}", js_str(arg.name.name), raw_literal(&arg.value)))
                .collect();
            format!("r(tm, {}, {{ {} }}, _d, {})", js_str(&key), named.join(", "), js_str(&format!("{{-{key}}}")))
        }
        ast::InlineExpression::Placeable { expression } => expression_text(expression),
    }
}

/// O valor de um argumento nomeado de termo (só literais, pela gramática do Fluent).
fn raw_literal(expr: &ast::InlineExpression<&str>) -> String {
    match expr {
        ast::InlineExpression::StringLiteral { value } => js_str(&unescape(value)),
        ast::InlineExpression::NumberLiteral { value } => {
            value.parse::<f64>().map_or_else(|_| js_str(value), |n| format!("{n:?}"))
        }
        _ => "undefined".to_owned(),
    }
}

/// As variáveis de uma mensagem, seguindo as referências a outras mensagens (que recebem os
/// mesmos argumentos), como o `t!` confere.
fn vars_in_pattern<'s>(
    pattern: &ast::Pattern<&'s str>,
    catalog: &Catalog<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            vars_in_expression(expression, catalog, depth, out);
        }
    }
}

fn vars_in_expression<'s>(
    expr: &ast::Expression<&'s str>,
    catalog: &Catalog<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    match expr {
        ast::Expression::Select { selector, variants } => {
            vars_in_inline(selector, catalog, depth, out);
            for variant in variants {
                vars_in_pattern(&variant.value, catalog, depth, out);
            }
        }
        ast::Expression::Inline(inline) => vars_in_inline(inline, catalog, depth, out),
    }
}

fn vars_in_inline<'s>(
    expr: &ast::InlineExpression<&'s str>,
    catalog: &Catalog<'s>,
    depth: usize,
    out: &mut BTreeSet<&'s str>,
) {
    match expr {
        ast::InlineExpression::VariableReference { id } => {
            out.insert(id.name);
        }
        ast::InlineExpression::FunctionReference { arguments, .. } => {
            for arg in &arguments.positional {
                vars_in_inline(arg, catalog, depth, out);
            }
            for arg in &arguments.named {
                vars_in_inline(&arg.value, catalog, depth, out);
            }
        }
        ast::InlineExpression::MessageReference { id, attribute } if depth < MAX_DEPTH => {
            if let Some(message) = catalog.messages.get(id.name) {
                let pattern = match attribute {
                    Some(attr) => message.attributes.iter().find(|a| a.id.name == attr.name).map(|a| &a.value),
                    None => message.value.as_ref(),
                };
                if let Some(pattern) = pattern {
                    vars_in_pattern(pattern, catalog, depth + 1, out);
                }
            }
        }
        ast::InlineExpression::Placeable { expression } => vars_in_expression(expression, catalog, depth, out),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_lists_keys_per_locale_and_references() {
        let files = [
            file("pt-BR", "-brand = Loja\nhome = { -brand }: { menu }\nmenu = Menu\n    .title = Abrir\nonly-pt = x\n"),
            file("en", "home = { $n ->\n   *[other] { other-msg }\n}\nmenu = Menu\n"),
        ];
        let catalog = ftl_catalog(&files).unwrap();
        let keys = |l: &str| catalog.keys[l].iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(keys("pt-BR"), ["home", "menu", "only-pt"]);
        assert_eq!(keys("en"), ["home", "menu"]);
        assert_eq!(catalog.referenced.iter().map(String::as_str).collect::<Vec<_>>(), ["menu", "other-msg"]);
        let e = ftl_catalog(&[file("en", "ok = 1\nbroken = {\n")]).unwrap_err();
        assert!(e.contains("erro(s) de sintaxe Fluent"), "{e}");
    }

    fn file(locale: &'static str, source: &'static str) -> FtlSource<'static> {
        FtlSource { locale, path: "config/locales/x/app.ftl", source }
    }

    #[test]
    fn keys_arguments_and_locales_are_typed() {
        let ts = i18n_ts(
            &[
                file("pt-BR", "hello = Olá, { $name }!\nitems = { $count ->\n    [one] um item\n   *[other] { $count } itens\n}\n"),
                file("en", "hello = Hello, { $name }!\nonly-en = Only { -brand }\n-brand = Loja\n"),
            ],
            "pt-br",
        )
        .unwrap();
        assert!(ts.starts_with("// GERADO por `rors contracts`"), "{ts}");
        assert!(ts.contains("export const locales = [\"en\", \"pt-BR\"] as const;"), "{ts}");
        assert!(ts.contains("export const defaultLocale: Locale = \"pt-BR\";"), "{ts}");
        assert!(ts.contains("  \"hello\": { readonly \"name\": Value };"), "{ts}");
        assert!(ts.contains("  \"items\": { readonly \"count\": Value };"), "{ts}");
        assert!(ts.contains("  \"only-en\": Record<string, never>;"), "{ts}");
        assert!(ts.contains("m[\"hello\"] = (_a, _d) => \"Olá, \" + v(_a, \"name\") + \"!\";"), "{ts}");
        assert!(
            ts.contains("sel(loc, _a[\"count\"], \"cardinal\", true, [\"one\", \"other\"], [() => \"um item\", () => v(_a, \"count\") + \" itens\"], 1)"),
            "{ts}"
        );
        assert!(ts.contains("r(tm, \"brand\", {  }, _d, \"{-brand}\")"), "{ts}");
    }

    #[test]
    fn literals_numbers_and_references_compile_like_the_server() {
        let ts = i18n_ts(
            &[file(
                "en",
                "price = { NUMBER($amount, minimumFractionDigits: 2) } { \"\\u00e9\" } { 3.50 }\n\
                 place = { NUMBER($n, type: \"ordinal\") ->\n    [one] {$n}st\n    [2] second\n   *[other] {$n}th\n}\n\
                 ref = { price } { place }\n\
                 btn = Ok\n    .title = Dica { $hint }\n\
                 use-attr = { btn.title }\n\
                 -term = T { $case }\n\
                 use-term = { -term(case: \"x\") }\n",
            )],
            "en",
        )
        .unwrap();
        assert!(ts.contains("num(_a[\"amount\"], 2) + \" \" + \"é\" + \" \" + \"3.50\""), "{ts}");
        assert!(ts.contains("\"ordinal\", false, [\"one\", 2.0, \"other\"]"), "{ts}");
        assert!(
            ts.contains("r(m, \"price\", _a, _d, \"{price}\") + \" \" + r(m, \"place\", _a, _d, \"{place}\")"),
            "{ts}"
        );
        assert!(ts.contains("r(tm, \"term\", { \"case\": \"x\" }, _d, \"{-term}\")"), "{ts}");
        // `ref` usa os argumentos de `price` e de `place`
        assert!(ts.contains("\"ref\": { readonly \"amount\": Value; readonly \"n\": Value };"), "{ts}");
        assert!(ts.contains("\"use-term\": Record<string, never>;"), "{ts}");
        // atributos entram no catálogo e nas referências, mas não são chaves de `t`
        assert!(ts.contains("m[\"btn.title\"] = (_a, _d) => \"Dica \" + v(_a, \"hint\");"), "{ts}");
        assert!(ts.contains("\"use-attr\": { readonly \"hint\": Value };"), "{ts}");
        assert!(!ts.contains("  \"btn.title\":"), "{ts}");
    }

    #[test]
    fn text_is_escaped_for_javascript() {
        assert_eq!(js_str("a\"b\\c\nd\u{2028}"), "\"a\\\"b\\\\c\\nd\\u{2028}\"");
        assert_eq!(js_str("</script>"), "\"</script>\"");
        assert_eq!(unescape("\\\"x\\\\ \\u00E9 \\U01F600 \\uZZZZ"), "\"x\\ é 😀 \u{FFFD}");
        assert_eq!(number_text("3.50"), "3.50");
        assert_eq!(number_text("007"), "7");
        assert_eq!(number_text("-1.0"), "-1.0");
    }

    #[test]
    fn invalid_sources_are_reported() {
        let err = i18n_ts(&[file("en", "x = { \n")], "en").unwrap_err();
        assert!(err.contains("erro(s) de sintaxe Fluent"), "{err}");
        assert!(i18n_ts(&[file("en", "x = y\n")], "pt-BR").unwrap_err().contains("i18n.default_locale"));
        assert!(i18n_ts(&[file("x y", "x = y\n")], "en").unwrap_err().contains("identificador de idioma"));
    }
}
