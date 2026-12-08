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
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|rejection| AppError::new(rejection.status(), "RORS-WEB-400", rejection.body_text()))?;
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
