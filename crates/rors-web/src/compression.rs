//! Compressão gzip das respostas por negociação (`Accept-Encoding`, ADR 0388).
//!
//! Vive dentro da camada do prazo, logo depois do `ETag`, sem camada própria: cada camada custa
//! alocações em toda requisição (ADR 0062). O `ETag` é o do corpo antes da compressão, então o
//! `If-None-Match` e o `If-Match` valem igual com e sem gzip; o `Vary: Accept-Encoding` separa as
//! duas formas nos caches.
//!
//! Só comprime corpo de tamanho conhecido (o que já está em memória): stream e SSE passam
//! intactos, sem buffer.

use std::io::Write as _;

use axum::body::{Body, HttpBody as _};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use flate2::Compression;
use flate2::write::GzEncoder;

/// Corpo menor que isso não compensa: o cabeçalho do gzip e a CPU custam mais que a economia.
pub(crate) const MIN_BODY: u64 = 1024;
/// Maior corpo comprimido: acima disso, a resposta passa intacta (o corpo já está em memória,
/// mas comprimir muitos megabytes por requisição prende uma thread).
pub(crate) const MAX_BODY: u64 = 8 * 1024 * 1024;
/// Maior `Accept-Encoding` lido; acima disso, a resposta sai sem compressão.
const MAX_ACCEPT_ENCODING: usize = 512;

/// Marca, nas extensões da resposta, a action com `#[action(.., compress = false)]` (ADR 0406):
/// a resposta sai sem compressão e sem `Vary: Accept-Encoding`, como as não elegíveis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Uncompressed;

/// O que a requisição permite, lido antes de ela seguir adiante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Negotiated {
    /// `web.compression = false` ou `HEAD`: a resposta passa intacta.
    Off,
    /// A resposta elegível ganha `Vary: Accept-Encoding`; com `gzip = true`, também o gzip.
    On { gzip: bool },
}

impl Negotiated {
    pub(crate) fn of(method: &Method, headers: &HeaderMap, enabled: bool) -> Self {
        // No `HEAD` o corpo chega vazio e o `Content-Length` é o do `GET`: nada a comprimir.
        if !enabled || method == Method::HEAD {
            return Self::Off;
        }
        let gzip = headers.get_all(header::ACCEPT_ENCODING).iter().map(|v| v.as_bytes().len()).sum::<usize>()
            <= MAX_ACCEPT_ENCODING
            && accepts_gzip(headers.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()));
        Self::On { gzip }
    }

    /// Comprime a resposta elegível quando o cliente aceita gzip e o resultado é menor.
    pub(crate) async fn apply(self, response: Response) -> Response {
        let Self::On { gzip } = self else { return response };
        let Some(len) = eligible(&response) else { return response };
        let (mut parts, body) = response.into_parts();
        crate::vary::append_vary(&mut parts.headers, vec![header::ACCEPT_ENCODING]);
        if !gzip {
            return Response::from_parts(parts, body);
        }
        let limit = usize::try_from(len).unwrap_or(usize::MAX);
        let Ok(bytes) = axum::body::to_bytes(body, limit).await else {
            // O corpo de tamanho exato falhou na leitura: a resposta já não pode ser entregue inteira.
            return axum::response::IntoResponse::into_response(crate::AppError::internal(
                "corpo da resposta ilegível ao comprimir",
            ));
        };
        // A compressão usa CPU: fora das threads que atendem as requisições. Se a tarefa falhar,
        // a resposta sai sem compressão (o `.ok()` descarta só o motivo).
        let original = bytes.clone();
        let compressed = tokio::task::spawn_blocking(move || gzip_bytes(&original)).await.ok().flatten();
        match compressed.filter(|c| c.len() < bytes.len()) {
            Some(compressed) => {
                parts.headers.remove(header::CONTENT_LENGTH);
                parts.headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                Response::from_parts(parts, Body::from(compressed))
            }
            None => Response::from_parts(parts, Body::from(bytes)),
        }
    }
}

/// O tamanho do corpo, se a resposta pode ser comprimida: `200`, sem `Content-Encoding`, sem
/// `Cache-Control: no-transform`, com tipo de texto e corpo de tamanho conhecido entre
/// [`MIN_BODY`] e [`MAX_BODY`].
fn eligible(response: &Response) -> Option<u64> {
    // O tamanho primeiro: a maioria das respostas pequenas sai daqui sem ler cabeçalho nenhum.
    let len = response.body().size_hint().exact().filter(|len| (MIN_BODY..=MAX_BODY).contains(len))?;
    let headers = response.headers();
    let eligible = response.status() == StatusCode::OK
        && response.extensions().get::<Uncompressed>().is_none()
        && !headers.contains_key(header::CONTENT_ENCODING)
        && !no_transform(headers)
        && compressible(headers.get(header::CONTENT_TYPE));
    eligible.then_some(len)
}

/// `Cache-Control: no-transform`: a resposta pede para não ser alterada no caminho.
fn no_transform(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-transform")))
}

/// Tipos de texto, que o gzip reduz: `text/*` (menos `text/event-stream`), JSON, XML,
/// JavaScript e SVG, com os sufixos `+json` e `+xml` (como `application/problem+json`).
fn compressible(content_type: Option<&HeaderValue>) -> bool {
    let Some(value) = content_type.and_then(|v| v.to_str().ok()) else { return false };
    // Comparações sem diferenciar maiúsculas, sem alocar uma cópia minúscula.
    let essence = value.split(';').next().unwrap_or_default().trim();
    let starts = |prefix: &str| essence.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix));
    let ends = |suffix: &str| {
        essence.len() >= suffix.len()
            && essence.get(essence.len() - suffix.len()..).is_some_and(|s| s.eq_ignore_ascii_case(suffix))
    };
    if essence.eq_ignore_ascii_case("text/event-stream") {
        return false;
    }
    starts("text/")
        || ["application/json", "application/javascript", "application/xml", "image/svg+xml"]
            .iter()
            .any(|t| essence.eq_ignore_ascii_case(t))
        || ends("+json")
        || ends("+xml")
}

/// Se o `Accept-Encoding` aceita gzip (RFC 9110 §12.5.3): `gzip`, `x-gzip` ou `*` com peso
/// maior que zero, e o `gzip` explícito vence o `*`.
fn accepts_gzip<'a>(values: impl Iterator<Item = &'a str>) -> bool {
    let mut gzip = None;
    let mut any = None;
    for item in values.flat_map(|v| v.split(',')) {
        let mut params = item.split(';');
        let coding = params.next().unwrap_or_default().trim();
        let accepted = params
            .filter_map(|p| p.trim().strip_prefix("q=").or_else(|| p.trim().strip_prefix("Q=")))
            .next_back()
            .is_none_or(|q| q.trim().parse::<f32>().is_ok_and(|q| q > 0.0));
        if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
            gzip = Some(accepted);
        } else if coding == "*" {
            any = Some(accepted);
        }
    }
    gzip.or(any).unwrap_or(false)
}

/// O corpo em gzip, nível 6 (o padrão do zlib). O cabeçalho sai sem data, então o mesmo corpo
/// dá os mesmos bytes.
fn gzip_bytes(body: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::with_capacity(body.len() / 2), Compression::new(6));
    encoder.write_all(body).ok()?;
    encoder.finish().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_static(value));
        }
        map
    }

    fn negotiated(accept: &'static str) -> Negotiated {
        Negotiated::of(&Method::GET, &headers(&[("accept-encoding", accept)]), true)
    }

    #[test]
    fn accept_encoding_follows_the_weights_and_the_explicit_gzip_wins_over_star() {
        assert_eq!(negotiated("gzip, deflate, br"), Negotiated::On { gzip: true });
        assert_eq!(negotiated("br;q=1.0, GZIP;q=0.5"), Negotiated::On { gzip: true });
        assert_eq!(negotiated("x-gzip"), Negotiated::On { gzip: true });
        assert_eq!(negotiated("*"), Negotiated::On { gzip: true });
        assert_eq!(negotiated("gzip;q=0"), Negotiated::On { gzip: false });
        assert_eq!(negotiated("gzip;q=0, *"), Negotiated::On { gzip: false }, "o gzip explícito vence o `*`");
        assert_eq!(negotiated("*;q=0"), Negotiated::On { gzip: false });
        assert_eq!(negotiated("br, identity"), Negotiated::On { gzip: false });
        assert_eq!(negotiated("gzip;q=abc"), Negotiated::On { gzip: false }, "peso inválido não aceita");
        let none = Negotiated::of(&Method::GET, &HeaderMap::new(), true);
        assert_eq!(none, Negotiated::On { gzip: false });
        let head = Negotiated::of(&Method::HEAD, &headers(&[("accept-encoding", "gzip")]), true);
        assert_eq!(head, Negotiated::Off);
        let off = Negotiated::of(&Method::GET, &headers(&[("accept-encoding", "gzip")]), false);
        assert_eq!(off, Negotiated::Off);
        let long: &'static str = Box::leak(format!("gzip, {}", "a, ".repeat(200)).into_boxed_str());
        assert_eq!(negotiated(long), Negotiated::On { gzip: false }, "cabeçalho longo demais é ignorado");
    }

    #[test]
    fn only_text_types_are_compressible() {
        for ok in ["text/html; charset=utf-8", "application/json", "application/problem+json", "image/svg+xml"] {
            assert!(compressible(Some(&HeaderValue::from_static(ok))), "{ok}");
        }
        assert!(compressible(Some(&HeaderValue::from_static("Text/HTML"))), "sem diferenciar maiúsculas");
        for no in [
            "TEXT/EVENT-STREAM",
            "text/event-stream",
            "image/png",
            "json",
            "",
            "application/octet-stream",
            "application/zip",
        ] {
            assert!(!compressible(Some(&HeaderValue::from_static(no))), "{no}");
        }
        assert!(!compressible(None));
    }

    #[test]
    fn the_same_body_gives_the_same_gzip_bytes() {
        let body = "olá ".repeat(500);
        let first = gzip_bytes(body.as_bytes()).unwrap();
        assert_eq!(first, gzip_bytes(body.as_bytes()).unwrap());
        assert!(first.len() < body.len() / 10, "{} de {}", first.len(), body.len());
    }
}
