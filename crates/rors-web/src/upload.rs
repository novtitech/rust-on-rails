//! Formulários `multipart/form-data` com arquivos: [`Multipart`] e [`Part`] (ADR 0438).

use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;

use crate::error::AppError;

/// Mais partes lidas de um formulário; a seguinte é recusada com `400`.
pub const MAX_PARTS: usize = 64;

/// Maior parte de texto lida por [`Part::text`], em bytes.
pub const MAX_TEXT_PART_BYTES: usize = 64 * 1024;

/// O corpo `multipart/form-data` de um formulário com arquivos.
///
/// As partes são lidas em ordem com [`next_part`](Self::next_part), sem juntar o corpo na
/// memória: um arquivo vai direto para o storage com `ctx.storage().put_upload(..)`. O corpo
/// inteiro respeita o `body_limit` da action (2 MiB sem ele), e passar do limite é `413`.
///
/// ```ignore
/// #[action(POST "/contratos", name = "leases.upload", body_limit = "25MB")]
/// pub async fn upload(ctx: Ctx, mut form: Multipart) -> Result<Json<Upload>> {
///     while let Some(part) = form.next_part().await? {
///         if part.name() == Some("contract") {
///             return Ok(Json(ctx.storage().put_upload("contratos", part).await?));
///         }
///     }
///     Err(AppError::bad_request("Envie o arquivo no campo `contract`."))
/// }
/// ```
pub struct Multipart {
    inner: axum::extract::Multipart,
    parts: usize,
}

impl std::fmt::Debug for Multipart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Multipart").field("parts", &self.parts).finish_non_exhaustive()
    }
}

impl<S: Send + Sync> FromRequest<S> for Multipart {
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let inner = axum::extract::Multipart::from_request(req, state).await.map_err(|_| {
            AppError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "RORS-WEB-415",
                "Envie o formulário com `Content-Type: multipart/form-data` e o `boundary`.",
            )
        })?;
        Ok(Self { inner, parts: 0 })
    }
}

impl Multipart {
    /// A próxima parte do formulário, ou `None` no fim.
    ///
    /// # Errors
    ///
    /// `400` para um corpo malformado ou com mais de [`MAX_PARTS`] partes; `413` acima do
    /// `body_limit` da action.
    pub async fn next_part(&mut self) -> Result<Option<Part<'_>>, AppError> {
        if self.parts >= MAX_PARTS {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "RORS-WEB-400",
                format!("O formulário tem mais de {MAX_PARTS} partes."),
            ));
        }
        match self.inner.next_field().await {
            Ok(Some(field)) => {
                self.parts += 1;
                Ok(Some(Part(field)))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(multipart_error(e.status())),
        }
    }
}

/// Uma parte do formulário: um campo de texto ou um arquivo enviado.
///
/// Como `Stream` de `Result<Bytes, std::io::Error>`, entrega o conteúdo em pedaços para
/// `ctx.storage().put_upload(..)` ou `put_stream(..)`. O erro de um corpo acima do
/// `body_limit` tem o tipo `std::io::ErrorKind::FileTooLarge`.
pub struct Part<'a>(axum::extract::multipart::Field<'a>);

impl std::fmt::Debug for Part<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Part")
            .field("name", &self.name())
            .field("file_name", &self.file_name())
            .field("content_type", &self.content_type())
            .finish()
    }
}

impl Part<'_> {
    /// O nome do campo no formulário (`name="contract"`).
    pub fn name(&self) -> Option<&str> {
        self.0.name()
    }

    /// O nome do arquivo informado pelo cliente, já limpo como o do `Download`: sem
    /// diretórios nem caracteres de controle. Serve para mostrar ao usuário, nunca como
    /// caminho ou chave. `None` num campo de texto.
    pub fn file_name(&self) -> Option<String> {
        self.0.file_name().map(crate::download::clean)
    }

    /// O `Content-Type` declarado pelo cliente. Não é conferido contra o conteúdo: trate como
    /// dica, e confira o arquivo se o tipo importar.
    pub fn content_type(&self) -> Option<&str> {
        self.0.content_type()
    }

    /// O conteúdo de um campo de texto, até [`MAX_TEXT_PART_BYTES`].
    ///
    /// # Errors
    ///
    /// `400` para texto maior que o limite, que não é UTF-8 ou para um corpo malformado;
    /// `413` acima do `body_limit` da action.
    pub async fn text(mut self) -> Result<String, AppError> {
        let mut text = Vec::new();
        while let Some(chunk) = self.0.chunk().await.map_err(|e| multipart_error(e.status()))? {
            if text.len().saturating_add(chunk.len()) > MAX_TEXT_PART_BYTES {
                return Err(AppError::new(
                    StatusCode::BAD_REQUEST,
                    "RORS-WEB-400",
                    format!("O campo de texto passa de {MAX_TEXT_PART_BYTES} bytes."),
                ));
            }
            text.extend_from_slice(&chunk);
        }
        String::from_utf8(text)
            .map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "RORS-WEB-400", "O campo de texto não é UTF-8."))
    }
}

impl futures_core::Stream for Part<'_> {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.0).poll_next(cx) {
            Poll::Ready(Some(Err(e))) => {
                let kind = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    std::io::ErrorKind::FileTooLarge
                } else {
                    std::io::ErrorKind::InvalidData
                };
                Poll::Ready(Some(Err(std::io::Error::new(kind, e.body_text()))))
            }
            Poll::Ready(Some(Ok(chunk))) => Poll::Ready(Some(Ok(chunk))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// O erro de leitura do corpo: `413` acima do `body_limit`, `400` no resto.
fn multipart_error(status: StatusCode) -> AppError {
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "RORS-WEB-413", "O corpo passa do limite da action.")
    } else {
        AppError::new(StatusCode::BAD_REQUEST, "RORS-WEB-400", "O formulário `multipart/form-data` está malformado.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn form(field: &[u8]) -> Multipart {
        let mut body = b"--b\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\n".to_vec();
        body.extend_from_slice(field);
        body.extend_from_slice(b"\r\n--b--\r\n");
        let req = axum::http::Request::post("/")
            .header("content-type", "multipart/form-data; boundary=b")
            .body(axum::body::Body::from(body))
            .unwrap();
        Multipart::from_request(req, &()).await.unwrap()
    }

    #[tokio::test]
    async fn text_parts_are_bounded_and_must_be_utf8() {
        let mut ok = form("olá".as_bytes()).await;
        let part = ok.next_part().await.unwrap().unwrap();
        assert_eq!((part.name(), part.file_name()), (Some("note"), None));
        assert_eq!(part.text().await.unwrap(), "olá");

        let mut big = form(&vec![b'a'; MAX_TEXT_PART_BYTES + 1]).await;
        let err = big.next_part().await.unwrap().unwrap().text().await.unwrap_err();
        assert_eq!((err.status(), err.code()), (StatusCode::BAD_REQUEST, "RORS-WEB-400"));

        let mut latin1 = form(&[0xE1]).await;
        let err = latin1.next_part().await.unwrap().unwrap().text().await.unwrap_err();
        assert!(err.detail().contains("UTF-8"), "{}", err.detail());
    }

    #[tokio::test]
    async fn a_body_that_is_not_multipart_is_415() {
        let req = axum::http::Request::post("/").body(axum::body::Body::from("x")).unwrap();
        let err = Multipart::from_request(req, &()).await.unwrap_err();
        assert_eq!((err.status(), err.code()), (StatusCode::UNSUPPORTED_MEDIA_TYPE, "RORS-WEB-415"));
    }
}
