//! Identidade da requisição: `Current<User>` exige login, e `MaybeCurrent<User>` o aceita
//! opcional (ADR 0201). A aplicação diz como resolver a identidade implementando
//! [`Authenticated`] no próprio tipo; o `rors generate auth` gera a implementação para `User`.

use std::future::Future;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use rors_core::Ctx;

use crate::error::AppError;

/// Um tipo que identifica quem fez a requisição (o usuário logado, um cliente da API…).
///
/// [`Current`] e [`MaybeCurrent`] chamam [`authenticate`](Self::authenticate) no máximo uma vez
/// por requisição: o resultado fica nas extensions, e uma segunda extração o reaproveita.
///
/// ```ignore
/// impl Authenticated for User {
///     async fn authenticate(ctx: &Ctx, parts: &mut Parts) -> Result<Option<Self>> {
///         let session = Session::from_request_parts(parts, &()).await?;
///         optional_user(ctx, &session).await
///     }
/// }
///
/// #[action(GET "/me", name = "accounts.me")]
/// pub async fn me(Current(user): Current<User>) -> Json<User> {
///     Json(user)
/// }
/// ```
pub trait Authenticated: Clone + Send + Sync + 'static {
    /// A identidade da requisição; `Ok(None)` quando não há login, e `Err` numa falha (do
    /// banco, de uma sessão inválida…), que vira a resposta de erro.
    ///
    /// # Errors
    ///
    /// O erro que a resolução quiser devolver ao cliente.
    fn authenticate(ctx: &Ctx, parts: &mut Parts) -> impl Future<Output = Result<Option<Self>, AppError>> + Send;

    /// A resposta de [`Current`] sem login. O padrão é `401` com "Faça login para continuar.";
    /// sobrescreva para responder no idioma da requisição, com o `Locale` lido de `parts`
    /// (ADR 0340). O `rors generate auth` gera essa sobrescrita num projeto com idiomas.
    fn sign_in_required(ctx: &Ctx, parts: &mut Parts) -> impl Future<Output = AppError> + Send {
        // O padrão não depende da requisição; quem sobrescreve usa os dois.
        let _ = (ctx, parts);
        async { AppError::unauthorized(SIGN_IN_REQUIRED) }
    }
}

/// A mensagem padrão de [`Authenticated::sign_in_required`].
const SIGN_IN_REQUIRED: &str = "Faça login para continuar.";

/// A identidade já resolvida nesta requisição, `None` incluído.
#[derive(Clone)]
struct Resolved<T>(Option<T>);

async fn resolve<T: Authenticated>(ctx: &Ctx, parts: &mut Parts) -> Result<Option<T>, AppError> {
    if let Some(Resolved(found)) = parts.extensions.get::<Resolved<T>>() {
        return Ok(found.clone());
    }
    let found = T::authenticate(ctx, parts).await?;
    parts.extensions.insert(Resolved(found.clone()));
    Ok(found)
}

/// A identidade `T` da requisição; sem ela, `401` antes da action rodar.
///
/// Pôr `Current<User>` na assinatura é o jeito de exigir login: a action não chega a rodar sem
/// ele. Para uma página que funciona com e sem login, use [`MaybeCurrent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current<T>(pub T);

impl<S, T> FromRequestParts<S> for Current<T>
where
    T: Authenticated,
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = Ctx::from_ref(state);
        match resolve::<T>(&ctx, parts).await? {
            Some(found) => Ok(Current(found)),
            None => Err(T::sign_in_required(&ctx, parts).await),
        }
    }
}

/// A identidade `T` da requisição, se houver: `MaybeCurrent(None)` sem login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaybeCurrent<T>(pub Option<T>);

impl<S, T> FromRequestParts<S> for MaybeCurrent<T>
where
    T: Authenticated,
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = Ctx::from_ref(state);
        Ok(MaybeCurrent(resolve::<T>(&ctx, parts).await?))
    }
}
