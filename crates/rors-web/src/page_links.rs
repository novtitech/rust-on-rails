//! O cabeçalho `Link` (RFC 8288) da paginação por cursor (ADR 0178).

use axum::extract::{FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponseParts, ResponseParts};

use crate::error::AppError;

/// O endereço da página seguinte no cabeçalho `Link`, com `rel="next"`.
///
/// Como extrator, guarda o caminho e a query da requisição. [`PageLinks::next`] troca o
/// `cursor` da query pelo da página seguinte e, como parte da resposta, acrescenta
/// `Link: </api/v1/products?limit=20&cursor=42>; rel="next"`. Na última página (`None`), não
/// acrescenta nada. O endereço é relativo: não depende do `Host`, que o cliente controla.
///
/// ```ignore
/// #[action(GET "/api/v1/products", name = "api.v1.products.index")]
/// pub async fn index(ctx: Ctx, links: PageLinks, Query(p): Query<ListParams>) -> Result<(PageLinks, Json<CursorPage<Product>>)> {
///     let page = Product::query().cursor_page(p.cursor.as_deref(), p.limit.unwrap_or(20), &ctx.db()).await?;
///     Ok((links.next(page.next_cursor.as_deref()), Json(page)))
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageLinks {
    path: String,
    query: Vec<String>,
    next: Option<String>,
}

impl PageLinks {
    /// O `Link` para a página do cursor `cursor`; `None` (a última página) não põe o `Link`.
    #[must_use]
    pub fn next(mut self, cursor: Option<&str>) -> Self {
        self.next = cursor.map(|cursor| {
            let mut query = self.query.clone();
            query.push(format!("cursor={}", encode(cursor)));
            format!("<{}?{}>; rel=\"next\"", self.path, query.join("&"))
        });
        self
    }

    /// O valor do `Link`, se houver página seguinte.
    pub fn header(&self) -> Option<&str> {
        self.next.as_deref()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PageLinks {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        // O endereço antes de um `nest`: o que o cliente pediu.
        let uri = parts.extensions.get::<OriginalUri>().map_or(&parts.uri, |OriginalUri(uri)| uri);
        let query = uri
            .query()
            .unwrap_or_default()
            .split('&')
            .filter(|pair| !pair.is_empty() && pair.split('=').next() != Some("cursor"))
            .map(str::to_owned)
            .collect();
        Ok(Self { path: uri.path().to_owned(), query, next: None })
    }
}

impl IntoResponseParts for PageLinks {
    type Error = AppError;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        if let Some(link) = self.next {
            // O caminho e a query vêm de um URI já válido, e o cursor vai codificado.
            let value = HeaderValue::try_from(link).map_err(|_| AppError::internal("cabeçalho `Link` inválido"))?;
            // `append`: o prefixo depreciado também põe um `Link` (ADR 0164).
            res.headers_mut().append(header::LINK, value);
        }
        Ok(res)
    }
}

/// O cursor em `%XX`, menos os caracteres não reservados (RFC 3986).
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use axum::http::Request;

    use super::*;

    async fn links(uri: &str) -> PageLinks {
        let (mut parts, ()) = Request::get(uri).body(()).unwrap().into_parts();
        <PageLinks as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await.unwrap()
    }

    #[tokio::test]
    async fn the_next_link_keeps_the_query_and_replaces_the_cursor() {
        let next = links("/api/v1/products?limit=20&cursor=7&q=caf%C3%A9").await.next(Some("42"));
        assert_eq!(next.header(), Some("</api/v1/products?limit=20&q=caf%C3%A9&cursor=42>; rel=\"next\""));
        let first = links("/p").await.next(Some("a b/&c"));
        assert_eq!(first.header(), Some("</p?cursor=a%20b%2F%26c>; rel=\"next\""));
        assert_eq!(links("/p?cursor=9").await.next(None).header(), None, "última página");
        let other = links("/p?cursorx=1&cursor&x=2").await.next(Some("3"));
        assert_eq!(other.header(), Some("</p?cursorx=1&x=2&cursor=3>; rel=\"next\""));
    }
}
