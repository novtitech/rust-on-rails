//! Redefinição de senha por e-mail (gerada por `rors generate auth`).
//!
//! - `POST /password/reset` responde `202` para qualquer e-mail válido e só enfileira o job
//!   `accounts.SendPasswordReset`: nem a resposta nem o tempo revelam quais e-mails têm conta.
//! - O job gera um token de uso único (256 bits), guarda só o hash e envia o link
//!   `{app.url}/password/reset/edit#token=…`. O token vai no fragmento (`#`), que o navegador
//!   não manda ao servidor: ele não aparece em logs de acesso nem no `Referer`.
//! - `PUT /password/reset` troca a senha com o token, que vale uma vez só e por 30 minutos,
//!   e encerra todas as sessões da conta.
//! - Um pedido novo não invalida os links já enviados, e cada conta tem no máximo
//!   `MAX_ACTIVE_RESETS` links válidos: pedidos repetidos não enchem a caixa da pessoa nem
//!   derrubam o link que ela está usando.
//! - [`require_app_url`] (em `src/lib.rs`) impede o boot sem `app.url`.
//! - O texto do e-mail fica em `templates/password_reset.txt` e `.html`.
//! - `config/default.toml` limita as tentativas nas duas rotas.

use std::time::{SystemTime, UNIX_EPOCH};

use rors::auth::{OneTimeToken, Password};
use rors::FieldErrors;
use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::actions::{MIN_PASSWORD_CHARS, is_email, normalize_email};
use super::records::{NewPassword, NewPasswordReset, PasswordReset, User, password_resets, users};

/// Validade do link de redefinição, em segundos.
const RESET_TTL_SECS: i64 = 30 * 60;

/// Links válidos ao mesmo tempo por conta; além disso, o pedido não envia nada.
const MAX_ACTIVE_RESETS: i64 = 3;

/// Gancho de boot (`.on_boot(..)` em `src/lib.rs`): sem `app.url`, os links de redefinição não
/// têm para onde apontar, e a aplicação não sobe.
///
/// # Errors
///
/// `RORS-CFG-002` quando `app.url` está vazia.
pub fn require_app_url(config: &rors::Config, _: &mut rors::Services) -> Result<(), rors::ConfigError> {
    config.framework().app.public_url().map(|_| ())
}

/// Corpo do pedido de redefinição.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResetRequest {
    pub email: String,
}

/// Corpo da redefinição: o token do link e a senha nova.
#[derive(Deserialize, RedactedDebug)]
#[serde(deny_unknown_fields)]
pub struct ResetForm {
    pub token: String,
    pub password: Password,
}


/// Pede o link de redefinição. Responde `202` mesmo sem conta para o e-mail.
#[action(POST "/password/reset", name = "accounts.request_password_reset", skip_authz = "redefinição de senha")]
pub async fn request_password_reset(
    ctx: Ctx,
__LOCALE_PARAM__    Json(form): Json<ResetRequest>,
) -> Result<StatusCode> {
    let email = normalize_email(&form.email);
    Validation::new()
        .check("email", is_email(&email), __INVALID_EMAIL__)
        .finish()?;
    SendPasswordReset { email }.enqueue(&ctx.db()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// O pedido de redefinição com este hash de token, ainda dentro do prazo. Conferido antes do
/// Argon2id, que é caro, e fora da transação, que não fica aberta durante o cálculo.
async fn valid_reset(ctx: &Ctx, token_hash: &str, invalid: &str) -> Result<PasswordReset> {
    PasswordReset::query()
        .filter(password_resets::token_hash.eq(token_hash).and(password_resets::expires_at.gt(now_secs())))
        .first(&ctx.db())
        .await?
        .ok_or_else(|| invalid_token(invalid))
}

/// Troca a senha com o token do link e encerra todas as sessões da conta.
#[action(PUT "/password/reset", name = "accounts.reset_password", skip_authz = "redefinição de senha por token")]
pub async fn reset_password(
    ctx: Ctx,
    session: Session,
__LOCALE_PARAM__    Json(form): Json<ResetForm>,
) -> Result<StatusCode> {
    let token_hash = OneTimeToken::hash_of(form.token.trim());
    Validation::new()
        .check(
            "password",
            form.password.expose().chars().count() >= MIN_PASSWORD_CHARS,
            __SHORT_PASSWORD__,
        )
        .finish()?;
    let Some(token_hash) = token_hash else {
        return Err(invalid_token(__INVALID_TOKEN__));
    };
    let reset = valid_reset(&ctx, &token_hash, __INVALID_TOKEN__).await?;
    let hash = ctx.passwords().hash_async(form.password).await?;

    let mut tx = ctx.db().begin().await?;
    // Apagar consome o token: entre duas requisições com o mesmo token, só uma apaga a linha.
    let consumed = PasswordReset::query()
        .filter(password_resets::id.eq(reset.id).and(password_resets::expires_at.gt(now_secs())))
        .delete_all(&mut tx)
        .await?;
    let user = User::query()
        .filter(users::id.eq(reset.user_id))
        .first(&mut tx)
        .await?;
    let (1, Some(mut user)) = (consumed, user) else {
        return Err(invalid_token(__INVALID_TOKEN__));
    };
    let change = NewPassword {
        password_hash: hash.as_str().to_owned(),
        password_version: user.password_version.saturating_add(1),
    };
    user.update(change, &mut tx).await?;
    // Os outros links pedidos para a conta deixam de valer.
    PasswordReset::query()
        .filter(password_resets::user_id.eq(user.id))
        .delete_all(&mut tx)
        .await?;
    tx.commit().await?;
    // Sessões abertas antes da troca guardaram a versão anterior e já são recusadas por
    // `current_user`; aqui elas também são apagadas.
    session.revoke_subject(&user.id.to_string()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Gera o token e envia o link por e-mail; sem conta para o e-mail, não faz nada.
///
/// O e-mail sai daqui com `ctx.mailer().deliver` (e não com `deliver_later`) para que o token
/// não fique gravado no payload de outro job. Se o envio falhar, o job tenta de novo com um
/// token novo, e o anterior, que ninguém recebeu, é apagado.
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[job(name = "accounts.SendPasswordReset", queue = "mailers", max_attempts = 5)]
pub struct SendPasswordReset {
    pub email: String,
}

impl Perform for SendPasswordReset {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let base = ctx.config().framework().app.public_url()?.to_owned();
        let db = ctx.db();
        let Some(user) = User::query()
            .filter(users::email.eq(&self.email))
            .first(&db)
            .await?
        else {
            return Ok(());
        };
        let now = now_secs();
        // Os vencidos, desta e de outras contas, saem antes da contagem.
        PasswordReset::query()
            .filter(password_resets::expires_at.lt(now))
            .delete_all(&db)
            .await?;
        let active = PasswordReset::query()
            .filter(password_resets::user_id.eq(user.id))
            .count(&db)
            .await?;
        if active >= MAX_ACTIVE_RESETS {
            // Pedidos repetidos (de outra pessoa, talvez): os links já enviados continuam valendo.
            return Ok(());
        }
        let token = OneTimeToken::generate()?;
        // A mensagem é montada antes de guardar o token: se o template falhar, nada fica salvo.
        let link = format!("{base}/password/reset/edit#token={}", token.as_str());
        let mail = Mail::new(user.email, "Redefinição de senha")
            .with_template(&PasswordResetMail { link: &link, minutes: RESET_TTL_SECS / 60 })?;
        let reset = PasswordReset::create(
            NewPasswordReset {
                user_id: user.id,
                token_hash: token.hash().to_owned(),
                expires_at: now.saturating_add(RESET_TTL_SECS),
            },
            &db,
        )
        .await?;
        if let Err(err) = ctx.mailer().deliver(&mail).await {
            // Ninguém recebeu este token: ele não conta no limite da próxima tentativa.
            reset.delete(&db).await?;
            return Err(err.into());
        }
        Ok(())
    }
}

/// O e-mail com o link, em `templates/password_reset.txt` e `.html` (Askama, conferidos na
/// compilação; o HTML escapa os valores). Sem `Debug`: o link leva o token.
#[derive(MailTemplate)]
#[mail(text = "templates/password_reset.txt", html = "templates/password_reset.html")]
struct PasswordResetMail<'a> {
    link: &'a str,
    minutes: i64,
}

/// Mesma resposta para token inexistente, vencido ou já usado.
fn invalid_token(message: &str) -> AppError {
    let mut fields = FieldErrors::new();
    fields.insert(
        "token".to_owned(),
        vec![message.to_owned()],
    );
    AppError::validation(fields)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
