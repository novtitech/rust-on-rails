//! Corpo da requisição com `Content-Encoding: gzip` (`web.request_decompression`, ADR 0408).
//!
//! O corpo comprimido e o descomprimido respeitam o limite de corpo da rota: um gzip pequeno
//! que se expande além dele (*decompression bomb*) para de ser lido no limite e vira `413`.

use std::io::Read as _;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error::AppError;
use crate::middleware::{PerRoute, RouteBodyLimits};

/// O limite de corpo de uma rota sem `body_limit`, o mesmo do `DefaultBodyLimit` do axum.
pub(crate) const DEFAULT_BODY_LIMIT: usize = 2 * 1024 * 1024;

/// O que o `Content-Encoding` da requisição pede.
#[derive(Debug, PartialEq, Eq)]
enum Encoding {
    /// Sem cabeçalho, ou só `identity`: o corpo passa como veio.
    Identity,
    Gzip,
    /// Outra codificação, ou mais de uma.
    Unsupported,
}

fn encoding(headers: &HeaderMap) -> Encoding {
    let mut found = Encoding::Identity;
    for value in headers.get_all(header::CONTENT_ENCODING) {
        let Ok(value) = value.to_str() else { return Encoding::Unsupported };
        for token in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            if token.eq_ignore_ascii_case("identity") {
                continue;
            }
            let gzip = token.eq_ignore_ascii_case("gzip") || token.eq_ignore_ascii_case("x-gzip");
            // Gzip duas vezes também é recusado: cada camada multiplicaria o trabalho.
            if !gzip || found == Encoding::Gzip {
                return Encoding::Unsupported;
            }
            found = Encoding::Gzip;
        }
    }
    found
}

/// Onde a descompressão vale: `web.request_decompression` e o `decompress` de cada action
/// (ADR 0409), com o limite de corpo de cada rota.
#[derive(Debug)]
pub(crate) struct Decompression {
    /// `web.request_decompression`.
    default: bool,
    /// `#[action(.., decompress = ..)]`, que vence o padrão.
    actions: PerRoute<bool>,
    /// `#[action(.., body_limit = ..)]`; sem ele, [`DEFAULT_BODY_LIMIT`].
    limits: RouteBodyLimits,
}

impl Decompression {
    /// `None` quando nenhuma rota descomprime: a pilha nem olha o `Content-Encoding`.
    pub(crate) fn new(default: bool, actions: PerRoute<bool>, limits: RouteBodyLimits) -> Option<Self> {
        (default || actions.any(|on| on)).then_some(Self { default, actions, limits })
    }

    /// O limite de corpo para descomprimir `req`, ou `None` se ela passa como veio: sem
    /// `Content-Encoding` (o caminho comum não paga nada além disso) ou numa rota que não
    /// descomprime.
    pub(crate) fn limit(&self, req: &Request) -> Option<usize> {
        if !req.headers().contains_key(header::CONTENT_ENCODING) {
            return None;
        }
        let on = self.actions.of(req).unwrap_or(self.default);
        on.then(|| self.limits.of(req).unwrap_or(DEFAULT_BODY_LIMIT))
    }
}

/// Descomprime o corpo em gzip até `limit` bytes, tira o `Content-Encoding` e acerta o
/// `Content-Length`. Um erro já é a resposta: `415`, `413` ou `400`.
pub(crate) async fn decompress(req: Request, limit: usize) -> Result<Request, Response> {
    match encoding(req.headers()) {
        Encoding::Identity => return Ok(req),
        Encoding::Gzip => {}
        Encoding::Unsupported => {
            return Err(AppError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "RORS-WEB-415",
                "`Content-Encoding` não aceito: envie o corpo sem compressão ou em `gzip`.",
            )
            .into_response());
        }
    }
    let (mut parts, body) = req.into_parts();
    let Ok(compressed) = axum::body::to_bytes(body, limit).await else {
        return Err(too_large(limit));
    };
    // Descomprimir é trabalho de CPU: fora das threads do runtime.
    let plain = tokio::task::spawn_blocking(move || gunzip(&compressed, limit))
        .await
        .map_err(|_| AppError::internal("a descompressão do corpo foi interrompida").into_response())?;
    let plain = match plain {
        Ok(Some(plain)) => plain,
        Ok(None) => return Err(too_large(limit)),
        Err(()) => {
            return Err(AppError::new(StatusCode::BAD_REQUEST, "RORS-WEB-400", "O corpo em `gzip` está corrompido.")
                .into_response());
        }
    };
    parts.headers.remove(header::CONTENT_ENCODING);
    // O corpo agora é um bloco de tamanho conhecido: o `Content-Length` o descreve.
    parts.headers.remove(header::TRANSFER_ENCODING);
    parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(plain.len()));
    Ok(Request::from_parts(parts, Body::from(plain)))
}

/// `Ok(None)` se o corpo descomprimido passa de `limit`: a leitura para em `limit + 1` bytes.
fn gunzip(compressed: &[u8], limit: usize) -> Result<Option<Vec<u8>>, ()> {
    let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut plain = Vec::new();
    flate2::read::MultiGzDecoder::new(compressed).take(cap).read_to_end(&mut plain).map_err(|_| ())?;
    Ok((plain.len() <= limit).then_some(plain))
}

fn too_large(limit: usize) -> Response {
    AppError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "RORS-WEB-413",
        format!("Corpo maior que o limite da action ({limit} bytes), mesmo descomprimido."),
    )
    .into_response()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn headers(values: &[&'static str]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for value in values {
            map.append(header::CONTENT_ENCODING, HeaderValue::from_static(value));
        }
        map
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn only_a_single_gzip_is_accepted() {
        assert_eq!(encoding(&headers(&[])), Encoding::Identity);
        assert_eq!(encoding(&headers(&["identity"])), Encoding::Identity);
        assert_eq!(encoding(&headers(&["gzip"])), Encoding::Gzip);
        assert_eq!(encoding(&headers(&["GZIP"])), Encoding::Gzip);
        assert_eq!(encoding(&headers(&["x-gzip"])), Encoding::Gzip);
        assert_eq!(encoding(&headers(&["identity, gzip"])), Encoding::Gzip);
        for bad in [&["br"][..], &["deflate"], &["gzip, gzip"], &["gzip", "gzip"], &["gzip, br"]] {
            assert_eq!(encoding(&headers(bad)), Encoding::Unsupported, "{bad:?}");
        }
    }

    #[test]
    fn the_plain_body_stops_at_the_limit() {
        let data = vec![b'a'; 10_000];
        let packed = gzip(&data);
        assert!(packed.len() < 100, "o gzip de um corpo repetido é pequeno");
        assert_eq!(gunzip(&packed, 10_000), Ok(Some(data)));
        assert_eq!(gunzip(&packed, 9_999), Ok(None), "um byte além do limite");
        assert_eq!(gunzip(b"isto nao e gzip", 10_000), Err(()));
        let mut two = gzip(b"ola, ");
        two.extend(gzip(b"mundo"));
        assert_eq!(gunzip(&two, 100), Ok(Some(b"ola, mundo".to_vec())), "vários membros, como no RFC 1952");
    }
}
