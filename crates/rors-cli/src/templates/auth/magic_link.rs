//! Login por link enviado ao e-mail (gerado por `rors generate magic-link`, ADR 0367).
//!
//! - `POST /magic_link` (`{"email"}`) responde `202` para qualquer e-mail válido e só enfileira o
//!   job `accounts.SendMagicLink`: nem a resposta nem o tempo revelam quais e-mails têm conta.
//! - O job gera um token de uso único (256 bits), guarda só o hash e envia o link
//!   `{app.url}/magic_link/edit#token=…`. O token vai no fragmento (`#`), que o navegador não
//!   manda ao servidor: ele não aparece em logs de acesso nem no `Referer`.
//! - `PUT /magic_link` (`{"token"}`) faz login com o token, que vale uma vez só, por
//!   `LINK_TTL_SECS` (15 minutos), e só enquanto o e-mail e a senha da conta forem os do
//!   pedido: trocar a senha invalida os links pendentes. O login troca o token da sessão,
//!   como o login com senha.
//! - **O primeiro login por link de um endereço troca a senha por uma que ninguém conhece e
//!   encerra as outras sessões da conta**, como a redefinição de senha: a conta pode ter sido
//!   criada por outra pessoa, com uma senha dela, antes de o dono do e-mail chegar. Para
//!   voltar a usar senha, use a redefinição de senha.
//! - `POST /magic_link/preview` (`{"token"}`) mostra, sem consumir o token, o e-mail mascarado
//!   da conta em que o link entra: a página o exibe antes do clique, para ninguém entrar sem
//!   perceber na conta de quem mandou o link.
//! - Usar um link invalida os outros links da conta. Cada conta tem no máximo
//!   `MAX_ACTIVE_LINKS` links válidos, e `config/default.toml` limita os pedidos por IP.
//! - O texto do e-mail fica em `templates/magic_link.txt` e `.html`.

use std::time::{SystemTime, UNIX_EPOCH};

use rors::FieldErrors;
use rors::auth::{OneTimeToken, Password};
use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::actions::{is_email, normalize_email};
use super::records::{NewPassword, User, UserId, users};

/// Validade do link de login, em segundos: curta, porque o link abre a conta.
const LINK_TTL_SECS: i64 = 15 * 60;

/// Links válidos ao mesmo tempo por conta; além disso, o pedido não envia nada.
const MAX_ACTIVE_LINKS: i64 = 3;

/// Chave da sessão com a versão da senha no login: a mesma de `accounts/actions.rs`, que o
/// `current_user` confere. Trocar a senha encerra também as sessões abertas por link.
const PASSWORD_VERSION: &str = "password_version";

/// Link de login pendente: só o hash do token, o endereço do pedido e o prazo.
#[derive(Record, Clone, PartialEq, RedactedDebug)]
#[record(table = "magic_links", timestamps)]
pub struct MagicLink {
    pub id: MagicLinkId,
    pub user_id: UserId,
    pub email: String,
    pub token_hash: String,
    /// A `password_version` da conta no pedido: trocar a senha invalida o link.
    pub password_version: i64,
    /// Segundos desde 1970-01-01 (UTC).
    pub expires_at: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Link novo, gravado pelo job `accounts.SendMagicLink`.
#[derive(Changeset)]
#[changeset(for = MagicLink)]
pub struct NewMagicLink {
    pub user_id: UserId,
    pub email: String,
    pub token_hash: String,
    pub password_version: i64,
    pub expires_at: i64,
}

/// O endereço de cada conta já provado por um link (uma linha por conta).
#[derive(Record, Clone, PartialEq, Debug)]
#[record(table = "magic_link_emails", timestamps)]
pub struct MagicLinkEmail {
    pub id: MagicLinkEmailId,
    pub user_id: UserId,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Prova nova, gravada no primeiro login por link de um endereço.
#[derive(Changeset)]
#[changeset(for = MagicLinkEmail)]
pub struct NewMagicLinkEmail {
    pub user_id: UserId,
    pub email: String,
}

/// Corpo do pedido do link.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagicLinkRequest {
    pub email: String,
}

/// O e-mail mascarado da conta em que um link entra (`a***@example.com`).
#[derive(Debug, Serialize)]
pub struct MagicLinkPreview {
    pub email: String,
}

/// Corpo do login e da prévia: o token do link.
#[derive(Deserialize, RedactedDebug)]
#[serde(deny_unknown_fields)]
pub struct MagicLinkForm {
    pub token: String,
}

/// Pede o link de login. Responde `202` mesmo sem conta para o e-mail.
#[action(POST "/magic_link", name = "accounts.request_magic_link", skip_authz = "login por link")]
pub async fn request_magic_link(ctx: Ctx, Json(form): Json<MagicLinkRequest>) -> Result<StatusCode> {
    let email = normalize_email(&form.email);
    Validation::new().check("email", is_email(&email), "informe um e-mail válido").finish()?;
    SendMagicLink { email }.enqueue(&ctx.db()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// O link pendente com este token, ainda no prazo, e a conta dele. `None` na conta quando o
/// e-mail ou a senha da conta não são mais os do pedido: o link não vale.
async fn pending_link<'e>(
    exec: impl rors::record::Executor<'e> + Copy,
    token: &str,
) -> Result<(MagicLink, Option<User>)> {
    let token_hash = OneTimeToken::hash_of(token.trim()).ok_or_else(invalid_token)?;
    let pending = MagicLink::query()
        .filter(magic_links::token_hash.eq(&token_hash).and(magic_links::expires_at.gt(now_secs())))
        .first(exec)
        .await?
        .ok_or_else(invalid_token)?;
    let user = User::query().filter(users::id.eq(pending.user_id)).first(exec).await?;
    let user = user.filter(|u| u.email == pending.email && u.password_version == pending.password_version);
    Ok((pending, user))
}

/// A conta em que o link entra, com o e-mail mascarado, sem consumir o token.
#[action(POST "/magic_link/preview", name = "accounts.preview_magic_link", skip_authz = "login por link")]
pub async fn preview_magic_link(ctx: Ctx, Json(form): Json<MagicLinkForm>) -> Result<Json<MagicLinkPreview>> {
    let (_, user) = pending_link(&*ctx.db(), &form.token).await?;
    let user = user.ok_or_else(invalid_token)?;
    Ok(Json(MagicLinkPreview { email: mask_email(&user.email) }))
}

/// Faz login com o token do link. Sem senha: o token prova que a pessoa lê o e-mail da conta.
#[action(PUT "/magic_link", name = "accounts.sign_in_with_magic_link", skip_authz = "login por link")]
pub async fn sign_in_with_magic_link(
    ctx: Ctx,
    session: Session,
    Json(form): Json<MagicLinkForm>,
) -> Result<StatusCode> {
    let db = ctx.db();
    // Conferido fora da transação, que não fica aberta durante o Argon2id.
    let (pending, user) = pending_link(&*db, &form.token).await?;
    let Some(user) = user else {
        // O link de um endereço ou de uma senha que a conta não tem mais sai do banco: não volta
        // a valer se o e-mail da conta voltar a ser o do pedido.
        pending.delete(&*db).await?;
        return Err(invalid_token());
    };
    // No primeiro login por link deste endereço, a senha vira uma que ninguém conhece.
    let unknown_password = if is_proven(&*db, &user).await? { None } else { Some(unknown_password(&ctx).await?) };
    let first_proof = unknown_password.is_some();
    let user = consume(&db, &pending, unknown_password).await?;
    if first_proof {
        // As sessões abertas com a senha anterior (de quem quer que a tenha escolhido) saem.
        session.revoke_subject(&user.id.to_string()).await?;
    }
    // `login` troca o token da sessão (contra fixação de sessão).
    session.login(user.id.to_string())?;
    session.insert(PASSWORD_VERSION, user.password_version)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Se o e-mail atual da conta já foi provado por um link.
async fn is_proven<'e>(exec: impl rors::record::Executor<'e>, user: &User) -> Result<bool> {
    let found = MagicLinkEmail::query()
        .filter(magic_link_emails::user_id.eq(user.id).and(magic_link_emails::email.eq(&user.email)))
        .count(exec)
        .await?;
    Ok(found > 0)
}

/// O hash de uma senha aleatória, que ninguém conhece.
async fn unknown_password(ctx: &Ctx) -> Result<rors::auth::PasswordHash> {
    let secret = OneTimeToken::generate()?;
    Ok(ctx.passwords().hash_async(Password::new(secret.as_str())).await?)
}

/// Consome o link numa transação e devolve a conta. Com `unknown_password`, troca a senha e
/// grava a prova do endereço.
async fn consume(
    db: &rors::record::Db,
    pending: &MagicLink,
    unknown_password: Option<rors::auth::PasswordHash>,
) -> Result<User> {
    let mut tx = db.begin().await?;
    // Apagar consome o token: entre duas requisições com o mesmo token, só uma apaga a linha.
    let consumed = MagicLink::query()
        .filter(magic_links::id.eq(pending.id).and(magic_links::expires_at.gt(now_secs())))
        .delete_all(&mut tx)
        .await?;
    let current = User::query().filter(users::id.eq(pending.user_id)).first(&mut tx).await?;
    let (1, Some(mut user)) = (
        consumed,
        current.filter(|u| u.email == pending.email && u.password_version == pending.password_version),
    ) else {
        // O link de um endereço ou de uma senha que a conta não tem mais sai do banco.
        tx.commit().await?;
        return Err(invalid_token());
    };
    // Os outros links da conta deixam de valer.
    MagicLink::query().filter(magic_links::user_id.eq(user.id)).delete_all(&mut tx).await?;
    if let Some(hash) = unknown_password {
        let change = NewPassword {
            password_hash: hash.as_str().to_owned(),
            password_version: user.password_version.saturating_add(1),
        };
        user.update(change, &mut tx).await?;
        MagicLinkEmail::query().filter(magic_link_emails::user_id.eq(user.id)).delete_all(&mut tx).await?;
        MagicLinkEmail::create(NewMagicLinkEmail { user_id: user.id, email: user.email.clone() }, &mut tx).await?;
    }
    tx.commit().await?;
    Ok(user)
}

/// `ana@example.com` vira `a***@example.com`: basta para a pessoa reconhecer a conta.
fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{domain}")
        }
        None => "***".to_owned(),
    }
}

/// Gera o token e envia o link ao e-mail; sem conta para o endereço, não faz nada.
///
/// O e-mail sai daqui com `ctx.mailer().deliver` (e não com `deliver_later`) para que o token
/// não fique gravado no payload de outro job. Se o envio falhar, o job tenta de novo com um
/// token novo, e o anterior, que ninguém recebeu, é apagado.
#[derive(RedactedDebug, Job, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[job(name = "accounts.SendMagicLink", queue = "mailers", max_attempts = 5)]
pub struct SendMagicLink {
    pub email: String,
}

impl Perform for SendMagicLink {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let base = ctx.config().framework().app.public_url()?.to_owned();
        let db = ctx.db();
        let Some(user) = User::query().filter(users::email.eq(&self.email)).first(&db).await? else {
            return Ok(());
        };
        let now = now_secs();
        // Os vencidos, desta e de outras contas, saem antes da contagem.
        MagicLink::query().filter(magic_links::expires_at.lt(now)).delete_all(&db).await?;
        let active = MagicLink::query().filter(magic_links::user_id.eq(user.id)).count(&db).await?;
        if active >= MAX_ACTIVE_LINKS {
            return Ok(());
        }
        let token = OneTimeToken::generate()?;
        // A mensagem é montada antes de guardar o token: se o template falhar, nada fica salvo.
        let link = format!("{base}/magic_link/edit#token={}", token.as_str());
        let mail = Mail::new(user.email.clone(), "Seu link para entrar")
            .with_template(&MagicLinkMail { link: &link, minutes: LINK_TTL_SECS / 60 })?;
        let pending = MagicLink::create(
            NewMagicLink {
                user_id: user.id,
                email: user.email,
                token_hash: token.hash().to_owned(),
                password_version: user.password_version,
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

/// O e-mail com o link, em `templates/magic_link.txt` e `.html` (Askama, conferidos na
/// compilação; o HTML escapa os valores). Sem `Debug`: o link leva o token.
#[derive(MailTemplate)]
#[mail(text = "templates/magic_link.txt", html = "templates/magic_link.html")]
struct MagicLinkMail<'a> {
    link: &'a str,
    minutes: i64,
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
