//! Sessão de navegador (`rors::Session`, ADR 0018): login, preferências e logout. As actions
//! declaram `skip_authz` (ADR 0025): cada uma age só sobre a própria sessão.

use rors::prelude::*;
use rors::serde::Deserialize;
use rors::serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct LoginForm {
    pub user: String,
}

#[derive(Debug, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct ThemeForm {
    pub theme: String,
}

/// Quem está na sessão, a preferência gravada e o aviso deixado pelo logout.
#[action(GET "/conta", name = "account.show")]
pub async fn show(session: Session) -> Json<Value> {
    Json(json!({
        "subject": session.subject(),
        "theme": session.get::<String>("theme"),
        "flash": session.get::<String>("flash"),
    }))
}

/// Login sem senha, só para o exemplo: uma aplicação confere a senha com `ctx.passwords()`.
#[action(POST "/conta/login", name = "account.login", skip_authz = "login")]
pub async fn login(session: Session, Json(form): Json<LoginForm>) -> Result<StatusCode> {
    session.login(form.user)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Grava uma preferência; cria a sessão de um visitante anônimo.
#[action(POST "/conta/tema", name = "account.theme", skip_authz = "preferência da própria sessão")]
pub async fn theme(session: Session, Json(form): Json<ThemeForm>) -> Result<StatusCode> {
    // Na sessão só entram valores pequenos e validados.
    Validation::new()
        .check("theme", (1..=32).contains(&form.theme.chars().count()), "use de 1 a 32 caracteres")
        .finish()?;
    session.insert("theme", form.theme)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Encerra a sessão e deixa um aviso numa sessão anônima nova (com outro token).
#[action(POST "/conta/logout", name = "account.logout", skip_authz = "própria sessão")]
pub async fn logout(session: Session) -> Result<StatusCode> {
    session.logout();
    session.insert("flash", "Você saiu.")?;
    Ok(StatusCode::NO_CONTENT)
}

/// Encerra todas as sessões de quem está logado (ex.: depois de trocar a senha).
#[action(POST "/conta/sair-de-todas", name = "account.revoke", skip_authz = "próprias sessões")]
pub async fn revoke(session: Session) -> Result<Json<Value>> {
    let subject = session.subject().ok_or_else(|| AppError::unauthorized("Faça login primeiro."))?;
    let removed = session.revoke_subject(&subject).await?;
    Ok(Json(json!({ "revoked": removed })))
}

/// Como quem chama se identificou: por token de API (`Authorization: Bearer`, ADR 0073), pela
/// sessão ou de nenhum jeito. O token nunca volta na resposta: uma aplicação procura o hash dele
/// no banco (`rors::auth::OneTimeToken::hash_of`).
#[action(GET "/conta/acesso", name = "account.access")]
pub async fn access(session: Session, token: Option<BearerToken>) -> Json<Value> {
    let via = match (&token, session.subject()) {
        (Some(_), _) => Some("token"),
        (None, Some(_)) => Some("session"),
        (None, None) => None,
    };
    Json(json!({ "via": via }))
}

/// Só com token: sem `Authorization: Bearer`, `401` com `WWW-Authenticate: Bearer`.
#[action(GET "/conta/token", name = "account.token")]
pub async fn token(token: BearerToken) -> Json<Value> {
    Json(json!({ "bytes": token.as_str().len() }))
}
