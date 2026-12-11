//! Confirmação de e-mail (gerada por `rors generate email-confirmation`, ADR 0209).
//!
//! - `POST /email/confirmation`, com login, responde `202` e enfileira o job
//!   `accounts.SendEmailConfirmation`, que envia o link `{app.url}/email/confirmation/edit#token=…`.
//!   O token (256 bits) vai no fragmento, que o navegador não manda ao servidor, e o banco
//!   guarda só o hash. Para enviar no cadastro, enfileire o job em `sign_up`:
//!   `SendEmailConfirmation { user_id: user.id }.enqueue(&ctx.db()).await?`.
//! - `PUT /email/confirmation` (`{"token"}`) confirma o endereço, sem precisar de login: o token
//!   vale uma vez só, por 24 horas, e só para o e-mail que a conta tinha no pedido.
//! - A confirmação é do endereço: se o e-mail da conta mudar, ele volta a não estar confirmado.
//! - `GET /email/confirmation` diz se o e-mail da conta logada está confirmado.
//! - [`confirmed_user`] é o [`current_user`] que também exige o e-mail confirmado (`403`):
//!   use-o nas actions que só uma conta confirmada pode usar.
//! - Cada conta tem no máximo `MAX_ACTIVE_LINKS` links válidos ao mesmo tempo, e
//!   `config/default.toml` limita os pedidos por IP.

use std::time::{SystemTime, UNIX_EPOCH};

use rors::FieldErrors;
use rors::auth::OneTimeToken;
use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::actions::current_user;
use super::records::{User, UserId, users};

/// Validade do link de confirmação, em segundos.
const LINK_TTL_SECS: i64 = 24 * 60 * 60;

/// Links válidos ao mesmo tempo por conta; além disso, o pedido não envia nada.
const MAX_ACTIVE_LINKS: i64 = 3;

/// Link de confirmação pendente: só o hash do token, o endereço que ele confirma e o prazo.
#[derive(Record, Clone, PartialEq, RedactedDebug)]
#[record(table = "email_confirmations", timestamps)]
pub struct EmailConfirmation {
    pub id: EmailConfirmationId,
    pub user_id: UserId,
    pub email: String,
    pub token_hash: String,
    /// Segundos desde 1970-01-01 (UTC).
    pub expires_at: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Link novo, gravado pelo job `accounts.SendEmailConfirmation`.
#[derive(Changeset)]
#[changeset(for = EmailConfirmation)]
pub struct NewEmailConfirmation {
    pub user_id: UserId,
    pub email: String,
    pub token_hash: String,
    pub expires_at: i64,
}

/// O endereço confirmado de uma conta (uma linha por conta).
#[derive(Record, Clone, PartialEq, Debug)]
#[record(table = "confirmed_emails", timestamps)]
pub struct ConfirmedEmail {
    pub id: ConfirmedEmailId,
    pub user_id: UserId,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Confirmação nova, gravada por `PUT /email/confirmation`.
#[derive(Changeset)]
#[changeset(for = ConfirmedEmail)]
pub struct NewConfirmedEmail {
    pub user_id: UserId,
    pub email: String,
}

/// Corpo da confirmação: o token do link.
#[derive(Deserialize, RedactedDebug)]
#[serde(deny_unknown_fields)]
pub struct ConfirmForm {
    pub token: String,
}

/// Se o e-mail da conta logada está confirmado.
#[derive(Debug, Serialize)]
pub struct EmailStatus {
    pub email: String,
    pub confirmed: bool,
}

/// O usuário da sessão, só se o e-mail dele estiver confirmado.
///
/// # Errors
///
/// `401` sem login; `403` com o e-mail ainda não confirmado; erros do banco.
pub async fn confirmed_user(ctx: &Ctx, session: &Session) -> Result<User> {
    let user = current_user(ctx, session).await?;
    if is_confirmed(&ctx.db(), &user).await? {
        Ok(user)
    } else {
        Err(AppError::forbidden("Confirme o seu e-mail antes: peça o link com `POST /email/confirmation` e abra-o."))
    }
}

/// Se o e-mail **atual** da conta foi confirmado: uma confirmação de outro endereço não vale.
async fn is_confirmed(db: &rors::record::Db, user: &User) -> Result<bool> {
    let found = ConfirmedEmail::query()
        .filter(confirmed_emails::user_id.eq(user.id).and(confirmed_emails::email.eq(&user.email)))
        .count(db)
        .await?;
    Ok(found > 0)
}

/// Se o e-mail da conta logada está confirmado.
#[action(GET "/email/confirmation", name = "accounts.email_confirmation", skip_authz = "o próprio e-mail")]
pub async fn email_confirmation(ctx: Ctx, session: Session) -> Result<Json<EmailStatus>> {
    let user = current_user(&ctx, &session).await?;
    let confirmed = is_confirmed(&ctx.db(), &user).await?;
    Ok(Json(EmailStatus { email: user.email, confirmed }))
}

/// Pede o link de confirmação para o e-mail da conta logada. Já confirmado, não envia nada.
#[action(POST "/email/confirmation", name = "accounts.request_email_confirmation", skip_authz = "o próprio e-mail")]
pub async fn request_email_confirmation(ctx: Ctx, session: Session) -> Result<StatusCode> {
    let user = current_user(&ctx, &session).await?;
    SendEmailConfirmation { user_id: user.id }.enqueue(&ctx.db()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Confirma o endereço com o token do link. Sem login: o token prova que a pessoa leu o e-mail.
#[action(PUT "/email/confirmation", name = "accounts.confirm_email", skip_authz = "confirmação por token")]
pub async fn confirm_email(ctx: Ctx, Json(form): Json<ConfirmForm>) -> Result<StatusCode> {
    let Some(token_hash) = OneTimeToken::hash_of(form.token.trim()) else {
        return Err(invalid_token());
    };
    let now = now_secs();
    let mut tx = ctx.db().begin().await?;
    let pending = EmailConfirmation::query()
        .filter(email_confirmations::token_hash.eq(&token_hash).and(email_confirmations::expires_at.gt(now)))
        .first(&mut tx)
        .await?
        .ok_or_else(invalid_token)?;
    // Apagar consome o token: entre duas requisições com o mesmo token, só uma apaga a linha.
    let consumed =
        EmailConfirmation::query().filter(email_confirmations::id.eq(pending.id)).delete_all(&mut tx).await?;
    let user = User::query().filter(users::id.eq(pending.user_id)).first(&mut tx).await?;
    // O link de um endereço antigo não confirma o novo.
    let (1, Some(user)) = (consumed, user.filter(|u| u.email == pending.email)) else {
        return Err(invalid_token());
    };
    // A confirmação anterior (de outro endereço) e os outros links da conta deixam de valer.
    ConfirmedEmail::query().filter(confirmed_emails::user_id.eq(user.id)).delete_all(&mut tx).await?;
    EmailConfirmation::query().filter(email_confirmations::user_id.eq(user.id)).delete_all(&mut tx).await?;
    ConfirmedEmail::create(NewConfirmedEmail { user_id: user.id, email: user.email }, &mut tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Gera o token e envia o link ao e-mail da conta; já confirmado, ou sem a conta, não faz nada.
///
/// O e-mail sai daqui com `ctx.mailer().deliver` (e não com `deliver_later`) para que o token
/// não fique gravado no payload de outro job. Se o envio falhar, o job tenta de novo com um
/// token novo, e o anterior, que ninguém recebeu, é apagado.
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[job(name = "accounts.SendEmailConfirmation", queue = "mailers", max_attempts = 5)]
pub struct SendEmailConfirmation {
    pub user_id: UserId,
}

impl Perform for SendEmailConfirmation {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let base = ctx.config().framework().app.public_url()?.to_owned();
        let db = ctx.db();
        let Some(user) = User::query().filter(users::id.eq(self.user_id)).first(&db).await? else {
            return Ok(());
        };
        if is_confirmed(&db, &user).await? {
            return Ok(());
        }
        let now = now_secs();
        // Os vencidos, desta e de outras contas, saem antes da contagem.
        EmailConfirmation::query().filter(email_confirmations::expires_at.lt(now)).delete_all(&db).await?;
        let active = EmailConfirmation::query().filter(email_confirmations::user_id.eq(user.id)).count(&db).await?;
        if active >= MAX_ACTIVE_LINKS {
            return Ok(());
        }
        let token = OneTimeToken::generate()?;
        // A mensagem é montada antes de guardar o token: se o template falhar, nada fica salvo.
        let link = format!("{base}/email/confirmation/edit#token={}", token.as_str());
        let mail = Mail::new(user.email.clone(), "Confirme o seu e-mail")
            .with_template(&EmailConfirmationMail { link: &link, hours: LINK_TTL_SECS / 3600 })?;
        let pending = EmailConfirmation::create(
            NewEmailConfirmation {
                user_id: user.id,
                email: user.email,
                token_hash: token.hash().to_owned(),
                expires_at: now.saturating_add(LINK_TTL_SECS),
            },
            &db,
        )
        .await?;
        if let Err(err) = ctx.mailer().deliver(&mail).await {
            // Ninguém recebeu este token: ele não conta no limite da próxima tentativa.
            pending.delete(&db).await?;
            return Err(err.into());
        }
        Ok(())
    }
}

/// O e-mail com o link, em `templates/email_confirmation.txt` e `.html` (Askama, conferidos na
/// compilação; o HTML escapa os valores). Sem `Debug`: o link leva o token.
#[derive(MailTemplate)]
#[mail(text = "templates/email_confirmation.txt", html = "templates/email_confirmation.html")]
struct EmailConfirmationMail<'a> {
    link: &'a str,
    hours: i64,
}

/// Mesma resposta para token inexistente, vencido, já usado ou de um endereço antigo.
fn invalid_token() -> AppError {
    let mut fields = FieldErrors::new();
    fields.insert("token".to_owned(), vec!["o link é inválido ou venceu; peça um novo".to_owned()]);
    AppError::validation(fields)
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
