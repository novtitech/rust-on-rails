//! Flash (ADR 0261): uma mensagem gravada na sessão por uma action e mostrada uma vez, na
//! página seguinte (o "salvo com sucesso" depois do redirecionamento).

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::session::Session;

/// Chave das mensagens na sessão.
const SESSION_KEY: &str = "rors.flash";

/// Grava as mensagens de flash da próxima página.
///
/// A mensagem fica na sessão até ser lida por [`FlashMessages`], em geral nas props
/// compartilhadas (`App::builder().shared_props::<T>()`), e some depois de lida.
///
/// ```
/// use rors_web::{AppError, Flash};
/// use axum::response::Redirect;
///
/// async fn create(flash: Flash) -> Result<Redirect, AppError> {
///     // … grava o produto …
///     flash.notice("Produto criado.")?;
///     Ok(Redirect::to("/products"))
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Flash {
    session: Session,
}

impl Flash {
    /// Mensagem de sucesso ou informação; troca um `notice` anterior ainda não lido.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-007` se os valores da sessão passarem de 4 KiB com a mensagem.
    pub fn notice(&self, message: impl Into<String>) -> Result<(), AppError> {
        self.set(|m| &mut m.notice, message.into())
    }

    /// Mensagem de erro ou aviso; troca um `alert` anterior ainda não lido.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-007` se os valores da sessão passarem de 4 KiB com a mensagem.
    pub fn alert(&self, message: impl Into<String>) -> Result<(), AppError> {
        self.set(|m| &mut m.alert, message.into())
    }

    fn set(&self, slot: fn(&mut FlashMessages) -> &mut Option<String>, message: String) -> Result<(), AppError> {
        let mut messages: FlashMessages = self.session.get(SESSION_KEY).unwrap_or_default();
        *slot(&mut messages) = Some(message);
        self.session.insert(SESSION_KEY, &messages)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Flash {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self { session: Session::from_request_parts(parts, state).await? })
    }
}

/// As mensagens de flash desta requisição, tiradas da sessão ao extrair: cada uma aparece uma
/// vez só.
///
/// Serializa como `{ "notice": "…", "alert": "…" }`, sem as ausentes; em TypeScript,
/// `{ notice?: string; alert?: string }`. Uma sessão sem flash não é criada nem gravada.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FlashMessages {
    /// O que [`Flash::notice`] gravou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// O que [`Flash::alert`] gravou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<String>,
}

impl FlashMessages {
    /// Não há mensagem.
    pub fn is_empty(&self) -> bool {
        self.notice.is_none() && self.alert.is_none()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for FlashMessages {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let session = Session::from_request_parts(parts, state).await?;
        let messages = session.get(SESSION_KEY).unwrap_or_default();
        session.remove(SESSION_KEY);
        Ok(messages)
    }
}

impl rors_contract::TsType for FlashMessages {
    fn ts_type() -> String {
        "{ notice?: string; alert?: string }".to_owned()
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": { "notice": { "type": "string" }, "alert": { "type": "string" } },
            "additionalProperties": false,
        })
    }
}
