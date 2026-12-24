//! Leitura em pedaços: [`StoredFile`] e [`ObjectStream`] (ADR 0434).

use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use tokio::io::{AsyncRead, ReadBuf};

/// Tamanho de cada pedaço lido do disco.
const CHUNK_BYTES: usize = 64 * 1024;

/// Um arquivo aberto por [`Storage::open`](crate::Storage::open): o tamanho e os pedaços,
/// lidos enquanto são consumidos.
#[derive(Debug)]
pub struct StoredFile {
    len: u64,
    modified: Option<std::time::SystemTime>,
    chunks: ObjectStream,
}

impl StoredFile {
    pub(crate) fn disk(file: tokio::fs::File, len: u64, modified: Option<std::time::SystemTime>) -> Self {
        Self { len, modified, chunks: ObjectStream(Inner::Disk { file, remaining: len, buf: vec![0; CHUNK_BYTES] }) }
    }

    /// O arquivo já inteiro na memória: o do serviço `memory` ou o lido do `s3`.
    pub(crate) fn memory(bytes: Bytes, modified: Option<std::time::SystemTime>) -> Self {
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Self { len, modified, chunks: ObjectStream(Inner::Memory(Some(bytes).filter(|b| !b.is_empty()))) }
    }

    /// O tamanho em bytes, conferido na abertura.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// A data da última gravação: a de modificação do arquivo no `disk`, a do `put` no
    /// `memory`. `None` se o sistema de arquivos não a informa.
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        self.modified
    }

    /// Se o arquivo está vazio.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Um objeto do `s3` lido aos pedaços (ADR 0444): o `GET` sai na primeira leitura, na versão
    /// do `HEAD` que informou `len` e `modified`.
    pub(crate) fn remote(fetch: Fetch, len: u64, modified: Option<std::time::SystemTime>) -> Self {
        let idle = fetch.s3.idle_timeout();
        let remote =
            Remote { fetch: Some(fetch), range: None, request: None, body: None, timer: None, idle, remaining: len };
        Self { len, modified, chunks: ObjectStream(Inner::Remote(remote)) }
    }

    /// Só os bytes de `part` (inclusive nas duas pontas, já dentro do tamanho): o `disk`
    /// posiciona o arquivo no começo do trecho, sem ler o que vem antes, e o `s3` pede só o
    /// trecho ao bucket (`Range`).
    pub(crate) async fn into_range(self, part: std::ops::RangeInclusive<u64>) -> std::io::Result<ObjectStream> {
        let (start, end) = part.into_inner();
        let count = end.saturating_sub(start).saturating_add(1);
        match self.chunks.0 {
            Inner::Disk { mut file, buf, .. } => {
                use tokio::io::AsyncSeekExt as _;
                file.seek(std::io::SeekFrom::Start(start)).await?;
                Ok(ObjectStream(Inner::Disk { file, remaining: count, buf }))
            }
            Inner::Memory(bytes) => {
                let bytes = bytes.unwrap_or_default();
                let from = usize::try_from(start).unwrap_or(usize::MAX).min(bytes.len());
                let to = usize::try_from(end).map_or(bytes.len(), |e| e.saturating_add(1).min(bytes.len()));
                Ok(ObjectStream(Inner::Memory(Some(bytes.slice(from..to.max(from))).filter(|b| !b.is_empty()))))
            }
            Inner::Remote(mut remote) => {
                remote.range = Some((start, end));
                remote.remaining = count;
                Ok(ObjectStream(Inner::Remote(remote)))
            }
        }
    }

    /// Os pedaços do arquivo, para um corpo de resposta ou outro `Stream`.
    pub fn into_stream(self) -> ObjectStream {
        self.chunks
    }
}

/// Os pedaços de um [`StoredFile`]: um `Stream` de `Result<Bytes, std::io::Error>` que entrega
/// exatamente o tamanho conferido na abertura.
///
/// O `disk` lê do arquivo aberto, que a gravação atômica nunca altera no lugar: um `put` na
/// mesma chave durante a leitura troca o arquivo da chave, e este continua lendo o antigo
/// inteiro. Um arquivo encurtado por fora no meio da leitura termina em erro
/// `UnexpectedEof`, nunca em sucesso com menos bytes.
#[derive(Debug)]
pub struct ObjectStream(Inner);

#[derive(Debug)]
enum Inner {
    Disk { file: tokio::fs::File, remaining: u64, buf: Vec<u8> },
    Memory(Option<Bytes>),
    Remote(Remote),
}

/// O que pedir ao bucket na primeira leitura de um objeto do `s3`.
pub(crate) struct Fetch {
    pub s3: std::sync::Arc<crate::s3::S3>,
    pub key: crate::StorageKey,
    /// A versão do `HEAD`, mandada no `If-Match`.
    pub etag: Option<String>,
}

type Request = Pin<Box<dyn Future<Output = Result<hyper::body::Incoming, std::io::ErrorKind>> + Send>>;

/// O corpo de um objeto do `s3`: o pedido ainda não feito, o pedido em andamento ou o corpo,
/// lido com um prazo de inatividade a cada pedaço.
struct Remote {
    fetch: Option<Fetch>,
    range: Option<(u64, u64)>,
    request: Option<Request>,
    body: Option<hyper::body::Incoming>,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
    idle: std::time::Duration,
    remaining: u64,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote").field("range", &self.range).field("remaining", &self.remaining).finish()
    }
}

impl Remote {
    /// Encerra a leitura: nenhum pedaço depois de um erro.
    fn fail(&mut self, kind: std::io::ErrorKind) -> Poll<Option<Result<Bytes, std::io::Error>>> {
        self.remaining = 0;
        self.body = None;
        self.request = None;
        Poll::Ready(Some(Err(kind.into())))
    }

    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<Bytes, std::io::Error>>> {
        use hyper::body::Body as _;
        loop {
            if self.remaining == 0 {
                return Poll::Ready(None);
            }
            if let Some(body) = &mut self.body {
                match Pin::new(body).poll_frame(cx) {
                    Poll::Ready(Some(Ok(frame))) => {
                        let Ok(data) = frame.into_data() else { continue };
                        let got = u64::try_from(data.len()).unwrap_or(u64::MAX);
                        if got > self.remaining {
                            return self.fail(std::io::ErrorKind::InvalidData);
                        }
                        self.remaining -= got;
                        if let Some(timer) = &mut self.timer {
                            timer.as_mut().reset(tokio::time::Instant::now() + self.idle);
                        }
                        if data.is_empty() {
                            continue;
                        }
                        return Poll::Ready(Some(Ok(data)));
                    }
                    Poll::Ready(Some(Err(_))) => return self.fail(std::io::ErrorKind::ConnectionAborted),
                    // O corpo acabou antes do tamanho do `HEAD`: erro, nunca sucesso com menos bytes.
                    Poll::Ready(None) => return self.fail(std::io::ErrorKind::UnexpectedEof),
                    Poll::Pending => {
                        let idle = self.idle;
                        let timer = self.timer.get_or_insert_with(|| Box::pin(tokio::time::sleep(idle)));
                        if timer.as_mut().poll(cx).is_ready() {
                            return self.fail(std::io::ErrorKind::TimedOut);
                        }
                        return Poll::Pending;
                    }
                }
            }
            if self.request.is_none() {
                let Some(fetch) = self.fetch.take() else { return Poll::Ready(None) };
                let range = self.range;
                self.request =
                    Some(Box::pin(async move { fetch.s3.fetch(&fetch.key, range, fetch.etag.as_deref()).await }));
            }
            if let Some(request) = &mut self.request {
                match request.as_mut().poll(cx) {
                    Poll::Ready(Ok(body)) => {
                        self.request = None;
                        self.body = Some(body);
                    }
                    Poll::Ready(Err(kind)) => return self.fail(kind),
                    Poll::Pending => return Poll::Pending,
                }
            }
        }
    }
}

impl futures_core::Stream for ObjectStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.get_mut().0 {
            Inner::Memory(bytes) => Poll::Ready(bytes.take().map(Ok)),
            Inner::Remote(remote) => remote.poll_next(cx),
            Inner::Disk { file, remaining, buf } => {
                if *remaining == 0 {
                    return Poll::Ready(None);
                }
                let want = usize::try_from(*remaining).map_or(buf.len(), |r| r.min(buf.len()));
                let Some(window) = buf.get_mut(..want) else {
                    return Poll::Ready(None);
                };
                let mut read = ReadBuf::new(window);
                match Pin::new(file).poll_read(cx, &mut read) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Err(e)) => {
                        *remaining = 0;
                        Poll::Ready(Some(Err(e)))
                    }
                    Poll::Ready(Ok(())) if read.filled().is_empty() => {
                        *remaining = 0;
                        Poll::Ready(Some(Err(std::io::ErrorKind::UnexpectedEof.into())))
                    }
                    Poll::Ready(Ok(())) => {
                        let chunk = Bytes::copy_from_slice(read.filled());
                        let got = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
                        *remaining = remaining.saturating_sub(got);
                        Poll::Ready(Some(Ok(chunk)))
                    }
                }
            }
        }
    }
}
