//! A resposta [`Download`]: um arquivo para o navegador salvar, com o nome seguro no
//! `Content-Disposition` (ADR 0177).

use std::path::{Component, Path};

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower_http::services::ServeFile;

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
/// dados do usuário, que não devem ficar em caches compartilhados. Com [`Download::new`], o
/// conteúdo vai inteiro na memória; [`Download::file`] lê um arquivo do disco em blocos, sem
/// carregá-lo todo (ADR 0206) e com o `Last-Modified` da data do arquivo (ADR 0342).
///
/// ```ignore
/// #[action(GET "/relatorios/{id}.csv", name = "reports.download")]
/// pub async fn download(ctx: Ctx, Path(id): Path<ReportId>) -> Result<Download> {
///     let report = Report::find(id, &ctx.db()).await?;
///     Ok(Download::new(&format!("{}.csv", report.title), report.to_csv()).content_type("text/csv; charset=utf-8"))
/// }
/// ```
#[derive(Debug)]
pub struct Download {
    filename: String,
    content_type: String,
    content: Content,
    /// O `Last-Modified` do arquivo em disco, que o `Download::file` lê da data dele.
    last_modified: Option<HeaderValue>,
    /// `Cache-Control: private, no-cache` em vez de `no-store` ([`Download::revalidate`]).
    revalidate: bool,
    /// `Accept-Ranges: bytes` ([`Download::accept_ranges`]).
    accept_ranges: bool,
}

/// O conteúdo: em memória ou lido do disco em blocos.
#[derive(Debug)]
enum Content {
    Memory(Bytes),
    /// O corpo do arquivo aberto e o `Content-Length` dele.
    File(Body, Option<HeaderValue>),
    /// `206`: o corpo de um trecho, as pontas (inclusive) e o tamanho total.
    Partial(Body, u64, u64, u64),
    /// `416`: o trecho começa depois do fim de um conteúdo deste tamanho.
    Unsatisfiable(u64),
}

impl Download {
    /// O arquivo `filename` com o conteúdo `body`, como `application/octet-stream`.
    pub fn new(filename: &str, body: impl Into<Bytes>) -> Self {
        Self::with(filename, Content::Memory(body.into()))
    }

    /// O arquivo em `path`, lido do disco em blocos enquanto a resposta é enviada, com o nome
    /// `filename` para o navegador, `Content-Length` e o `Last-Modified` da data de modificação
    /// do arquivo.
    ///
    /// `path` é escolhido pela aplicação: um caminho com `..` é recusado, e um nome vindo do
    /// cliente deve ser conferido contra uma lista ou um registro no banco antes de virar
    /// caminho.
    ///
    /// ```ignore
    /// #[action(GET "/backups/{id}", name = "backups.download")]
    /// pub async fn download(ctx: Ctx, Path(id): Path<BackupId>) -> Result<Download> {
    ///     let backup = Backup::find(id, &ctx.db()).await?;
    ///     Download::file(&backup.name, &backup.path).await
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `404` se o arquivo não existe (ou é um diretório); `500` para um caminho com `..` ou se
    /// o arquivo não pode ser aberto (o motivo vai para o log, não para a resposta).
    pub async fn file(filename: &str, path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref();
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(AppError::internal("`Download::file` recebeu um caminho com `..`"));
        }
        // Um diretório abre como arquivo no Linux, e o erro só viria no meio do envio, com o
        // `200` já mandado: confere antes, fora do runtime (é uma chamada de sistema bloqueante).
        let owned = path.to_owned();
        let is_file = tokio::task::spawn_blocking(move || std::fs::metadata(owned).is_ok_and(|m| m.is_file()))
            .await
            .unwrap_or(false);
        if !is_file {
            return Err(AppError::not_found("Arquivo não encontrado."));
        }
        let response = ServeFile::new(path).try_call(Request::new(Body::empty())).await.map_err(|e| {
            tracing::error!(error = %e, "não foi possível abrir o arquivo do `Download::file`");
            AppError::internal("não foi possível abrir o arquivo para download")
        })?;
        match response.status() {
            StatusCode::OK => {
                let length = response.headers().get(header::CONTENT_LENGTH).cloned();
                let last_modified = response.headers().get(header::LAST_MODIFIED).cloned();
                let mut download = Self::with(filename, Content::File(Body::new(response.into_body()), length));
                download.last_modified = last_modified;
                Ok(download)
            }
            StatusCode::NOT_FOUND => Err(AppError::not_found("Arquivo não encontrado.")),
            status => {
                tracing::error!(%status, "resposta inesperada ao abrir o arquivo do `Download::file`");
                Err(AppError::internal("não foi possível abrir o arquivo para download"))
            }
        }
    }

    /// Um arquivo de `len` bytes que chega em pedaços por `stream` e é enviado enquanto é lido,
    /// sem juntá-lo na memória, com `Content-Length: len`. Serve para conteúdo que não está
    /// num caminho do disco, como o de `ctx.storage().download(..)` (ADR 0434).
    ///
    /// Se o `stream` falhar ou entregar menos que `len` bytes, a conexão é encerrada no meio do
    /// envio (o `200` já foi): o cliente vê o download incompleto, nunca um arquivo truncado
    /// como se estivesse inteiro.
    pub fn stream<S, E>(filename: &str, len: u64, stream: S) -> Self
    where
        S: futures_core::Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<axum::BoxError>,
    {
        Self::with(filename, Content::File(Body::from_stream(stream), Some(HeaderValue::from(len))))
    }

    /// O trecho `part` (inclusive nas duas pontas) de um arquivo de `total` bytes, em `206`
    /// com `Content-Range` e `Accept-Ranges: bytes`. `stream` entrega só os bytes do trecho.
    /// Para chegar aqui a partir do `Range` da requisição, use [`ByteRange::resolve`](crate::ByteRange::resolve);
    /// do storage, `ctx.storage().download_range(..)` faz tudo (ADR 0436).
    pub fn partial<S, E>(filename: &str, total: u64, part: std::ops::RangeInclusive<u64>, stream: S) -> Self
    where
        S: futures_core::Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<axum::BoxError>,
    {
        let (start, end) = part.into_inner();
        let mut download = Self::with(filename, Content::Partial(Body::from_stream(stream), start, end, total));
        download.accept_ranges = true;
        download
    }

    /// `416` para um trecho que começa depois do fim de um arquivo de `total` bytes, com
    /// `Content-Range: bytes */total` para o cliente saber o tamanho.
    pub fn range_not_satisfiable(filename: &str, total: u64) -> Self {
        let mut download = Self::with(filename, Content::Unsatisfiable(total));
        download.accept_ranges = true;
        download
    }

    /// Anuncia `Accept-Ranges: bytes`: o cliente pode pedir trechos desta URL para retomar o
    /// download. Use só quando a action de fato responde ao `Range` (ADR 0436).
    #[must_use]
    pub fn accept_ranges(mut self) -> Self {
        self.accept_ranges = true;
        self
    }

    fn with(filename: &str, content: Content) -> Self {
        Self {
            filename: clean(filename),
            content_type: "application/octet-stream".to_owned(),
            content,
            last_modified: None,
            revalidate: false,
            accept_ranges: false,
        }
    }

    /// Deixa o navegador guardar uma cópia e conferir com o servidor antes de reusá-la:
    /// `Cache-Control: private, no-cache` em vez de `no-store`. Com o `Last-Modified` do
    /// [`Download::file`] ou um `ETag`, a próxima requisição recebe `304` sem corpo se o arquivo
    /// não mudou (ADR 0330 e ADR 0163).
    ///
    /// Use só para arquivos que o próprio usuário pode rever: `private` mantém a cópia fora de
    /// caches compartilhados, mas ela fica no disco do navegador. O padrão, `no-store`, não deixa
    /// cópia nenhuma.
    ///
    /// ```ignore
    /// Ok(Download::file("manual.pdf", "public/manual.pdf").await?.revalidate())
    /// ```
    #[must_use]
    pub fn revalidate(mut self) -> Self {
        self.revalidate = true;
        self
    }

    /// Põe o `Last-Modified` na resposta, como o [`Download::file`] faz com a data do arquivo.
    /// Com [`revalidate`](Self::revalidate), a requisição seguinte com `If-Modified-Since` igual
    /// ou posterior recebe `304` sem corpo (ADR 0435).
    #[must_use]
    pub fn last_modified(mut self, at: crate::LastModified) -> Self {
        self.last_modified = HeaderValue::from_str(&at.to_string()).ok();
        self
    }

    /// Troca o `Content-Type` (`text/csv; charset=utf-8`). Um valor que não cabe num cabeçalho
    /// vira `500` na resposta.
    #[must_use]
    pub fn content_type(mut self, content_type: &str) -> Self {
        content_type.clone_into(&mut self.content_type);
        self
    }

    /// O `Content-Disposition: attachment` de `filename`, limpo como o de um `Download`: sem
    /// diretórios, sem controles e com o nome não ASCII também no `filename*`. Serve para quem
    /// pede o cabeçalho a outro servidor, como numa URL pré-assinada do bucket (ADR 0449).
    pub fn content_disposition(filename: &str) -> String {
        attachment_disposition(&clean(filename))
    }

    /// O nome do arquivo, já limpo.
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// O `Content-Disposition`.
    fn disposition(&self) -> String {
        attachment_disposition(&self.filename)
    }
}

/// `attachment` com o nome já limpo por [`clean`]: em ASCII no `filename` e, se o nome tiver
/// outros caracteres, também no `filename*` da RFC 8187. Só ASCII visível, espaço e `%XX`.
pub(crate) fn attachment_disposition(filename: &str) -> String {
    let ascii: String =
        filename.chars().map(|c| if c.is_ascii() && !matches!(c, '"' | '\\' | '%') { c } else { '_' }).collect();
    let mut out = format!("attachment; filename=\"{ascii}\"");
    if ascii != filename {
        out.push_str("; filename*=UTF-8''");
        for b in filename.bytes() {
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
        let mut response = match self.content {
            Content::Memory(bytes) => (StatusCode::OK, bytes).into_response(),
            Content::File(body, length) => {
                let mut response = Response::new(body);
                if let Some(length) = length {
                    response.headers_mut().insert(header::CONTENT_LENGTH, length);
                }
                response
            }
            Content::Partial(body, start, end, total) => {
                let mut response = Response::new(body);
                *response.status_mut() = StatusCode::PARTIAL_CONTENT;
                let length = end.saturating_sub(start).saturating_add(1);
                let headers = response.headers_mut();
                headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
                if let Ok(range) = HeaderValue::try_from(format!("bytes {start}-{end}/{total}")) {
                    headers.insert(header::CONTENT_RANGE, range);
                }
                response
            }
            Content::Unsatisfiable(total) => {
                let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                if let Ok(range) = HeaderValue::try_from(format!("bytes */{total}")) {
                    response.headers_mut().insert(header::CONTENT_RANGE, range);
                }
                response
            }
        };
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, content_type);
        headers.insert(header::CONTENT_DISPOSITION, disposition);
        if let Some(last_modified) = self.last_modified {
            headers.insert(header::LAST_MODIFIED, last_modified);
        }
        if self.accept_ranges {
            headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        }
        let cache = if self.revalidate { "private, no-cache" } else { "no-store" };
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        response
    }
}

/// Só o nome (sem diretórios), sem controles e com até [`MAX_NAME`] caracteres; `download`
/// quando nada sobra ou sobra só `.`/`..`.
pub(crate) fn clean(filename: &str) -> String {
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

    #[tokio::test]
    async fn a_streamed_download_sends_its_length_and_chunks_in_order() {
        struct Two(Vec<Bytes>);
        impl futures_core::Stream for Two {
            type Item = Result<Bytes, std::io::Error>;
            fn poll_next(
                mut self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Option<Self::Item>> {
                std::task::Poll::Ready((!self.0.is_empty()).then(|| Ok(self.0.remove(0))))
            }
        }
        let chunks = Two(vec![Bytes::from_static(b"id\n"), Bytes::from_static(b"1\n")]);
        let res = Download::stream("a.csv", 5, chunks).into_response();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_LENGTH], "5");
        assert_eq!(res.headers()[header::CONTENT_DISPOSITION], "attachment; filename=\"a.csv\"");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"id\n1\n");
    }

    #[tokio::test]
    async fn partial_and_unsatisfiable_answers_carry_content_range() {
        struct One(Option<Bytes>);
        impl futures_core::Stream for One {
            type Item = Result<Bytes, std::io::Error>;
            fn poll_next(
                mut self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Option<Self::Item>> {
                std::task::Poll::Ready(self.0.take().map(Ok))
            }
        }
        let res = Download::partial("a.bin", 100, 10..=14, One(Some(Bytes::from_static(b"abcde")))).into_response();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(res.headers()[header::CONTENT_RANGE], "bytes 10-14/100");
        assert_eq!(res.headers()[header::CONTENT_LENGTH], "5");
        assert_eq!(res.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(&axum::body::to_bytes(res.into_body(), 64).await.unwrap()[..], b"abcde");

        let res = Download::range_not_satisfiable("a.bin", 100).into_response();
        assert_eq!(res.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(res.headers()[header::CONTENT_RANGE], "bytes */100");
        assert!(axum::body::to_bytes(res.into_body(), 64).await.unwrap().is_empty());

        let plain = Download::new("a.txt", "x").into_response();
        assert!(plain.headers().get(header::ACCEPT_RANGES).is_none(), "só quem atende ao `Range` anuncia");
        let announced = Download::new("a.txt", "x").accept_ranges().into_response();
        assert_eq!(announced.headers()[header::ACCEPT_RANGES], "bytes");
    }

    #[test]
    fn last_modified_goes_into_the_response() {
        let at = crate::LastModified::from_unix_secs(784_111_777).unwrap();
        let res = Download::new("a.txt", "x").last_modified(at).into_response();
        assert_eq!(res.headers()[header::LAST_MODIFIED], "Sun, 06 Nov 1994 08:49:37 GMT");
        assert!(Download::new("a.txt", "x").into_response().headers().get(header::LAST_MODIFIED).is_none());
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

    /// Lê o corpo quadro a quadro: (bytes, quantos quadros).
    async fn frames(body: Body) -> (Vec<u8>, usize) {
        use axum::body::HttpBody as _;
        let mut body = std::pin::pin!(body);
        let (mut out, mut count) = (Vec::new(), 0);
        while let Some(frame) = std::future::poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            out.extend_from_slice(&frame.unwrap().into_data().unwrap());
            count += 1;
        }
        (out, count)
    }

    #[tokio::test]
    async fn a_file_is_sent_in_chunks_with_its_length_and_the_same_headers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("grande.bin");
        let data: Vec<u8> = (0..200_000u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
        std::fs::write(&path, &data).unwrap();

        let res = Download::file("backup ç.bin", &path).await.unwrap().into_response();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_LENGTH], "200000");
        assert_eq!(res.headers()[header::CONTENT_TYPE], "application/octet-stream", "não o tipo adivinhado");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            res.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .contains("filename*=UTF-8''backup%20%C3%A7.bin")
        );
        let (body, count) = frames(res.into_body()).await;
        assert_eq!(body, data);
        assert!(count > 1, "em blocos, não inteiro na memória: {count} quadro(s)");
    }

    #[tokio::test]
    async fn missing_files_directories_and_parent_paths_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let missing = Download::file("x", dir.path().join("nao-existe")).await.unwrap_err().into_response();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        let folder = Download::file("x", dir.path()).await.unwrap_err().into_response();
        assert_eq!(folder.status(), StatusCode::NOT_FOUND);
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        let sneaky = dir.path().join("sub").join("..").join("a.txt");
        let parent = Download::file("x", sneaky).await.unwrap_err().into_response();
        assert_eq!(parent.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
