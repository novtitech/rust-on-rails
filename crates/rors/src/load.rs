//! `Load<R, P>`: o registro do `{id}` da rota lido já pelo escopo da policy `P` (ADR 0374).

use std::marker::PhantomData;
use std::ops::Deref;

use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{FromRef, FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use rors_core::Ctx;
use rors_record::policy::Policy;
use rors_record::{CtxDbExt as _, DbError, Id, Record};
use rors_web::{AppError, Authenticated, Current};

/// O nome do parâmetro do caminho que `Load` lê.
const ID_PARAM: &str = "id";

/// O registro `R` do `{id}` da rota, lido pelo escopo da policy `P` para a identidade da
/// requisição.
///
/// Junta numa assinatura o que a action faria à mão: exige login (`Current<P::Subject>`, `401`
/// sem ele), lê o `{id}` do caminho e busca com `R::query().scoped::<P>(&quem).find(id, &db)`.
/// Um registro fora do escopo responde `404` (`RORS-DB-012`), igual a um que não existe: quem
/// não pode ver não descobre que o id existe (IDOR, OWASP A01).
///
/// ```ignore
/// #[action(GET "/posts/{id}", name = "posts.show")]
/// pub async fn show(post: Load<Post, PostPolicy>) -> Json<Post> {
///     Json(post.into_inner())
/// }
/// ```
///
/// O escopo decide só o que a identidade pode **ler**. Para alterar ou apagar, a action ainda
/// chama `authorize!(..)?;` com a regra da escrita: ver não implica poder mudar, e o
/// `rors check authz` continua exigindo o `authorize!` nas actions de comando. O registro é
/// lido fora de transação; para escrever só se ele ainda estiver no escopo, use
/// `R::query().scoped::<P>(&quem).filter(..).update_all(..)` ou leia numa `Tx` com trava.
///
/// Não confunda com [`rors::record::Load`](crate::record::Load), o trait dos preloads: só este
/// extrator entra no `prelude`.
///
/// O id inválido (`abc`) responde `404`, como o [`Path`](crate::Path). O `#[action]` recusa na
/// compilação um `Load` numa rota sem o segmento `{id}`; fora dele (uma rota montada à mão),
/// a falta do `{id}` é erro do programa e responde `500` (`RORS-WEB-500`), sem detalhes no corpo
/// em produção.
pub struct Load<R, P> {
    record: R,
    // `fn() -> P`: a policy é só um marcador de tipo; não é guardada.
    _policy: PhantomData<fn() -> P>,
}

impl<R, P> Load<R, P> {
    /// O registro lido.
    pub fn into_inner(self) -> R {
        self.record
    }
}

impl<R, P> Deref for Load<R, P> {
    type Target = R;

    fn deref(&self) -> &R {
        &self.record
    }
}

impl<R: std::fmt::Debug, P> std::fmt::Debug for Load<R, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Load").field(&self.record).finish()
    }
}

impl<S, R, P> FromRequestParts<S> for Load<R, P>
where
    R: Record + Send,
    P: Policy<R>,
    P::Subject: Authenticated,
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        // A identidade antes do id: sem login é `401`, sem revelar se o id existe.
        let Current(subject) = Current::<P::Subject>::from_request_parts(parts, state).await?;
        let id = route_id::<R, S>(parts, state).await?;
        let ctx = Ctx::from_ref(state);
        let db = ctx.db();
        let found: Result<R, DbError> = rors_record::__private::query::<R>().scoped::<P>(&subject).find(id, &db).await;
        Ok(Self { record: found?, _policy: PhantomData })
    }
}

/// O `{id}` da rota como `Id<R>`.
async fn route_id<R, S: Send + Sync>(parts: &mut Parts, state: &S) -> Result<Id<R>, AppError> {
    let params = match RawPathParams::from_request_parts(parts, state).await {
        Ok(params) => params,
        // Um `%FF` no caminho vem do cliente: é um id que não existe, não um erro do programa.
        Err(RawPathParamsRejection::InvalidUtf8InPathParam(_)) => return Err(invalid_id()),
        Err(_) => return Err(missing_id_param()),
    };
    let Some((_, value)) = params.iter().find(|(name, _)| *name == ID_PARAM) else {
        return Err(missing_id_param());
    };
    value.parse().map_err(|_| invalid_id())
}

/// O id que não é número: `404`, como o [`Path`](crate::Path).
fn invalid_id() -> AppError {
    AppError::not_found("Recurso não encontrado (id inválido).")
}

/// A rota sem `{id}`: erro do programa, sem detalhes no corpo em produção.
fn missing_id_param() -> AppError {
    AppError::internal("`Load` precisa de uma rota com o parâmetro `{id}`.")
}
