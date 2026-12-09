//! `ETag` automático e `304 Not Modified` com `If-None-Match` (ADR 0163).
//!
//! Só em `GET` com resposta `200` e corpo de tamanho conhecido até [`MAX_BODY`]: o corpo já está
//! em memória, e o hash não lê nada além dele. Respostas com `ETag` próprio ou
//! `Cache-Control: no-store` passam intactas.

use axum::body::{Body, HttpBody as _};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use crate::error::AppError;

/// Maior corpo que recebe `ETag`; acima disso, a resposta passa sem ele.
pub(crate) const MAX_BODY: u64 = 1024 * 1024;

/// O que a requisição diz ao `ETag`, lido antes de ela seguir adiante.
///
/// Vive dentro da camada do prazo, sem camada própria: cada camada custa alocações em toda
/// requisição (ADR 0062).
#[derive(Debug)]
pub(crate) enum Conditional {
    /// Não é `GET`, ou o `ETag` está desligado: a resposta passa intacta. No `HEAD` o corpo
    /// chega vazio, e o hash dele não seria o do `GET`.
    Skip,
    /// `GET`, com o `If-None-Match` que veio (se veio).
    Get(Option<HeaderValue>),
}

impl Conditional {
    pub(crate) fn of(req: &Request, enabled: bool) -> Self {
        if !enabled || req.method() != Method::GET {
            return Self::Skip;
        }
        Self::Get(req.headers().get(header::IF_NONE_MATCH).cloned())
    }

    /// Põe o `ETag` na resposta, ou troca por `304` se o cliente já tem o mesmo corpo.
    pub(crate) async fn apply(self, response: Response) -> Response {
        match self {
            Self::Skip => response,
            Self::Get(if_none_match) => tag(response, if_none_match.as_ref()).await,
        }
    }
}

/// Se a resposta recebe `ETag`: `200`, sem `ETag` próprio, sem `no-store` e com corpo de
/// tamanho conhecido até [`MAX_BODY`].
fn taggable(response: &Response) -> bool {
    let headers = response.headers();
    let no_store = headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-store")));
    response.status() == StatusCode::OK
        && !headers.contains_key(header::ETAG)
        && !no_store
        && response.body().size_hint().exact().is_some_and(|len| len <= MAX_BODY)
}

async fn tag(response: Response, if_none_match: Option<&HeaderValue>) -> Response {
    if !taggable(&response) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let limit = usize::try_from(MAX_BODY).unwrap_or(usize::MAX);
    let Ok(bytes) = axum::body::to_bytes(body, limit).await else {
        // O corpo de tamanho exato falhou na leitura: a resposta já não pode ser entregue inteira.
        return AppError::internal("corpo da resposta ilegível ao calcular o ETag").into_response();
    };
    let etag = etag_of(&bytes);
    if if_none_match.is_some_and(|value| matches(value, &etag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        strip_content_headers(&mut parts.headers);
        parts.headers.insert(header::ETAG, etag);
        return Response::from_parts(parts, Body::empty());
    }
    parts.headers.insert(header::ETAG, etag);
    Response::from_parts(parts, Body::from(bytes))
}

/// `ETag` forte: os primeiros 16 bytes do SHA-256 do corpo, em hexadecimal e entre aspas.
fn etag_of(body: &[u8]) -> HeaderValue {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(body);
    let mut quoted = [b'"'; 34];
    let nibbles = digest.iter().take(16).flat_map(|b| [b >> 4, b & 0x0f]);
    for (slot, nibble) in quoted.iter_mut().skip(1).zip(nibbles) {
        *slot = HEX.get(usize::from(nibble)).copied().unwrap_or(b'0');
    }
    HeaderValue::from_bytes(&quoted).unwrap_or_else(|_| HeaderValue::from_static("\"\""))
}

/// Comparação fraca do `If-None-Match` (RFC 9110 §13.1.2): `*` ou uma das etiquetas, com ou sem `W/`.
fn matches(if_none_match: &HeaderValue, etag: &HeaderValue) -> bool {
    let Ok(list) = if_none_match.to_str() else { return false };
    let Ok(ours) = etag.to_str() else { return false };
    list.split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours)
}

/// Um `304` não tem corpo: os cabeçalhos que o descrevem saem.
fn strip_content_headers(headers: &mut HeaderMap) {
    for name in [header::CONTENT_LENGTH, header::CONTENT_TYPE, header::CONTENT_ENCODING] {
        headers.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(s: &str) -> HeaderValue {
        HeaderValue::from_str(s).unwrap()
    }

    #[test]
    fn etag_is_a_strong_quoted_digest_of_the_body() {
        let a = etag_of(b"{\"ok\":true}");
        assert_eq!(a.len(), 34, "32 dígitos hexadecimais entre aspas: {a:?}");
        assert!(a.to_str().unwrap().starts_with('"') && !a.to_str().unwrap().starts_with("W/"));
        assert_eq!(a, etag_of(b"{\"ok\":true}"), "o mesmo corpo, a mesma etiqueta");
        assert_ne!(a, etag_of(b"{\"ok\":false}"));
    }

    #[test]
    fn if_none_match_compares_weakly_against_any_tag_in_the_list() {
        let ours = value("\"abc\"");
        assert!(matches(&value("\"abc\""), &ours));
        assert!(matches(&value("W/\"abc\""), &ours), "comparação fraca");
        assert!(matches(&value("\"x\", \"abc\""), &ours));
        assert!(matches(&value("*"), &ours));
        assert!(!matches(&value("\"abcd\""), &ours));
        assert!(!matches(&value("abc"), &ours), "sem aspas não é a mesma etiqueta");
        assert!(!matches(&value(""), &ours));
    }

    #[test]
    fn only_complete_small_ok_responses_without_no_store_or_own_etag_are_tagged() {
        let ok = || Response::new(Body::from("corpo"));
        assert!(taggable(&ok()));
        let mut created = ok();
        *created.status_mut() = StatusCode::CREATED;
        assert!(!taggable(&created));
        let mut own = ok();
        own.headers_mut().insert(header::ETAG, value("\"dela\""));
        assert!(!taggable(&own));
        let mut private = ok();
        private.headers_mut().insert(header::CACHE_CONTROL, value("private, No-Store"));
        assert!(!taggable(&private));
        let big = Response::new(Body::from(vec![b'x'; usize::try_from(MAX_BODY).unwrap() + 1]));
        assert!(!taggable(&big), "acima do limite não lê o corpo");
    }
}
