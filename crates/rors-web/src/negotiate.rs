//! Negociação de conteúdo pelo `Accept` (ADR 0182): a mesma action responde HTML ou JSON.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error::AppError;

/// Mais faixas de mídia lidas de um `Accept`.
const MAX_RANGES: usize = 32;

/// A preferência do cliente entre HTML e JSON, lida do `Accept` (RFC 9110 §12.5.1).
///
/// Vale a faixa mais específica que cobre cada tipo (`text/html`, depois `text/*`, depois
/// `*/*`) com o seu `q`. No empate, e sem o cabeçalho, vence o HTML, como num navegador; um
/// cliente de API pede `Accept: application/json`.
///
/// ```ignore
/// #[action(GET "/products/{id}", name = "products.show")]
/// pub async fn show(ctx: Ctx, accept: Accept, Path(id): Path<ProductId>) -> Result<Negotiate<Page, Json<Product>>> {
///     let product = Product::find(id, &ctx.db()).await?;
///     Ok(accept.negotiate(|| Page::new("products/Show").prop("product", &product), || Json(product)))
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accept {
    /// `q` do HTML e do JSON, em milésimos (`0` = recusado).
    html: u16,
    json: u16,
}

impl Accept {
    /// A resposta no formato que o cliente prefere: só a função escolhida é chamada. Se o
    /// cliente recusa os dois, [`Negotiate::NotAcceptable`] (`406`).
    pub fn negotiate<A, B>(&self, html: impl FnOnce() -> A, json: impl FnOnce() -> B) -> Negotiate<A, B> {
        match (self.html, self.json) {
            (0, 0) => Negotiate::NotAcceptable,
            (h, j) if h >= j => Negotiate::Html(html()),
            _ => Negotiate::Json(json()),
        }
    }

    /// Se o cliente prefere JSON a HTML.
    pub fn prefers_json(&self) -> bool {
        self.json > self.html
    }

    fn parse(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
            return Self { html: 1000, json: 1000 };
        };
        // (especificidade, q) da faixa que cobre cada tipo.
        let mut html: Option<(u8, u16)> = None;
        let mut json: Option<(u8, u16)> = None;
        for range in value.split(',').take(MAX_RANGES) {
            let mut parts = range.split(';');
            let media = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
            let q = parts
                .filter_map(|p| p.trim().split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("q"))
                .map_or(Some(1000), |(_, v)| quality(v.trim()));
            let Some(q) = q else { continue };
            let pick = |slot: &mut Option<(u8, u16)>, exact: &str, family: &str| {
                let specificity = if media == exact {
                    3
                } else if media == family {
                    2
                } else if media == "*/*" {
                    1
                } else {
                    return;
                };
                if slot.is_none_or(|(s, _)| specificity > s) {
                    *slot = Some((specificity, q));
                }
            };
            pick(&mut html, "text/html", "text/*");
            pick(&mut json, "application/json", "application/*");
        }
        Self { html: html.map_or(0, |(_, q)| q), json: json.map_or(0, |(_, q)| q) }
    }
}

/// `q` de 0 a 1 com até três casas, em milésimos; `None` se malformado.
fn quality(v: &str) -> Option<u16> {
    let (int, frac) = v.split_once('.').unwrap_or((v, ""));
    if frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{frac:0<3}");
    match int {
        "0" => digits.parse().ok(),
        "1" if digits == "000" => Some(1000),
        _ => None,
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Accept {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::parse(parts.headers.get(header::ACCEPT).and_then(|v| v.to_str().ok())))
    }
}

/// A resposta escolhida por [`Accept::negotiate`], com `Vary: Accept`: um cache guarda uma cópia
/// por formato.
#[derive(Debug, Clone)]
pub enum Negotiate<A, B> {
    /// O cliente prefere HTML.
    Html(A),
    /// O cliente prefere JSON.
    Json(B),
    /// O cliente não aceita nenhum dos dois: `406` (`RORS-WEB-406`).
    NotAcceptable,
}

impl<A: IntoResponse, B: IntoResponse> IntoResponse for Negotiate<A, B> {
    fn into_response(self) -> Response {
        let mut response = match self {
            Self::Html(a) => a.into_response(),
            Self::Json(b) => b.into_response(),
            Self::NotAcceptable => AppError::new(
                StatusCode::NOT_ACCEPTABLE,
                "RORS-WEB-406",
                "Esta rota responde `text/html` ou `application/json`; inclua um deles no `Accept`.",
            )
            .into_response(),
        };
        response.headers_mut().append(header::VARY, HeaderValue::from_static("accept"));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(accept: Option<&str>) -> &'static str {
        match Accept::parse(accept).negotiate(|| "html", || "json") {
            Negotiate::Html(h) => h,
            Negotiate::Json(j) => j,
            Negotiate::NotAcceptable => "406",
        }
    }

    #[test]
    fn the_most_specific_range_and_its_q_decide() {
        assert_eq!(pick(None), "html", "sem `Accept`, o do navegador");
        assert_eq!(pick(Some("*/*")), "html", "empate: o primeiro");
        assert_eq!(pick(Some("application/json")), "json");
        assert_eq!(pick(Some("text/html,application/xhtml+xml,*/*;q=0.8")), "html");
        assert_eq!(pick(Some("application/json;q=0.9, text/html;q=0.5")), "json");
        assert_eq!(pick(Some("*/*;q=0.1, application/*")), "json", "`application/*` é mais específico");
        assert_eq!(pick(Some("Application/JSON; Q=1")), "json", "sem diferenciar maiúsculas");
        assert_eq!(pick(Some("text/html;q=0, */*")), "json", "HTML recusado");
        assert_eq!(pick(Some("image/png")), "406");
        assert_eq!(pick(Some("text/html;q=0, application/json;q=0")), "406");
        assert_eq!(pick(Some("application/json;q=2, text/html;q=0.5")), "html", "`q` inválido ignora a faixa");
    }

    #[test]
    fn quality_values_follow_the_rfc_grammar() {
        assert_eq!(quality("1"), Some(1000));
        assert_eq!(quality("0.5"), Some(500));
        assert_eq!(quality("0.125"), Some(125));
        for bad in ["1.5", "0.1234", "-1", "abc", "", "0.x"] {
            assert_eq!(quality(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_response_varies_by_accept_and_406_has_a_code() {
        let res = Negotiate::<&str, &str>::Json("{}").into_response();
        assert_eq!(res.headers()[header::VARY], "accept");
        let res = Negotiate::<&str, &str>::NotAcceptable.into_response();
        assert_eq!(res.status(), StatusCode::NOT_ACCEPTABLE);
    }
}
