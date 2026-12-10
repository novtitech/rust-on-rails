//! Contratos do Rust on Rails (docs/05, ADR 0016): tipos TypeScript gerados a partir dos tipos
//! Rust (`#[derive(Contract)]`) e rotas tipadas a partir das actions.
//!
//! O derive fica em `rors::Contract`; este crate tem a trait [`TsType`], o registro dos
//! contratos ([`CONTRACTS`]) e os geradores de `contracts.ts` ([`contracts_ts`]) e `routes.ts`
//! ([`routes_ts`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

#[doc(hidden)]
mod i18n;

pub use i18n::{FtlCatalog, FtlSource, ftl_catalog, i18n_ts};
pub use serde_json;

pub mod breaking;
pub mod client;
pub mod openapi;
pub mod schema;
pub use linkme;

/// Cabeçalho dos arquivos gerados.
pub const GENERATED_HEADER: &str =
    "// GERADO por `rors contracts` (Rust on Rails): não edite. Mude os tipos Rust e gere de novo.\n";

/// O tipo TypeScript de um tipo Rust, como ele aparece em JSON (serde).
///
/// Implementado para os tipos da biblioteca padrão e, pelo `#[derive(Contract)]`, para os
/// tipos da aplicação.
#[diagnostic::on_unimplemented(
    message = "`{Self}` não tem tipo TypeScript",
    label = "campo sem tipo TypeScript",
    note = "derive `Contract` em `{Self}` (`#[derive(Serialize, Contract)]`) ou use um tipo suportado: textos, números, `bool`, `Option`, `Vec`, mapas com chave de texto, `Id`, `Timestamp`, `Date`, `Paginated`, `CursorPage`"
)]
pub trait TsType {
    /// A expressão TypeScript do tipo (`string`, `number[]`, `ProductCard | null`…).
    fn ts_type() -> String;

    /// O JSON Schema (2020-12, o do OpenAPI 3.1) do tipo como o serde o escreve (ADR 0074). Um
    /// contrato devolve `{"$ref": "#/components/schemas/<Nome>"}`. O padrão, `{}`, aceita qualquer
    /// valor: implemente-o junto com o `ts_type` num tipo próprio.
    fn json_schema() -> serde_json::Value {
        serde_json::json!({})
    }
}

/// Tipo com declaração própria em `contracts.ts`, gerada pelo `#[derive(Contract)]`.
pub trait Contract: TsType {
    /// Nome do tipo em TypeScript.
    const NAME: &'static str;

    /// A declaração (`export interface …` ou `export type …`).
    fn declaration() -> String;

    /// O JSON Schema completo do tipo, para `components.schemas` do OpenAPI (ADR 0074).
    fn schema() -> serde_json::Value;
}

/// Um contrato registrado pelo derive.
#[derive(Debug, Clone, Copy)]
pub struct ContractDef {
    /// Nome em TypeScript.
    pub name: &'static str,
    /// Caminho do tipo em Rust (`hello::features::home::DashboardProps`), para mensagens.
    pub rust_path: &'static str,
    /// Gera a declaração.
    pub declaration: fn() -> String,
    /// Gera o JSON Schema (ADR 0074).
    pub schema: fn() -> serde_json::Value,
}

/// Todos os contratos do binário, registrados em tempo de link pelo `#[derive(Contract)]`.
#[linkme::distributed_slice]
pub static CONTRACTS: [ContractDef];

/// Erro ao gerar os contratos, com código estável.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ContractError {
    /// Dois tipos com o mesmo nome em TypeScript (`RORS-CONTRACT-001`).
    #[error(
        "[RORS-CONTRACT-001] dois tipos com o nome TypeScript `{name}`: {paths}. Renomeie um deles ou use `#[contract(rename = \"OutroNome\")]`"
    )]
    DuplicateName { name: String, paths: String },
    /// Nomes de rotas incompatíveis entre si (`RORS-CONTRACT-002`).
    #[error("[RORS-CONTRACT-002] {0}")]
    RouteName(String),
    /// Os `.ftl` não viraram `i18n.ts` (`RORS-I18N-002`).
    #[error("[RORS-I18N-002] i18n.ts: {0}")]
    I18n(String),
}

macro_rules! ts_primitive {
    ($ts:literal, $schema:expr; $($t:ty),*) => {
        $(impl TsType for $t {
            fn ts_type() -> String {
                $ts.to_owned()
            }

            fn json_schema() -> serde_json::Value {
                $schema
            }
        })*
    };
}

ts_primitive!("string", serde_json::json!({ "type": "string" }); String, str);
ts_primitive!("string", serde_json::json!({ "type": "string", "minLength": 1, "maxLength": 1 }); char);
ts_primitive!("boolean", serde_json::json!({ "type": "boolean" }); bool);
ts_primitive!("number", schema::integer("int32", true); u8, u16);
ts_primitive!("number", schema::integer("int64", true); u32, u64, u128, usize);
ts_primitive!("number", schema::integer("int32", false); i8, i16, i32);
ts_primitive!("number", schema::integer("int64", false); i64, i128, isize);
// O serde_json escreve `NaN` e `±Infinity` como `null`.
ts_primitive!("number | null", serde_json::json!({ "type": ["number", "null"] }); f32, f64);
ts_primitive!("null", serde_json::json!({ "type": "null" }); ());
ts_primitive!("unknown", serde_json::json!({}); serde_json::Value);

impl<T: TsType + ?Sized> TsType for &T {
    fn ts_type() -> String {
        T::ts_type()
    }

    fn json_schema() -> serde_json::Value {
        T::json_schema()
    }
}

/// `Cow<'a, str>` e os outros empréstimos que o serde escreve como o valor de dentro (ADR 0297).
impl<T: TsType + ToOwned + ?Sized> TsType for Cow<'_, T> {
    fn ts_type() -> String {
        T::ts_type()
    }

    fn json_schema() -> serde_json::Value {
        T::json_schema()
    }
}

impl<T: TsType + ?Sized> TsType for Box<T> {
    fn ts_type() -> String {
        T::ts_type()
    }

    fn json_schema() -> serde_json::Value {
        T::json_schema()
    }
}

impl<T: TsType + ?Sized> TsType for Arc<T> {
    fn ts_type() -> String {
        T::ts_type()
    }

    fn json_schema() -> serde_json::Value {
        T::json_schema()
    }
}

impl<T: TsType + ?Sized> TsType for Rc<T> {
    fn ts_type() -> String {
        T::ts_type()
    }

    fn json_schema() -> serde_json::Value {
        T::json_schema()
    }
}

impl<T: TsType> TsType for Option<T> {
    fn ts_type() -> String {
        let inner = T::ts_type();
        if inner == "null" || inner.ends_with(" | null") { inner } else { format!("{inner} | null") }
    }

    fn json_schema() -> serde_json::Value {
        schema::nullable(T::json_schema())
    }
}

/// `T[]`, com parênteses quando `T` é uma união.
pub fn array_of(inner: &str) -> String {
    if inner.contains(" | ") { format!("({inner})[]") } else { format!("{inner}[]") }
}

macro_rules! ts_list {
    ($($t:ident),*) => {
        $(impl<T: TsType> TsType for $t<T> {
            fn ts_type() -> String {
                array_of(&T::ts_type())
            }

            fn json_schema() -> serde_json::Value {
                schema::array(T::json_schema())
            }
        })*
    };
}

ts_list!(Vec, VecDeque, BTreeSet);

impl<T: TsType, S> TsType for HashSet<T, S> {
    fn ts_type() -> String {
        array_of(&T::ts_type())
    }

    fn json_schema() -> serde_json::Value {
        schema::array(T::json_schema())
    }
}

impl<T: TsType> TsType for [T] {
    fn ts_type() -> String {
        array_of(&T::ts_type())
    }

    fn json_schema() -> serde_json::Value {
        schema::array(T::json_schema())
    }
}

impl<T: TsType, const N: usize> TsType for [T; N] {
    fn ts_type() -> String {
        array_of(&T::ts_type())
    }

    fn json_schema() -> serde_json::Value {
        let mut out = schema::array(T::json_schema());
        if let Some(object) = out.as_object_mut() {
            object.insert("minItems".to_owned(), N.into());
            object.insert("maxItems".to_owned(), N.into());
        }
        out
    }
}

/// Chave de mapa que o serde escreve como texto.
pub trait TsKey {}
impl TsKey for String {}
impl TsKey for &str {}

impl<K: TsKey, V: TsType, S> TsType for HashMap<K, V, S> {
    fn ts_type() -> String {
        format!("Record<string, {}>", V::ts_type())
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({ "type": "object", "additionalProperties": V::json_schema() })
    }
}

impl<K: TsKey, V: TsType> TsType for BTreeMap<K, V> {
    fn ts_type() -> String {
        format!("Record<string, {}>", V::ts_type())
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({ "type": "object", "additionalProperties": V::json_schema() })
    }
}

macro_rules! ts_tuple {
    ($($n:ident),+) => {
        impl<$($n: TsType),+> TsType for ($($n,)+) {
            fn ts_type() -> String {
                format!("[{}]", [$($n::ts_type()),+].join(", "))
            }

            fn json_schema() -> serde_json::Value {
                schema::tuple(vec![$($n::json_schema()),+])
            }
        }
    };
}

ts_tuple!(A, B);
ts_tuple!(A, B, C);
ts_tuple!(A, B, C, D);

/// Nome de propriedade em TypeScript: sem aspas se for identificador, com aspas se não.
pub fn ts_key(name: &str) -> String {
    let ident = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident { name.to_owned() } else { serde_json::Value::String(name.to_owned()).to_string() }
}

/// Texto como literal de string TypeScript (com aspas).
pub fn ts_string(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

/// O `contracts.ts`: as declarações de todos os contratos, em ordem alfabética.
///
/// # Errors
///
/// `RORS-CONTRACT-001` se dois tipos tiverem o mesmo nome em TypeScript.
pub fn contracts_ts(defs: &[ContractDef]) -> Result<String, ContractError> {
    let mut by_name: BTreeMap<&str, Vec<&ContractDef>> = BTreeMap::new();
    for def in defs {
        by_name.entry(def.name).or_default().push(def);
    }
    let mut out = String::from(GENERATED_HEADER);
    for (name, defs) in by_name {
        if let [_, _, ..] = defs.as_slice() {
            let mut paths: Vec<_> = defs.iter().map(|d| format!("`{}`", d.rust_path)).collect();
            paths.sort();
            return Err(ContractError::DuplicateName { name: name.to_owned(), paths: paths.join(", ") });
        }
        if let Some(def) = defs.first() {
            out.push('\n');
            out.push_str(&(def.declaration)());
            out.push('\n');
        }
    }
    Ok(out)
}

/// Uma rota com nome, para o `routes.ts`.
#[derive(Debug, Clone, Copy)]
pub struct RouteSpec<'a> {
    /// Nome com pontos (`products.show`): vira `routes.products.show(...)`.
    pub name: &'a str,
    /// Método HTTP (`GET`…).
    pub method: &'a str,
    /// Caminho com parâmetros (`/products/{id}`, `/files/{*path}`).
    pub path: &'a str,
}

enum Node<'a> {
    Route(RouteSpec<'a>),
    Group(BTreeMap<&'a str, Node<'a>>),
}

/// O `routes.ts`: uma função por rota com nome, agrupadas pelos pontos do nome, que devolve
/// `{ url, method }` (aceito por `<Link href>` e `router.visit` do Inertia).
///
/// # Errors
///
/// `RORS-CONTRACT-002` se um nome for prefixo de outro (`products` e `products.show`) ou
/// tiver um segmento vazio.
pub fn routes_ts(routes: &[RouteSpec<'_>]) -> Result<String, ContractError> {
    let mut root: BTreeMap<&str, Node<'_>> = BTreeMap::new();
    for route in routes {
        insert(&mut root, route)?;
    }
    let mut body = String::new();
    let mut helpers = Helpers::default();
    write_group(&mut body, &root, 1, &mut helpers);
    let mut out = String::from(GENERATED_HEADER);
    out.push_str(
        "\n/** Métodos aceitos por `<Link href>`, `router.visit` e `useForm`. */\n\
         export type Method = \"get\" | \"post\" | \"put\" | \"patch\" | \"delete\";\n\n\
         export interface Route {\n  url: string;\n  method: Method;\n}\n\n\
         /** Rotas `HEAD` e `OPTIONS`: não servem para navegar nem para formulários. */\n\
         export interface OtherRoute {\n  url: string;\n  method: \"head\" | \"options\";\n}\n\n\
         export type Query = Record<string, string | number | boolean | null | undefined>;\n\n\
         function url(path: string, query?: Query): string {\n\
         \x20 const params = new URLSearchParams();\n\
         \x20 for (const [key, value] of Object.entries(query ?? {})) {\n\
         \x20   if (value !== null && value !== undefined) params.append(key, String(value));\n\
         \x20 }\n\
         \x20 const search = params.toString();\n\
         \x20 return search ? `${path}?${search}` : path;\n\
         }\n",
    );
    if helpers.param || helpers.rest {
        // `.` e `..` não são codificados pelo `encodeURIComponent` e o navegador os resolve: um
        // valor vindo do usuário levaria a requisição para outra rota.
        out.push_str(
            "\nconst param = (value: string | number): string => {\n\
             \x20 const text = String(value);\n\
             \x20 if (text === \"\" || text === \".\" || text === \"..\") throw new Error(`parâmetro de rota inválido: \"${text}\"`);\n\
             \x20 return encodeURIComponent(text);\n\
             };\n",
        );
    }
    if helpers.rest {
        out.push_str("const rest = (value: string): string => value.split(\"/\").map(param).join(\"/\");\n");
    }
    let _ = write!(out, "\nexport const routes = {{\n{body}}} as const;\n");
    Ok(out)
}

fn insert<'a>(root: &mut BTreeMap<&'a str, Node<'a>>, route: &RouteSpec<'a>) -> Result<(), ContractError> {
    let segments: Vec<&str> = route.name.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(ContractError::RouteName(format!("o nome de rota `{}` tem um segmento vazio", route.name)));
    }
    if segments.contains(&"__proto__") {
        return Err(ContractError::RouteName(format!(
            "o nome de rota `{}` usa `__proto__`, que trocaria o protótipo do objeto `routes`",
            route.name
        )));
    }
    let Some((last, groups)) = segments.split_last() else { return Ok(()) };
    let mut level = root;
    for (i, seg) in groups.iter().enumerate() {
        let node = level.entry(seg).or_insert_with(|| Node::Group(BTreeMap::new()));
        level = match node {
            Node::Group(children) => children,
            Node::Route(other) => {
                return Err(ContractError::RouteName(format!(
                    "a rota `{}` e o grupo `{}` de `{}` têm o mesmo nome: renomeie uma delas (ex.: `{}.index`)",
                    other.name,
                    segments.get(..=i).unwrap_or_default().join("."),
                    route.name,
                    other.name
                )));
            }
        };
    }
    match level.get(last) {
        Some(Node::Group(_)) => Err(ContractError::RouteName(format!(
            "a rota `{}` tem o nome de um grupo de rotas: renomeie-a (ex.: `{}.index`)",
            route.name, route.name
        ))),
        Some(Node::Route(other)) => Err(ContractError::RouteName(format!(
            "duas rotas com o nome `{}` ({} {} e {} {})",
            route.name, other.method, other.path, route.method, route.path
        ))),
        None => {
            level.insert(last, Node::Route(*route));
            Ok(())
        }
    }
}

#[derive(Default)]
struct Helpers {
    param: bool,
    rest: bool,
}

fn write_group(out: &mut String, group: &BTreeMap<&str, Node<'_>>, depth: usize, helpers: &mut Helpers) {
    let pad = "  ".repeat(depth);
    for (key, node) in group {
        match node {
            Node::Group(children) => {
                let _ = writeln!(out, "{pad}{}: {{", ts_key(key));
                write_group(out, children, depth + 1, helpers);
                let _ = writeln!(out, "{pad}}},");
            }
            Node::Route(route) => {
                let _ = writeln!(out, "{pad}{}: {},", ts_key(key), route_fn(route, helpers));
            }
        }
    }
}

/// `(params: { "id": string | number }, query?: Query): Route => ({ url: …, method: "get" })`.
fn route_fn(route: &RouteSpec<'_>, helpers: &mut Helpers) -> String {
    let mut params = Vec::new();
    let mut template = String::new();
    for (i, seg) in route.path.split('/').enumerate() {
        if i > 0 {
            template.push('/');
        }
        match seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(name) => {
                if let Some(rest) = name.strip_prefix('*') {
                    helpers.rest = true;
                    params.push(format!("{}: string", ts_string(rest)));
                    let _ = write!(template, "${{rest(params[{}])}}", ts_string(rest));
                } else {
                    helpers.param = true;
                    params.push(format!("{}: string | number", ts_string(name)));
                    let _ = write!(template, "${{param(params[{}])}}", ts_string(name));
                }
            }
            None => template.push_str(&escape_template(seg)),
        }
    }
    let method = route.method.to_ascii_lowercase();
    let args = if params.is_empty() {
        "query?: Query".to_owned()
    } else {
        format!("params: {{ {} }}, query?: Query", params.join("; "))
    };
    let kind = if matches!(method.as_str(), "head" | "options") { "OtherRoute" } else { "Route" };
    format!("({args}): {kind} => ({{ url: url(`{template}`, query), method: {} }})", ts_string(&method))
}

/// Texto literal dentro de um template string do TypeScript.
fn escape_template(s: &str) -> String {
    s.replace('\\', "\\\\").replace('`', "\\`").replace("${", "\\${")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_types_map_to_typescript() {
        assert_eq!(String::ts_type(), "string");
        assert_eq!(<Option<Vec<u32>>>::ts_type(), "number[] | null");
        assert_eq!(<Vec<Option<String>>>::ts_type(), "(string | null)[]");
        assert_eq!(<HashMap<String, bool>>::ts_type(), "Record<string, boolean>");
        assert_eq!(<(String, i64)>::ts_type(), "[string, number]");
        assert_eq!(<Arc<str>>::ts_type(), "string");
        assert_eq!(f64::ts_type(), "number | null", "NaN e infinito viram null no JSON");
        assert_eq!(<Option<f64>>::ts_type(), "number | null");
        assert_eq!(<Vec<f32>>::ts_type(), "(number | null)[]");
    }

    fn decl_a() -> String {
        "export interface A {}".into()
    }

    fn no_schema() -> serde_json::Value {
        serde_json::json!({})
    }

    #[test]
    fn contracts_are_sorted_and_names_are_unique() {
        let b = ContractDef {
            name: "B",
            rust_path: "x::B",
            declaration: || "export interface B {}".into(),
            schema: no_schema,
        };
        let a = ContractDef { name: "A", rust_path: "x::A", declaration: decl_a, schema: no_schema };
        let ts = contracts_ts(&[b, a]).unwrap();
        assert!(ts.starts_with(GENERATED_HEADER));
        assert!(ts.find("interface A").unwrap() < ts.find("interface B").unwrap());
        let dup = ContractDef { name: "A", rust_path: "y::A", declaration: decl_a, schema: no_schema };
        let err = contracts_ts(&[a, dup]).unwrap_err().to_string();
        assert!(err.contains("RORS-CONTRACT-001") && err.contains("`x::A`") && err.contains("`y::A`"), "{err}");
    }

    #[test]
    fn routes_are_grouped_typed_and_encoded() {
        let routes = [
            RouteSpec { name: "products.show", method: "GET", path: "/products/{id}" },
            RouteSpec { name: "products.index", method: "GET", path: "/products" },
            RouteSpec { name: "files.get", method: "GET", path: "/files/{*path}" },
            RouteSpec { name: "home", method: "POST", path: "/a`b${c}" },
        ];
        let ts = routes_ts(&routes).unwrap();
        assert!(
            ts.contains(
                "    show: (params: { \"id\": string | number }, query?: Query): Route => ({ url: url(`/products/${param(params[\"id\"])}`, query), method: \"get\" }),"
            ),
            "{ts}"
        );
        assert!(ts.contains("index: (query?: Query): Route => ({ url: url(`/products`, query), method: \"get\" })"));
        assert!(ts.contains("`/files/${rest(params[\"path\"])}`"), "{ts}");
        assert!(ts.contains("url(`/a\\`b\\${c}`, query), method: \"post\""), "{ts}");
        assert!(ts.contains("const rest = "));
        assert!(ts.contains("text === \"..\") throw new Error"), "{ts}");
        // `Method` é o que o Inertia aceita em `<Link href>`; HEAD e OPTIONS ficam de fora.
        assert!(ts.contains("export type Method = \"get\" | \"post\" | \"put\" | \"patch\" | \"delete\";"), "{ts}");
        let probe = routes_ts(&[RouteSpec { name: "probe", method: "HEAD", path: "/p" }]).unwrap();
        assert!(
            probe.contains("probe: (query?: Query): OtherRoute => ({ url: url(`/p`, query), method: \"head\" })"),
            "{probe}"
        );
        let simple = routes_ts(&[RouteSpec { name: "home", method: "GET", path: "/" }]).unwrap();
        assert!(!simple.contains("const param ="), "sem helpers que o TypeScript acusaria como não usados");
    }

    #[test]
    fn route_names_must_not_collide() {
        let leaf_then_group = [
            RouteSpec { name: "products", method: "GET", path: "/p" },
            RouteSpec { name: "products.show", method: "GET", path: "/p/{id}" },
        ];
        assert!(routes_ts(&leaf_then_group).unwrap_err().to_string().contains("RORS-CONTRACT-002"));
        let group_then_leaf = [leaf_then_group[1], leaf_then_group[0]];
        assert!(routes_ts(&group_then_leaf).is_err());
        assert!(routes_ts(&[RouteSpec { name: "a..b", method: "GET", path: "/" }]).is_err());
        assert!(routes_ts(&[RouteSpec { name: "x.__proto__", method: "GET", path: "/" }]).is_err());
        assert_eq!(ts_key("tem-traço"), "\"tem-traço\"");
        assert_eq!(ts_key("delete"), "delete");
    }
}
