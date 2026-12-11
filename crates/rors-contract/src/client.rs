//! `api-client.ts` (ADR 0196): uma função tipada por action em `/api`, com o corpo, a query,
//! os parâmetros do caminho e a resposta nos tipos de `contracts.ts`, e os erros em
//! problem+json como `ApiError`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::{GENERATED_HEADER, ts_key, ts_string};

/// Uma action em `/api` para o cliente.
#[derive(Debug, Clone)]
pub struct ClientOp<'a> {
    /// Nome com pontos (`api.v1.products.show`): vira `api.v1.products.show(...)`.
    pub name: &'a str,
    /// Método HTTP (`GET`…).
    pub method: &'a str,
    /// Caminho com parâmetros (`/api/v1/products/{id}`).
    pub path: &'a str,
    /// Tipo TypeScript do corpo da requisição (`Json<T>` ou `Body<T>`).
    pub body: Option<String>,
    /// Tipo TypeScript da query (`Query<T>`).
    pub query: Option<String>,
    /// Tipo TypeScript da resposta; `None` é uma resposta sem corpo descrito.
    pub response: Option<String>,
    /// Texto do `@deprecated` no JSDoc da função (ADR 0335); `None` é uma rota em uso.
    pub deprecated: Option<String>,
}

enum Node<'a> {
    Op(&'a ClientOp<'a>),
    Group(BTreeMap<&'a str, Node<'a>>),
}

/// O `api-client.ts`. `contracts` são os nomes de `contracts.ts`: os usados nos tipos entram
/// no `import type`. Os nomes das rotas já foram conferidos pelo `routes.ts`; um nome que
/// colide com outro aqui fica de fora, sem erro.
pub fn api_client_ts(ops: &[ClientOp<'_>], contracts: &[&str]) -> String {
    let mut root: BTreeMap<&str, Node<'_>> = BTreeMap::new();
    for op in ops {
        insert(&mut root, op);
    }
    let mut body = String::new();
    write_group(&mut body, &root, 1);

    let mut used: Vec<&str> = contracts
        .iter()
        .copied()
        .filter(|name| {
            ops.iter().any(|op| [&op.body, &op.query, &op.response].into_iter().flatten().any(|ts| mentions(ts, name)))
        })
        .collect();
    used.sort_unstable();
    used.dedup();

    let mut out = String::from(GENERATED_HEADER);
    if !used.is_empty() {
        let _ = writeln!(out, "\nimport type {{ {} }} from \"./contracts\";", used.join(", "));
    }
    out.push_str(RUNTIME);
    // Só o que alguma rota usa: com `noUnusedLocals`, um auxiliar sobrando quebra o `tsc`.
    if ops.iter().any(|op| op.path.contains('{')) {
        out.push_str(PARAM);
    }
    if ops.iter().any(|op| op.path.contains("{*")) {
        out.push_str(REST);
    }
    let _ = write!(out, "\nexport const api = {{\n{body}}} as const;\n");
    out
}

/// Se `ts` usa o identificador `name` (não só um nome que o contém).
fn mentions(ts: &str, name: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    ts.match_indices(name).any(|(i, _)| {
        let before = ts.get(..i).and_then(|s| s.chars().next_back());
        let after = ts.get(i + name.len()..).and_then(|s| s.chars().next());
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

fn insert<'a>(root: &mut BTreeMap<&'a str, Node<'a>>, op: &'a ClientOp<'a>) {
    let segments: Vec<&str> = op.name.split('.').collect();
    let Some((last, groups)) = segments.split_last() else { return };
    let mut level = root;
    for seg in groups {
        let node = level.entry(seg).or_insert_with(|| Node::Group(BTreeMap::new()));
        level = match node {
            Node::Group(children) => children,
            Node::Op(_) => return,
        };
    }
    level.entry(last).or_insert(Node::Op(op));
}

fn write_group(out: &mut String, group: &BTreeMap<&str, Node<'_>>, depth: usize) {
    let pad = "  ".repeat(depth);
    for (key, node) in group {
        match node {
            Node::Group(children) => {
                let _ = writeln!(out, "{pad}{}: {{", ts_key(key));
                write_group(out, children, depth + 1);
                let _ = writeln!(out, "{pad}}},");
            }
            Node::Op(op) => {
                if let Some(text) = &op.deprecated {
                    let _ = writeln!(out, "{pad}/** @deprecated {} */", jsdoc_text(text));
                }
                let _ = writeln!(out, "{pad}{}: {},", ts_key(key), op_fn(op));
            }
        }
    }
}

/// O texto numa linha de comentário `/** … */`: sem quebras de linha nem um `*/` que fecharia
/// o comentário antes da hora.
fn jsdoc_text(text: &str) -> String {
    text.split(char::is_control).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ").replace("*/", "*\\/")
}

/// `(params: { "id": string | number }, body: T, query?: Q, options?: ApiOptions): Promise<R> => request(..)`.
fn op_fn(op: &ClientOp<'_>) -> String {
    let mut params = Vec::new();
    let mut template = String::new();
    for (i, seg) in op.path.split('/').enumerate() {
        if i > 0 {
            template.push('/');
        }
        match seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(name) => {
                let (name, helper, ty) = match name.strip_prefix('*') {
                    Some(rest) => (rest, "rest", "string"),
                    None => (name, "param", "string | number"),
                };
                params.push(format!("{}: {ty}", ts_string(name)));
                let _ = write!(template, "${{{helper}(params[{}])}}", ts_string(name));
            }
            None => template.push_str(&seg.replace('\\', "\\\\").replace('`', "\\`").replace("${", "\\${")),
        }
    }
    let mut args = Vec::new();
    if !params.is_empty() {
        args.push(format!("params: {{ {} }}", params.join("; ")));
    }
    if let Some(body) = &op.body {
        args.push(format!("body: {body}"));
    }
    if let Some(query) = &op.query {
        args.push(format!("query?: {query}"));
    }
    args.push("options?: ApiOptions".to_owned());
    let response = op.response.as_deref().unwrap_or("void");
    let body_arg = if op.body.is_some() { "body" } else { "undefined" };
    let query_arg = if op.query.is_some() { "query" } else { "undefined" };
    format!(
        "({}): Promise<{response}> => request<{response}>({}, `{template}`, {query_arg}, {body_arg}, options)",
        args.join(", "),
        ts_string(&op.method.to_ascii_lowercase())
    )
}

/// Codifica um parâmetro de rota.
const PARAM: &str = r#"
/** `.` e `..` não são codificados e o navegador os resolve: levariam a outra rota. */
const param = (value: string | number): string => {
  const text = String(value);
  if (text === "" || text === "." || text === "..") throw new Error(`parâmetro de rota inválido: "${text}"`);
  return encodeURIComponent(text);
};
"#;

/// Codifica um curinga (`{*caminho}`) segmento a segmento; depende do `PARAM`.
const REST: &str = r#"const rest = (value: string): string => value.split("/").map(param).join("/");
"#;

/// O código comum: `ApiError`, `ApiOptions` e o `request` com o `fetch`.
const RUNTIME: &str = r#"
/** Corpo `application/problem+json` dos erros (`422` traz `errors` por campo). */
export interface Problem {
  type?: string;
  title?: string;
  status?: number;
  detail?: string;
  code?: string;
  errors?: Record<string, string[]>;
}

/** Resposta fora de `2xx`: o status e o problem+json, se o corpo for um. */
export class ApiError extends Error {
  readonly status: number;
  readonly problem: Problem | null;

  constructor(status: number, problem: Problem | null) {
    super(problem?.detail ?? problem?.title ?? `HTTP ${status}`);
    this.name = "ApiError";
    this.status = status;
    this.problem = problem;
  }

  /** O código estável do erro (`RORS-VAL-001`). */
  get code(): string | undefined {
    return this.problem?.code;
  }
}

/** Opções de cada chamada. */
export interface ApiOptions {
  /** Token de API: vai em `Authorization: Bearer`. Sem ele, vale a sessão (cookie). */
  token?: string;
  /** `Idempotency-Key` de um `POST` ou `PATCH` que pode ser repetido. */
  idempotencyKey?: string;
  /** Prefixo das URLs (`https://api.exemplo.com`); sem ele, a mesma origem. */
  baseUrl?: string;
  headers?: Record<string, string>;
  signal?: AbortSignal;
}

type QueryValue = string | number | boolean | null | undefined;

function url(path: string, query?: object): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries((query ?? {}) as Record<string, QueryValue>)) {
    if (value !== null && value !== undefined) params.append(key, String(value));
  }
  const search = params.toString();
  return search ? `${path}?${search}` : path;
}

/** O token contra CSRF do cookie `XSRF-TOKEN`, enviado em `X-XSRF-TOKEN` (fora do navegador, nada). */
function csrfToken(): string | undefined {
  if (typeof document === "undefined") return undefined;
  for (const part of document.cookie.split(";")) {
    const [name, ...value] = part.trim().split("=");
    if (name === "XSRF-TOKEN") return decodeURIComponent(value.join("="));
  }
  return undefined;
}

async function request<T>(method: string, path: string, query: object | undefined, body: unknown, options?: ApiOptions): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json", ...options?.headers };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (options?.token) headers["Authorization"] = `Bearer ${options.token}`;
  if (options?.idempotencyKey) headers["Idempotency-Key"] = options.idempotencyKey;
  if (method !== "get") {
    const csrf = csrfToken();
    if (csrf) headers["X-XSRF-TOKEN"] = csrf;
  }
  const response = await fetch(`${options?.baseUrl ?? ""}${url(path, query)}`, {
    method: method.toUpperCase(),
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
    signal: options?.signal,
  });
  const json = (response.headers.get("content-type") ?? "").includes("json");
  if (!response.ok) {
    const problem = json ? ((await response.json().catch(() => null)) as Problem | null) : null;
    throw new ApiError(response.status, problem);
  }
  if (response.status === 204 || !json) return undefined as T;
  return (await response.json()) as T;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn op<'a>(name: &'a str, method: &'a str, path: &'a str) -> ClientOp<'a> {
        ClientOp { name, method, path, body: None, query: None, response: None, deprecated: None }
    }

    #[test]
    fn each_action_becomes_a_typed_function_in_its_group() {
        let ops = [
            ClientOp {
                query: Some("ProductListParams".into()),
                response: Some("{ items: ProductResource[]; limit: number; next_cursor: string | null }".into()),
                ..op("api.v1.products.index", "GET", "/api/v1/products")
            },
            ClientOp {
                body: Some("ProductForm".into()),
                response: Some("ProductResource".into()),
                ..op("api.v1.products.update", "PATCH", "/api/v1/products/{id}")
            },
            op("api.v1.products.delete", "DELETE", "/api/v1/products/{id}"),
        ];
        let ts = api_client_ts(&ops, &["ProductForm", "ProductResource", "ProductListParams", "Product", "Other"]);
        assert!(ts.starts_with(GENERATED_HEADER), "{ts}");
        assert!(
            ts.contains("import type { ProductForm, ProductListParams, ProductResource } from \"./contracts\";"),
            "{ts}"
        );
        assert!(ts.contains("export const api = {\n  api: {\n    v1: {\n      products: {\n"), "{ts}");
        assert!(ts.contains(
            "index: (query?: ProductListParams, options?: ApiOptions): Promise<{ items: ProductResource[]; limit: number; next_cursor: string | null }> => request<{ items: ProductResource[]; limit: number; next_cursor: string | null }>(\"get\", `/api/v1/products`, query, undefined, options),"
        ), "{ts}");
        assert!(ts.contains(
            "update: (params: { \"id\": string | number }, body: ProductForm, options?: ApiOptions): Promise<ProductResource> => request<ProductResource>(\"patch\", `/api/v1/products/${param(params[\"id\"])}`, undefined, body, options),"
        ), "{ts}");
        assert!(
            ts.contains("delete: (params: { \"id\": string | number }, options?: ApiOptions): Promise<void>"),
            "{ts}"
        );
        assert!(ts.contains("export class ApiError extends Error"), "{ts}");
    }

    #[test]
    fn without_contracts_there_is_no_import_and_names_are_matched_whole() {
        let ts = api_client_ts(&[op("api.ping", "GET", "/api/ping")], &["Ping"]);
        assert!(!ts.contains("import type"), "{ts}");
        assert!(mentions("Foo[] | null", "Foo") && !mentions("FooBar", "Foo") && !mentions("BarFoo", "Foo"));
    }

    #[test]
    fn route_helpers_are_emitted_only_when_a_route_uses_them() {
        let none = api_client_ts(&[op("api.ping", "GET", "/api/ping")], &[]);
        assert!(!none.contains("const param =") && !none.contains("const rest ="), "{none}");

        let param = api_client_ts(&[op("api.show", "GET", "/api/{id}")], &[]);
        assert!(param.contains("const param =") && !param.contains("const rest ="), "{param}");

        let rest = api_client_ts(&[op("api.files", "GET", "/files/{*path}")], &[]);
        assert!(rest.contains("const param =") && rest.contains("const rest ="), "{rest}");
        assert!(rest.contains("${rest(params[\"path\"])}"), "{rest}");
    }

    /// ADR 0335: a função de uma rota depreciada leva `@deprecated` no JSDoc, numa linha só e
    /// sem um `*/` que fecharia o comentário; as outras, nada.
    #[test]
    fn a_deprecated_route_gets_a_jsdoc_deprecated_tag() {
        let ops = [
            ClientOp {
                deprecated: Some("Depreciada desde 2026-11-01. Veja https://exemplo.com/a*/b\nx".into()),
                ..op("api.v1.old", "GET", "/api/v1/old")
            },
            op("api.v1.new", "GET", "/api/v1/new"),
        ];
        let ts = api_client_ts(&ops, &[]);
        assert!(
            ts.contains(
                "      /** @deprecated Depreciada desde 2026-11-01. Veja https://exemplo.com/a*\\/b x */\n      old: ("
            ),
            "{ts}"
        );
        assert_eq!(ts.matches("@deprecated").count(), 1, "{ts}");
    }
}
