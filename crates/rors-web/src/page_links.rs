//! O cabeçalho `Link` (RFC 8288) da paginação por cursor (ADR 0178) e por número de página
//! (ADR 0185).

use axum::extract::{FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponseParts, ResponseParts};

use crate::error::AppError;

/// Os endereços das páginas vizinhas no cabeçalho `Link` (RFC 8288).
///
/// Como extrator, guarda o caminho e a query da requisição. [`PageLinks::next`] troca o
/// `cursor` da query pelo da página seguinte e, como parte da resposta, acrescenta
/// `Link: </api/v1/products?limit=20&cursor=42>; rel="next"`. Na última página (`None`), não
/// acrescenta nada. Fora da primeira página (a requisição trouxe um `cursor`), põe antes
/// `rel="first"`, a mesma query sem o `cursor` (ADR 0305). O endereço é relativo: não depende
/// do `Host`, que o cliente controla.
///
/// Na paginação por número de página, [`PageLinks::pages`] troca o `page` da query e põe
/// `rel="first"`, `rel="prev"`, `rel="next"` e `rel="last"`, cada um só quando existe.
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
    /// Os pares `nome=valor` da query, como chegaram.
    query: Vec<String>,
    /// O valor do `Link`: os elementos já montados, separados por `, `.
    links: String,
}

impl PageLinks {
    /// O `Link` para a página do cursor `cursor`; `None` (a última página) não põe o `next`.
    /// Fora da primeira página (a requisição trouxe um `cursor` não vazio), põe antes o
    /// `first`: a mesma query, sem o `cursor`.
    #[must_use]
    pub fn next(mut self, cursor: Option<&str>) -> Self {
        let paged =
            self.query.iter().any(|pair| pair.split_once('=').is_some_and(|(k, v)| k == "cursor" && !v.is_empty()));
        if paged {
            let link = self.first_link("cursor");
            self.push(&link);
        }
        if let Some(cursor) = cursor {
            let link = self.link("cursor", &encode(cursor), "next");
            self.push(&link);
        }
        self
    }

    /// Os `Link` da página `page` de `total_pages` (a paginação por número, `?page=`):
    /// `first` e `last` quando há alguma página, `prev` depois da primeira e `next` antes da
    /// última. Uma página além da última aponta `prev` para a última.
    ///
    /// ```ignore
    /// let page = Product::query().paginate(p.page.unwrap_or(1), 20, &ctx.db()).await?;
    /// Ok((links.pages(page.page, page.total_pages), Json(page)))
    /// ```
    #[must_use]
    pub fn pages(mut self, page: u32, total_pages: u64) -> Self {
        let page = u64::from(page.max(1));
        if total_pages == 0 {
            return self;
        }
        let mut rels = vec![(1, "first")];
        if page > 1 {
            rels.push((page.saturating_sub(1).min(total_pages), "prev"));
        }
        if page < total_pages {
            rels.push((page.saturating_add(1), "next"));
        }
        rels.push((total_pages, "last"));
        for (number, rel) in rels {
            let link = self.link("page", &number.to_string(), rel);
            self.push(&link);
        }
        self
    }

    /// O valor do `Link`, se houver alguma página vizinha: os elementos separados por `, `.
    pub fn header(&self) -> Option<&str> {
        (!self.links.is_empty()).then_some(self.links.as_str())
    }

    fn push(&mut self, link: &str) {
        if !self.links.is_empty() {
            self.links.push_str(", ");
        }
        self.links.push_str(link);
    }

    /// `<caminho?query>; rel="first"`, sem o `nome` da query; sem `?` quando ela fica vazia.
    fn first_link(&self, name: &str) -> String {
        let query: Vec<&str> =
            self.query.iter().map(String::as_str).filter(|pair| pair.split('=').next() != Some(name)).collect();
        if query.is_empty() {
            format!("<{}>; rel=\"first\"", self.path)
        } else {
            format!("<{}?{}>; rel=\"first\"", self.path, query.join("&"))
        }
    }

    /// `<caminho?query&nome=valor>; rel="rel"`, sem o `nome` que já estava na query.
    fn link(&self, name: &str, value: &str, rel: &str) -> String {
        let mut query: Vec<&str> =
            self.query.iter().map(String::as_str).filter(|pair| pair.split('=').next() != Some(name)).collect();
        let pair = format!("{name}={value}");
        query.push(&pair);
        format!("<{}?{}>; rel=\"{rel}\"", self.path, query.join("&"))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PageLinks {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        // O endereço antes de um `nest`: o que o cliente pediu.
        let uri = parts.extensions.get::<OriginalUri>().map_or(&parts.uri, |OriginalUri(uri)| uri);
        let query =
            uri.query().unwrap_or_default().split('&').filter(|pair| !pair.is_empty()).map(str::to_owned).collect();
        Ok(Self { path: uri.path().to_owned(), query, links: String::new() })
    }
}

impl IntoResponseParts for PageLinks {
    type Error = AppError;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        if let Some(link) = self.header() {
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
        assert_eq!(
            next.header(),
            Some(
                "</api/v1/products?limit=20&q=caf%C3%A9>; rel=\"first\", \
                 </api/v1/products?limit=20&q=caf%C3%A9&cursor=42>; rel=\"next\""
            )
        );
        let first = links("/p").await.next(Some("a b/&c"));
        assert_eq!(first.header(), Some("</p?cursor=a%20b%2F%26c>; rel=\"next\""));
        assert_eq!(links("/p?cursor=9").await.next(None).header(), Some("</p>; rel=\"first\""), "última página");
        assert_eq!(links("/p").await.next(None).header(), None, "página única");
        let other = links("/p?cursorx=1&cursor&x=2").await.next(Some("3"));
        assert_eq!(other.header(), Some("</p?cursorx=1&x=2&cursor=3>; rel=\"next\""));
    }

    #[tokio::test]
    async fn the_first_link_appears_only_after_the_first_page() {
        // Sem `cursor`, vazio ou sem valor: é a primeira página, e não há `first`.
        for uri in ["/p?limit=5", "/p?cursor=&limit=5", "/p?limit=5&cursor"] {
            assert_eq!(links(uri).await.next(Some("6")).header(), Some("</p?limit=5&cursor=6>; rel=\"next\""), "{uri}");
        }
        // Um nome que só começa com `cursor` não é o cursor.
        assert_eq!(links("/p?cursorx=1").await.next(None).header(), None);
        let deep = links("/p?a=1&cursor=8&b=2").await.next(Some("12"));
        assert_eq!(deep.header(), Some("</p?a=1&b=2>; rel=\"first\", </p?a=1&b=2&cursor=12>; rel=\"next\""));
    }

    #[tokio::test]
    async fn page_links_point_to_the_neighbours_that_exist() {
        let middle = links("/c?q=a&page=2&per_page=5").await.pages(2, 3);
        assert_eq!(
            middle.header(),
            Some(
                "</c?q=a&per_page=5&page=1>; rel=\"first\", </c?q=a&per_page=5&page=1>; rel=\"prev\", \
                 </c?q=a&per_page=5&page=3>; rel=\"next\", </c?q=a&per_page=5&page=3>; rel=\"last\""
            )
        );
        assert_eq!(
            links("/c").await.pages(1, 2).header(),
            Some("</c?page=1>; rel=\"first\", </c?page=2>; rel=\"next\", </c?page=2>; rel=\"last\"")
        );
        assert_eq!(
            links("/c?page=9").await.pages(9, 2).header(),
            Some("</c?page=1>; rel=\"first\", </c?page=2>; rel=\"prev\", </c?page=2>; rel=\"last\""),
            "além da última, `prev` aponta para a última"
        );
        assert_eq!(links("/c").await.pages(1, 0).header(), None, "sem linhas, sem `Link`");
    }
}
