//! Tokens de API pessoais (gerados por `rors generate api-tokens`, ADR 0073).
//!
//! - `POST /api_tokens` cria um token para a conta logada **pela sessão** e o mostra uma vez só:
//!   o banco guarda só o hash (SHA-256). Um token não cria, lista nem apaga tokens.
//! - Cada token vence (`expires_in_days`, padrão 90, no máximo 365) e deixa de valer quando a
//!   senha da conta muda ou quando é apagado (`DELETE /api_tokens/{id}`).
//! - [`current_api_user`] aceita `Authorization: Bearer <token>` ou, sem ele, a sessão. Use-o
//!   nas actions de API (o `rors generate api` já usa).
//! - Cada token tem um escopo ([`ApiScope`], ADR 0189): `read` (o padrão) só passa nas actions
//!   que pedem `ApiScope::Read`; `write` passa nas duas. A sessão não tem escopo.
//! - Um pedido só com o token, sem cookie, não passa pela proteção contra CSRF: o navegador não
//!   envia o token sozinho.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use rors::auth::OneTimeToken;
use rors::axum::http::header;
use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::actions::current_user;
use super::records::{User, UserId, users};

/// Prefixo dos tokens: ajuda a reconhecê-los num vazamento (varredura de segredos).
pub const TOKEN_PREFIX: &str = "rors_pat_";

/// Validade padrão e máxima de um token, em dias.
const DEFAULT_DAYS: i64 = 90;
const MAX_DAYS: i64 = 365;

/// Tokens por conta.
const MAX_TOKENS_PER_USER: i64 = 25;

/// Intervalo mínimo entre duas gravações de `last_used_at`, em segundos: cada requisição não
/// vira uma escrita no banco.
const LAST_USED_RESOLUTION_SECS: i64 = 300;

/// O que um token pode fazer (ADR 0189). `Write` inclui a leitura.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, DbEnum)]
#[serde(rename_all = "snake_case")]
pub enum ApiScope {
    /// Só as actions de leitura (`GET`).
    Read,
    /// Leitura e escrita.
    Write,
}

/// Token de API: só o hash do segredo, a versão da senha na criação, o escopo e o vencimento.
#[derive(Record, Clone, PartialEq, Serialize)]
#[record(table = "api_tokens", timestamps)]
pub struct ApiToken {
    pub id: ApiTokenId,
    pub user_id: UserId,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    /// A versão da senha quando o token foi criado: trocar a senha invalida o token.
    #[serde(skip)]
    pub password_version: i64,
    pub scope: ApiScope,
    /// Segundos desde 1970-01-01 (UTC).
    pub expires_at: i64,
    /// Segundos desde 1970-01-01 (UTC), com resolução de alguns minutos.
    pub last_used_at: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiToken")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("name", &self.name)
            .field("scope", &self.scope)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Token novo, gravado por [`create_api_token`].
#[derive(Changeset)]
#[changeset(for = ApiToken)]
pub struct NewApiToken {
    pub user_id: UserId,
    #[validate(not_blank, length(max = 100))]
    pub name: String,
    pub token_hash: String,
    pub password_version: i64,
    pub scope: ApiScope,
    pub expires_at: i64,
}

/// Corpo da criação.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenRequest {
    pub name: String,
    pub expires_in_days: Option<i64>,
    /// Padrão `read`: o menor privilégio que serve.
    pub scope: Option<ApiScope>,
}

/// Resposta da criação: o único momento em que o token aparece.
#[derive(Serialize)]
pub struct CreatedApiToken {
    #[serde(flatten)]
    pub api_token: ApiToken,
    pub token: String,
}

impl fmt::Debug for CreatedApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedApiToken").field("api_token", &self.api_token).finish_non_exhaustive()
    }
}

/// O usuário do token de `Authorization: Bearer` ou, sem ele, o da sessão. Um token
/// inexistente, vencido, apagado ou anterior à última troca de senha é `401`, sem tentar a
/// sessão. Um token `read` numa action que pede `ApiScope::Write` é `403`.
///
/// # Errors
///
/// `401` sem token nem sessão válidos; `403` sem o escopo; erros do banco.
pub async fn current_api_user(
    ctx: &Ctx,
    session: &Session,
    token: Option<&BearerToken>,
    needs: ApiScope,
) -> Result<User> {
    let Some(token) = token else {
        return current_user(ctx, session).await;
    };
    let hash = token.as_str().strip_prefix(TOKEN_PREFIX).and_then(OneTimeToken::hash_of).ok_or_else(invalid_token)?;
    let db = ctx.db();
    let now = now_secs();
    let Some(api_token) = ApiToken::query()
        .filter(api_tokens::token_hash.eq(&hash).and(api_tokens::expires_at.gt(now)))
        .first(&db)
        .await?
    else {
        return Err(invalid_token());
    };
    let user = User::query().filter(users::id.eq(api_token.user_id)).first(&db).await?;
    let Some(user) = user.filter(|u| u.password_version == api_token.password_version) else {
        return Err(invalid_token());
    };
    if needs == ApiScope::Write && api_token.scope != ApiScope::Write {
        return Err(AppError::forbidden(
            "O token só tem o escopo `read`; para alterar dados, crie um token com `\"scope\": \"write\"`.",
        ));
    }
    let (id, cutoff) = (api_token.id.get(), now - LAST_USED_RESOLUTION_SECS);
    if api_token.last_used_at.is_none_or(|t| t < cutoff) {
        // O `WHERE` repete a condição: entre requisições simultâneas, só uma grava. O último uso
        // é informativo: uma falha aqui (banco ocupado, réplica só de leitura) não nega o acesso.
        let _informative = rors::sql!(unchecked: "UPDATE api_tokens SET last_used_at = {now} WHERE id = {id} AND (last_used_at IS NULL OR last_used_at < {cutoff})")
            .execute(&db)
            .await;
    }
    Ok(user)
}

/// Cria um token para a conta logada pela sessão e o devolve uma vez só.
#[action(POST "/api_tokens", name = "accounts.api_tokens.create", skip_authz = "tokens da própria conta")]
pub async fn create_api_token(
    ctx: Ctx,
    session: Session,
    body: Body<ApiTokenRequest>,
) -> Result<(StatusCode, [(header::HeaderName, &'static str); 1], Json<CreatedApiToken>)> {
    let user = current_user(&ctx, &session).await?;
    let form = body.parse()?;
    let days = form.expires_in_days.unwrap_or(DEFAULT_DAYS);
    let db = ctx.db();
    drop_stale_tokens(&db, &user).await?;
    // Contagem e inclusão não são atômicas: pedidos simultâneos da mesma sessão podem passar
    // um pouco do limite, que protege contra acúmulo, não contra abuso.
    let existing = ApiToken::query().filter(api_tokens::user_id.eq(user.id)).count(&db).await?;
    Validation::new()
        .check("expires_in_days", (1..=MAX_DAYS).contains(&days), "use de 1 a 365 dias")
        .check("name", existing < MAX_TOKENS_PER_USER, "a conta já tem 25 tokens: apague um antes")
        .finish()?;
    let secret = OneTimeToken::generate()?;
    let api_token = ApiToken::create(
        NewApiToken {
            user_id: user.id,
            name: form.name.trim().to_owned(),
            token_hash: secret.hash().to_owned(),
            password_version: user.password_version,
            scope: form.scope.unwrap_or(ApiScope::Read),
            expires_at: now_secs() + days * 86_400,
        },
        &db,
    )
    .await?;
    let token = format!("{TOKEN_PREFIX}{}", secret.as_str());
    // A resposta traz uma credencial: nenhum cache a guarda.
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    Ok((StatusCode::CREATED, no_store, Json(CreatedApiToken { api_token, token })))
}

/// Apaga os tokens vencidos ou de antes da última troca de senha, que não valem mais: saem
/// antes da contagem do limite por conta.
async fn drop_stale_tokens(db: &rors::record::Db, user: &User) -> Result<()> {
    ApiToken::query()
        .filter(
            api_tokens::user_id
                .eq(user.id)
                .and(api_tokens::expires_at.le(now_secs()).or(api_tokens::password_version.ne(user.password_version))),
        )
        .delete_all(db)
        .await?;
    Ok(())
}

/// Os tokens da conta logada pela sessão, sem os segredos.
#[action(GET "/api_tokens", name = "accounts.api_tokens.index")]
pub async fn list_api_tokens(ctx: Ctx, session: Session) -> Result<Json<Vec<ApiToken>>> {
    let user = current_user(&ctx, &session).await?;
    let tokens = ApiToken::query().filter(api_tokens::user_id.eq(user.id)).all(&ctx.db()).await?;
    Ok(Json(tokens))
}

/// O token usado na requisição, para o cliente conferir nome e vencimento.
#[action(GET "/api_tokens/current", name = "accounts.api_tokens.current")]
pub async fn current_api_token(ctx: Ctx, session: Session, token: BearerToken) -> Result<Json<ApiToken>> {
    current_api_user(&ctx, &session, Some(&token), ApiScope::Read).await?;
    let hash = token.as_str().strip_prefix(TOKEN_PREFIX).and_then(OneTimeToken::hash_of).ok_or_else(invalid_token)?;
    let api_token = ApiToken::query().filter(api_tokens::token_hash.eq(&hash)).first(&ctx.db()).await?;
    api_token.map(Json).ok_or_else(invalid_token)
}

/// Apaga um token da conta logada pela sessão; o de outra conta é `404`.
#[action(DELETE "/api_tokens/{id}", name = "accounts.api_tokens.delete", skip_authz = "só apaga tokens da própria conta")]
pub async fn delete_api_token(ctx: Ctx, session: Session, Path(id): Path<ApiTokenId>) -> Result<StatusCode> {
    let user = current_user(&ctx, &session).await?;
    let removed = ApiToken::query()
        .filter(api_tokens::id.eq(id).and(api_tokens::user_id.eq(user.id)))
        .delete_all(&ctx.db())
        .await?;
    if removed == 0 {
        return Err(AppError::not_found("Token não encontrado."));
    }
    Ok(StatusCode::NO_CONTENT)
}

fn invalid_token() -> AppError {
    AppError::unauthorized("O token de acesso é inválido ou venceu.").with_www_authenticate("Bearer")
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
