//! O serviço `s3` (ADR 0443): um objeto por chave num bucket do AWS S3 ou de um serviço
//! compatível (Cloudflare R2, MinIO, Tigris), com as requisições assinadas pela SigV4
//! (ADR 0442) e enviadas por HTTPS com as raízes públicas embutidas.

use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use rors_core::config::{S3_PART_SIZE_RANGE, S3_TIMEOUT_RANGE, S3Section};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::sigv4::{self, Credentials, EMPTY_PAYLOAD_SHA256, Scope, SignedRequest};
use crate::{Confirmation, FileKind, StorageError, StorageKey, accepts};

/// Quantos endereços de um host são tentados na conexão.
const MAX_ADDRESSES: usize = 8;

pub(crate) struct S3 {
    region: String,
    access_key_id: String,
    secret_access_key: String,
    timeout: Duration,
    tls: bool,
    /// O cliente TLS do `endpoint` `https://`: as raízes públicas ou as do `ca_file` (ADR 0475).
    connector: Option<tokio_rustls::TlsConnector>,
    /// O host da conexão e do TLS: `<bucket>.<host>` ou, com `path_style`, o do endpoint.
    host: Host<String>,
    port: u16,
    /// O valor do cabeçalho `Host`: o host e a porta, se não for a padrão.
    authority: String,
    /// O caminho antes da chave: `/<bucket>` com `path_style`, vazio sem ele.
    prefix: String,
    /// O nome do bucket, para o `x-amz-copy-source` da cópia (ADR 0453).
    bucket: String,
    /// Tamanho de cada parte do envio em partes (`storage.s3.part_size`, ADR 0448).
    part_size: usize,
    /// Onde o navegador acessa o bucket nas URLs assinadas: o `storage.s3.public_endpoint`
    /// (ADR 0472) ou o próprio endpoint. `None` no HTTP da rede interna fora de `development` e
    /// `test` sem endpoint público, porque o endereço só existe para o app (ADR 0468).
    presign: Option<PresignBase>,
}

/// O esquema e o `Host` das URLs assinadas: a assinatura vale para esse host.
struct PresignBase {
    scheme: &'static str,
    authority: String,
}

/// Maior corpo de resposta lido nas operações do envio em partes: o S3 responde XMLs curtos, e
/// um corpo maior que isto é tratado como resposta inválida.
const MAX_XML_REPLY: usize = 64 * 1024;
/// Maior número de partes de um envio, pelo S3.
const MAX_PARTS: usize = 10_000;
/// Prazo de juntar as partes: com muitas partes, o S3 pode levar minutos, mandando espaços em
/// branco enquanto isso. Estourado, o resultado é incerto, e o envio não é cancelado (ADR 0448).
const COMPLETE_LIMIT: Duration = Duration::from_secs(15 * 60);
/// Menor vazão esperada no envio de uma parte, em bytes por segundo: o prazo de cada parte é o
/// maior entre `storage.s3.timeout` e o tempo de enviá-la nesta vazão.
const MIN_PART_RATE: u64 = 1024 * 1024;

/// O prazo do envio de uma parte de `part_size` bytes.
fn part_timeout(timeout: Duration, part_size: usize) -> Duration {
    let size = u64::try_from(part_size).unwrap_or(u64::MAX);
    timeout.max(Duration::from_secs(size / MIN_PART_RATE))
}

/// Como terminou o pedido de juntar as partes.
enum Completion {
    Done,
    /// O bucket respondeu que não juntou: o envio pode ser cancelado.
    Refused(ErrorKind),
    /// Sem resposta clara (prazo, conexão, corpo inválido): o bucket pode ter juntado.
    Uncertain(ErrorKind),
}

/// Teto da conexão de um corpo lido aos pedaços. A leitura em si tem o prazo de inatividade
/// por pedaço; este teto só solta uma conexão esquecida (ADR 0444).
const STREAM_CONNECTION_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// As partes de uma requisição assinada.
struct Signed<'a> {
    method: Method,
    /// A chave do objeto, ou `None` para a raiz do bucket (a listagem, ADR 0460).
    key: Option<&'a StorageKey>,
    /// A consulta, assinada e posta na URL.
    query: &'a [(&'a str, &'a str)],
    /// O SHA-256 do corpo (`x-amz-content-sha256`).
    payload: &'a str,
    body: Bytes,
    /// Cabeçalhos fora da assinatura (`Range`, `If-Match`).
    extra: &'a [(header::HeaderName, String)],
    /// Cabeçalhos assinados além dos de toda requisição: os `x-amz-*` precisam estar na
    /// assinatura (`x-amz-copy-source` da cópia, ADR 0453).
    signed_headers: &'a [(&'a str, &'a str)],
    /// O prazo da conexão: o da operação, ou mais longo para um corpo lido aos pedaços.
    connection_limit: Duration,
}

/// Um envio em partes aberto (ADR 0448). Concluído, o objeto aparece inteiro de uma vez; até
/// lá, o que existia em `key` continua intacto. Descartado sem `complete` nem `abort` (o
/// *future* da gravação cancelado no meio), cancela o envio no bucket em segundo plano, para
/// não deixar partes guardadas e cobradas.
pub(crate) struct MultipartUpload {
    s3: Arc<S3>,
    key: StorageKey,
    id: String,
    etags: Vec<String>,
    open: bool,
}

impl MultipartUpload {
    /// Abre o envio de `key`.
    pub(crate) async fn start(s3: &Arc<S3>, key: &StorageKey) -> Result<Self, StorageError> {
        let id = s3.create_multipart(key).await?;
        Ok(Self { s3: Arc::clone(s3), key: key.clone(), id, etags: Vec::new(), open: true })
    }

    /// Envia a próxima parte.
    pub(crate) async fn part(&mut self, bytes: Bytes) -> Result<(), StorageError> {
        if self.etags.len() >= MAX_PARTS {
            // Defensivo: com as faixas de `max_object_bytes` (até 5 GiB) e `part_size` (desde
            // 5 MiB), um envio não passa de 1 024 partes.
            let part = u64::try_from(self.s3.part_size).unwrap_or(u64::MAX);
            let parts = u64::try_from(self.etags.len()).unwrap_or(u64::MAX);
            let limit = part.saturating_mul(10_000);
            let size = part.saturating_mul(parts).saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            return Err(StorageError::TooLarge { key: self.key.to_string(), size, limit });
        }
        let etag = self.s3.upload_part(&self.key, &self.id, self.etags.len() + 1, bytes).await?;
        self.etags.push(etag);
        Ok(())
    }

    /// Junta as partes no objeto. A partir daqui, nem o `Drop` nem o `abort` cancelam: o bucket
    /// pode já estar juntando, e cancelar agora poderia valer depois de o objeto novo existir.
    /// Só uma recusa explícita cancela; sem resposta clara, o erro diz que o resultado é incerto.
    pub(crate) async fn complete(&mut self) -> Result<(), StorageError> {
        self.open = false;
        let key = self.key.to_string();
        match self.s3.complete_multipart(&self.key, &self.id, &self.etags).await {
            Completion::Done => Ok(()),
            Completion::Refused(kind) => {
                self.cancel().await;
                Err(StorageError::Io { action: "gravar", key, kind })
            }
            Completion::Uncertain(kind) => {
                tracing::warn!(key = %self.key, "sem resposta clara ao juntar as partes: o objeto pode ter sido gravado");
                Err(StorageError::Io { action: "confirmar se gravou", key, kind })
            }
        }
    }

    /// Cancela o envio, se ainda está aberto. Uma falha só vai para o log: a gravação já falhou,
    /// e a regra de ciclo de vida do bucket (`AbortIncompleteMultipartUpload`) apaga o que sobrar.
    pub(crate) async fn abort(mut self) {
        if self.open {
            self.open = false;
            self.cancel().await;
        }
    }

    async fn cancel(&self) {
        if let Err(e) = self.s3.abort_multipart(&self.key, &self.id).await {
            tracing::warn!(error = %e, "não foi possível cancelar o envio em partes no bucket");
        }
    }
}

impl Drop for MultipartUpload {
    fn drop(&mut self) {
        if !self.open {
            return;
        }
        let (s3, key, id) = (Arc::clone(&self.s3), self.key.clone(), std::mem::take(&mut self.id));
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    if let Err(e) = s3.abort_multipart(&key, &id).await {
                        tracing::warn!(error = %e, "não foi possível cancelar o envio em partes interrompido");
                    }
                });
            }
            Err(_) => tracing::warn!(key = %key, "envio em partes interrompido fora do runtime: não foi cancelado"),
        }
    }
}

/// O corpo lido inteiro, até `MAX_XML_REPLY` bytes.
async fn read_small(body: Incoming) -> Result<Bytes, ErrorKind> {
    match Limited::new(body, MAX_XML_REPLY).collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(_) => Err(ErrorKind::InvalidData),
    }
}

/// O texto do primeiro `<tag>…</tag>` de um XML do S3, sem interpretar o resto.
fn xml_text(xml: &[u8], tag: &str) -> Option<String> {
    let xml = std::str::from_utf8(xml).ok()?;
    let start = xml.find(&format!("<{tag}>"))?.checked_add(tag.len() + 2)?;
    let rest = xml.get(start..)?;
    let len = rest.find(&format!("</{tag}>"))?;
    rest.get(..len).map(str::to_owned)
}

/// Um id ou `ETag` do bucket que pode ir para uma consulta e para um XML sem escape: de 1 a
/// `max` caracteres ASCII visíveis, sem `<`, `>` e `&`.
fn is_token(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_graphic() && !b"<>&".contains(&b))
}

/// O XML do `CompleteMultipartUpload`, com as partes na ordem.
fn complete_body(etags: &[String]) -> String {
    let parts: String = etags
        .iter()
        .enumerate()
        .map(|(i, etag)| format!("<Part><ETag>{etag}</ETag><PartNumber>{}</PartNumber></Part>", i + 1))
        .collect();
    format!(
        "<CompleteMultipartUpload xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{parts}</CompleteMultipartUpload>"
    )
}

/// Maior corpo lido de uma página do `ListObjectsV2`: até [`crate::MAX_LIST_PAGE`] entradas com
/// chaves de até 512 bytes cabem com folga.
const MAX_LIST_REPLY: usize = 2 * 1024 * 1024;

/// Um objeto de uma página do `ListObjectsV2`: a chave como o bucket a deu, o tamanho e a data.
pub(crate) struct ListedObject {
    pub key: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Os `<Contents>` de uma resposta do `ListObjectsV2` e o `<IsTruncated>`. Um item sem chave ou
/// sem tamanho legível torna a resposta inválida.
fn parse_listing(xml: &[u8]) -> Option<(Vec<ListedObject>, bool)> {
    let text = std::str::from_utf8(xml).ok()?;
    let mut objects = Vec::new();
    for block in text.split("<Contents>").skip(1) {
        let block = block.split("</Contents>").next()?.as_bytes();
        let key = url_decoded(&xml_text(block, "Key")?)?;
        let size = xml_text(block, "Size")?.parse::<u64>().ok()?;
        let modified = xml_text(block, "LastModified").and_then(|date| iso_8601(&date));
        objects.push(ListedObject { key, size, modified });
    }
    let truncated = xml_text(xml, "IsTruncated").is_some_and(|v| v == "true");
    Some((objects, truncated))
}

/// A chave de uma listagem com `encoding-type=url`: `%XX` vira o byte e `+` vira espaço (a forma
/// do S3), e o resultado precisa ser UTF-8. `None` para um `%` sem dois dígitos hexadecimais.
fn url_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let digit = |b: Option<u8>| char::from(b?).to_digit(16).and_then(|d| u8::try_from(d).ok());
                digit(rest.next())?.checked_mul(16)?.checked_add(digit(rest.next())?)?
            }
            other => other,
        });
    }
    String::from_utf8(bytes).ok()
}

/// `2026-12-24T10:30:00.000Z` (o `LastModified` do S3) em `SystemTime`, ou `None` fora do formato.
fn iso_8601(text: &str) -> Option<SystemTime> {
    let days = rors_core::config::civil_days(text.get(..10)?)?;
    if text.get(10..11)? != "T" || !text.ends_with('Z') {
        return None;
    }
    let mut parts = text.get(11..19)?.split(':').map(|p| p.parse::<u64>().ok());
    let (Some(Some(h)), Some(Some(m)), Some(Some(s)), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if h > 23 || m > 59 || s > 60 {
        return None;
    }
    let secs = u64::try_from(days).ok()?.checked_mul(86_400)?.checked_add(h * 3600 + m * 60 + s)?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

/// O que o `HEAD` informa de um objeto.
pub(crate) struct Head {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub etag: Option<String>,
}

fn content_length(headers: &header::HeaderMap) -> Option<u64> {
    headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok())
}

fn last_modified(headers: &header::HeaderMap) -> Option<SystemTime> {
    headers
        .get(header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .and_then(rors_web::LastModified::parse)
        .map(rors_web::LastModified::to_system_time)
}

/// O host da conexão e o valor do `Host` de um endpoint: `<bucket>.<host>` ou, com `path_style`,
/// o do endpoint, com a porta quando não é a padrão.
fn bucket_host(
    url: &Url,
    endpoint_host: Host<String>,
    section: &S3Section,
    bad: &dyn Fn(&str) -> StorageError,
) -> Result<(Host<String>, String), StorageError> {
    let host = if section.path_style {
        endpoint_host
    } else {
        match endpoint_host {
            Host::Domain(name) => Host::Domain(format!("{}.{name}", section.bucket)),
            Host::Ipv4(_) | Host::Ipv6(_) => {
                return Err(bad("é um IP: ligue `storage.s3.path_style`, porque o bucket não cabe num host IP"));
            }
        }
    };
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    Ok((host, authority))
}

/// Confere o `storage.s3.public_endpoint` (ADR 0472): o endereço que o navegador usa nas URLs
/// assinadas, como um domínio que o proxy repassa ao bucket da rede interna mantendo o `Host`.
/// Precisa de `https://` fora de `development` e `test`, porque o arquivo vai pela internet.
fn public_base(section: &S3Section, relaxed: bool) -> Result<PresignBase, StorageError> {
    // Como no endpoint, a mensagem não repete a URL, que poderia trazer credenciais.
    let bad = |what: &str| StorageError::Config(format!("`storage.s3.public_endpoint` {what}"));
    let url = Url::parse(&section.public_endpoint).map_err(|_| bad("não é uma URL válida"))?;
    let scheme = match url.scheme() {
        "https" => "https",
        "http" if relaxed => "http",
        _ => return Err(bad("precisa ser `https://`: o navegador baixa e envia os arquivos por ele")),
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("não pode ter usuário e senha"));
    }
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return Err(bad("não pode ter caminho, consulta nem fragmento"));
    }
    let host = url.host().ok_or_else(|| bad("não tem host"))?.to_owned();
    let (_, authority) = bucket_host(&url, host, section, &bad)?;
    Ok(PresignBase { scheme, authority })
}

/// Diz se o host do endpoint só existe dentro da rede do app, pela regra comum das chaves
/// `allow_insecure_*` ([`rors_core::net::is_internal_host`]). O `url` já normalizou o host:
/// `http://2130706433` chega aqui como `127.0.0.1`.
fn is_internal_host(host: &Host<String>) -> bool {
    match host {
        Host::Domain(name) => rors_core::net::is_internal_host(name),
        Host::Ipv4(ip) => rors_core::net::is_internal_host(&ip.to_string()),
        Host::Ipv6(ip) => rors_core::net::is_internal_host(&ip.to_string()),
    }
}

/// O que uma operação recebeu do bucket.
struct Reply {
    status: StatusCode,
    headers: header::HeaderMap,
    body: Incoming,
}

impl S3 {
    /// Confere `[storage.s3]` no boot. `http://` só passa em `development` e `test`, ou com
    /// `allow_insecure_http` para um host da rede interna (ADR 0468).
    pub(crate) fn from_section(section: &S3Section, env: &str, root: &Path) -> Result<Self, StorageError> {
        let invalid = |msg: String| StorageError::Config(msg);
        check_bucket(&section.bucket)?;
        if section.region.is_empty()
            || !section.region.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(invalid(format!(
                "`storage.s3.region = \"{}\"` não é uma região: use letras minúsculas, dígitos e `-` (`us-east-1`, ou `auto` no R2)",
                section.region
            )));
        }
        if section.access_key_id.is_empty() || section.secret_access_key.is_empty() {
            return Err(invalid(
                "o serviço `s3` precisa de `storage.s3.access_key_id` e `storage.s3.secret_access_key`; defina-os por \
                 `RORS__STORAGE__S3__ACCESS_KEY_ID` e `RORS__STORAGE__S3__SECRET_ACCESS_KEY`"
                    .to_owned(),
            ));
        }
        let timeout = section.timeout.as_duration();
        if !S3_TIMEOUT_RANGE.contains(&timeout) {
            return Err(invalid(format!(
                "`storage.s3.timeout = \"{}\"` precisa estar entre 1s e 10m",
                section.timeout
            )));
        }
        let part_size = usize::try_from(section.part_size)
            .ok()
            .filter(|_| S3_PART_SIZE_RANGE.contains(&section.part_size))
            .ok_or_else(|| {
                invalid(format!(
                    "`storage.s3.part_size = {}` precisa estar entre 5242880 (5 MiB, o mínimo do S3) e 536870912 \
                     (512 MiB)",
                    section.part_size
                ))
            })?;

        let endpoint = if section.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", section.region)
        } else {
            section.endpoint.clone()
        };
        // A mensagem não repete o endpoint: uma URL com usuário e senha, recusada logo abaixo,
        // levaria a credencial para o log do boot.
        let bad = |what: &str| invalid(format!("`storage.s3.endpoint` {what}"));
        let url = Url::parse(&endpoint).map_err(|_| bad("não é uma URL válida"))?;
        // O esquema antes do resto: `seaweedfs:8333`, sem `http://`, vira o esquema `seaweedfs`.
        if !matches!(url.scheme(), "http" | "https") {
            return Err(bad("precisa ser `https://`"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(bad("não pode ter usuário e senha; use `storage.s3.access_key_id` e `secret_access_key`"));
        }
        if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
            return Err(bad("não pode ter caminho, consulta nem fragmento"));
        }
        let endpoint_host = url.host().ok_or_else(|| bad("não tem host"))?.to_owned();
        let relaxed = matches!(env, "development" | "test");
        let tls = match url.scheme() {
            "https" => true,
            "http" if relaxed => false,
            "http" if section.allow_insecure_http && is_internal_host(&endpoint_host) => {
                tracing::warn!(
                    env,
                    host = %endpoint_host,
                    "storage.s3.allow_insecure_http: os arquivos vão ao bucket por HTTP, sem criptografia, pela rede interna"
                );
                false
            }
            "http" if section.allow_insecure_http => {
                return Err(bad(
                    "com `storage.s3.allow_insecure_http`, `http://` só vale para um host da rede interna: um nome \
                     sem ponto (`seaweedfs`), `localhost` ou um IP privado; fora dela, use `https://`",
                ));
            }
            "http" => {
                return Err(bad("precisa ser `https://`; `http://` só vale em `development` e `test`, ou com \
                     `storage.s3.allow_insecure_http = true` para um bucket na rede interna"));
            }
            _ => return Err(bad("precisa ser `https://`")),
        };
        // Sem TLS, uma CA não teria o que conferir: a chave esquecida ali seria uma falsa garantia.
        let connector = match (tls, section.ca_file.is_empty()) {
            (true, _) => Some(tls_connector(&section.ca_file, root)?),
            (false, true) => None,
            (false, false) => {
                return Err(invalid(
                    "`storage.s3.ca_file` só vale com um `storage.s3.endpoint` `https://`; com `http://`, não há \
                     certificado para conferir"
                        .to_owned(),
                ));
            }
        };
        let port = url.port_or_known_default().ok_or_else(|| bad("não tem porta"))?;
        let (host, authority) = bucket_host(&url, endpoint_host, section, &bad)?;
        let presign = if section.public_endpoint.is_empty() {
            (tls || relaxed)
                .then(|| PresignBase { scheme: if tls { "https" } else { "http" }, authority: authority.clone() })
        } else {
            Some(public_base(section, relaxed)?)
        };
        let prefix = if section.path_style { format!("/{}", section.bucket) } else { String::new() };
        Ok(Self {
            region: section.region.clone(),
            access_key_id: section.access_key_id.clone(),
            secret_access_key: section.secret_access_key.clone(),
            timeout,
            tls,
            connector,
            host,
            port,
            authority,
            prefix,
            bucket: section.bucket.clone(),
            part_size,
            presign,
        })
    }

    /// Se as URLs assinadas valem fora do app: falso no HTTP da rede interna em produção sem
    /// `storage.s3.public_endpoint`.
    pub(crate) fn presigns(&self) -> bool {
        self.presign.is_some()
    }

    /// O esquema e o `Host` das URLs assinadas. Só é chamado com [`presigns`](Self::presigns);
    /// sem base, cai no próprio endpoint.
    fn presign_base(&self) -> (&'static str, &str) {
        match &self.presign {
            Some(base) => (base.scheme, base.authority.as_str()),
            None => (if self.tls { "https" } else { "http" }, self.authority.as_str()),
        }
    }

    /// O tamanho de cada parte do envio em partes: até ele, uma gravação vai num `PUT` só.
    pub(crate) fn part_size(&self) -> usize {
        self.part_size
    }

    /// Abre o envio em partes de `key` (`POST ?uploads`) e devolve o id do envio.
    async fn create_multipart(&self, key: &StorageKey) -> Result<String, StorageError> {
        let failed = |kind| StorageError::Io { action: "gravar", key: key.to_string(), kind };
        let exchange = async {
            let send = self.send_with(Method::POST, key, &[("uploads", "")], EMPTY_PAYLOAD_SHA256, Bytes::new(), &[]);
            let reply = send.await?;
            expect_success(&reply, key, "gravar")?;
            read_small(reply.body).await
        };
        let body = self.within(exchange).await.map_err(failed)?.map_err(failed)?;
        xml_text(&body, "UploadId").filter(|id| is_token(id, 1024)).ok_or_else(|| failed(ErrorKind::InvalidData))
    }

    /// Envia a parte `number` (de 1 a 10 000) do envio `id` e devolve o `ETag` dela.
    async fn upload_part(
        &self,
        key: &StorageKey,
        id: &str,
        number: usize,
        bytes: Bytes,
    ) -> Result<String, StorageError> {
        let failed = |kind| StorageError::Io { action: "gravar", key: key.to_string(), kind };
        let payload = sigv4::sha256_hex(&bytes);
        let number = number.to_string();
        let query = [("partNumber", number.as_str()), ("uploadId", id)];
        let deadline = part_timeout(self.timeout, self.part_size);
        let send = self.signed(Signed {
            method: Method::PUT,
            key: Some(key),
            query: &query,
            payload: &payload,
            body: bytes,
            extra: &[],
            signed_headers: &[],
            connection_limit: deadline,
        });
        let reply =
            tokio::time::timeout(deadline, send).await.map_err(|_| failed(ErrorKind::TimedOut))?.map_err(failed)?;
        expect_success(&reply, key, "gravar").map_err(failed)?;
        reply
            .headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .filter(|etag| is_token(etag, 256))
            .map(str::to_owned)
            .ok_or_else(|| failed(ErrorKind::InvalidData))
    }

    /// Junta as partes no objeto (`POST ?uploadId`). Só uma recusa explícita do bucket (um status
    /// de erro, ou o `200` com um erro no corpo, que o S3 pode responder) é `Refused`; prazo,
    /// conexão ou corpo inválido deixam o resultado incerto.
    async fn complete_multipart(&self, key: &StorageKey, id: &str, parts: &[String]) -> Completion {
        let body = complete_body(parts);
        let payload = sigv4::sha256_hex(body.as_bytes());
        let query = [("uploadId", id)];
        let send = self.signed(Signed {
            method: Method::POST,
            key: Some(key),
            query: &query,
            payload: &payload,
            body: Bytes::from(body),
            extra: &[],
            signed_headers: &[],
            connection_limit: COMPLETE_LIMIT,
        });
        let exchange = async {
            let reply = send.await.map_err(Completion::Uncertain)?;
            expect_success(&reply, key, "gravar").map_err(Completion::Refused)?;
            read_small(reply.body).await.map_err(Completion::Uncertain)
        };
        let reply = match tokio::time::timeout(COMPLETE_LIMIT, exchange).await {
            Err(_) => return Completion::Uncertain(ErrorKind::TimedOut),
            Ok(Err(completion)) => return completion,
            Ok(Ok(reply)) => reply,
        };
        if xml_text(&reply, "Code").is_some() {
            tracing::warn!(key = %key, "o bucket recusou juntar as partes do envio");
            return Completion::Refused(ErrorKind::Other);
        }
        if !reply.windows(32).any(|w| w == b"</CompleteMultipartUploadResult>") {
            return Completion::Uncertain(ErrorKind::InvalidData);
        }
        Completion::Done
    }

    /// Cancela o envio `id` (`DELETE ?uploadId`): o bucket apaga as partes já enviadas.
    async fn abort_multipart(&self, key: &StorageKey, id: &str) -> Result<(), StorageError> {
        let failed = |kind| StorageError::Io { action: "cancelar", key: key.to_string(), kind };
        let query = [("uploadId", id)];
        let send = self.send_with(Method::DELETE, key, &query, EMPTY_PAYLOAD_SHA256, Bytes::new(), &[]);
        let reply = self.within(send).await.map_err(failed)?.map_err(failed)?;
        expect_success(&reply, key, "cancelar").map_err(failed)
    }

    /// A URL pré-assinada de um `GET` de `key`, válida por `expires_secs` (ADR 0449), com os
    /// cabeçalhos da resposta pedidos em `response` (`response-content-disposition`…).
    pub(crate) fn presigned_get(&self, key: &StorageKey, expires_secs: u64, response: &[(&str, &str)]) -> String {
        let (scheme, authority) = self.presign_base();
        let path = format!("{}/{}", self.prefix, key.as_str());
        let amz_date = sigv4::amz_date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let path_and_query = sigv4::presign(
            &Credentials { access_key_id: &self.access_key_id, secret_access_key: &self.secret_access_key },
            &Scope { region: &self.region, service: "s3" },
            &amz_date,
            &sigv4::Presigned {
                method: "GET",
                host: authority,
                path: &path,
                expires_secs,
                headers: &[],
                extra: response,
            },
        );
        format!("{scheme}://{authority}{path_and_query}")
    }

    /// A URL pré-assinada de um `PUT` com exatamente `size` bytes na área dos pendentes de `key`
    /// (`.rors-uploads/<chave>`), válida por `expires_secs` (ADR 0453), e os cabeçalhos assinados
    /// que o navegador precisa mandar além do `Content-Length`: o tipo fixo
    /// `application/octet-stream` e o `If-None-Match: *`. A URL nunca aponta para a chave final:
    /// mesmo num serviço que ignore o `If-None-Match`, ela não sobrescreve o arquivo confirmado.
    pub(crate) fn presigned_put(
        &self,
        key: &StorageKey,
        size: u64,
        expires_secs: u64,
    ) -> (String, [(&'static str, &'static str); 2]) {
        // O navegador grava na área dos pendentes; a chave final só recebe a cópia conferida.
        let (scheme, authority) = self.presign_base();
        let path = format!("{}/{}", self.prefix, key.pending_upload().as_str());
        let amz_date = sigv4::amz_date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let length = size.to_string();
        let client = [("content-type", "application/octet-stream"), ("if-none-match", "*")];
        let mut signed: Vec<(&str, &str)> = vec![("content-length", &length)];
        signed.extend_from_slice(&client);
        let path_and_query = sigv4::presign(
            &Credentials { access_key_id: &self.access_key_id, secret_access_key: &self.secret_access_key },
            &Scope { region: &self.region, service: "s3" },
            &amz_date,
            &sigv4::Presigned {
                method: "PUT",
                host: authority,
                path: &path,
                expires_secs,
                headers: &signed,
                extra: &[],
            },
        );
        (format!("{scheme}://{authority}{path_and_query}"), client)
    }

    /// Confirma o envio direto de `key` (ADR 0453): o tamanho e o tipo do arquivo, ou
    /// `Missing` se ele não chegou. Com a chave final já gravada (confirmação repetida), confere
    /// a dela, sem apagá-la: acima de `limit` ou fora de `accept`, recusa. Senão, confere o
    /// pendente (acima de `limit` ou fora de `accept`, apaga e recusa), copia no próprio bucket
    /// para a chave final, presa à versão conferida (`x-amz-copy-source-if-match`), e apaga o
    /// pendente. O tipo vem dos primeiros bytes da mesma versão (ADR 0457); com `accept`, a
    /// chave final é conferida de novo depois da cópia e apagada se o tipo mudou.
    pub(crate) async fn confirm(
        &self,
        key: &StorageKey,
        limit: u64,
        accept: Option<&[FileKind]>,
    ) -> Result<Confirmation, StorageError> {
        if let Some(head) = self.head(key).await? {
            // Gravada por outro caminho acima do limite: recusada, mas não apagada daqui.
            if head.len > limit {
                return Err(StorageError::TooLarge { key: key.to_string(), size: head.len, limit });
            }
            let kind = self.kind_of(key, &head).await?;
            if !accepts(accept, kind) {
                return Ok(Confirmation::Refused);
            }
            return Ok(Confirmation::Stored { len: head.len, kind });
        }
        let pending = key.pending_upload();
        let Some(head) = self.head(&pending).await? else { return Ok(Confirmation::Missing) };
        if head.len > limit {
            self.delete(&pending).await?;
            return Err(StorageError::TooLarge { key: key.to_string(), size: head.len, limit });
        }
        let failed = |kind| StorageError::Io { action: "confirmar", key: key.to_string(), kind };
        // Leitura do tipo e cópia presas ao mesmo `ETag`: sem ele, nada é lido nem copiado.
        let etag = head.etag.clone().ok_or_else(|| failed(ErrorKind::InvalidData))?;
        let kind = self.kind_of(&pending, &head).await?;
        if !accepts(accept, kind) {
            self.delete(&pending).await?;
            return Ok(Confirmation::Refused);
        }
        let source = format!("/{}/{}", self.bucket, sigv4::encode_path(pending.as_str()));
        let signed = [("x-amz-copy-source", source.as_str()), ("x-amz-copy-source-if-match", etag.as_str())];
        let copy = async {
            let reply = self
                .signed(Signed {
                    method: Method::PUT,
                    key: Some(key),
                    query: &[],
                    payload: EMPTY_PAYLOAD_SHA256,
                    body: Bytes::new(),
                    extra: &[],
                    signed_headers: &signed,
                    connection_limit: COMPLETE_LIMIT,
                })
                .await?;
            expect_success(&reply, key, "confirmar")?;
            read_small(reply.body).await
        };
        // A cópia de um objeto grande pode levar minutos; como no envio em partes, o S3 pode
        // responder `200` com um erro no corpo.
        let reply = tokio::time::timeout(COMPLETE_LIMIT, copy)
            .await
            .map_err(|_| failed(ErrorKind::TimedOut))?
            .map_err(failed)?;
        if xml_text(&reply, "Code").is_some() || !reply.windows(19).any(|w| w == b"</CopyObjectResult>") {
            tracing::warn!(key = %key, "o bucket recusou a cópia do envio direto");
            return Err(failed(ErrorKind::Other));
        }
        // Com tipos exigidos, a chave final é conferida de novo: um serviço que ignore as
        // pré-condições (`If-None-Match` no envio, `x-amz-copy-source-if-match` na cópia) pode
        // ter copiado outro conteúdo, enviado de novo entre a leitura e a cópia. A chave final
        // acabou de ser criada por esta cópia, então apagá-la aqui é seguro.
        if accept.is_some() {
            let copied = Head { len: head.len, modified: None, etag: None };
            if self.kind_of(key, &copied).await? != kind {
                tracing::warn!(key = %key, "a chave final do envio direto não tem o tipo conferido no pendente");
                self.delete(key).await?;
                self.delete(&pending).await?;
                return Ok(Confirmation::Refused);
            }
        }
        if let Err(e) = self.delete(&pending).await {
            // A chave final já está gravada; o pendente fica para a regra de ciclo de vida.
            tracing::warn!(key = %key, error = %e, "o envio direto foi confirmado, mas o pendente ficou no bucket");
        }
        Ok(Confirmation::Stored { len: head.len, kind })
    }

    /// O tipo de `key` pelos primeiros bytes da versão de `head` (`Range` e `If-Match`): só
    /// até [`FileKind::SIGNATURE_BYTES`] atravessam a rede. Um objeto vazio não tem tipo.
    async fn kind_of(&self, key: &StorageKey, head: &Head) -> Result<Option<FileKind>, StorageError> {
        let Some(end) = head.len.min(FileKind::SIGNATURE_BYTES as u64).checked_sub(1) else {
            return Ok(None);
        };
        let failed = |kind| StorageError::Io { action: "conferir o tipo", key: key.to_string(), kind };
        let read = async {
            let body = self.fetch(key, Some((0, end)), head.etag.as_deref()).await?;
            read_small(body).await
        };
        let head_bytes = self.within(read).await.map_err(failed)?.map_err(failed)?;
        Ok(FileKind::detect(&head_bytes))
    }

    /// Grava `bytes` em `key`.
    pub(crate) async fn put(&self, key: &StorageKey, bytes: Bytes) -> Result<(), StorageError> {
        let failed = |kind| StorageError::Io { action: "gravar", key: key.to_string(), kind };
        let payload = sigv4::sha256_hex(&bytes);
        let reply = self.within(self.send(Method::PUT, key, &payload, bytes)).await.map_err(failed)?.map_err(failed)?;
        expect_success(&reply, key, "gravar").map_err(failed)
    }

    /// O conteúdo de `key` e a data da última gravação, ou `None` se não existe. Um objeto
    /// acima de `limit` bytes é recusado sem ser lido inteiro.
    pub(crate) async fn get(
        &self,
        key: &StorageKey,
        limit: u64,
    ) -> Result<Option<(Bytes, Option<SystemTime>)>, StorageError> {
        let failed = |kind| StorageError::Io { action: "ler", key: key.to_string(), kind };
        self.within(async {
            let reply = self.send(Method::GET, key, EMPTY_PAYLOAD_SHA256, Bytes::new()).await?;
            if reply.status == StatusCode::NOT_FOUND {
                return Ok(Ok(None));
            }
            expect_success(&reply, key, "ler")?;
            let modified = last_modified(&reply.headers);
            let declared = content_length(&reply.headers);
            if let Some(size) = declared.filter(|size| *size > limit) {
                return Ok(Err(StorageError::TooLarge { key: key.to_string(), size, limit }));
            }
            let cap = usize::try_from(limit).unwrap_or(usize::MAX);
            match Limited::new(reply.body, cap).collect().await {
                Ok(body) => Ok(Ok(Some((body.to_bytes(), modified)))),
                Err(e) if e.downcast_ref::<http_body_util::LengthLimitError>().is_some() => {
                    Ok(Err(StorageError::TooLarge { key: key.to_string(), size: limit.saturating_add(1), limit }))
                }
                Err(_) => Err(ErrorKind::UnexpectedEof),
            }
        })
        .await
        .map_err(failed)?
        .map_err(failed)?
    }

    /// Se `key` existe (`HEAD`).
    pub(crate) async fn exists(&self, key: &StorageKey) -> Result<bool, StorageError> {
        Ok(self.head(key).await?.is_some())
    }

    /// Uma página do `ListObjectsV2`: até `limit` objetos cujas chaves começam com `prefix` (já
    /// com o `/` do fim, ou vazio para o bucket inteiro), depois de `after`, e se há mais (ADR 0460).
    pub(crate) async fn list(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ListedObject>, bool), StorageError> {
        let failed = |kind| StorageError::List { prefix: prefix.to_owned(), kind };
        let max_keys = limit.to_string();
        // `encoding-type=url`: a chave volta codificada, sem entidades XML nem caracteres de
        // controle, e o cursor é a chave real depois de decodificada (ADR 0460).
        let mut query = vec![("encoding-type", "url"), ("list-type", "2"), ("max-keys", max_keys.as_str())];
        if !prefix.is_empty() {
            query.push(("prefix", prefix));
        }
        if let Some(after) = after {
            query.push(("start-after", after));
        }
        let list = async {
            let reply = self
                .signed(Signed {
                    method: Method::GET,
                    key: None,
                    query: &query,
                    payload: EMPTY_PAYLOAD_SHA256,
                    body: Bytes::new(),
                    extra: &[],
                    signed_headers: &[],
                    connection_limit: self.timeout,
                })
                .await?;
            if !reply.status.is_success() {
                tracing::warn!(status = reply.status.as_u16(), prefix, "o bucket do serviço `s3` recusou a listagem");
                return Err(match reply.status {
                    StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => ErrorKind::PermissionDenied,
                    _ => ErrorKind::Other,
                });
            }
            match Limited::new(reply.body, MAX_LIST_REPLY).collect().await {
                Ok(collected) => Ok(collected.to_bytes()),
                Err(_) => Err(ErrorKind::InvalidData),
            }
        };
        let xml = self.within(list).await.map_err(failed)?.map_err(failed)?;
        parse_listing(&xml).ok_or_else(|| failed(ErrorKind::InvalidData))
    }

    /// O tamanho, a data e a versão de `key` (`HEAD`), ou `None` se não existe.
    pub(crate) async fn head(&self, key: &StorageKey) -> Result<Option<Head>, StorageError> {
        let failed = |kind| StorageError::Io { action: "consultar", key: key.to_string(), kind };
        let reply =
            self.within(self.send(Method::HEAD, key, EMPTY_PAYLOAD_SHA256, Bytes::new())).await.map_err(failed)?;
        let reply = reply.map_err(failed)?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        expect_success(&reply, key, "consultar").map_err(failed)?;
        let len = content_length(&reply.headers).ok_or_else(|| failed(ErrorKind::InvalidData))?;
        let etag = reply.headers.get(header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
        Ok(Some(Head { len, modified: last_modified(&reply.headers), etag }))
    }

    /// O corpo de `key` para ler aos pedaços (ADR 0444): o `GET` inteiro ou, com `range`, só o
    /// trecho (`206`), na versão `etag` do `HEAD` (`If-Match`), para não juntar pedaços de duas
    /// gravações. O prazo vale até os cabeçalhos; o corpo tem o prazo de inatividade de quem lê.
    pub(crate) async fn fetch(
        &self,
        key: &StorageKey,
        range: Option<(u64, u64)>,
        etag: Option<&str>,
    ) -> Result<Incoming, ErrorKind> {
        let mut extra: Vec<(header::HeaderName, String)> = Vec::new();
        if let Some((start, end)) = range {
            extra.push((header::RANGE, format!("bytes={start}-{end}")));
        }
        if let Some(etag) = etag {
            extra.push((header::IF_MATCH, etag.to_owned()));
        }
        let send = self.send_streaming(key, &extra);
        let reply = self.within(send).await??;
        let expected = if range.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
        if reply.status == StatusCode::PRECONDITION_FAILED {
            // Gravado de novo entre o `HEAD` e o `GET`: quem lê recomeça e recebe a versão nova.
            return Err(ErrorKind::Interrupted);
        }
        expect_success(&reply, key, "ler")?;
        if reply.status != expected {
            return Err(ErrorKind::InvalidData);
        }
        Ok(reply.body)
    }

    /// O prazo de inatividade de quem lê um corpo aos pedaços: o mesmo `storage.s3.timeout`.
    pub(crate) fn idle_timeout(&self) -> Duration {
        self.timeout
    }

    /// Apaga `key`; `false` se não existia. O S3 responde `204` nos dois casos, por isso a
    /// existência é consultada antes.
    pub(crate) async fn delete(&self, key: &StorageKey) -> Result<bool, StorageError> {
        if !self.exists(key).await? {
            return Ok(false);
        }
        let failed = |kind| StorageError::Io { action: "apagar", key: key.to_string(), kind };
        let reply =
            self.within(self.send(Method::DELETE, key, EMPTY_PAYLOAD_SHA256, Bytes::new())).await.map_err(failed)?;
        let reply = reply.map_err(failed)?;
        expect_success(&reply, key, "apagar").map_err(failed)?;
        Ok(true)
    }

    /// `operation` dentro de `storage.s3.timeout`.
    async fn within<T>(&self, operation: impl Future<Output = T>) -> Result<T, ErrorKind> {
        tokio::time::timeout(self.timeout, operation).await.map_err(|_| ErrorKind::TimedOut)
    }

    /// Assina e envia uma requisição para `key`, devolvendo o status, os cabeçalhos e o corpo.
    async fn send(&self, method: Method, key: &StorageKey, payload: &str, body: Bytes) -> Result<Reply, ErrorKind> {
        self.send_with(method, key, &[], payload, body, &[]).await
    }

    /// `send` com uma consulta assinada (`?uploadId=…`) e cabeçalhos a mais, fora da assinatura.
    async fn send_with(
        &self,
        method: Method,
        key: &StorageKey,
        query: &[(&str, &str)],
        payload: &str,
        body: Bytes,
        extra: &[(header::HeaderName, String)],
    ) -> Result<Reply, ErrorKind> {
        self.signed(Signed {
            method,
            key: Some(key),
            query,
            payload,
            body,
            extra,
            signed_headers: &[],
            connection_limit: self.timeout,
        })
        .await
    }

    /// O `GET` de um corpo lido aos pedaços, com cabeçalhos a mais (`Range`, `If-Match`) e o
    /// teto de conexão mais longo (ADR 0444).
    async fn send_streaming(
        &self,
        key: &StorageKey,
        extra: &[(header::HeaderName, String)],
    ) -> Result<Reply, ErrorKind> {
        self.signed(Signed {
            method: Method::GET,
            key: Some(key),
            query: &[],
            payload: EMPTY_PAYLOAD_SHA256,
            body: Bytes::new(),
            extra,
            signed_headers: &[],
            connection_limit: STREAM_CONNECTION_LIMIT,
        })
        .await
    }

    /// Assina e envia a requisição.
    async fn signed(&self, request: Signed<'_>) -> Result<Reply, ErrorKind> {
        let Signed { method, key, query, payload, body, extra, signed_headers, connection_limit } = request;
        let path = match key {
            Some(key) => format!("{}/{}", self.prefix, key.as_str()),
            // A raiz do bucket: `/` com o bucket no host, `/<bucket>` com `path_style`.
            None if self.prefix.is_empty() => "/".to_owned(),
            None => self.prefix.clone(),
        };
        let amz_date = sigv4::amz_date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let authorization = sigv4::authorization(
            &Credentials { access_key_id: &self.access_key_id, secret_access_key: &self.secret_access_key },
            &Scope { region: &self.region, service: "s3" },
            &amz_date,
            &SignedRequest {
                method: method.as_str(),
                path: &path,
                query,
                headers: &[
                    &[("host", self.authority.as_str()), ("x-amz-content-sha256", payload), ("x-amz-date", &amz_date)],
                    signed_headers,
                ]
                .concat(),
                payload_sha256: payload,
            },
        );
        let mut uri = sigv4::encode_path(&path);
        if !query.is_empty() {
            uri.push('?');
            uri.push_str(&sigv4::canonical_query(query));
        }
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, &self.authority)
            .header("x-amz-content-sha256", payload)
            .header("x-amz-date", &amz_date)
            .header(header::AUTHORIZATION, authorization)
            .header(header::USER_AGENT, concat!("rors-storage/", env!("CARGO_PKG_VERSION")));
        for (name, value) in extra {
            request = request.header(name, value);
        }
        for (name, value) in signed_headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Full::new(body)).map_err(|_| ErrorKind::InvalidInput)?;
        let tcp = self.connect().await?;
        if self.tls {
            let name = self.server_name()?;
            let connector = self.connector.as_ref().ok_or(ErrorKind::Unsupported)?;
            let stream = connector.connect(name, tcp).await.map_err(|_| ErrorKind::ConnectionAborted)?;
            exchange(stream, request, connection_limit).await
        } else {
            exchange(tcp, request, connection_limit).await
        }
    }

    async fn connect(&self) -> Result<TcpStream, ErrorKind> {
        let addresses: Vec<SocketAddr> = match &self.host {
            Host::Ipv4(ip) => vec![SocketAddr::new(IpAddr::V4(*ip), self.port)],
            Host::Ipv6(ip) => vec![SocketAddr::new(IpAddr::V6(*ip), self.port)],
            Host::Domain(name) => tokio::net::lookup_host((name.as_str(), self.port))
                .await
                .map_err(|_| ErrorKind::NotFound)?
                .take(MAX_ADDRESSES)
                .collect(),
        };
        for address in addresses {
            if let Ok(stream) = TcpStream::connect(address).await {
                return Ok(stream);
            }
        }
        Err(ErrorKind::ConnectionRefused)
    }

    fn server_name(&self) -> Result<ServerName<'static>, ErrorKind> {
        let name = match &self.host {
            Host::Domain(name) => ServerName::try_from(name.clone()).ok(),
            Host::Ipv4(ip) => Some(ServerName::from(IpAddr::V4(*ip))),
            Host::Ipv6(ip) => Some(ServerName::from(IpAddr::V6(*ip))),
        };
        name.ok_or(ErrorKind::InvalidInput)
    }
}

/// O bucket de `storage.s3.bucket`: de 3 a 63 caracteres entre minúsculas, dígitos, `.` e `-`,
/// com letra ou dígito nas pontas e sem `..`.
fn check_bucket(bucket: &str) -> Result<(), StorageError> {
    let edges = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let valid = (3..=63).contains(&bucket.len())
        && bucket.bytes().all(|b| edges(b) || b == b'.' || b == b'-')
        && bucket.bytes().next().is_some_and(edges)
        && bucket.bytes().last().is_some_and(edges)
        && !bucket.contains("..");
    if valid {
        Ok(())
    } else {
        Err(StorageError::Config(format!(
            "`storage.s3.bucket = \"{bucket}\"` não é um nome de bucket: use de 3 a 63 caracteres entre letras \
             minúsculas, dígitos, `.` e `-`, começando e terminando em letra ou dígito"
        )))
    }
}

/// Um status de sucesso, ou o tipo de falha. O status vai para o log; a resposta do bucket, não.
fn expect_success(reply: &Reply, key: &StorageKey, action: &str) -> Result<(), ErrorKind> {
    if reply.status.is_success() {
        return Ok(());
    }
    tracing::warn!(status = reply.status.as_u16(), key = %key, action, "o bucket do serviço `s3` recusou a operação");
    Err(match reply.status {
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => ErrorKind::PermissionDenied,
        StatusCode::NOT_FOUND => ErrorKind::NotFound,
        _ => ErrorKind::Other,
    })
}

async fn exchange<S>(stream: S, request: Request<Full<Bytes>>, deadline: Duration) -> Result<Reply, ErrorKind>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|_| ErrorKind::ConnectionAborted)?;
    tokio::spawn(async move {
        // A conexão termina com o corpo da resposta; um erro dela aparece na leitura. O prazo
        // solta a conexão de um servidor que nunca fecha.
        let _ = tokio::time::timeout(deadline, conn).await;
    });
    let response: Response<Incoming> = sender.send_request(request).await.map_err(|_| ErrorKind::ConnectionAborted)?;
    let (parts, body) = response.into_parts();
    Ok(Reply { status: parts.status, headers: parts.headers, body })
}

/// O cliente TLS do `endpoint`, conferido no boot: com `ca_file` vazio, as raízes públicas
/// embutidas, montadas uma vez; com ele, só as CAs do arquivo (ADR 0475).
fn tls_connector(ca_file: &str, root: &Path) -> Result<tokio_rustls::TlsConnector, StorageError> {
    static PUBLIC: OnceLock<Option<tokio_rustls::TlsConnector>> = OnceLock::new();
    let unavailable = || StorageError::Config("o cliente TLS do serviço `s3` não pôde ser montado".to_owned());
    if ca_file.is_empty() {
        return PUBLIC
            .get_or_init(|| {
                let mut roots = rustls::RootCertStore::empty();
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                client_config(roots)
            })
            .clone()
            .ok_or_else(unavailable);
    }
    client_config(ca_roots(ca_file, root)?).ok_or_else(unavailable)
}

/// As CAs do `ca_file`, e só elas: as raízes públicas não entram (ADR 0475).
fn ca_roots(ca_file: &str, root: &Path) -> Result<rustls::RootCertStore, StorageError> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject as _;
    let path = root.join(ca_file);
    let bad = |what: &str| StorageError::Config(format!("`storage.s3.ca_file = \"{ca_file}\"` {what}"));
    let certs = CertificateDer::pem_file_iter(&path)
        .map_err(|_| bad("não pôde ser lido: confira o caminho, relativo à raiz do projeto"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| bad("não é um arquivo PEM válido"))?;
    if certs.is_empty() {
        return Err(bad("não tem nenhum certificado (`-----BEGIN CERTIFICATE-----`)"));
    }
    let mut roots = rustls::RootCertStore::empty();
    for cert in certs {
        roots.add(cert).map_err(|_| bad("tem um certificado que não serve como CA"))?;
    }
    Ok(roots)
}

fn client_config(roots: rustls::RootCertStore) -> Option<tokio_rustls::TlsConnector> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(tokio_rustls::TlsConnector::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR 0475: com `ca_file`, as raízes são só as CAs do arquivo, sem as públicas embutidas.
    #[test]
    fn a_ca_file_replaces_the_public_roots() {
        let dir = tempfile::tempdir().unwrap();
        let pem: String = (0..2)
            .map(|_| {
                let key = rcgen::KeyPair::generate().unwrap();
                let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
                params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
                params.self_signed(&key).unwrap().pem()
            })
            .collect();
        std::fs::write(dir.path().join("cas.pem"), pem).unwrap();
        assert_eq!(ca_roots("cas.pem", dir.path()).unwrap().len(), 2, "as duas CAs do arquivo, e nada mais");
        assert!(webpki_roots::TLS_SERVER_ROOTS.len() > 2);
    }

    #[test]
    fn a_big_part_gets_time_to_travel_at_one_mib_per_second() {
        let thirty = Duration::from_secs(30);
        assert_eq!(part_timeout(thirty, 8 * 1024 * 1024), thirty, "a parte padrão fica no prazo da operação");
        assert_eq!(part_timeout(thirty, 512 * 1024 * 1024), Duration::from_secs(512));
        assert_eq!(part_timeout(Duration::from_secs(600), 64 * 1024 * 1024), Duration::from_secs(600));
    }

    #[test]
    fn multipart_xml_is_read_and_written_without_trusting_the_bucket() {
        let created = b"<?xml version=\"1.0\"?><InitiateMultipartUploadResult><Bucket>b</Bucket>\
                        <UploadId>VXBsb2FkIElE.x-y_z</UploadId></InitiateMultipartUploadResult>";
        assert_eq!(xml_text(created, "UploadId").as_deref(), Some("VXBsb2FkIElE.x-y_z"));
        assert_eq!(xml_text(b"<UploadId>sem fim", "UploadId"), None);
        assert_eq!(xml_text(&[0xff, 0xfe], "UploadId"), None, "corpo que não é UTF-8");

        assert!(is_token("\"a54357aff0632cce46d942af68356b38\"", 256));
        for bad in ["", "com espaço", "a<b", "a&b", "a>b", "linha\nnova"] {
            assert!(!is_token(bad, 256), "{bad:?}");
        }
        assert!(!is_token(&"a".repeat(257), 256));

        let body = complete_body(&["\"e1\"".to_owned(), "\"e2\"".to_owned()]);
        assert!(body.starts_with("<CompleteMultipartUpload xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">"));
        assert!(body.contains("<Part><ETag>\"e1\"</ETag><PartNumber>1</PartNumber></Part><Part><ETag>\"e2\"</ETag><PartNumber>2</PartNumber></Part>"), "{body}");
    }

    fn section(endpoint: &str, path_style: bool) -> S3Section {
        let mut s3 = S3Section::default();
        s3.bucket = "loja-arquivos".into();
        s3.endpoint = endpoint.into();
        s3.path_style = path_style;
        s3.access_key_id = "AKIDEXEMPLO".into();
        s3.secret_access_key = "segredo".into();
        s3
    }

    #[test]
    fn the_listing_reads_each_object_and_refuses_a_broken_reply() {
        let xml = b"<ListBucketResult><IsTruncated>true</IsTruncated><Contents><Key>a/1</Key>\
            <LastModified>2026-12-24T10:30:00.000Z</LastModified><Size>7</Size></Contents>\
            <Contents><Key>a/2</Key><Size>0</Size></Contents></ListBucketResult>";
        let (objects, truncated) = parse_listing(xml).unwrap();
        assert!(truncated);
        let shape: Vec<(&str, u64, bool)> =
            objects.iter().map(|o| (o.key.as_str(), o.size, o.modified.is_some())).collect();
        assert_eq!(shape, [("a/1", 7, true), ("a/2", 0, false)]);
        assert!(parse_listing(b"<Contents><Key>a</Key><Size>dez</Size></Contents>").is_none());
        assert!(parse_listing(b"<Contents><Key>a%2</Key><Size>1</Size></Contents>").is_none());
        let (empty, truncated) = parse_listing(b"<ListBucketResult></ListBucketResult>").unwrap();
        assert!(empty.is_empty() && !truncated);
    }

    #[test]
    fn listed_keys_are_url_decoded() {
        assert_eq!(url_decoded("a/x%26y+z%2B%C3%A9").as_deref(), Some("a/x&y z+é"));
        assert_eq!(url_decoded("a/1").as_deref(), Some("a/1"));
        for bad in ["%", "%2", "%zz", "%FF"] {
            assert_eq!(url_decoded(bad), None, "{bad}");
        }
    }

    #[test]
    fn iso_8601_dates_become_system_times() {
        let at = |text| iso_8601(text).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
        assert_eq!(at("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(at("2026-12-24T10:30:05Z"), Some(1_798_108_205));
        for bad in ["2026-12-24 10:30:05Z", "2026-12-24T10:30:05", "2026-12-24T24:00:00Z", "2026-13-01T00:00:00Z", ""] {
            assert_eq!(at(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_bucket_goes_to_the_host_or_to_the_path() {
        let aws = S3::from_section(&section("", false), "production", Path::new(".")).unwrap();
        assert!(aws.tls);
        assert_eq!(
            (aws.authority.as_str(), aws.port, aws.prefix.as_str()),
            ("loja-arquivos.s3.us-east-1.amazonaws.com", 443, "")
        );

        let minio = S3::from_section(&section("http://minio.local:9000", true), "development", Path::new(".")).unwrap();
        assert!(!minio.tls);
        assert_eq!(
            (minio.authority.as_str(), minio.port, minio.prefix.as_str()),
            ("minio.local:9000", 9000, "/loja-arquivos")
        );

        let r2 =
            S3::from_section(&section("https://conta.r2.cloudflarestorage.com/", false), "production", Path::new("."))
                .unwrap();
        assert_eq!(r2.authority, "loja-arquivos.conta.r2.cloudflarestorage.com");
    }

    #[test]
    fn insecure_http_in_production_is_only_for_an_internal_host() {
        let insecure = |endpoint: &str| {
            let mut s3 = section(endpoint, true);
            s3.allow_insecure_http = true;
            S3::from_section(&s3, "production", Path::new("."))
        };
        for internal in [
            "http://seaweedfs:8333",
            "http://localhost:9000",
            "http://10.0.1.7:8333",
            "http://172.20.0.3",
            "http://192.168.1.10:9000",
            "http://127.0.0.1:9000",
            "http://[::1]:9000",
            "http://[fd00::7]:8333",
            "http://2130706433",
            "http://0x7f.1",
            "http://10.0.0.1.",
            "http://SEAWEEDFS:8333",
        ] {
            let s3 = insecure(internal).unwrap_or_else(|e| panic!("{internal}: {e}"));
            assert!(!s3.tls, "{internal}");
        }
        assert_eq!(insecure("http://seaweedfs:8333").unwrap().authority, "seaweedfs:8333");
        for public in [
            "http://s3.exemplo.com",
            "http://seaweedfs.",
            "http://8.8.8.8",
            "http://169.254.169.254",
            "http://[2001:db8::1]",
            "http://134744072",
            "http://0x8.8.8.8",
            "http://0.0.0.0",
            "http://[::ffff:10.0.0.1]",
            "http://[fd00:ec2::254]",
            "http://evil%2Ecom",
        ] {
            let err = insecure(public).err().unwrap_or_else(|| panic!("{public} passou")).to_string();
            assert!(err.contains("só vale para um host da rede interna"), "{public}: {err}");
        }
        let https = insecure("https://s3.exemplo.com").unwrap();
        assert!(https.tls && https.presigns(), "a chave não muda nada com `https://`");
        assert!(!insecure("http://seaweedfs:8333").unwrap().presigns(), "a URL assinada levaria ao host interno");
        let dev = S3::from_section(&section("http://minio.local:9000", true), "development", Path::new(".")).unwrap();
        assert!(dev.presigns(), "o MinIO local de `development` continua com URLs assinadas");
        for bare in ["seaweedfs:8333", "localhost:9000"] {
            let err = insecure(bare).err().unwrap().to_string();
            assert!(err.contains("precisa ser `https://`"), "{bare}: {err}");
        }

        let off = S3::from_section(&section("http://seaweedfs:8333", true), "production", Path::new("."))
            .err()
            .unwrap()
            .to_string();
        assert!(off.contains("storage.s3.allow_insecure_http = true"), "sem a chave, a mensagem ensina: {off}");
    }

    #[test]
    fn a_public_endpoint_signs_urls_for_the_browser_host() {
        let with_public = |endpoint: &str, public: &str, path_style: bool, env: &str| {
            let mut s3 = section(endpoint, path_style);
            s3.allow_insecure_http = true;
            s3.public_endpoint = public.into();
            S3::from_section(&s3, env, Path::new("."))
        };
        let s3 = with_public("http://seaweedfs:8333", "https://arquivos.loja.com", true, "production").unwrap();
        assert!(s3.presigns(), "com o endereço público, o bucket interno volta a ter URLs assinadas");
        let url = s3.presigned_get(&StorageKey::new("a/b.pdf").unwrap(), 60, &[]);
        assert!(url.starts_with("https://arquivos.loja.com/loja-arquivos/a/b.pdf?X-Amz-"), "{url}");
        let (put, _) = s3.presigned_put(&StorageKey::new("a/c.pdf").unwrap(), 3, 60);
        assert!(put.starts_with("https://arquivos.loja.com/loja-arquivos/.rors-uploads/a/c.pdf?"), "{put}");
        assert_eq!(s3.authority, "seaweedfs:8333", "as operações do app continuam pela rede interna");

        let host = with_public("https://s3.exemplo.com", "https://cdn.loja.com:8443", false, "production").unwrap();
        let url = host.presigned_get(&StorageKey::new("a").unwrap(), 60, &[]);
        assert!(url.starts_with("https://loja-arquivos.cdn.loja.com:8443/a?"), "o bucket no host: {url}");

        let refused = |public: &str, path_style: bool| {
            with_public("http://seaweedfs:8333", public, path_style, "production").err().unwrap().to_string()
        };
        for (public, expected) in [
            ("http://arquivos.loja.com", "precisa ser `https://`"),
            ("arquivos.loja.com", "não é uma URL válida"),
            ("arquivos.loja.com:443", "precisa ser `https://`"),
            ("https://u:s3nh4@arquivos.loja.com", "usuário e senha"),
            ("https://arquivos.loja.com/base", "caminho"),
            ("nada disso", "não é uma URL válida"),
        ] {
            let err = refused(public, true);
            assert!(err.contains("storage.s3.public_endpoint") && err.contains(expected), "{public}: {err}");
            assert!(!err.contains("s3nh4"), "{err}");
        }
        assert!(refused("https://203.0.113.7", false).contains("ligue `storage.s3.path_style`"));
        let dev = with_public("http://localhost:9000", "http://localhost:9000", true, "development").unwrap();
        assert!(dev.presign_base().0 == "http", "em desenvolvimento, `http://` vale");
    }

    #[test]
    fn bucket_names_follow_the_s3_rules() {
        for ok in ["abc", "loja-arquivos", "loja.arquivos.2026", &"a".repeat(63)] {
            assert!(check_bucket(ok).is_ok(), "{ok}");
        }
        for bad in ["ab", "Loja", "-loja", "loja-", "loja..x", "loja_x", &"a".repeat(64)] {
            assert!(check_bucket(bad).is_err(), "{bad}");
        }
    }
}
