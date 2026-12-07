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
