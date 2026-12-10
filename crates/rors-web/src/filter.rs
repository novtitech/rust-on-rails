//! Filtros pedidos pelo cliente: `?filter[price][gte]=10&filter[category]=shoes` (ADR 0180).

use std::fmt;
use std::marker::PhantomData;
use std::str::FromStr;

use axum::extract::{FromRequestParts, Query};
use axum::http::Uri;
use axum::http::request::Parts;
use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Deserializer, Visitor};

use crate::error::AppError;

/// Os operadores aceitos em `filter[campo][op]`; sem `[op]`, `eq`.
pub(crate) const FILTER_OPS: &[&str] = &["eq", "ne", "gt", "gte", "lt", "lte", "contains", "in"];
/// Mais valores aceitos numa lista de `filter[campo][in]`: cada um é um parâmetro do `IN`.
pub const MAX_FILTER_LIST: usize = 100;
/// Mais filtros aceitos numa requisição.
const MAX_FILTERS: usize = 32;
/// Maior nome de campo aceito.
const MAX_NAME: usize = 64;

/// Os filtros de `?filter[campo][op]=valor`, lidos para o tipo `T`, que declara os aceitos.
///
/// Cada `filter[campo][op]` vira o campo `campo_op` de `T` (`filter[price][gte]` é
/// `price_gte`), e `filter[campo]` vira `campo` (igualdade). `T` deriva `Deserialize` com
/// `#[serde(deny_unknown_fields)]` e tem só campos `Option`: a lista do que o cliente pode
/// filtrar é a do tipo, e o tipo de cada campo converte o valor (`"10"` para `i64`).
///
/// ```ignore
/// #[derive(Debug, Default, Deserialize, Contract)]
/// #[serde(deny_unknown_fields)]
/// pub struct ProductFilter {
///     pub category: Option<String>,
///     pub price_gte: Option<i64>,
///     pub price_lte: Option<i64>,
/// }
///
/// #[action(GET "/products", name = "products.index")]
/// pub async fn index(ctx: Ctx, Filter(f): Filter<ProductFilter>) -> Result<Json<Vec<Product>>> {
///     let mut query = Product::query();
///     if let Some(category) = f.category { query = query.filter(products::category.eq(category)); }
///     if let Some(min) = f.price_gte { query = query.filter(products::price.ge(min)); }
///     if let Some(max) = f.price_lte { query = query.filter(products::price.le(max)); }
///     Ok(Json(query.all(&ctx.db()).await?))
/// }
/// ```
///
/// `filter[campo][in]=1,2,3` vira o campo `campo_in`, do tipo [`FilterList<T>`], aplicado com
/// `coluna.eq_any(lista)` (ADR 0186).
///
/// Os demais parâmetros da query ficam para outros extratores. Um campo que `T` não tem, um
/// valor que não converte, um operador fora de `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `contains`
/// e `in`, o mesmo filtro duas vezes ou mais de 32 filtros é `400` (`RORS-WEB-400`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter<T>(pub T);

/// Os pares `filter[..]` da query, já na forma plana `campo_op=valor` e reencodados.
fn flatten(query: &str) -> Result<Vec<(String, String)>, AppError> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let Some(rest) = key.strip_prefix("filter[") else { continue };
        let (field, op) = match rest.split_once("][") {
            Some((field, op)) => (field, op.strip_suffix(']')),
            None => (rest.strip_suffix(']').unwrap_or_default(), Some("eq")),
        };
        let valid_field = !field.is_empty()
            && field.len() <= MAX_NAME
            && field.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let Some(op) = op.filter(|op| valid_field && FILTER_OPS.contains(op)) else {
            return Err(AppError::bad_request(format!(
                "`{key}` não é um filtro válido: use `filter[campo]=valor` ou `filter[campo][op]=valor`, com `op` entre {}.",
                FILTER_OPS.join(", ")
            )));
        };
        let name = if op == "eq" { field.to_owned() } else { format!("{field}_{op}") };
        if out.iter().any(|(n, _)| *n == name) {
            return Err(AppError::bad_request(format!("o filtro `{key}` aparece mais de uma vez.")));
        }
        if out.len() == MAX_FILTERS {
            return Err(AppError::bad_request(format!("no máximo {MAX_FILTERS} filtros por requisição.")));
        }
        out.push((name, value.into_owned()));
    }
    Ok(out)
}

impl<T: DeserializeOwned> Filter<T> {
    fn parse(query: Option<&str>) -> Result<Self, AppError> {
        let pairs = flatten(query.unwrap_or_default())?;
        let encoded = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&pairs).finish();
        let uri: Uri = format!("/?{encoded}").parse().map_err(|_| AppError::bad_request("filtros inválidos."))?;
        let Query(value) = Query::<T>::try_from_uri(&uri).map_err(|e| {
            // A mensagem do serde cita o campo (`unknown field `x`, expected one of ..`).
            let detail = e.body_text();
            let detail = detail.strip_prefix("Failed to deserialize query string: ").unwrap_or(&detail);
            AppError::bad_request(format!("filtro inválido ({detail}); `filter[campo][op]` vira o campo `campo_op`."))
        })?;
        Ok(Self(value))
    }
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Filter<T> {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::parse(parts.uri.query())
    }
}

/// A lista de `filter[campo][in]=a,b,c` (ADR 0186): os valores separados por vírgula, cada um
/// convertido com o `FromStr` de `T`.
///
/// Uma lista vazia, um item vazio (`1,,2`), um item que não converte ou mais de
/// [`MAX_FILTER_LIST`] itens é `400` pelo [`Filter`]. Um valor com vírgula não cabe na lista.
///
/// ```ignore
/// #[derive(Debug, Default, Deserialize, Contract)]
/// #[serde(deny_unknown_fields)]
/// pub struct ProductFilter {
///     pub id_in: Option<FilterList<i64>>,
/// }
/// // ...
/// if let Some(ids) = f.id_in { query = query.filter(products::id.eq_any(ids)); }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterList<T>(Vec<T>);

impl<T> FilterList<T> {
    /// Os valores, na ordem em que chegaram.
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }

    /// Os valores, na ordem em que chegaram.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> IntoIterator for FilterList<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<T: FromStr> FilterList<T> {
    fn parse(text: &str) -> Result<Self, String> {
        if text.is_empty() {
            return Err("a lista está vazia".to_owned());
        }
        let mut items = Vec::new();
        for (i, item) in text.split(',').enumerate() {
            if i == MAX_FILTER_LIST {
                return Err(format!("a lista tem mais de {MAX_FILTER_LIST} valores"));
            }
            if item.is_empty() {
                return Err("a lista tem um valor vazio".to_owned());
            }
            items.push(item.parse().map_err(|_| format!("`{item}` não é um valor válido da lista"))?);
        }
        Ok(Self(items))
    }
}

impl<'de, T: FromStr> Deserialize<'de> for FilterList<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text<T>(PhantomData<T>);
        impl<T: FromStr> Visitor<'_> for Text<T> {
            type Value = FilterList<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("valores separados por vírgula")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
                FilterList::parse(text).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Text(PhantomData))
    }
}

impl<T> rors_contract::TsType for FilterList<T> {
    fn ts_type() -> String {
        "string".to_owned()
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "string",
            "description": format!("Valores separados por vírgula (até {MAX_FILTER_LIST})."),
        })
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ProductFilter {
        category: Option<String>,
        price_gte: Option<i64>,
        price_lt: Option<i64>,
        name_contains: Option<String>,
        id_in: Option<FilterList<i64>>,
    }

    fn parse(query: &str) -> Result<ProductFilter, AppError> {
        Filter::<ProductFilter>::parse(Some(query)).map(|Filter(f)| f)
    }

    #[test]
    fn filters_become_typed_fields() {
        let f = parse("page=2&filter%5Bprice%5D%5Bgte%5D=10&filter[category]=sapatos%20finos&filter[name][contains]=a%26b&filter[price][lt]=99").unwrap();
        assert_eq!(
            f,
            ProductFilter {
                category: Some("sapatos finos".into()),
                price_gte: Some(10),
                price_lt: Some(99),
                name_contains: Some("a&b".into()),
                id_in: None,
            }
        );
        assert_eq!(parse("sort=-name").unwrap(), ProductFilter::default(), "sem filtros");
        let ids = parse("filter[id][in]=3,1,2").unwrap().id_in.unwrap();
        assert_eq!(ids.as_slice(), [3, 1, 2]);
        let hundred = (0..100).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        assert_eq!(parse(&format!("filter[id][in]={hundred}")).unwrap().id_in.unwrap().into_vec().len(), 100);
    }

    #[test]
    fn a_bad_list_is_a_400_that_says_why() {
        let many = (0..101).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        for (bad, why) in [
            ("filter[id][in]=", "vazia"),
            ("filter[id][in]=1,,2", "valor vazio"),
            ("filter[id][in]=1,dois", "`dois`"),
            (&format!("filter[id][in]={many}"), "mais de 100"),
        ] {
            let err = parse(bad).unwrap_err();
            assert_eq!(err.status(), StatusCode::BAD_REQUEST, "{bad}");
            assert!(err.to_string().contains(why), "{bad}: {err}");
        }
    }

    #[test]
    fn anything_outside_the_type_or_the_syntax_is_a_400() {
        let many = (0..33).map(|i| format!("filter[c{i}]=1")).collect::<Vec<_>>().join("&");
        for bad in [
            "filter[senha]=x",
            "filter[price][gte]=dez",
            "filter[price][like]=1",
            "filter[price][gte=1",
            "filter[]=1",
            "filter[a-b]=1",
            "filter[category]=a&filter[category]=b",
            &many,
        ] {
            let err = parse(bad).unwrap_err();
            assert_eq!(err.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
        let err = parse("filter[senha]=x").unwrap_err().to_string();
        assert!(err.contains("senha") && err.contains("price_gte"), "{err}");
    }
}
