//! Arquivos guardados pela aplicação (ADR 0431): `.storage()` no boot, `ctx.storage()` nas
//! actions e nos jobs, chaves validadas ([`StorageKey`]) e os serviços `disk` e `memory`.
//!
//! ```ignore
//! use rors::storage::{CtxStorageExt as _, StorageKey};
//!
//! let key = StorageKey::generate("relatorios")?;
//! ctx.storage().put(&key, csv.into_bytes()).await?;
//! let de_volta = ctx.storage().get(&key).await?; // Option<Bytes>
//! ```

mod disk;
mod key;
mod kind;
mod object;
mod s3;
mod sigv4;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use bytes::Bytes;
use rors_core::{Config, Ctx, Services};

pub use key::{MAX_KEY_BYTES, StorageKey};
pub use kind::FileKind;
pub use object::{ObjectStream, StoredFile};

/// Maior valor aceito em `storage.max_object_bytes`: 5 GiB.
pub const MAX_OBJECT_BYTES_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

/// Erro do serviço de arquivos.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StorageError {
    /// `[storage]` inválida (`RORS-STOR-001`); a aplicação não sobe.
    #[error("[RORS-STOR-001] {0}")]
    Config(String),
    /// Chave fora do formato (`RORS-STOR-002`).
    #[error(
        "[RORS-STOR-002] chave de arquivo inválida: {0}; use `StorageKey::generate(\"prefixo\")` ou segmentos com \
         letras ASCII, dígitos, `.`, `_` e `-`"
    )]
    InvalidKey(String),
    /// Arquivo acima de `storage.max_object_bytes` (`RORS-STOR-003`).
    /// Em [`Storage::put_stream`], `size` é o que já tinha chegado quando o limite estourou.
    #[error(
        "[RORS-STOR-003] o arquivo `{key}` passa de `storage.max_object_bytes` ({limit} bytes): {size} bytes; \
         nada foi gravado"
    )]
    TooLarge { key: String, size: u64, limit: u64 },
    /// O serviço falhou (`RORS-STOR-004`). A mensagem leva a chave, nunca o caminho no disco.
    #[error("[RORS-STOR-004] não foi possível {action} o arquivo `{key}`: {kind}")]
    Io { action: &'static str, key: String, kind: std::io::ErrorKind },
    /// O serviço falhou ao listar os arquivos de um prefixo em [`Storage::list`] (`RORS-STOR-004`,
    /// como as outras falhas do serviço).
    #[error("[RORS-STOR-004] não foi possível listar os arquivos de `{prefix}`: {kind}")]
    List { prefix: String, kind: std::io::ErrorKind },
    /// No `disk`, a pasta do prefixo passou de [`MAX_LIST_SCAN`] entradas em [`Storage::list`]
    /// (`RORS-STOR-004`): liste por prefixos menores.
    #[error(
        "[RORS-STOR-004] a pasta de `{prefix}` passou de {MAX_LIST_SCAN} entradas; liste por prefixos menores \
         (por exemplo, a pasta de cada usuário)"
    )]
    ListTooLarge { prefix: String },
    /// A origem de [`Storage::put_stream`] falhou antes do fim, por exemplo o cliente que
    /// desconectou no meio do upload (`RORS-STOR-006`). Nada foi gravado; o erro da origem fica
    /// em [`std::error::Error::source`], fora da mensagem.
    #[error("[RORS-STOR-006] a origem do arquivo `{key}` falhou antes do fim; nada foi gravado")]
    Source {
        key: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// Prazo de URL pré-assinada fora de 1 segundo a 7 dias (`RORS-STOR-007`).
    #[error(
        "[RORS-STOR-007] o prazo da URL pré-assinada precisa estar entre 1 segundo e 7 dias (o máximo da assinatura \
         do S3): {secs} s; para links mais longos, sirva o arquivo pela action com `download`"
    )]
    UrlExpiry { secs: u64 },
}

/// O serviço de arquivos registrado por `.storage()`.
pub struct Storage {
    backend: Backend,
    max_object_bytes: u64,
}

enum Backend {
    Disk(disk::Disk),
    /// O conteúdo e a hora do `put`, que faz as vezes da data de modificação do disco.
    Memory(Mutex<BTreeMap<StorageKey, (Bytes, SystemTime)>>),
    /// Um bucket do AWS S3 ou compatível (ADR 0443).
    S3(Arc<s3::S3>),
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let service = match self.backend {
            Backend::Disk(_) => "disk",
            Backend::Memory(_) => "memory",
            Backend::S3(_) => "s3",
        };
        f.debug_struct("Storage").field("service", &service).field("max_object_bytes", &self.max_object_bytes).finish()
    }
}

impl Storage {
    /// Monta o serviço de `[storage]`, criando a pasta do `disk`.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-001`: serviço desconhecido, `memory` fora de `development` e `test`, `root`
    /// vazia ou com `..`, pasta que não pode ser criada ou limite fora da faixa.
    pub fn from_config(config: &Config) -> Result<Self, StorageError> {
        let section = &config.framework().storage;
        if !(1..=MAX_OBJECT_BYTES_LIMIT).contains(&section.max_object_bytes) {
            return Err(StorageError::Config(format!(
                "`storage.max_object_bytes = {}` precisa ficar entre 1 e {MAX_OBJECT_BYTES_LIMIT} (5 GiB)",
                section.max_object_bytes
            )));
        }
        let backend = match section.service.as_str() {
            "disk" => Backend::Disk(disk::Disk::open(config.root(), &section.root)?),
            "s3" => {
                if let Some(warning) = s3_memory_warning(section.max_object_bytes) {
                    tracing::warn!("{warning}");
                }
                Backend::S3(Arc::new(s3::S3::from_section(&section.s3, config.env(), config.root())?))
            }
            "memory" if matches!(config.env(), "development" | "test") => Backend::Memory(Mutex::default()),
            "memory" => {
                return Err(StorageError::Config(format!(
                    "`storage.service = \"memory\"` perde os arquivos ao reiniciar e só vale em `development` e `test` \
                     (ambiente `{}`); use `disk`",
                    config.env()
                )));
            }
            other => {
                return Err(StorageError::Config(format!(
                    "`storage.service = \"{other}\"` não existe; use `disk`, `s3` ou `memory`"
                )));
            }
        };
        Ok(Self { backend, max_object_bytes: section.max_object_bytes })
    }

    /// O maior arquivo aceito, em bytes.
    pub fn max_object_bytes(&self) -> u64 {
        self.max_object_bytes
    }

    /// Guarda `bytes` em `key`, substituindo o que houver. A gravação é atômica: quem lê vê o
    /// arquivo antigo ou o novo inteiro, nunca um pedaço. Devolve o tamanho gravado.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` acima de `storage.max_object_bytes`, sem gravar nada; `RORS-STOR-004` se
    /// o serviço falhar.
    pub async fn put(&self, key: &StorageKey, bytes: impl Into<Bytes>) -> Result<u64, StorageError> {
        let bytes = bytes.into();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.check_size(key, size)?;
        match &self.backend {
            Backend::Disk(disk) => disk.put(key, &bytes).await?,
            Backend::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone(), (bytes, SystemTime::now()));
            }
            Backend::S3(s3) => s3.put(key, bytes).await?,
        }
        Ok(size)
    }

    /// Guarda em `key` os pedaços de `chunks` à medida que chegam, sem juntar o arquivo inteiro
    /// na memória do `disk`: serve para gravar o corpo de uma requisição
    /// (`body.into_data_stream()`). O limite é conferido a cada pedaço, e a gravação é atômica
    /// como a de [`put`](Self::put). Devolve o tamanho gravado.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` ao passar de `storage.max_object_bytes`, `RORS-STOR-006` se a origem
    /// falhar e `RORS-STOR-004` se o serviço falhar. Em todos, nada é gravado e o arquivo que já
    /// existia em `key` continua intacto.
    pub async fn put_stream<S, E>(&self, key: &StorageKey, chunks: S) -> Result<u64, StorageError>
    where
        S: futures_core::Stream<Item = Result<Bytes, E>> + Send,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let mut chunks = std::pin::pin!(chunks);
        let mut source = ChunkSource { key, limit: self.max_object_bytes, received: 0 };
        match &self.backend {
            Backend::Disk(disk) => {
                let mut pending = disk.begin(key).await?;
                while let Some(chunk) = source.next(chunks.as_mut()).await? {
                    pending.write(&chunk).await?;
                }
                pending.commit().await?;
                Ok(source.received)
            }
            Backend::Memory(map) => {
                let mut whole = bytes::BytesMut::new();
                while let Some(chunk) = source.next(chunks.as_mut()).await? {
                    whole.extend_from_slice(&chunk);
                }
                map.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), (whole.freeze(), SystemTime::now()));
                Ok(source.received)
            }
            Backend::S3(s3) => {
                put_stream_s3(s3, key, &mut source, chunks.as_mut()).await?;
                Ok(source.received)
            }
        }
    }

    /// Guarda uma parte de formulário (`Multipart`) numa chave nova sob `prefix`
    /// (`<prefix>/<uuid v7>`), em *streaming*, e devolve o [`Upload`] com a chave para gravar
    /// no Record (ADR 0438).
    ///
    /// Valem os dois limites: o `body_limit` da action para o corpo inteiro e
    /// `storage.max_object_bytes` para o arquivo. O nome e o tipo informados pelo cliente vêm
    /// no `Upload` só para mostrar. Do nome, a chave leva só a extensão, quando ela tem de 1 a 10
    /// letras ou dígitos ASCII (`Contrato.PDF` dá `<prefix>/<uuid v7>.pdf`), para o download
    /// sair com um nome útil (ADR 0440).
    ///
    /// Aceita qualquer conteúdo; o `kind` do `Upload` diz o tipo reconhecido pelos primeiros
    /// bytes, depois de gravado. Para aceitar só alguns tipos, use
    /// [`put_upload_as`](Self::put_upload_as), que recusa antes de gravar (ADR 0456).
    ///
    /// ```ignore
    /// while let Some(part) = form.next_part().await? {
    ///     if part.name() == Some("contract") {
    ///         let upload = ctx.storage().put_upload("contratos", part).await?;
    ///         lease.contract_key = upload.key.to_string();
    ///     }
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `413` acima de um dos limites; `400` para upload interrompido ou malformado; `500` se o
    /// serviço falhar ou `prefix` não for um prefixo de chave válido (o `RORS-STOR-*` vai para
    /// o log). Em todos, nada é gravado.
    pub async fn put_upload(&self, prefix: &str, part: rors_web::Part<'_>) -> Result<Upload, rors_web::AppError> {
        self.receive(prefix, part, None, "Storage::put_upload").await
    }

    /// O [`put_upload`](Self::put_upload) que só aceita os tipos de `accept`, conferidos pelos
    /// primeiros bytes do arquivo, e não pelo nome nem pelo `Content-Type` do cliente (ADR 0456).
    ///
    /// O arquivo de outro tipo, ou de tipo não reconhecido (texto, SVG, HTML), é recusado antes
    /// de gravar qualquer byte. A chave leva a extensão do tipo reconhecido (`Foto.PNG` com
    /// conteúdo JPEG dá `<prefix>/<uuid v7>.jpg`), para o download sair com o nome certo.
    ///
    /// ```ignore
    /// let upload = ctx.storage().put_upload_as("contratos", part, &[FileKind::Pdf]).await?;
    /// ```
    ///
    /// # Errors
    ///
    /// `415` (`RORS-WEB-415`) para um tipo fora de `accept`, com os tipos aceitos na mensagem;
    /// os demais, como no `put_upload`.
    pub async fn put_upload_as(
        &self,
        prefix: &str,
        part: rors_web::Part<'_>,
        accept: &[FileKind],
    ) -> Result<Upload, rors_web::AppError> {
        self.receive(prefix, part, Some(accept), "Storage::put_upload_as").await
    }

    /// Lê os primeiros bytes da parte, reconhece o tipo, confere `accept` e grava o arquivo
    /// inteiro (os bytes lidos e o resto) numa chave nova.
    async fn receive(
        &self,
        prefix: &str,
        part: rors_web::Part<'_>,
        accept: Option<&[FileKind]>,
        operation: &'static str,
    ) -> Result<Upload, rors_web::AppError> {
        let file_name = part.file_name();
        let content_type = part.content_type().map(str::to_owned);
        let mut part = std::pin::pin!(part);
        let head = read_head(part.as_mut()).await.map_err(|e| source_failed(&e))?;
        let kind = FileKind::detect(head.signature().as_slice());
        let key = match accept {
            Some(accept) => {
                let Some(kind) = kind.filter(|kind| accept.contains(kind)) else {
                    return Err(not_accepted(accept));
                };
                upload_key_with(prefix, Some(kind.extension()))
            }
            None => upload_key(prefix, file_name.as_deref()),
        }
        .map_err(|e| upload_failed(operation, &e))?;
        match self.put_stream(&key, Prefixed { head: head.chunks.into(), eof: head.eof, rest: part }).await {
            Ok(size) => Ok(Upload { key, size, file_name, content_type, kind }),
            Err(StorageError::TooLarge { limit, .. }) => Err(too_large(limit)),
            Err(StorageError::Source { source, .. }) => Err(source_failed(source.as_ref())),
            Err(e) => Err(upload_failed(operation, &e)),
        }
    }

    /// O conteúdo de `key`, ou `None` se não existe.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` para um arquivo acima de `storage.max_object_bytes`; `RORS-STOR-004` se o
    /// serviço falhar.
    pub async fn get(&self, key: &StorageKey) -> Result<Option<Bytes>, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.get(key, self.max_object_bytes).await,
            Backend::Memory(map) => {
                Ok(map.lock().unwrap_or_else(PoisonError::into_inner).get(key).map(|(bytes, _)| bytes.clone()))
            }
            Backend::S3(s3) => Ok(s3.get(key, self.max_object_bytes).await?.map(|(bytes, _)| bytes)),
        }
    }

    /// Abre `key` para ler em pedaços, sem carregar o arquivo inteiro na memória; `None` se não
    /// existe. Para responder a um download, use [`download`](Self::download).
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` para um arquivo acima de `storage.max_object_bytes`; `RORS-STOR-004` se o
    /// serviço falhar.
    pub async fn open(&self, key: &StorageKey) -> Result<Option<StoredFile>, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.open_file(key, self.max_object_bytes).await,
            Backend::Memory(map) => {
                let map = map.lock().unwrap_or_else(PoisonError::into_inner);
                Ok(map.get(key).map(|(bytes, modified)| StoredFile::memory(bytes.clone(), Some(*modified))))
            }
            // O `HEAD` dá o tamanho, a data e a versão; o `GET` sai na primeira leitura, aos
            // pedaços e, num `Range`, só com o trecho (ADR 0444).
            Backend::S3(s3) => {
                let Some(head) = s3.head(key).await? else { return Ok(None) };
                if head.len > self.max_object_bytes {
                    return Err(StorageError::TooLarge {
                        key: key.to_string(),
                        size: head.len,
                        limit: self.max_object_bytes,
                    });
                }
                let fetch = object::Fetch { s3: Arc::clone(s3), key: key.clone(), etag: head.etag };
                Ok(Some(StoredFile::remote(fetch, head.len, head.modified)))
            }
        }
    }

    /// A resposta de download de `key`, enviada em pedaços com `Content-Length`, o nome
    /// `filename` no `Content-Disposition` (limpo por [`Download`](rors_web::Download)) e o
    /// `Last-Modified` do arquivo (ADR 0435). O padrão é `no-store`; com `.revalidate()`, o
    /// navegador guarda uma cópia e recebe `304` enquanto o arquivo não mudar.
    ///
    /// ```ignore
    /// #[action(GET "/relatorios/{id}/arquivo", name = "reports.file")]
    /// pub async fn file(ctx: Ctx, Path(id): Path<ReportId>) -> Result<Download> {
    ///     let report = Report::find(id, &ctx.db()).await?; // a policy confere o dono antes
    ///     ctx.storage().download(&report.file_key()?, &report.file_name).await
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `404` se `key` não existe; `500` se o serviço falhar ou o arquivo passar do limite (o
    /// `RORS-STOR-*` vai para o log, não para a resposta).
    pub async fn download(&self, key: &StorageKey, filename: &str) -> Result<rors_web::Download, rors_web::AppError> {
        match self.open(key).await {
            Ok(Some(file)) => {
                let modified = file.modified().and_then(rors_web::LastModified::from_system_time);
                let download = rors_web::Download::stream(filename, file.len(), file.into_stream());
                Ok(match modified {
                    Some(at) => download.last_modified(at),
                    None => download,
                })
            }
            Ok(None) => Err(rors_web::AppError::not_found("Arquivo não encontrado.")),
            Err(e) => Err(download_failed(&e)),
        }
    }

    /// Como [`download`](Self::download), atendendo ao `Range` da requisição (`Option<ByteRange>`
    /// na action) para retomar downloads (ADR 0436):
    /// - sem `range`, ou com `If-Range` que não é a data do arquivo: o arquivo inteiro (`200`);
    /// - com um trecho dentro do arquivo: só ele, em `206` com `Content-Range`, lendo do disco a
    ///   partir do começo do trecho ou pedindo só o trecho ao bucket do `s3` (ADR 0444);
    /// - com um trecho que começa depois do fim: `416` com `Content-Range: bytes */tamanho`.
    ///
    /// Todas as respostas anunciam `Accept-Ranges: bytes`.
    ///
    /// ```ignore
    /// #[action(GET "/relatorios/{id}/arquivo", name = "reports.file")]
    /// pub async fn file(ctx: Ctx, Path(id): Path<ReportId>, range: Option<ByteRange>) -> Result<Download> {
    ///     let report = Report::find(id, &ctx.db()).await?; // a policy confere o dono antes
    ///     ctx.storage().download_range(&report.file_key()?, &report.file_name, range.as_ref()).await
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Os mesmos de [`download`](Self::download).
    pub async fn download_range(
        &self,
        key: &StorageKey,
        filename: &str,
        range: Option<&rors_web::ByteRange>,
    ) -> Result<rors_web::Download, rors_web::AppError> {
        let file = match self.open(key).await {
            Ok(Some(file)) => file,
            Ok(None) => return Err(rors_web::AppError::not_found("Arquivo não encontrado.")),
            Err(e) => return Err(download_failed(&e)),
        };
        let modified = file.modified().and_then(rors_web::LastModified::from_system_time);
        let total = file.len();
        let resolution = range.map_or(rors_web::RangeResolution::Full, |r| r.resolve(total, modified));
        let download = match resolution {
            rors_web::RangeResolution::Partial(part) => {
                let chunks = file.into_range(part.clone()).await.map_err(|e| {
                    download_failed(&StorageError::Io { action: "ler", key: key.to_string(), kind: e.kind() })
                })?;
                rors_web::Download::partial(filename, total, part, chunks)
            }
            rors_web::RangeResolution::Unsatisfiable => rors_web::Download::range_not_satisfiable(filename, total),
            _ => rors_web::Download::stream(filename, total, file.into_stream()).accept_ranges(),
        };
        Ok(match modified {
            Some(at) => download.last_modified(at),
            None => download,
        })
    }

    /// Uma URL temporária e assinada para o navegador baixar `key` direto do bucket do `s3`, sem
    /// o arquivo passar pela aplicação (ADR 0449). A resposta do bucket vem como anexo com o nome
    /// `filename` (limpo como o de um [`Download`](rors_web::Download)) e `no-store`. Devolve
    /// `None` nos serviços `disk` e `memory`, que não têm um endereço próprio, e no `s3` aceito
    /// por `storage.s3.allow_insecure_http` sem `storage.s3.public_endpoint`, cujo endereço só
    /// existe na rede interna (ADR 0468): sirva com [`download_range`](Self::download_range).
    /// Com `public_endpoint`, a URL vai para esse endereço, assinada para o host dele (ADR 0472).
    ///
    /// Quem tem a URL baixa o arquivo até ela vencer, sem login. Ela não pode ser revogada antes
    /// do prazo (só trocando as credenciais do bucket), continua valendo se o acesso for retirado
    /// depois, fica no histórico do navegador e mostra ao cliente o id da chave de acesso, a região
    /// e o bucket. Confira o acesso na action antes de gerá-la, use o menor prazo que funciona e
    /// não a guarde nem a registre em log.
    ///
    /// ```ignore
    /// #[action(GET "/relatorios/{id}/arquivo", name = "reports.file")]
    /// pub async fn file(ctx: Ctx, Path(id): Path<ReportId>, range: Option<ByteRange>) -> Result<Response> {
    ///     let report = Report::find(id, &ctx.db()).await?; // a policy confere o dono antes
    ///     let key = report.file_key()?;
    ///     let storage = ctx.storage();
    ///     match storage.presigned_download(&key, &report.file_name, Duration::from_secs(300))? {
    ///         Some(url) => Ok(Redirect::to(&url).into_response()),
    ///         None => Ok(storage.download_range(&key, &report.file_name, range.as_ref()).await?.into_response()),
    ///     }
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `RORS-STOR-007` para um prazo fora de 1 segundo a 7 dias.
    pub fn presigned_download(
        &self,
        key: &StorageKey,
        filename: &str,
        expires: std::time::Duration,
    ) -> Result<Option<String>, StorageError> {
        check_expiry(expires)?;
        let secs = expires.as_secs();
        match &self.backend {
            Backend::Disk(_) | Backend::Memory(_) => Ok(None),
            Backend::S3(s3) if !s3.presigns() => Ok(None),
            Backend::S3(s3) => {
                let disposition = rors_web::Download::content_disposition(filename);
                let response =
                    [("response-cache-control", "no-store"), ("response-content-disposition", disposition.as_str())];
                Ok(Some(s3.presigned_get(key, secs, &response)))
            }
        }
    }

    /// Um envio direto do navegador ao bucket do `s3`, sem o arquivo passar pela aplicação
    /// (ADR 0453): uma chave nova sob `prefix` (com a extensão de `file_name`, como no
    /// [`put_upload`](Self::put_upload)) e uma URL de `PUT` que só aceita exatamente `size`
    /// bytes, com `Content-Type: application/octet-stream`, uma vez só e até `expires`. Devolve
    /// `None` no `disk`, no `memory` e no `s3` só alcançável pela rede interna, sem
    /// `storage.s3.public_endpoint` (ADR 0468 e 0472): receba o arquivo pela action com
    /// `put_upload`.
    ///
    /// O fluxo:
    /// 1. a action confere o acesso e chama `presigned_upload` com o tamanho que o cliente diz;
    /// 2. o navegador faz o `PUT` na `url` com os `headers` devolvidos e o arquivo no corpo. O
    ///    arquivo vai para a área dos pendentes (`.rors-uploads/<chave>` no bucket), nunca para a
    ///    chave final;
    /// 3. a action recebe a `key` de volta, confere o prefixo (`StorageKey::check_in`) e chama
    ///    [`confirm_upload`](Self::confirm_upload), que copia o arquivo para a chave final, antes
    ///    de gravá-la no Record.
    ///
    /// O bucket precisa de uma regra de CORS que aceite `PUT` da origem do app com esses
    /// cabeçalhos e de uma regra de ciclo de vida que apague `.rors-uploads/` depois de um dia:
    /// ela só alcança os envios nunca confirmados. Como no download, quem tem a URL envia até ela
    /// vencer, sem como revogá-la, e ela mostra o id da chave de acesso, a região e o bucket: use
    /// prazos de minutos e limite quantas URLs cada usuário pede (cada uma pode valer
    /// `storage.max_object_bytes` de armazenamento até a limpeza).
    ///
    /// # Errors
    ///
    /// `RORS-STOR-002` para um prefixo inválido, `RORS-STOR-003` para `size` acima de
    /// `storage.max_object_bytes` e `RORS-STOR-007` para um prazo fora de 1 segundo a 7 dias.
    pub fn presigned_upload(
        &self,
        prefix: &str,
        file_name: Option<&str>,
        size: u64,
        expires: std::time::Duration,
    ) -> Result<Option<DirectUpload>, StorageError> {
        let secs = check_expiry(expires)?;
        let key = upload_key(prefix, file_name)?;
        if size > self.max_object_bytes {
            return Err(StorageError::TooLarge { key: key.to_string(), size, limit: self.max_object_bytes });
        }
        match &self.backend {
            Backend::Disk(_) | Backend::Memory(_) => Ok(None),
            Backend::S3(s3) if !s3.presigns() => Ok(None),
            Backend::S3(s3) => {
                let (url, headers) = s3.presigned_put(&key, size, secs);
                let headers = headers.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
                Ok(Some(DirectUpload { key, method: "PUT", url, headers, size }))
            }
        }
    }

    /// Confere um envio direto ([`presigned_upload`](Self::presigned_upload)): o tamanho do
    /// arquivo em `key`, ou `None` se o navegador ainda não o enviou. No `s3`, copia o arquivo
    /// da área dos pendentes para `key` no próprio bucket, presa à versão conferida, e apaga o
    /// pendente; confirmar de novo devolve o tamanho do que já está em `key`. Um pendente acima
    /// de `storage.max_object_bytes` é apagado e recusado. Funciona em todo serviço: no `disk` e
    /// no `memory`, que não têm pendentes, só confere o arquivo em `key`, e um arquivo acima do
    /// limite é recusado sem ser apagado.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` para o arquivo acima do limite (no `s3`, o pendente já foi apagado) e
    /// `RORS-STOR-004` se o serviço falhar.
    pub async fn confirm_upload(&self, key: &StorageKey) -> Result<Option<u64>, StorageError> {
        // Sem lista de tipos, nada é recusado pelo tipo.
        Ok(match self.confirm(key, None).await? {
            Confirmation::Stored { len, .. } => Some(len),
            Confirmation::Missing | Confirmation::Refused => None,
        })
    }

    /// O [`confirm_upload`](Self::confirm_upload) com o tipo pelos primeiros bytes e, com
    /// `accept`, a recusa de outro tipo: no `s3`, o pendente recusado é apagado antes da cópia.
    async fn confirm(&self, key: &StorageKey, accept: Option<&[FileKind]>) -> Result<Confirmation, StorageError> {
        if let Backend::S3(s3) = &self.backend {
            return s3.confirm(key, self.max_object_bytes, accept).await;
        }
        // Fora do `s3` não há área dos pendentes: `key` já é o arquivo final, e um arquivo acima
        // do limite ou de outro tipo é recusado sem ser apagado, como a chave final no `s3`.
        let Some(file) = self.open(key).await? else { return Ok(Confirmation::Missing) };
        let len = file.len();
        let mut stream = std::pin::pin!(file.into_stream());
        let head = read_head(stream.as_mut()).await.map_err(|e| StorageError::Io {
            action: "conferir o tipo",
            key: key.to_string(),
            kind: e.kind(),
        })?;
        let kind = FileKind::detect(head.signature().as_slice());
        if !accepts(accept, kind) {
            return Ok(Confirmation::Refused);
        }
        Ok(Confirmation::Stored { len, kind })
    }

    /// Começa o envio direto de uma action de upload: [`presigned_upload`](Self::presigned_upload)
    /// com os erros já em `AppError` (ADR 0454).
    ///
    /// Devolve `None` no `disk`, no `memory` e no `s3` da rede interna: o cliente envia o arquivo à action de
    /// [`put_upload`](Self::put_upload). Use prazos de minutos: a URL vale até `expires`.
    ///
    /// ```ignore
    /// let upload = ctx.storage().start_direct_upload("contratos", &request, Duration::from_secs(300))?;
    /// Ok(Json(upload))
    /// ```
    ///
    /// # Errors
    ///
    /// `413` para `request.size` acima de `storage.max_object_bytes`; `500` para um prefixo ou
    /// prazo inválido (o `RORS-STOR-*` vai para o log).
    pub fn start_direct_upload(
        &self,
        prefix: &str,
        request: &UploadRequest,
        expires: std::time::Duration,
    ) -> Result<Option<DirectUpload>, rors_web::AppError> {
        match self.presigned_upload(prefix, request.file_name.as_deref(), request.size, expires) {
            Ok(upload) => Ok(upload),
            Err(StorageError::TooLarge { limit, .. }) => Err(too_large(limit)),
            Err(e) => Err(upload_failed("Storage::start_direct_upload", &e)),
        }
    }

    /// Termina o envio direto de uma action de upload: confere que a chave é deste `prefix` e
    /// chama [`confirm_upload`](Self::confirm_upload), com os erros já em `AppError` (ADR 0454).
    ///
    /// Devolve o [`Upload`] com a chave para gravar no Record e o tipo reconhecido pelos
    /// primeiros bytes; o nome e o tipo declarado ficam vazios, porque o arquivo não passou pela
    /// aplicação. Para recusar outro tipo, use [`finish_direct_upload_as`](Self::finish_direct_upload_as).
    ///
    /// # Errors
    ///
    /// `422` para uma chave fora de `prefix/`; `409` se o arquivo ainda não chegou ao serviço;
    /// `413` acima de `storage.max_object_bytes` (o pendente já foi apagado); `500` se o serviço
    /// falhar (o `RORS-STOR-*` vai para o log).
    pub async fn finish_direct_upload(
        &self,
        prefix: &str,
        confirmation: &UploadConfirmation,
    ) -> Result<Upload, rors_web::AppError> {
        let key = StorageKey::check_in(&confirmation.key, prefix)
            .and_then(|()| StorageKey::new(&confirmation.key).map_err(|e| e.to_string()))
            .map_err(|message| rors_web::AppError::validation([("key".to_owned(), vec![message])].into()))?;
        self.finish(key, None, "Storage::finish_direct_upload").await
    }

    /// O [`start_direct_upload`](Self::start_direct_upload) que só aceita os tipos de `accept`
    /// (ADR 0457).
    ///
    /// O arquivo ainda não existe, então o pedido é conferido pela extensão do nome: sem uma
    /// extensão de um tipo aceito, a resposta é `415` antes de assinar. A chave leva a extensão
    /// do tipo (`Foto.JPEG` dá `<prefix>/<uuid v7>.jpg`), e o
    /// [`finish_direct_upload_as`](Self::finish_direct_upload_as) confere o conteúdo.
    ///
    /// # Errors
    ///
    /// `415` (`RORS-WEB-415`) para um nome sem extensão de um tipo aceito; os demais, como no
    /// `start_direct_upload`.
    pub fn start_direct_upload_as(
        &self,
        prefix: &str,
        request: &UploadRequest,
        expires: std::time::Duration,
        accept: &[FileKind],
    ) -> Result<Option<DirectUpload>, rors_web::AppError> {
        let kind = request
            .file_name
            .as_deref()
            .and_then(|name| name.rsplit_once('.'))
            .and_then(|(_, extension)| FileKind::from_extension(extension))
            .filter(|kind| accept.contains(kind))
            .ok_or_else(|| unaccepted_name(accept))?;
        let file_name = format!("arquivo.{}", kind.extension());
        let request = UploadRequest { file_name: Some(file_name), size: request.size };
        self.start_direct_upload(prefix, &request, expires)
    }

    /// O [`finish_direct_upload`](Self::finish_direct_upload) que confere o conteúdo pelos
    /// primeiros bytes (ADR 0457): ele precisa ser do tipo da extensão da chave, que precisa
    /// estar em `accept`. No `s3`, o arquivo recusado é apagado da área dos pendentes antes da
    /// cópia, e a chave final nunca o recebe.
    ///
    /// # Errors
    ///
    /// `415` (`RORS-WEB-415`) para o conteúdo de outro tipo; os demais, como no
    /// `finish_direct_upload`.
    pub async fn finish_direct_upload_as(
        &self,
        prefix: &str,
        confirmation: &UploadConfirmation,
        accept: &[FileKind],
    ) -> Result<Upload, rors_web::AppError> {
        let key = StorageKey::check_in(&confirmation.key, prefix)
            .and_then(|()| StorageKey::new(&confirmation.key).map_err(|e| e.to_string()))
            .map_err(|message| rors_web::AppError::validation([("key".to_owned(), vec![message])].into()))?;
        let expected = key.extension().and_then(FileKind::from_extension).filter(|kind| accept.contains(kind));
        let Some(expected) = expected else { return Err(not_accepted(accept)) };
        let result = self.finish(key, Some(&[expected]), "Storage::finish_direct_upload_as").await;
        result.map_err(|e| if e.code() == "RORS-WEB-415" { not_accepted(accept) } else { e })
    }

    /// Confirma `key` e monta o `Upload`, com os erros em `AppError`.
    async fn finish(
        &self,
        key: StorageKey,
        accept: Option<&[FileKind]>,
        operation: &'static str,
    ) -> Result<Upload, rors_web::AppError> {
        match self.confirm(&key, accept).await {
            Ok(Confirmation::Stored { len, kind }) => {
                Ok(Upload { key, size: len, file_name: None, content_type: None, kind })
            }
            Ok(Confirmation::Missing) => Err(rors_web::AppError::conflict(
                "O arquivo ainda não chegou ao serviço de arquivos: envie-o pela URL antes de confirmar.",
            )),
            Ok(Confirmation::Refused) => Err(not_accepted(accept.unwrap_or_default())),
            Err(StorageError::TooLarge { limit, .. }) => Err(too_large(limit)),
            Err(e) => Err(upload_failed(operation, &e)),
        }
    }

    /// Apaga `key`. Devolve `false` se não existia.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-004` se o serviço falhar.
    pub async fn delete(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.delete(key).await,
            Backend::Memory(map) => Ok(map.lock().unwrap_or_else(PoisonError::into_inner).remove(key).is_some()),
            Backend::S3(s3) => s3.delete(key).await,
        }
    }

    /// Apaga, sem devolver erro, o arquivo de uma chave gravada num registro que deixou de
    /// apontá-la: um `attachment` substituído ou um registro apagado (ADR 0441). A gravação do
    /// registro já aconteceu, e falhar agora não a desfaz. Por isso, uma chave inválida ou uma
    /// falha do serviço vão para o log (`warn`), e o arquivo que sobrar não é servido por ninguém.
    pub async fn discard(&self, key: &str) {
        let result = match StorageKey::new(key) {
            Ok(key) => self.delete(&key).await.map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "não foi possível apagar o arquivo que saiu do registro");
        }
    }

    /// Uma página dos arquivos sob `prefix/` (ou do serviço inteiro, com `""`), em ordem de chave,
    /// depois do cursor `after` e com até `limit` itens (de 1 a [`MAX_LIST_PAGE`]; fora disso, o
    /// mais próximo). A próxima página começa em [`Listing::next`] (ADR 0460).
    ///
    /// Serve para varrer o storage, por exemplo atrás de arquivos que nenhum registro aponta. Um
    /// objeto cuja chave não é uma [`StorageKey`] válida (gravado fora da aplicação) fica de fora,
    /// como a área dos envios diretos ainda não confirmados; por isso uma página do `s3` pode vir
    /// vazia e ainda ter `next`: a varredura termina pelo `next`, nunca pela página vazia. No
    /// `disk`, cada página percorre a pasta do prefixo (sem seguir os links simbólicos que estão
    /// dentro dela) para pôr as chaves em ordem; acima de [`MAX_LIST_SCAN`] entradas,
    /// `RORS-STOR-004`. Um arquivo apagado durante a listagem só fica de fora.
    ///
    /// ```no_run
    /// # async fn varrer(storage: &rors_storage::Storage) -> Result<(), rors_storage::StorageError> {
    /// let mut after = None;
    /// loop {
    ///     let page = storage.list("leases/contract", after.as_deref(), 500).await?;
    ///     for entry in &page.entries {
    ///         println!("{} ({} bytes)", entry.key, entry.size);
    ///     }
    ///     match page.next {
    ///         Some(next) => after = Some(next),
    ///         None => break,
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// `RORS-STOR-002` para um prefixo fora do formato de chave ou um cursor acima de 1024
    /// bytes; `RORS-STOR-004` se o serviço falhar, se a pasta do `disk` for grande demais ou se o
    /// bucket responder uma página fora do formato (ou com um cursor que não avança).
    pub async fn list(&self, prefix: &str, after: Option<&str>, limit: usize) -> Result<Listing, StorageError> {
        if !prefix.is_empty() {
            StorageKey::check(prefix).map_err(|e| StorageError::InvalidKey(format!("o prefixo de `list` {e}")))?;
        }
        if after.is_some_and(|after| after.len() > 2 * MAX_KEY_BYTES) {
            return Err(StorageError::InvalidKey(format!("o cursor `after` passa de {} bytes", 2 * MAX_KEY_BYTES)));
        }
        let limit = limit.clamp(1, MAX_LIST_PAGE);
        let under = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
        match &self.backend {
            Backend::Disk(disk) => {
                let mut entries = disk.list(prefix, after, limit + 1).await?;
                Ok(Listing::page(&mut entries, limit))
            }
            Backend::Memory(map) => {
                let map = map.lock().unwrap_or_else(PoisonError::into_inner);
                let mut entries: Vec<StoredEntry> = map
                    .iter()
                    .filter(|(key, _)| key.as_str().starts_with(&under) && after.is_none_or(|a| key.as_str() > a))
                    .take(limit + 1)
                    .map(|(key, (bytes, modified))| StoredEntry {
                        key: key.clone(),
                        size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                        modified: Some(*modified),
                    })
                    .collect();
                Ok(Listing::page(&mut entries, limit))
            }
            Backend::S3(s3) => {
                let (mut objects, mut truncated) = s3.list(&under, after, limit).await?;
                // A resposta do bucket não é confiável: no máximo `limit` itens, só chaves sob o
                // prefixo e depois do cursor, e um cursor que avança (senão a varredura não acaba).
                if objects.len() > limit {
                    objects.truncate(limit);
                    truncated = true;
                }
                let next = if truncated { objects.last().map(|o| o.key.clone()) } else { None };
                if next
                    .as_deref()
                    .is_some_and(|next| next.len() > 2 * MAX_KEY_BYTES || after.is_some_and(|after| next <= after))
                {
                    return Err(StorageError::List {
                        prefix: prefix.to_owned(),
                        kind: std::io::ErrorKind::InvalidData,
                    });
                }
                let entries = objects
                    .into_iter()
                    .filter(|o| o.key.starts_with(&under) && after.is_none_or(|after| o.key.as_str() > after))
                    .filter_map(|o| {
                        let key = StorageKey::new(&o.key).ok()?;
                        Some(StoredEntry { key, size: o.size, modified: o.modified })
                    })
                    .collect();
                Ok(Listing { entries, next })
            }
        }
    }

    /// Se `key` existe.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-004` se o serviço falhar.
    pub async fn exists(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.exists(key).await,
            Backend::Memory(map) => Ok(map.lock().unwrap_or_else(PoisonError::into_inner).contains_key(key)),
            Backend::S3(s3) => s3.exists(key).await,
        }
    }

    fn check_size(&self, key: &StorageKey, size: u64) -> Result<(), StorageError> {
        if size > self.max_object_bytes {
            return Err(StorageError::TooLarge { key: key.to_string(), size, limit: self.max_object_bytes });
        }
        Ok(())
    }
}

/// Maior página de [`Storage::list`]: o máximo do `ListObjectsV2` do S3.
pub const MAX_LIST_PAGE: usize = 1000;

/// Mais entradas (arquivos e pastas) que [`Storage::list`] percorre numa página do `disk`.
pub const MAX_LIST_SCAN: usize = 1_000_000;

/// Um arquivo listado por [`Storage::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoredEntry {
    /// A chave do arquivo.
    pub key: StorageKey,
    /// O tamanho, em bytes.
    pub size: u64,
    /// A data da última gravação, quando o serviço informa.
    pub modified: Option<SystemTime>,
}

/// Uma página de [`Storage::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    /// Os arquivos da página, em ordem de chave.
    pub entries: Vec<StoredEntry>,
    /// O cursor da próxima página, para passar em `after`, ou `None` na última. Uma página pode
    /// vir sem arquivos e ainda ter `next` (no `s3`, quando só havia objetos que não são chaves
    /// da aplicação): continue até `next` ser `None`.
    pub next: Option<String>,
}

impl Listing {
    /// A página de `limit` itens a partir de até `limit + 1` lidos: o item a mais só diz que há
    /// próxima página, que começa depois do último devolvido.
    fn page(entries: &mut Vec<StoredEntry>, limit: usize) -> Self {
        let more = entries.len() > limit;
        entries.truncate(limit);
        let next = if more { entries.last().map(|e| e.key.to_string()) } else { None };
        Self { entries: std::mem::take(entries), next }
    }
}

/// Um arquivo recebido de um formulário e guardado por [`Storage::put_upload`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Upload {
    /// A chave nova do arquivo, para gravar no Record (`<campo>_key`).
    pub key: StorageKey,
    /// O tamanho gravado, em bytes.
    pub size: u64,
    /// O nome informado pelo cliente, limpo (sem diretórios nem controles); só para mostrar.
    pub file_name: Option<String>,
    /// O `Content-Type` declarado pelo cliente, não conferido contra o conteúdo.
    pub content_type: Option<String>,
    /// O tipo reconhecido pelos primeiros bytes ([`FileKind`]), ou `None` se nenhum bate. No
    /// envio direto, é lido do serviço na confirmação (ADR 0457).
    ///
    /// Só informa: quando ele chega, o arquivo já está gravado, com a extensão do nome enviado.
    /// Para recusar outro tipo antes de gravar, use [`Storage::put_upload_as`] ou, no envio
    /// direto, [`Storage::finish_direct_upload_as`].
    pub kind: Option<FileKind>,
}

/// O resultado da confirmação de um envio direto.
pub(crate) enum Confirmation {
    /// O arquivo não chegou.
    Missing,
    /// O arquivo está na chave final, com o tamanho e o tipo pelos primeiros bytes.
    Stored { len: u64, kind: Option<FileKind> },
    /// O tipo não está na lista: no `s3`, o pendente foi apagado; a chave final nunca é apagada.
    Refused,
}

/// Se o tipo `kind` passa na lista `accept` (`None` aceita tudo, inclusive o não reconhecido).
pub(crate) fn accepts(accept: Option<&[FileKind]>, kind: Option<FileKind>) -> bool {
    accept.is_none_or(|accept| kind.is_some_and(|kind| accept.contains(&kind)))
}

/// O pedido de um envio direto que o cliente manda em JSON à action (ADR 0454).
///
/// Vai para [`Storage::start_direct_upload`]. Campos desconhecidos são recusados.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct UploadRequest {
    /// O nome do arquivo no cliente; a chave leva só a extensão, como no `put_upload`.
    #[serde(default)]
    pub file_name: Option<String>,
    /// O tamanho exato do arquivo, em bytes: o bucket recusa um envio de outro tamanho.
    pub size: u64,
}

/// A chave que o cliente devolve em JSON depois do envio direto (ADR 0454).
///
/// Vai para [`Storage::finish_direct_upload`]. Campos desconhecidos são recusados.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct UploadConfirmation {
    /// A `key` do [`DirectUpload`].
    pub key: String,
}

/// Um envio direto do navegador ao bucket, de [`Storage::presigned_upload`] (ADR 0453). Vai
/// em JSON para o cliente, que faz o `PUT` na `url` com os `headers` e o arquivo no corpo.
#[derive(Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct DirectUpload {
    /// A chave do arquivo, que o cliente devolve à action depois do envio.
    pub key: StorageKey,
    /// Sempre `PUT`.
    pub method: &'static str,
    /// A URL assinada. Quem a tem envia o arquivo até ela vencer: não a registre em log.
    pub url: String,
    /// Os cabeçalhos que o `PUT` precisa levar com esses valores; o `Content-Length` sai do
    /// corpo e precisa ser `size`.
    pub headers: std::collections::BTreeMap<String, String>,
    /// O tamanho que o envio precisa ter, em bytes.
    pub size: u64,
}

/// Sem a `url`, que leva a assinatura: um `Debug` num log não a entrega.
impl std::fmt::Debug for DirectUpload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectUpload")
            .field("key", &self.key)
            .field("method", &self.method)
            .field("url", &"<assinada>")
            .field("headers", &self.headers)
            .field("size", &self.size)
            .finish()
    }
}

/// O acúmulo de uma parte do envio em partes. A capacidade cresce em dobro, mas nunca passa do
/// tamanho da parte: a memória de uma gravação fica em uma parte, sem a sobra do crescimento.
struct PartBuffer {
    bytes: Vec<u8>,
    part_size: usize,
}

impl PartBuffer {
    fn new(part_size: usize) -> Self {
        Self { bytes: Vec::new(), part_size }
    }

    /// Guarda de `chunk` o que cabe na parte e devolve o resto, sem copiá-lo.
    fn fill(&mut self, chunk: Bytes) -> Bytes {
        let room = self.part_size.saturating_sub(self.bytes.len());
        let take = room.min(chunk.len());
        let needed = self.bytes.len().saturating_add(take);
        if needed > self.bytes.capacity() {
            let target = self.bytes.capacity().saturating_mul(2).max(needed).min(self.part_size);
            self.bytes.reserve_exact(target.saturating_sub(self.bytes.len()));
        }
        self.bytes.extend_from_slice(chunk.get(..take).unwrap_or_default());
        chunk.slice(take..)
    }

    fn is_full(&self) -> bool {
        self.bytes.len() >= self.part_size
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// A parte acumulada, sem cópia; o acúmulo recomeça vazio.
    fn take(&mut self) -> Bytes {
        Bytes::from(std::mem::take(&mut self.bytes))
    }
}

/// A gravação em *streaming* no `s3` (ADR 0448): até `storage.s3.part_size`, um `PUT` só; acima,
/// o envio em partes, com uma parte na memória de cada vez. O objeto só aparece no fim; uma falha
/// no meio cancela o envio, e o que existia em `key` continua intacto.
async fn put_stream_s3<S, E>(
    s3: &Arc<s3::S3>,
    key: &StorageKey,
    source: &mut ChunkSource<'_>,
    mut chunks: std::pin::Pin<&mut S>,
) -> Result<(), StorageError>
where
    S: futures_core::Stream<Item = Result<Bytes, E>>,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let mut buffer = PartBuffer::new(s3.part_size());
    let mut upload: Option<s3::MultipartUpload> = None;
    let result = async {
        while let Some(mut chunk) = source.next(chunks.as_mut()).await? {
            while !chunk.is_empty() {
                chunk = buffer.fill(chunk);
                if buffer.is_full() {
                    let open = match &mut upload {
                        Some(open) => open,
                        None => upload.insert(s3::MultipartUpload::start(s3, key).await?),
                    };
                    open.part(buffer.take()).await?;
                }
            }
        }
        match &mut upload {
            None => s3.put(key, buffer.take()).await,
            Some(open) => {
                if !buffer.is_empty() {
                    open.part(buffer.take()).await?;
                }
                open.complete().await
            }
        }
    }
    .await;
    if result.is_err()
        && let Some(open) = upload
    {
        open.abort().await;
    }
    result
}

/// Acima disto, o boot do serviço `s3` avisa do custo de memória de cada `get`.
const S3_MEMORY_WARNING_BYTES: u64 = 100 * 1024 * 1024;

/// O aviso de memória do serviço `s3`: o `get` junta o arquivo na memória, até
/// `storage.max_object_bytes` (ADR 0443). O `open` e os downloads leem aos pedaços (ADR 0444), e
/// as gravações em *streaming* guardam uma parte de cada vez (ADR 0448).
fn s3_memory_warning(max_object_bytes: u64) -> Option<String> {
    (max_object_bytes > S3_MEMORY_WARNING_BYTES).then(|| {
        format!(
            "`storage.max_object_bytes = {max_object_bytes}` com o serviço `s3`: cada `get` ocupa até esse \
             tanto de memória enquanto dura (os downloads e as gravações em streaming, não); prefira `open` e \
             `download` para arquivos grandes, ou mantenha o limite em até 100 MiB"
        )
    })
}

/// Maior prazo de uma URL pré-assinada: 7 dias, o máximo da SigV4 pela consulta.
const MAX_PRESIGNED_SECS: u64 = 7 * 24 * 60 * 60;

/// Os segundos de um prazo de URL pré-assinada, de 1 segundo a 7 dias (`RORS-STOR-007`).
fn check_expiry(expires: std::time::Duration) -> Result<u64, StorageError> {
    let secs = expires.as_secs();
    if expires < std::time::Duration::from_secs(1) || expires > std::time::Duration::from_secs(MAX_PRESIGNED_SECS) {
        return Err(StorageError::UrlExpiry { secs });
    }
    Ok(secs)
}

/// Maior extensão do nome enviado que vai para a chave do upload.
const MAX_UPLOAD_EXTENSION: usize = 10;

/// A chave nova de um upload: `<prefix>/<uuid v7>`, com a extensão do nome enviado se ela tem
/// de 1 a 10 letras ou dígitos ASCII, em minúsculas. Qualquer outra fica de fora.
fn upload_key(prefix: &str, file_name: Option<&str>) -> Result<StorageKey, StorageError> {
    let extension = file_name.and_then(|name| name.rsplit_once('.')).and_then(|(stem, ext)| {
        let fits = (1..=MAX_UPLOAD_EXTENSION).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric());
        (fits && !stem.is_empty()).then_some(ext)
    });
    upload_key_with(prefix, extension)
}

/// Uma chave nova sob `prefix`, com `extension` (já conferida) em minúsculas.
fn upload_key_with(prefix: &str, extension: Option<&str>) -> Result<StorageKey, StorageError> {
    let key = StorageKey::generate(prefix)?;
    match extension {
        Some(ext) => StorageKey::new(&format!("{key}.{}", ext.to_ascii_lowercase())),
        None => Ok(key),
    }
}

/// O `413` ou o `400` de uma parte que falhou no meio: o corpo acima do `body_limit` da action,
/// ou o upload interrompido ou malformado.
fn source_failed(source: &(dyn std::error::Error + Send + Sync + 'static)) -> rors_web::AppError {
    let body_limit =
        source.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::FileTooLarge);
    if body_limit {
        rors_web::AppError::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "RORS-WEB-413",
            "O corpo passa do limite da action.",
        )
    } else {
        rors_web::AppError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "RORS-WEB-400",
            "O upload foi interrompido ou está malformado.",
        )
    }
}

/// O `415` de um arquivo cujo conteúdo não é de um dos tipos aceitos. A mensagem diz os
/// aceitos, nunca o que o cliente declarou.
fn not_accepted(accept: &[FileKind]) -> rors_web::AppError {
    let names: Vec<&str> = accept.iter().map(|kind| kind.label()).collect();
    let detail = match names.as_slice() {
        [] => "Nenhum tipo de arquivo é aceito aqui.".to_owned(),
        [one] => format!("O conteúdo do arquivo não é {one}: envie um arquivo {one}."),
        [rest @ .., last] => {
            format!("O conteúdo do arquivo não é de um tipo aceito: envie {} ou {last}.", rest.join(", "))
        }
    };
    rors_web::AppError::new(axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE, "RORS-WEB-415", detail)
}

/// O `415` do pedido de envio direto: só o nome foi conferido (o arquivo ainda não existe), então
/// a mensagem fala da extensão, sem repetir o nome enviado.
fn unaccepted_name(accept: &[FileKind]) -> rors_web::AppError {
    let extensions: Vec<String> = accept.iter().map(|kind| format!(".{}", kind.extension())).collect();
    let detail = match extensions.as_slice() {
        [] => "Nenhum tipo de arquivo é aceito aqui.".to_owned(),
        [one] => format!("O nome do arquivo precisa terminar com {one}."),
        [rest @ .., last] => format!("O nome do arquivo precisa terminar com {} ou {last}.", rest.join(", ")),
    };
    rors_web::AppError::new(axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE, "RORS-WEB-415", detail)
}

/// Os primeiros pedaços de uma parte, lidos para reconhecer o tipo antes de gravar.
struct Head {
    /// Os pedaços como chegaram, sem cópia, até somarem [`FileKind::SIGNATURE_BYTES`].
    chunks: Vec<Bytes>,
    /// Se a parte já terminou: o resto não é lido de novo depois do fim.
    eof: bool,
}

impl Head {
    /// Os primeiros [`FileKind::SIGNATURE_BYTES`] bytes (menos, se o arquivo for menor): a única
    /// cópia, de no máximo 12 bytes.
    fn signature(&self) -> Vec<u8> {
        let mut signature = Vec::with_capacity(FileKind::SIGNATURE_BYTES);
        for chunk in &self.chunks {
            let missing = FileKind::SIGNATURE_BYTES.saturating_sub(signature.len());
            signature.extend(chunk.iter().take(missing));
        }
        signature
    }
}

/// Lê pedaços da parte até somarem [`FileKind::SIGNATURE_BYTES`] bytes ou o arquivo acabar.
/// Pedaços vazios são ignorados, num limite de voltas que impede um laço sem fim.
async fn read_head<S>(mut part: std::pin::Pin<&mut S>) -> Result<Head, std::io::Error>
where
    S: futures_core::Stream<Item = Result<Bytes, std::io::Error>>,
{
    const MAX_POLLS: usize = 64;
    let mut head = Head { chunks: Vec::new(), eof: false };
    let mut received = 0;
    for _ in 0..MAX_POLLS {
        if received >= FileKind::SIGNATURE_BYTES {
            break;
        }
        match std::future::poll_fn(|cx| part.as_mut().poll_next(cx)).await {
            Some(chunk) => {
                let chunk = chunk?;
                if !chunk.is_empty() {
                    received += chunk.len();
                    head.chunks.push(chunk);
                }
            }
            None => {
                head.eof = true;
                break;
            }
        }
    }
    Ok(head)
}

/// Os pedaços já lidos por [`read_head`] seguidos do resto da parte, para o `put_stream`.
struct Prefixed<'a, S> {
    head: std::collections::VecDeque<Bytes>,
    eof: bool,
    rest: std::pin::Pin<&'a mut S>,
}

impl<S> futures_core::Stream for Prefixed<'_, S>
where
    S: futures_core::Stream<Item = Result<Bytes, std::io::Error>>,
{
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        if let Some(chunk) = self.head.pop_front() {
            return std::task::Poll::Ready(Some(Ok(chunk)));
        }
        if self.eof {
            return std::task::Poll::Ready(None);
        }
        self.rest.as_mut().poll_next(cx)
    }
}

/// O `413` de um arquivo acima de `storage.max_object_bytes`.
fn too_large(limit: u64) -> rors_web::AppError {
    rors_web::AppError::new(
        axum::http::StatusCode::PAYLOAD_TOO_LARGE,
        "RORS-WEB-413",
        format!("O arquivo passa do limite de {limit} bytes."),
    )
}

/// O `500` de um upload que falhou no serviço; o `RORS-STOR-*` vai para o log.
fn upload_failed(operation: &'static str, e: &StorageError) -> rors_web::AppError {
    tracing::error!(operation, error = %e, "não foi possível guardar o arquivo enviado");
    rors_web::AppError::internal("não foi possível guardar o arquivo enviado")
}

/// O `500` de um download que falhou; o `RORS-STOR-*` vai para o log, não para a resposta.
fn download_failed(e: &StorageError) -> rors_web::AppError {
    tracing::error!(error = %e, "não foi possível abrir o arquivo do `Storage::download`");
    rors_web::AppError::internal("não foi possível abrir o arquivo para download")
}

/// Lê os pedaços de um `put_stream`, conferindo o limite e convertendo o erro da origem.
struct ChunkSource<'a> {
    key: &'a StorageKey,
    limit: u64,
    received: u64,
}

impl ChunkSource<'_> {
    async fn next<S, E>(&mut self, mut chunks: std::pin::Pin<&mut S>) -> Result<Option<Bytes>, StorageError>
    where
        S: futures_core::Stream<Item = Result<Bytes, E>>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let next = std::future::poll_fn(|cx| chunks.as_mut().poll_next(cx)).await;
        let chunk = match next {
            None => return Ok(None),
            Some(Err(e)) => return Err(StorageError::Source { key: self.key.to_string(), source: e.into() }),
            Some(Ok(chunk)) => chunk,
        };
        self.received = self.received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if self.received > self.limit {
            return Err(StorageError::TooLarge { key: self.key.to_string(), size: self.received, limit: self.limit });
        }
        Ok(Some(chunk))
    }
}

/// Gancho de boot de `.storage()`: confere `[storage]` e registra o [`Storage`].
///
/// # Errors
///
/// `RORS-STOR-001`; o boot falha.
pub fn install(config: &Config, services: &mut Services) -> Result<(), StorageError> {
    services.insert(Arc::new(Storage::from_config(config)?));
    Ok(())
}

/// Acesso ao serviço de arquivos a partir do contexto: `ctx.storage()`.
pub trait CtxStorageExt {
    /// O [`Storage`] registrado por `.storage()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.storage()` em `App::builder()` (`RORS-STOR-005`).
    fn storage(&self) -> Arc<Storage>;
}

impl CtxStorageExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn storage(&self) -> Arc<Storage> {
        self.try_get::<Storage>().unwrap_or_else(|| panic!("{MISSING}"))
    }
}

const MISSING: &str = "[RORS-STOR-005] `ctx.storage()` sem o serviço: chame `.storage()` em `App::builder()`";

#[cfg(test)]
mod tests;

#[cfg(test)]
mod upload_key_tests {
    #[test]
    fn s3_warns_about_memory_above_100_mib() {
        assert_eq!(super::s3_memory_warning(25 * 1024 * 1024), None, "o padrão não avisa");
        assert_eq!(super::s3_memory_warning(100 * 1024 * 1024), None);
        let warning = super::s3_memory_warning(5 * 1024 * 1024 * 1024).expect("5 GiB avisa");
        assert!(warning.contains("5368709120") && warning.contains("memória"), "{warning}");
    }

    #[test]
    fn the_upload_key_keeps_only_a_short_alphanumeric_extension() {
        let key = |name: Option<&str>| super::upload_key("leases/contract", name).unwrap().to_string();
        let pdf = key(Some("Contrato Final.PDF"));
        assert!(pdf.starts_with("leases/contract/") && pdf.ends_with(".pdf"), "{pdf}");
        assert!(key(Some("backup.tar.gz")).ends_with(".gz"));
        for name in [None, Some("semextensao"), Some("a.p$f"), Some("a.extensaolonga"), Some("a."), Some(".env")] {
            let plain = key(name);
            assert!(!plain.contains('.'), "{name:?} -> {plain}");
        }
    }
}
