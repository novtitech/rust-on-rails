//! A ordenação pedida pelo cliente: `?sort=-created_at,name` (ADR 0179).

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use rors_core::Sort;

use crate::error::AppError;

/// Maior `?sort=` aceito, em bytes.
const MAX_LEN: usize = 512;
/// Mais critérios aceitos num `?sort=`: cada um é uma coluna a mais no `ORDER BY`.
const MAX_KEYS: usize = 8;

/// A ordenação pedida em `?sort=-created_at,name`: `-` na frente é decrescente.
///
/// O extrator só lê o formato; os campos aceitos são os que a action lista em
/// [`Sorting::check`], que devolve `400` com a lista para qualquer outro. Ordenar por uma coluna
/// que não deveria ser exposta (um hash, um saldo) revelaria a ordem dos valores, por isso não
/// há "todas as colunas" por padrão.
///
/// ```ignore
/// #[action(GET "/categories", name = "categories.index")]
/// pub async fn index(ctx: Ctx, sorting: Sorting) -> Result<Json<Vec<Category>>> {
///     let mut query = Category::query();
///     for (field, sort) in sorting.check(&["name", "created_at"])? {
///         query = query.order(match field {
///             "name" => categories::name.by(sort),
///             _ => categories::created_at.by(sort),
///         });
///     }
///     Ok(Json(query.all(&ctx.db()).await?))
/// }
/// ```
///
/// Um `?sort=` vazio, repetido, com mais de 8 critérios, acima de 512 bytes, com um campo fora
/// de letras ASCII, dígitos e `_` ou com o mesmo campo duas vezes é `400` (`RORS-WEB-400`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sorting(Vec<(String, Sort)>);

impl Sorting {
    /// Os critérios pedidos, na ordem do `?sort=`, desde que todos estejam em `allowed`; sem o
    /// parâmetro, nenhum (a action aplica a ordem padrão).
    ///
    /// # Errors
    ///
    /// `400` (`RORS-WEB-400`) com os campos aceitos, se algum pedido não estiver em `allowed`.
    pub fn check<'a>(&'a self, allowed: &[&str]) -> Result<Vec<(&'a str, Sort)>, AppError> {
        if let Some((field, _)) = self.0.iter().find(|(field, _)| !allowed.contains(&field.as_str())) {
            return Err(AppError::bad_request(format!(
                "não dá para ordenar por `{field}`; use {} (`-` na frente para decrescente).",
                allowed.iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join(", ")
            )));
        }
        Ok(self.0.iter().map(|(field, sort)| (field.as_str(), *sort)).collect())
    }

    /// Se o cliente não pediu ordenação.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn parse(query: Option<&str>) -> Result<Self, AppError> {
        let mut found = None;
        for (key, value) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            if key != "sort" {
                continue;
            }
            if found.is_some() {
                return Err(AppError::bad_request("`sort` aparece mais de uma vez; use `?sort=-created_at,name`."));
            }
            found = Some(value);
        }
        let Some(raw) = found else { return Ok(Self::default()) };
        if raw.len() > MAX_LEN {
            return Err(AppError::bad_request(format!("`sort` passa de {MAX_LEN} bytes.")));
        }
        let mut keys: Vec<(String, Sort)> = Vec::new();
        for item in raw.split(',').map(str::trim) {
            let (field, sort) = match item.strip_prefix('-') {
                Some(field) => (field, Sort::Desc),
                None => (item, Sort::Asc),
            };
            if field.is_empty() || !field.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err(AppError::bad_request(
                    "`sort` é uma lista de campos separados por vírgula, com letras ASCII, dígitos e `_`, e `-` na frente para decrescente: `?sort=-created_at,name`.",
                ));
            }
            if keys.iter().any(|(k, _)| k == field) {
                return Err(AppError::bad_request(format!("`sort` repete o campo `{field}`.")));
            }
            if keys.len() == MAX_KEYS {
                return Err(AppError::bad_request(format!("`sort` aceita no máximo {MAX_KEYS} campos.")));
            }
            keys.push((field.to_owned(), sort));
        }
        Ok(Self(keys))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Sorting {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::parse(parts.uri.query())
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;

    #[test]
    fn the_sort_is_read_in_order_with_the_direction() {
        let s = Sorting::parse(Some("page=2&sort=-created_at,%20name")).unwrap();
        assert_eq!(s.check(&["name", "created_at"]).unwrap(), vec![("created_at", Sort::Desc), ("name", Sort::Asc)]);
        let none = Sorting::parse(Some("page=2")).unwrap();
        assert!(none.is_empty() && none.check(&[]).unwrap().is_empty());
    }

    #[test]
    fn fields_outside_the_allowed_list_are_a_400_with_the_list() {
        let s = Sorting::parse(Some("sort=password_hash")).unwrap();
        let err = s.check(&["name", "created_at"]).unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        assert!(err.to_string().contains("`name`, `created_at`"), "{err}");
    }

    #[test]
    fn malformed_sorts_are_a_400() {
        let nine = (0..9).map(|i| format!("c{i}")).collect::<Vec<_>>().join(",");
        let long = format!("sort={}", "a".repeat(MAX_LEN + 1));
        for bad in [
            "sort=",
            "sort=-",
            "sort=a,,b",
            "sort=a;b",
            "sort=--a",
            "sort=a,-a",
            "sort=a&sort=b",
            &format!("sort={nine}"),
            &long,
        ] {
            let err = Sorting::parse(Some(bad)).unwrap_err();
            assert_eq!(err.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
    }
}
