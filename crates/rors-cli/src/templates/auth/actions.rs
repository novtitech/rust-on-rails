//! Cadastro, login, logout e troca de senha (gerados por `rors generate auth`). As actions
//! declaram `skip_authz` para o `rors check authz` (ADR 0025): cada uma age só sobre a própria
//! conta ou sessão.
//!
//! - As senhas usam Argon2id (`ctx.passwords()`), e o banco guarda só o hash.
//! - O login responde igual, e no mesmo tempo, para e-mail inexistente e senha errada.
//! - Trocar a senha encerra todas as sessões da conta e abre uma nova.
//! - `config/default.toml` limita as tentativas em `/session` e `/registration`.

use rors::auth::{Password, PasswordHash, Verification};
use rors::axum::extract::FromRequestParts as _;
use rors::axum::http::request::Parts;
use rors::prelude::*;
use serde::Deserialize;

use super::records::{NewPassword, NewUser, User, UserId, users};

/// Menor senha aceita, em caracteres (OWASP ASVS 5.0 recomenda 15 sem segundo fator).
pub(super) const MIN_PASSWORD_CHARS: usize = 15;

/// Chave da sessão com a versão da senha no momento do login.
const PASSWORD_VERSION: &str = "password_version";

/// Corpo do cadastro e do login. A senha nunca aparece em `Debug` nem em logs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub email: String,
    pub password: Password,
}

/// Corpo da troca de senha.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    pub current_password: Password,
    pub password: Password,
}

/// O usuário da sessão, ou `401` sem login, se a conta não existe mais ou se a senha mudou
/// depois do login.
///
/// # Errors
///
/// `401` sem sessão válida; erros do banco.
pub async fn current_user(ctx: &Ctx, session: &Session) -> Result<User> {
    let id: Option<UserId> = session.subject().and_then(|s| s.parse().ok());
    let Some(id) = id else {
        return Err(sign_in_required());
    };
    let user = User::query().filter(users::id.eq(id)).first(&ctx.db()).await?;
    match user {
        // Um login que terminou durante uma troca de senha escapa do `revoke_subject`, mas
        // guardou a versão anterior: não vale.
        Some(user) if session.get::<i64>(PASSWORD_VERSION) == Some(user.password_version) => Ok(user),
        _ => {
            session.logout();
            Err(sign_in_required())
        }
    }
}

/// O usuário da sessão para `Current<User>` (login obrigatório, `401` sem ele) e
/// `MaybeCurrent<User>` (opcional), resolvido uma vez por requisição (ADR 0201).
impl Authenticated for User {
    async fn authenticate(ctx: &Ctx, parts: &mut Parts) -> Result<Option<Self>> {
        let session = Session::from_request_parts(parts, &()).await?;
        match current_user(ctx, &session).await {
            Ok(user) => Ok(Some(user)),
            Err(e) if e.status() == StatusCode::UNAUTHORIZED => Ok(None),
            Err(e) => Err(e),
        }
    }
__SIGN_IN_REQUIRED__}

/// Faz login de `user`, guardando a versão da senha conferida.
fn sign_in_as(session: &Session, user: &User) -> Result<()> {
    // `login` troca o token da sessão (contra fixação de sessão).
    session.login(user.id.to_string())?;
    session.insert(PASSWORD_VERSION, user.password_version)
}

/// Cria a conta e já faz login.
#[action(POST "/registration", name = "accounts.sign_up", skip_authz = "cadastro")]
pub async fn sign_up(
    ctx: Ctx,
    session: Session,
__LOCALE_PARAM__    Json(form): Json<Credentials>,
) -> Result<(StatusCode, Json<User>)> {
    let email = normalize_email(&form.email);
    Validation::new()
        .check("email", is_email(&email), __INVALID_EMAIL__)
        .check(
            "password",
            form.password.expose().chars().count() >= MIN_PASSWORD_CHARS,
            __SHORT_PASSWORD__,
        )
        .finish()?;
    let hash = ctx.passwords().hash_async(form.password).await?;
    let user = User::create(
        NewUser {
            email,
            password_hash: hash.as_str().to_owned(),
        },
        &ctx.db(),
    )
    .await?;
    sign_in_as(&session, &user)?;
    Ok((StatusCode::CREATED, Json(user)))
}

/// Login com e-mail e senha.
#[action(POST "/session", name = "accounts.sign_in", skip_authz = "login")]
pub async fn sign_in(
    ctx: Ctx,
    session: Session,
__LOCALE_PARAM__    Json(form): Json<Credentials>,
) -> Result<StatusCode> {
    let db = ctx.db();
    let passwords = ctx.passwords();
    let email = normalize_email(&form.email);
    let Some(user) = User::query()
        .filter(users::email.eq(&email))
        .first(&db)
        .await?
    else {
        // O mesmo custo de uma conta existente: o tempo não revela quais e-mails têm conta.
        let _ignored = passwords.verify_unknown_user_async(form.password).await;
        return Err(invalid_credentials(__INVALID_CREDENTIALS__));
    };
    let Ok(hash) = PasswordHash::parse(user.password_hash.clone()) else {
        return Err(invalid_credentials(__INVALID_CREDENTIALS__));
    };
    match passwords.verify_async(form.password.clone(), hash).await {
        Verification::Invalid => return Err(invalid_credentials(__INVALID_CREDENTIALS__)),
        Verification::ValidNeedsRehash => {
            // Parâmetros do Argon2id mudaram: grava o hash novo enquanto a senha está em mãos,
            // só se a senha não foi trocada no meio do caminho (a troca vence).
            let new = passwords.hash_async(form.password).await?.as_str().to_owned();
            let (id, old) = (user.id.get(), user.password_hash.clone());
            rors::sql!(unchecked: "UPDATE users SET password_hash = {new} WHERE id = {id} AND password_hash = {old}")
                .execute(&db)
                .await?;
        }
        Verification::Valid => {}
    }
    sign_in_as(&session, &user)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Logout: apaga a sessão.
#[action(DELETE "/session", name = "accounts.sign_out", skip_authz = "própria sessão")]
pub async fn sign_out(session: Session) -> StatusCode {
    session.logout();
    StatusCode::NO_CONTENT
}

/// Quem está logado.
#[action(GET "/me", name = "accounts.me")]
pub async fn me(Current(user): Current<User>) -> Json<User> {
    Json(user)
}

/// Troca a senha: confere a atual, encerra todas as sessões da conta e abre uma nova.
#[action(PUT "/password", name = "accounts.change_password", skip_authz = "própria conta")]
pub async fn change_password(
    ctx: Ctx,
    session: Session,
__LOCALE_PARAM__    Json(form): Json<PasswordChange>,
) -> Result<StatusCode> {
    let mut user = current_user(&ctx, &session).await?;
    let passwords = ctx.passwords();
    let current = PasswordHash::parse(user.password_hash.clone()).ok();
    let valid = match current {
        Some(hash) => passwords
            .verify_async(form.current_password, hash)
            .await
            .is_valid(),
        None => false,
    };
    Validation::new()
        .check("current_password", valid, __WRONG_PASSWORD__)
        .check(
            "password",
            form.password.expose().chars().count() >= MIN_PASSWORD_CHARS,
            __SHORT_PASSWORD__,
        )
        .finish()?;
    let hash = passwords.hash_async(form.password).await?;
    let change = NewPassword {
        password_hash: hash.as_str().to_owned(),
        password_version: user.password_version.saturating_add(1),
    };
    user.update(change, &ctx.db()).await?;
    // Encerra as sessões da conta; um login concorrente que escape daqui guardou a versão
    // anterior e é recusado por `current_user`.
    session.revoke_subject(&user.id.to_string()).await?;
    sign_in_as(&session, &user)?;
    Ok(StatusCode::NO_CONTENT)
}

fn sign_in_required() -> AppError {
    AppError::unauthorized("Faça login para continuar.")
}

fn invalid_credentials(message: &str) -> AppError {
    AppError::unauthorized(message)
}

/// E-mails são comparados sem espaços nas pontas e em minúsculas.
pub(super) fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Conferência simples: o e-mail só é confirmado de verdade com uma mensagem enviada a ele.
pub(super) fn is_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    email.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
}
