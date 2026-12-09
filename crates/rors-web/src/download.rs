//! A resposta [`Download`]: um arquivo para o navegador salvar, com o nome seguro no
//! `Content-Disposition` (ADR 0177).

use axum::body::Bytes;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error::AppError;

/// Maior nome de arquivo, em caracteres, depois de limpo.
const MAX_NAME: usize = 200;

/// Um arquivo para baixar: `200` com `Content-Disposition: attachment`.
///
/// O nome vem limpo: só a parte depois da última `/` ou `\`, sem caracteres de controle, e
/// `download` quando nada sobra. Vai em `filename="…"` só com ASCII (o resto vira `_`) e, se
/// tiver acentos, também em `filename*=UTF-8''…` (RFC 6266 e RFC 8187). Um nome vindo do
/// usuário não injeta parâmetros nem cabeçalhos.
///
/// O padrão é `application/octet-stream` e `Cache-Control: no-store`: um arquivo costuma ter
/// dados do usuário, que não devem ficar em caches compartilhados. O arquivo vai inteiro na
/// memória; para arquivos grandes, o streaming é planejado.
///
/// ```ignore
/// #[action(GET "/relatorios/{id}.csv", name = "reports.download")]
/// pub async fn download(ctx: Ctx, Path(id): Path<ReportId>) -> Result<Download> {
///     let report = Report::find(id, &ctx.db()).await?;
///     Ok(Download::new(&format!("{}.csv", report.title), report.to_csv()).content_type("text/csv; charset=utf-8"))
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    filename: String,
    content_type: String,
    body: Bytes,
}

impl Download {
    /// O arquivo `filename` com o conteúdo `body`, como `application/octet-stream`.
    pub fn new(filename: &str, body: impl Into<Bytes>) -> Self {
        Self { filename: clean(filename), content_type: "application/octet-stream".to_owned(), body: body.into() }
    }

    /// Troca o `Content-Type` (`text/csv; charset=utf-8`). Um valor que não cabe num cabeçalho
    /// vira `500` na resposta.
    #[must_use]
    pub fn content_type(mut self, content_type: &str) -> Self {
        content_type.clone_into(&mut self.content_type);
        self
    }

    /// O nome do arquivo, já limpo.
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// O `Content-Disposition`.
    fn disposition(&self) -> String {
        let ascii: String = self
            .filename
            .chars()
            .map(|c| if c.is_ascii() && !matches!(c, '"' | '\\' | '%') { c } else { '_' })
            .collect();
        let mut out = format!("attachment; filename=\"{ascii}\"");
        if ascii != self.filename {
            out.push_str("; filename*=UTF-8''");
            for b in self.filename.bytes() {
                // `attr-char` da RFC 8187; o resto vai em `%XX`.
                if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
                    out.push(char::from(b));
                } else {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
        }
        out
    }
}

impl IntoResponse for Download {
    fn into_response(self) -> Response {
        let Ok(content_type) = HeaderValue::try_from(self.content_type.as_str()) else {
            return AppError::internal("`Download::content_type` recebeu um valor que não cabe no cabeçalho")
                .into_response();
        };
        // Só ASCII visível, espaço e `%XX`: sempre um cabeçalho válido.
        let Ok(disposition) = HeaderValue::try_from(self.disposition()) else {
            return AppError::internal("`Content-Disposition` inválido").into_response();
        };
        let mut response = (StatusCode::OK, self.body).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, content_type);
        headers.insert(header::CONTENT_DISPOSITION, disposition);
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }
}

/// Só o nome (sem diretórios), sem controles e com até [`MAX_NAME`] caracteres; `download`
/// quando nada sobra ou sobra só `.`/`..`.
fn clean(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = base.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    let name = name.trim();
    if name.is_empty() || name.chars().all(|c| c == '.') { "download".to_owned() } else { name.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disposition(name: &str) -> String {
        Download::new(name, "x").disposition()
    }

    #[test]
    fn ascii_names_go_quoted_and_others_also_encoded() {
        assert_eq!(disposition("relatorio.csv"), "attachment; filename=\"relatorio.csv\"");
        assert_eq!(
            disposition("relatório 2026.csv"),
            "attachment; filename=\"relat_rio 2026.csv\"; filename*=UTF-8''relat%C3%B3rio%202026.csv"
        );
    }

    #[test]
    fn a_hostile_name_cannot_inject_parameters_paths_or_headers() {
        let d = disposition("../../etc/x\";\r\nSet-Cookie: a=b; .csv");
        assert!(!d.contains('\r') && !d.contains('\n'), "{d}");
        assert!(
            d.starts_with("attachment; filename=\"x_;Set-Cookie: a=b; .csv\"; filename*=UTF-8''x%22%3BSet-Cookie"),
            "{d}"
        );
        assert_eq!(Download::new("C:\\Users\\ana\\nota.txt", "x").filename(), "nota.txt");
        for empty in ["", "/", "..", " . ", "\u{7}"] {
            assert_eq!(Download::new(empty, "x").filename(), "download", "{empty:?}");
        }
        assert_eq!(Download::new(&"a".repeat(500), "x").filename().len(), MAX_NAME);
        assert!(HeaderValue::try_from(disposition(&"ç\"%".repeat(100))).is_ok());
    }

    #[test]
    fn the_response_has_the_file_and_safe_defaults() {
        let res = Download::new("a.csv", "id\n1\n").content_type("text/csv; charset=utf-8").into_response();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "text/csv; charset=utf-8");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(res.headers()[header::CONTENT_DISPOSITION], "attachment; filename=\"a.csv\"");
        let bad = Download::new("a", "x").content_type("text/plain\r\nX: y").into_response();
        assert_eq!(bad.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(Download::new("a", "x").into_response().headers()[header::CONTENT_TYPE], "application/octet-stream");
    }
}
