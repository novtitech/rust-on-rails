//! Campos esparsos: `?fields=id,name` escolhe os campos da resposta (ADR 0168), e
//! `?fields=id,author.name` os de um objeto aninhado (ADR 0199).

use std::collections::BTreeMap;
use std::fmt;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::{self, Deserializer, Visitor};
use serde_json::{Map, Value};

use crate::error::AppError;

/// Maior `?fields=` aceito, em bytes.
const MAX_LEN: usize = 1024;
/// Mais nomes aceitos num `?fields=`.
const MAX_NAMES: usize = 64;
/// Mais níveis num caminho (`a.b.c.d`).
const MAX_DEPTH: usize = 4;

/// Os campos pedidos em `?fields=id,name,price`; sem o parâmetro, todos.
///
/// O extrator só lê e confere a lista; quem escolhe os campos é [`Fields::select`] (um objeto ou
/// uma lista de objetos) ou [`Fields::select_items`] (os `items` de uma página), que devolvem
/// um [`Sparse`]. Um nome que não é campo da resposta é `400` com os nomes disponíveis: a lista
/// de campos aceitos é a do tipo serializado, e um DTO separado do Record não deixa vazar nada.
///
/// ```ignore
/// #[action(GET "/categories", name = "categories.index")]
/// pub async fn index(ctx: Ctx, fields: Fields) -> Result<Sparse<Paginated<Category>>> {
///     let page = Category::query().paginate(1, 20, &ctx.db()).await?;
///     Ok(fields.select_items(page))
/// }
/// ```
///
/// Um caminho com `.` escolhe os campos de um objeto aninhado, ou de cada objeto de uma lista
/// aninhada: `?fields=id,author.name,tags.slug` (ADR 0199). `author` sozinho mantém o objeto
/// inteiro, mesmo junto de `author.name`, e um aninhado `null` fica `null`. Um nome que o objeto
/// aninhado não tem também é `400`, com o caminho e os nomes disponíveis naquele nível.
///
/// Um `?fields=` vazio, repetido, com mais de 64 nomes, acima de 1 KiB, com mais de 4 níveis
/// num caminho ou com um nome fora de letras ASCII, dígitos e `_` é `400` (`RORS-WEB-400`).
///
/// Também é campo de uma struct de query com `deny_unknown_fields` (ADR 0309), como o
/// [`crate::Sorting`]: `pub fields: Option<Fields>` aceita `?fields=` com as mesmas regras e
/// continua recusando o resto; sem o parâmetro, `unwrap_or_default()` devolve todos os campos.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields(Option<Vec<String>>);

impl Fields {
    /// Os nomes pedidos (`author.name` inteiro), na ordem do `?fields=` e sem repetições;
    /// `None` sem o parâmetro.
    pub fn names(&self) -> Option<&[String]> {
        self.0.as_deref()
    }

    /// Se o campo de primeiro nível `name` vai na resposta, inteiro ou em parte (`author` com
    /// `?fields=author.name`); sempre, sem o parâmetro. Para pular trabalho caro.
    pub fn includes(&self, name: &str) -> bool {
        self.0.as_ref().is_none_or(|names| names.iter().any(|n| n.split('.').next() == Some(name)))
    }

    /// Só os campos pedidos de `value`, um objeto ou uma lista de objetos.
    pub fn select<T: Serialize>(&self, value: T) -> Sparse<T> {
        Sparse { value, fields: self.clone(), items: false }
    }

    /// Só os campos pedidos de cada um dos `items` de uma página (`Paginated`, `CursorPage`);
    /// o resto da página (`total`, `next_cursor`…) fica como está.
    pub fn select_items<T: Serialize>(&self, page: T) -> Sparse<T> {
        Sparse { value: page, fields: self.clone(), items: true }
    }

    fn parse(query: Option<&str>) -> Result<Self, AppError> {
        let mut found = None;
        for (key, value) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            if key != "fields" {
                continue;
            }
            if found.is_some() {
                return Err(AppError::bad_request("`fields` aparece mais de uma vez; use `?fields=id,name`."));
            }
            found = Some(value);
        }
        let Some(raw) = found else { return Ok(Self(None)) };
        Self::from_value(&raw).map_err(AppError::bad_request)
    }

    /// Lê o valor de um `fields` (`id,author.name`); o erro é a mensagem para o cliente.
    fn from_value(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_LEN {
            return Err(format!("`fields` passa de {MAX_LEN} bytes."));
        }
        let mut names: Vec<String> = Vec::new();
        for name in raw.split(',').map(str::trim) {
            let valid =
                |segment: &str| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !name.split('.').all(valid) {
                return Err(
                    "`fields` é uma lista de nomes separados por vírgula, com letras ASCII, dígitos e `_`, e `.` para um campo aninhado: `?fields=id,author.name`."
                        .to_owned(),
                );
            }
            if name.split('.').count() > MAX_DEPTH {
                return Err(format!(
                    "`{name}` passa de {MAX_DEPTH} níveis; `fields` aceita caminhos como `author.name`."
                ));
            }
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
        if names.len() > MAX_NAMES {
            return Err(format!("`fields` aceita até {MAX_NAMES} nomes."));
        }
        Ok(Self(Some(names)))
    }
}

impl<'de> serde::Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;

        impl Visitor<'_> for FieldsVisitor {
            type Value = Fields;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("nomes separados por vírgula, como `id,author.name`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Fields, E> {
                Fields::from_value(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(FieldsVisitor)
    }
}

impl rors_contract::TsType for Fields {
    fn ts_type() -> String {
        "string".to_owned()
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "string",
            "description": format!(
                "Só estes campos na resposta, separados por vírgula, e `.` para um campo aninhado (`id,author.name`; até {MAX_NAMES} nomes, {MAX_DEPTH} níveis e {MAX_LEN} bytes)."
            ),
        })
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Fields {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::parse(parts.uri.query())
    }
}

/// Resposta JSON com só os campos pedidos em [`Fields`]. No OpenAPI, vale o esquema de `T`.
#[derive(Debug, Clone)]
pub struct Sparse<T> {
    value: T,
    fields: Fields,
    items: bool,
}

impl<T: Serialize> IntoResponse for Sparse<T> {
    fn into_response(self) -> Response {
        let Some(names) = self.fields.0 else { return axum::Json(self.value).into_response() };
        let mut value = match serde_json::to_value(&self.value) {
            Ok(value) => value,
            Err(e) => return AppError::internal(format!("resposta não serializável: {e}")).into_response(),
        };
        let target = if self.items { value.get_mut("items") } else { Some(&mut value) };
        let tree = Tree::of(&names);
        match target.map(|t| keep(t, &tree, "")) {
            Some(Ok(())) => axum::Json(value).into_response(),
            Some(Err(e)) => e.into_response(),
            None => AppError::internal("`select_items` numa resposta sem `items`").into_response(),
        }
    }
}

/// Os caminhos pedidos como árvore: `None` é o campo inteiro, `Some` só os campos de dentro.
#[derive(Debug, Default)]
struct Tree(BTreeMap<String, Option<Tree>>);

impl Tree {
    fn of(paths: &[String]) -> Self {
        let mut tree = Self::default();
        for path in paths {
            tree.insert(&path.split('.').collect::<Vec<_>>());
        }
        tree
    }

    fn insert(&mut self, segments: &[&str]) {
        let Some((first, rest)) = segments.split_first() else { return };
        if rest.is_empty() {
            // O campo inteiro vence os caminhos dentro dele.
            self.0.insert((*first).to_owned(), None);
            return;
        }
        let entry = self.0.entry((*first).to_owned()).or_insert_with(|| Some(Self::default()));
        if let Some(sub) = entry {
            sub.insert(rest);
        }
    }
}

/// Deixa só os campos de `tree` em `value` (um objeto, uma lista de objetos ou `null`). Um nome
/// que nenhum objeto tem é `400` com os disponíveis; uma lista vazia aceita qualquer nome.
/// `path` é o caminho até `value`, para a mensagem (vazio no primeiro nível).
fn keep(value: &mut Value, tree: &Tree, path: &str) -> Result<(), AppError> {
    let objects: Vec<&mut Map<String, Value>> = match value {
        Value::Object(map) => vec![map],
        Value::Array(list) => list.iter_mut().filter_map(Value::as_object_mut).collect(),
        Value::Null if !path.is_empty() => return Ok(()),
        _ if path.is_empty() => {
            return Err(AppError::internal("campos esparsos numa resposta que não é objeto nem lista"));
        }
        _ => {
            return Err(AppError::bad_request(format!(
                "`{path}` não é um objeto: peça o campo inteiro, sem `.` depois dele."
            )));
        }
    };
    let qualified = |name: &str| if path.is_empty() { name.to_owned() } else { format!("{path}.{name}") };
    if !objects.is_empty()
        && let Some(unknown) = tree.0.keys().find(|n| !objects.iter().any(|o| o.contains_key(n.as_str())))
    {
        let mut available: Vec<&str> = objects
            .iter()
            .flat_map(|o| o.keys().map(String::as_str))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        available.truncate(MAX_NAMES);
        let place = if path.is_empty() { "desta resposta".to_owned() } else { format!("de `{path}`") };
        return Err(AppError::bad_request(format!(
            "`{}` não é um campo {place}; use `fields` com: {}.",
            qualified(unknown),
            available.join(", ")
        )));
    }
    for object in objects {
        object.retain(|k, _| tree.0.contains_key(k));
        for (name, sub) in &tree.0 {
            if let (Some(sub), Some(inner)) = (sub, object.get_mut(name)) {
                keep(inner, sub, &qualified(name))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use serde_json::json;

    fn fields(query: &str) -> Fields {
        Fields::parse(Some(query)).unwrap()
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ListParams {
        cursor: Option<String>,
        fields: Option<Fields>,
    }

    fn params(query: &str) -> Result<ListParams, String> {
        let uri: axum::http::Uri = format!("/?{query}").parse().unwrap();
        axum::extract::Query::<ListParams>::try_from_uri(&uri).map(|q| q.0).map_err(|e| e.body_text())
    }

    #[test]
    fn the_fields_are_a_field_of_a_query_struct_with_the_same_rules() {
        let p = params("cursor=x&fields=id,%20author.name,id").unwrap();
        assert_eq!(p.cursor.as_deref(), Some("x"));
        let names = p.fields.unwrap();
        assert_eq!(names.names(), Some(&["id".to_owned(), "author.name".to_owned()][..]), "sem repetir");
        assert_eq!(params("").unwrap().fields.unwrap_or_default().names(), None, "sem o parâmetro, todos");
        let long = format!("fields={}", "a,".repeat(600));
        let deep = "fields=a.b.c.d.e".to_owned();
        let many = format!("fields={}", (0..65).map(|i| format!("c{i}")).collect::<Vec<_>>().join(","));
        for (bad, why) in [
            ("fields=a;b", "letras ASCII"),
            ("fields=", "letras ASCII"),
            (deep.as_str(), "níveis"),
            (many.as_str(), "até 64 nomes"),
            (long.as_str(), "bytes"),
            ("fields=a&fields=b", "duplicate field"),
            ("campos=1", "unknown field"),
        ] {
            let err = params(bad).unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
    }

    async fn body(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[test]
    fn the_list_is_parsed_trimmed_and_deduplicated() {
        assert_eq!(fields("page=2").names(), None);
        assert_eq!(fields("fields=id,%20name,id").names(), Some(&["id".to_owned(), "name".to_owned()][..]));
        assert!(fields("fields=id").includes("id") && !fields("fields=id").includes("name"));
        assert!(fields("").includes("qualquer"));
        for bad in [
            "fields=",
            "fields=id,,name",
            "fields=a.",
            "fields=.a",
            "fields=a..b",
            "fields=a.b.c.d.e",
            "fields=id&fields=name",
            "fields=n%C3%A3o",
        ] {
            assert!(Fields::parse(Some(bad)).is_err(), "{bad}");
        }
        let many = (0..=MAX_NAMES).map(|i| format!("c{i}")).collect::<Vec<_>>().join(",");
        assert!(Fields::parse(Some(&format!("fields={many}"))).is_err());
        assert!(Fields::parse(Some(&format!("fields={}", "a".repeat(MAX_LEN + 1)))).is_err());
    }

    #[tokio::test]
    async fn objects_lists_and_page_items_keep_only_the_requested_fields() {
        let row = json!({ "id": 1, "name": "Meias", "slug": "meias" });
        let (_, one) = body(fields("fields=name,id").select(row.clone()).into_response()).await;
        assert_eq!(one, json!({ "id": 1, "name": "Meias" }));
        let (_, list) = body(fields("fields=slug").select(vec![row.clone(), row.clone()]).into_response()).await;
        assert_eq!(list, json!([{ "slug": "meias" }, { "slug": "meias" }]));
        let page = json!({ "items": [row.clone()], "total": 1 });
        let (_, page) = body(fields("fields=id").select_items(page).into_response()).await;
        assert_eq!(page, json!({ "items": [{ "id": 1 }], "total": 1 }));
        let (_, all) = body(Fields::default().select(row.clone()).into_response()).await;
        assert_eq!(all, row);
    }

    #[test]
    fn nested_paths_count_their_first_level_and_keep_their_depth() {
        let f = fields("fields=id,author.name,a.b.c.d");
        assert!(f.includes("author") && f.includes("a") && !f.includes("name"));
        assert_eq!(f.names().map(<[String]>::len), Some(3));
    }

    #[tokio::test]
    async fn nested_paths_keep_only_the_requested_fields_inside() {
        let post = json!({
            "id": 1, "title": "Oi",
            "author": { "id": 7, "name": "Ana", "email": "ana@exemplo.test" },
            "tags": [{ "slug": "a", "hits": 1 }, { "slug": "b", "hits": 2 }],
            "editor": null,
        });
        let (status, one) =
            body(fields("fields=id,author.name,tags.slug,editor.name").select(post.clone()).into_response()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            one,
            json!({ "id": 1, "author": { "name": "Ana" }, "tags": [{ "slug": "a" }, { "slug": "b" }], "editor": null })
        );
        // O campo inteiro vence o caminho dentro dele, em qualquer ordem.
        for query in ["fields=author.name,author", "fields=author,author.name"] {
            let (_, whole) = body(fields(query).select(post.clone()).into_response()).await;
            assert_eq!(whole, json!({ "author": post["author"] }), "{query}");
        }
        // Numa página, vale para cada item.
        let page = json!({ "items": [post.clone()], "total": 1 });
        let (_, page) = body(fields("fields=author.id").select_items(page).into_response()).await;
        assert_eq!(page, json!({ "items": [{ "author": { "id": 7 } }], "total": 1 }));
    }

    #[tokio::test]
    async fn an_unknown_nested_field_is_a_400_with_the_path_and_the_names_of_that_level() {
        let post = json!({ "id": 1, "author": { "id": 7, "name": "Ana" } });
        let (status, problem) = body(fields("fields=author.senha").select(post.clone()).into_response()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let detail = problem["detail"].as_str().unwrap();
        assert!(
            detail.contains("`author.senha`") && detail.contains("de `author`") && detail.contains("id, name"),
            "{detail}"
        );
        // Campos de um valor que não é objeto.
        let (status, problem) = body(fields("fields=id.valor").select(post).into_response()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(problem["detail"].as_str().unwrap().contains("`id` não é um objeto"), "{problem}");
    }

    #[tokio::test]
    async fn an_unknown_field_is_a_400_with_the_available_names() {
        let (status, problem) =
            body(fields("fields=id,senha").select(json!({ "id": 1, "name": "x" })).into_response()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(problem["code"], "RORS-WEB-400");
        let detail = problem["detail"].as_str().unwrap();
        assert!(detail.contains("`senha`") && detail.contains("id, name"), "{detail}");
        // Lista vazia: nada para conferir.
        let (status, _) = body(fields("fields=senha").select(Vec::<Value>::new()).into_response()).await;
        assert_eq!(status, StatusCode::OK);
    }
}
