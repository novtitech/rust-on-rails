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

    /// Só os bytes de `part` (inclusive nas duas pontas, já dentro do tamanho): o `disk`
    /// posiciona o arquivo no começo do trecho, sem ler o que vem antes.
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
}

impl futures_core::Stream for ObjectStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.get_mut().0 {
            Inner::Memory(bytes) => Poll::Ready(bytes.take().map(Ok)),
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
