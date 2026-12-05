//! Erros HTTP com um único caminho: toda action retorna [`Result`], e o [`AppError`] vira
//! `application/problem+json` (RFC 9457) com um código estável.

use std::collections::BTreeMap;
use std::fmt;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// Resultado padrão de actions.
pub type Result<T, E = AppError> = std::result::Result<T, E>;

/// Erros por campo (`{"name": ["é obrigatório"]}`).
pub type FieldErrors = BTreeMap<String, Vec<String>>;

/// Erro de aplicação convertido automaticamente em resposta HTTP.
///
/// Qualquer `std::error::Error` vira um erro interno (500) com `?`. Os detalhes internos
/// só aparecem no corpo da resposta em builds de debug; em release ficam apenas no log.
pub struct AppError {
    status: StatusCode,
    code: &'static str,
    detail: String,
    fields: FieldErrors,
    source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
}

impl AppError {
    pub fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self { status, code, detail: detail.into(), fields: FieldErrors::new(), source: None }
    }

    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "RORS-WEB-400", detail)
    }

    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "RORS-WEB-401", detail)
    }

    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "RORS-WEB-403", detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "RORS-WEB-404", detail)
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "RORS-WEB-409", detail)
    }

    pub fn validation(fields: FieldErrors) -> Self {
        let mut err = Self::new(StatusCode::UNPROCESSABLE_ENTITY, "RORS-VAL-001", "Os dados enviados são inválidos.");
        err.fields = fields;
        err
    }

    pub fn service_unavailable(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "RORS-WEB-503", detail)
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "RORS-WEB-500", detail)
    }

    /// Substitui o código estável (ex.: `"ORDERS-001"`).
    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = code;
        self
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn fields(&self) -> &FieldErrors {
        &self.fields
    }
}

impl<E> From<E> for AppError
where
    E: std::error::Error + Send + Sync + 'static,
{
    fn from(err: E) -> Self {
        let mut app = AppError::internal(err.to_string());
        app.source = Some(Box::new(err));
        app
    }
}

impl fmt::Debug for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("detail", &self.detail)
            .field("fields", &self.fields)
            .field("source", &self.source)
            .finish()
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.detail)
    }
}

/// Corpo `application/problem+json` (RFC 9457).
#[derive(Debug, Serialize)]
pub struct Problem<'a> {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub title: &'a str,
    pub status: u16,
    pub detail: &'a str,
    pub code: &'a str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub errors: &'a FieldErrors,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let internal = self.status.is_server_error();
        if internal {
            tracing::error!(code = self.code, detail = %self.detail, source = ?self.source, "erro interno");
        }
        let detail = if internal && !cfg!(debug_assertions) {
            "Ocorreu um erro interno. Consulte os logs com o identificador da requisição."
        } else {
            self.detail.as_str()
        };
        let problem = Problem {
            kind: "about:blank",
            title: self.status.canonical_reason().unwrap_or("Error"),
            status: self.status.as_u16(),
            detail,
            code: self.code,
            errors: &self.fields,
        };
        let body = serde_json::to_vec(&problem).unwrap_or_default();
        let mut response = (self.status, body).into_response();
        response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json"));
        response
    }
}

/// Acumula erros de validação por campo.
///
/// ```
/// # use rors_web::Validation;
/// let name = "";
/// let price = -1;
/// let result = Validation::new()
///     .check("name", !name.is_empty(), "é obrigatório")
///     .check("price", price >= 0, "não pode ser negativo")
///     .finish();
/// assert_eq!(result.unwrap_err().fields().len(), 2);
/// ```
#[derive(Debug, Default, Clone)]
pub struct Validation {
    errors: FieldErrors,
}

impl Validation {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra `message` em `field` quando `ok` é falso.
    #[must_use]
    pub fn check(mut self, field: &str, ok: bool, message: &str) -> Self {
        if !ok {
            self.add(field, message);
        }
        self
    }

    pub fn add(&mut self, field: &str, message: &str) {
        self.errors.entry(field.to_owned()).or_default().push(message.to_owned());
    }

    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// `Ok(())` se não houver erros, ou um [`AppError`] 422 com os erros por campo.
    pub fn finish(self) -> Result<()> {
        if self.errors.is_empty() { Ok(()) } else { Err(AppError::validation(self.errors)) }
    }
}
