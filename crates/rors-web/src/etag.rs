//! `ETag` automático e `304 Not Modified` com `If-None-Match` (ADR 0163); `If-Match` com `412`
//! e `428` para a concorrência otimista (ADR 0166).
//!
//! Só em `GET` com resposta `200` e corpo de tamanho conhecido até [`MAX_BODY`]: o corpo já está
//! em memória, e o hash não lê nada além dele. Respostas com `ETag` próprio ou
//! `Cache-Control: no-store` passam intactas.

use axum::body::{Body, HttpBody as _};
use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, IntoResponseParts, Response, ResponseParts};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::AppError;

/// Etiqueta forte de uma representação: a mesma que o `ETag` automático põe na resposta `200`
/// de `GET` com o mesmo corpo (ADR 0163, ADR 0166).
///
/// ```ignore
/// let current = ETag::of_json(&category)?;
/// if_match.check(&current)?;                 // 412 se o cliente editou outra versão
/// category.update(form, &db).await?;
/// Ok((ETag::of_json(&category)?, Json(category)))
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ETag(HeaderValue);

impl ETag {
    /// A etiqueta de um corpo: o SHA-256 truncado em 16 bytes, em hexadecimal e entre aspas.
    pub fn of_bytes(body: &[u8]) -> Self {
        Self(etag_of(body))
    }

    /// A etiqueta do JSON de `value`, como o `Json(value)` da action o serializa.
    ///
    /// # Errors
    ///
    /// `500` se `value` não virar JSON (um mapa com chaves que não são texto, por exemplo).
    pub fn of_json<T: Serialize + ?Sized>(value: &T) -> Result<Self, AppError> {
        serde_json::to_vec(value)
            .map(|body| Self::of_bytes(&body))
            .map_err(|e| AppError::internal(format!("representação sem JSON para o ETag: {e}")))
    }

    /// O valor do cabeçalho, com as aspas (`"9f86d081884c7d65…"`).
    pub fn as_str(&self) -> &str {
        self.0.to_str().unwrap_or_default()
    }
}

impl std::fmt::Display for ETag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `(ETag::of_json(&x)?, Json(x))`: a resposta leva o `ETag` da nova versão.
impl IntoResponseParts for ETag {
    type Error = std::convert::Infallible;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        res.headers_mut().insert(header::ETAG, self.0);
        Ok(res)
    }
}

/// O `If-Match` da requisição, para a concorrência otimista (RFC 9110 §13.1.1, ADR 0166).
///
/// O cliente manda o `ETag` da versão que leu; a action confere contra a versão atual antes
/// de alterar. Nenhuma alteração de outra pessoa é sobrescrita sem aviso.
#[derive(Debug, Clone, Default)]
pub struct IfMatch(Option<String>);

/// Maior `If-Match` aceito; uma lista maior é `400`.
const MAX_IF_MATCH: usize = 4096;

impl IfMatch {
    /// Se a requisição trouxe `If-Match`.
    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }

    /// Sem `If-Match`, passa; com ele, `current` precisa estar na lista (ou a lista ser `*`).
    ///
    /// # Errors
    ///
    /// `412` com `RORS-WEB-412` se a versão do cliente não é a atual.
    pub fn check(&self, current: &ETag) -> Result<(), AppError> {
        match &self.0 {
            None => Ok(()),
            Some(list) if strong_match(list, current.as_str()) => Ok(()),
            Some(_) => Err(stale()),
        }
    }

    /// Como [`IfMatch::check`], mas exige o cabeçalho: sem ele, a alteração é recusada.
    ///
    /// # Errors
    ///
    /// `428` com `RORS-WEB-428` sem `If-Match`; `412` com `RORS-WEB-412` se a versão não é a atual.
    pub fn require(&self, current: &ETag) -> Result<(), AppError> {
        if self.0.is_none() {
            return Err(AppError::new(
                StatusCode::PRECONDITION_REQUIRED,
                "RORS-WEB-428",
                "Envie em `If-Match` o `ETag` da versão que você leu (o `GET` do recurso devolve o `ETag`).",
            ));
        }
        self.check(current)
    }
}

fn stale() -> AppError {
    AppError::new(
        StatusCode::PRECONDITION_FAILED,
        "RORS-WEB-412",
        "O recurso mudou desde que você o leu: busque a versão atual (o `ETag` novo) e refaça a alteração sobre ela.",
    )
}

/// Comparação forte (RFC 9110 §8.8.3.2): `*`, ou uma etiqueta forte igual; `W/…` nunca casa.
fn strong_match(list: &str, current: &str) -> bool {
    list.split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || (!candidate.starts_with("W/") && candidate == current))
}

impl<S: Send + Sync> FromRequestParts<S> for IfMatch {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(value) = parts.headers.get(header::IF_MATCH) else { return Ok(Self(None)) };
        match value.to_str() {
            Ok(text) if text.len() <= MAX_IF_MATCH && !text.trim().is_empty() => Ok(Self(Some(text.to_owned()))),
            _ => Err(AppError::bad_request(format!(
                "`If-Match` precisa ser `*` ou uma lista de `ETag`s em texto, até {MAX_IF_MATCH} bytes."
            ))),
        }
    }
}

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
    fn if_match_uses_the_strong_comparison_and_require_demands_the_header() {
        let current = ETag::of_bytes(b"v2");
        let header = |s: &str| IfMatch(Some(s.to_owned()));
        assert!(IfMatch(None).check(&current).is_ok(), "sem If-Match, passa");
        assert!(header(current.as_str()).check(&current).is_ok());
        assert!(header(&format!("\"x\", {current}")).check(&current).is_ok(), "lista");
        assert!(header("*").check(&current).is_ok());
        let weak = header(&format!("W/{current}")).check(&current).unwrap_err();
        assert_eq!((weak.status(), weak.code()), (StatusCode::PRECONDITION_FAILED, "RORS-WEB-412"), "W/ nunca casa");
        let stale = header(ETag::of_bytes(b"v1").as_str()).check(&current).unwrap_err();
        assert_eq!(stale.code(), "RORS-WEB-412");
        let missing = IfMatch(None).require(&current).unwrap_err();
        assert_eq!((missing.status(), missing.code()), (StatusCode::PRECONDITION_REQUIRED, "RORS-WEB-428"));
        assert!(header(current.as_str()).require(&current).is_ok());
    }

    #[test]
    fn of_json_matches_the_etag_of_the_serialized_body() {
        let value = serde_json::json!({ "id": 1, "name": "Calçados" });
        let body = serde_json::to_vec(&value).unwrap();
        assert_eq!(ETag::of_json(&value).unwrap(), ETag::of_bytes(&body));
        assert_eq!(ETag::of_bytes(&body).0, etag_of(&body), "a mesma do ETag automático");
        let bad: std::collections::HashMap<(u8, u8), u8> = [((1, 2), 3)].into();
        assert_eq!(ETag::of_json(&bad).unwrap_err().status(), StatusCode::INTERNAL_SERVER_ERROR);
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
