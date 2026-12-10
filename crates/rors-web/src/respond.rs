//! Respostas com a semântica REST no tipo (ADR 0170): `201`, `202` e `204`.
//!
//! Com elas, o status sai da assinatura da action, e o OpenAPI documenta o status certo, em vez
//! do `2XX` genérico de `(StatusCode, Json<T>)`.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::error::AppError;

/// `204 No Content`: a alteração deu certo e não há corpo.
///
/// ```ignore
/// #[action(DELETE "/categories/{id}", name = "categories.delete")]
/// pub async fn delete(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<NoContent> {
///     Category::find(id, &ctx.db()).await?.delete(&ctx.db()).await?;
///     Ok(NoContent)
/// }
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoContent;

impl IntoResponse for NoContent {
    fn into_response(self) -> Response {
        StatusCode::NO_CONTENT.into_response()
    }
}

/// `201 Created` com o recurso criado em JSON e, com [`Created::at`], o cabeçalho `Location`.
///
/// ```ignore
/// #[action(POST "/categories", name = "categories.create")]
/// pub async fn create(ctx: Ctx, Json(form): Json<CategoryForm>) -> Result<Created<Category>> {
///     let category = Category::create(form, &ctx.db()).await?;
///     let location = format!("/categories/{}", category.id);
///     Ok(Created::new(category).at(location))
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created<T> {
    value: T,
    location: Option<String>,
}

impl<T> Created<T> {
    /// O recurso criado, sem `Location`.
    pub fn new(value: T) -> Self {
        Self { value, location: None }
    }

    /// Põe o `Location` com o endereço do recurso criado (`/categories/7`).
    ///
    /// Um endereço que não cabe num cabeçalho (com quebra de linha, por exemplo) vira `500` na
    /// resposta, e o registro já criado continua lá: monte-o com dados do próprio recurso.
    #[must_use]
    pub fn at(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// O recurso criado.
    pub fn value(&self) -> &T {
        &self.value
    }
}

impl<T: Serialize> IntoResponse for Created<T> {
    fn into_response(self) -> Response {
        let location = match self.location.map(HeaderValue::try_from).transpose() {
            Ok(location) => location,
            Err(_) => {
                return AppError::internal("`Created::at` recebeu um endereço que não cabe no cabeçalho `Location`")
                    .into_response();
            }
        };
        let mut response = (StatusCode::CREATED, axum::Json(self.value)).into_response();
        if let Some(location) = location
            && response.status() == StatusCode::CREATED
        {
            response.headers_mut().insert(header::LOCATION, location);
        }
        response
    }
}

/// `202 Accepted`: o pedido foi aceito e segue em segundo plano (um job, por exemplo); o corpo
/// diz como acompanhar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Accepted<T>(pub T);

impl<T: Serialize> IntoResponse for Accepted<T> {
    fn into_response(self) -> Response {
        (StatusCode::ACCEPTED, axum::Json(self.0)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_type_has_its_status_and_created_has_the_location() {
        assert_eq!(NoContent.into_response().status(), StatusCode::NO_CONTENT);
        assert_eq!(Accepted(json!({ "job": 1 })).into_response().status(), StatusCode::ACCEPTED);
        let created = Created::new(json!({ "id": 7 })).at("/categories/7").into_response();
        assert_eq!(created.status(), StatusCode::CREATED);
        assert_eq!(created.headers()[header::LOCATION], "/categories/7");
        assert!(Created::new(1).into_response().headers().get(header::LOCATION).is_none());
        let bad = Created::new(1).at("/a\r\nSet-Cookie: x=1").into_response();
        assert_eq!(bad.status(), StatusCode::INTERNAL_SERVER_ERROR, "sem injeção de cabeçalho");
        assert!(bad.headers().get(header::SET_COOKIE).is_none());
    }
}
