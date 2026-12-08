//! Extractors que convertem rejeições em [`AppError`] (problem+json), em vez das respostas
//! em texto puro do Axum.

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::AppError;

/// Corpo JSON de entrada **e** de saída.
///
/// Erros de desserialização viram `400`/`415`/`422` em `application/problem+json`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Json<T>(pub T);

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(value)) => Ok(Json(value)),
            Err(rejection) => {
                let status = rejection.status();
                let code = match status.as_u16() {
                    413 => "RORS-WEB-413",
                    415 => "RORS-WEB-415",
                    422 => "RORS-WEB-422",
                    _ => "RORS-WEB-400",
                };
                Err(AppError::new(status, code, rejection.body_text()))
            }
        }
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

/// Corpo JSON lido, mas só interpretado em [`Body::parse`], depois da autorização.
///
/// Com [`Json`], o corpo é desserializado antes de a action começar: um cliente sem permissão
/// que manda um corpo incompleto recebe `422`, com os nomes dos campos, e não `403`. Com `Body`,
/// a action decide o acesso primeiro e lê o corpo depois:
///
/// ```ignore
/// #[action(PATCH "/posts/{id}", name = "posts.update")]
/// pub async fn update(ctx: Ctx, session: Session, Path(id): Path<PostId>, body: Body<PostForm>) -> Result<Json<Post>> {
///     let user = current_user(&ctx, &session).await?;
///     let mut post = Post::find(id, &ctx.db()).await?;
///     authorize!(policies::update(&user, &post))?;
///     let form = body.parse()?; // 422 só para quem pode alterar
///     post.update(form, &ctx.db()).await?;
///     Ok(Json(post))
/// }
/// ```
///
/// A extração confere o `Content-Type` (`415`) e o limite de tamanho do corpo (`413`), que não
/// revelam nada do formato esperado.
pub struct Body<T> {
    bytes: axum::body::Bytes,
    _type: std::marker::PhantomData<fn() -> T>,
}

impl<T> std::fmt::Debug for Body<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body").field("len", &self.bytes.len()).finish()
    }
}

impl<T: DeserializeOwned> Body<T> {
    /// Desserializa o corpo, com os mesmos erros de [`Json`].
    ///
    /// # Errors
    ///
    /// `400` (`RORS-WEB-400`) para JSON malformado e `422` (`RORS-WEB-422`) para um corpo que não
    /// corresponde a `T`, em `application/problem+json`.
    pub fn parse(self) -> Result<T, AppError> {
        axum::Json::<T>::from_bytes(&self.bytes).map(|axum::Json(value)| value).map_err(|rejection| {
            let status = rejection.status();
            let code = if status.as_u16() == 422 { "RORS-WEB-422" } else { "RORS-WEB-400" };
            AppError::new(status, code, rejection.body_text())
        })
    }
}

impl<T, S> FromRequest<S> for Body<T>
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        if !is_json(req.headers()) {
            return Err(AppError::new(
                axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "RORS-WEB-415",
                "Expected request with `Content-Type: application/json`",
            ));
        }
        let bytes = axum::body::Bytes::from_request(req, state).await.map_err(|rejection| {
            let code = if rejection.status().as_u16() == 413 { "RORS-WEB-413" } else { "RORS-WEB-400" };
            AppError::new(rejection.status(), code, rejection.body_text())
        })?;
        Ok(Self { bytes, _type: std::marker::PhantomData })
    }
}

/// `application/json` ou `application/<algo>+json`, como no `axum::Json`.
fn is_json(headers: &axum::http::HeaderMap) -> bool {
    let Some(value) = headers.get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let essence = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match essence.split_once('/') {
        Some(("application", sub)) => sub == "json" || sub.ends_with("+json"),
        _ => false,
    }
}

/// Parâmetros tipados do path. Um valor que não converte para o tipo (ex.: `abc` para um
/// id numérico) responde `404`, e não `400`/`500`: o recurso simplesmente não existe.
#[derive(Debug, Clone, Copy, Default)]
pub struct Path<T>(pub T);

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(value)) => Ok(Path(value)),
            Err(rejection) => Err(AppError::not_found(format!("Recurso não encontrado ({})", rejection.body_text()))),
        }
    }
}

/// Query string tipada. Erros respondem `400` em problem+json.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<T>(pub T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Query(value)),
            Err(rejection) => Err(AppError::bad_request(rejection.body_text())),
        }
    }
}

/// Maior token aceito em `Authorization: Bearer`, em bytes: um token maior é recusado sem
/// chegar ao banco.
pub const MAX_BEARER_TOKEN_BYTES: usize = 512;

/// O token de `Authorization: Bearer <token>` (RFC 6750), para APIs autenticadas por token
/// (ADR 0073).
///
/// Como `Option<BearerToken>`, é `None` sem o cabeçalho `Authorization` ou com outro esquema
/// (`Basic`), e a action decide se aceita a sessão. Sem o `Option`, a falta do token é `401`.
/// Um `Bearer` vazio, maior que [`MAX_BEARER_TOKEN_BYTES`] ou com caracteres fora da RFC 6750
/// é `401` (`RORS-WEB-401`), com `WWW-Authenticate: Bearer`.
///
/// O token nunca aparece em `Debug` e é apagado da memória ao sair de escopo. Guarde no banco
/// só o hash dele (`rors::auth::OneTimeToken::hash_of`).
#[derive(Clone)]
pub struct BearerToken(zeroize::Zeroizing<String>);

impl BearerToken {
    /// O token recebido. Nunca grave no banco nem no log.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// O token de um valor de `Authorization`: `Ok(None)` para outro esquema, erro para um
    /// `Bearer` malformado.
    fn parse(value: &axum::http::HeaderValue) -> Result<Option<Self>, AppError> {
        let Ok(value) = value.to_str() else { return Err(bearer_error()) };
        let Some((scheme, token)) = value.split_once(' ') else {
            return if value.eq_ignore_ascii_case("bearer") { Err(bearer_error()) } else { Ok(None) };
        };
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Ok(None);
        }
        // b64token da RFC 6750: letras, dígitos e `-._~+/`, com `=` só no fim.
        let body = token.trim_end_matches('=');
        let valid = !body.is_empty()
            && token.len() <= MAX_BEARER_TOKEN_BYTES
            && body.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b));
        if valid { Ok(Some(Self(zeroize::Zeroizing::new(token.to_owned())))) } else { Err(bearer_error()) }
    }
}

impl std::fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BearerToken(****)")
    }
}

fn bearer_error() -> AppError {
    AppError::unauthorized("O token de acesso é inválido.").with_www_authenticate("Bearer")
}

impl<S: Send + Sync> axum::extract::OptionalFromRequestParts<S> for BearerToken {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, Self::Rejection> {
        match parts.headers.get(axum::http::header::AUTHORIZATION) {
            Some(value) => Self::parse(value),
            None => Ok(None),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for BearerToken {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let token = <Self as axum::extract::OptionalFromRequestParts<S>>::from_request_parts(parts, state).await?;
        token.ok_or_else(|| {
            AppError::unauthorized("Envie o token de acesso em `Authorization: Bearer`.")
                .with_www_authenticate("Bearer")
        })
    }
}

/// Identificador da requisição (header `x-request-id` recebido ou gerado como UUIDv7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(pub String);

impl<S: Send + Sync> FromRequestParts<S> for RequestId {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<RequestId>()
            .cloned()
            .ok_or_else(|| AppError::internal("RequestId indisponível: o middleware request_id não está ativo"))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::response::IntoResponse;

    use super::*;

    fn parse(value: &str) -> Result<Option<String>, AppError> {
        BearerToken::parse(&HeaderValue::from_str(value).expect("cabeçalho válido"))
            .map(|t| t.map(|t| t.as_str().to_owned()))
    }

    #[test]
    fn bearer_tokens_follow_rfc_6750() {
        assert_eq!(parse("Bearer abc-1.2_3~4+5/6==").unwrap().as_deref(), Some("abc-1.2_3~4+5/6=="));
        assert_eq!(parse("bearer abc").unwrap().as_deref(), Some("abc"), "o esquema ignora maiúsculas");
        assert_eq!(parse("Basic dXNlcjpzZW5oYQ==").unwrap(), None, "outro esquema fica para a action");
        assert_eq!(parse("Token").unwrap(), None);
        let longest = "a".repeat(MAX_BEARER_TOKEN_BYTES);
        assert_eq!(parse(&format!("Bearer {longest}")).unwrap().as_deref(), Some(longest.as_str()));
        for bad in ["Bearer", "Bearer ", "Bearer  abc", "Bearer a b", "Bearer a=b", "Bearer ===", "Bearer é"] {
            let Ok(value) = HeaderValue::from_str(bad) else { continue };
            let err = BearerToken::parse(&value).expect_err(bad);
            assert_eq!((err.status(), err.code()), (StatusCode::UNAUTHORIZED, "RORS-WEB-401"), "{bad:?}");
        }
        let too_long = format!("Bearer {}", "a".repeat(MAX_BEARER_TOKEN_BYTES + 1));
        assert!(parse(&too_long).is_err(), "acima do limite");
        let opaque = HeaderValue::from_bytes(b"Bearer \xff").expect("bytes opacos");
        assert!(BearerToken::parse(&opaque).is_err(), "fora do ASCII visível");
    }

    #[test]
    fn a_bearer_rejection_asks_for_a_bearer_token_and_never_shows_it() {
        let response = bearer_error().into_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers().get(header::WWW_AUTHENTICATE).map(|v| v.to_str().unwrap()), Some("Bearer"));
        let token = parse("Bearer segredo").unwrap().unwrap();
        assert_eq!(format!("{:?}", BearerToken(zeroize::Zeroizing::new(token))), "BearerToken(****)");
        assert!(AppError::unauthorized("x").into_response().headers().get(header::WWW_AUTHENTICATE).is_none());
    }
}
