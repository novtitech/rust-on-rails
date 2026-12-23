//! O serviço `s3` (ADR 0443): um objeto por chave num bucket do AWS S3 ou de um serviço
//! compatível (Cloudflare R2, MinIO, Tigris), com as requisições assinadas pela SigV4
//! (ADR 0442) e enviadas por HTTPS com as raízes públicas embutidas.

use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use rors_core::config::{S3_TIMEOUT_RANGE, S3Section};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::sigv4::{self, Credentials, EMPTY_PAYLOAD_SHA256, Scope, SignedRequest};
use crate::{StorageError, StorageKey};

/// Quantos endereços de um host são tentados na conexão.
const MAX_ADDRESSES: usize = 8;

pub(crate) struct S3 {
    region: String,
    access_key_id: String,
    secret_access_key: String,
    timeout: Duration,
    tls: bool,
    /// O host da conexão e do TLS: `<bucket>.<host>` ou, com `path_style`, o do endpoint.
    host: Host<String>,
    port: u16,
    /// O valor do cabeçalho `Host`: o host e a porta, se não for a padrão.
    authority: String,
    /// O caminho antes da chave: `/<bucket>` com `path_style`, vazio sem ele.
    prefix: String,
}

/// Teto da conexão de um corpo lido aos pedaços. A leitura em si tem o prazo de inatividade
/// por pedaço; este teto só solta uma conexão esquecida (ADR 0444).
const STREAM_CONNECTION_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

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

/// O que uma operação recebeu do bucket.
struct Reply {
    status: StatusCode,
    headers: header::HeaderMap,
    body: Incoming,
}

impl S3 {
    /// Confere `[storage.s3]` no boot. `http://` só passa em `development` e `test`.
    pub(crate) fn from_section(section: &S3Section, env: &str) -> Result<Self, StorageError> {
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

        let endpoint = if section.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", section.region)
        } else {
            section.endpoint.clone()
        };
        // A mensagem não repete o endpoint: uma URL com usuário e senha, recusada logo abaixo,
        // levaria a credencial para o log do boot.
        let bad = |what: &str| invalid(format!("`storage.s3.endpoint` {what}"));
        let url = Url::parse(&endpoint).map_err(|_| bad("não é uma URL válida"))?;
        let tls = match url.scheme() {
            "https" => true,
            "http" if matches!(env, "development" | "test") => false,
            "http" => return Err(bad("precisa ser `https://`; `http://` só vale em `development` e `test`")),
            _ => return Err(bad("precisa ser `https://`")),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err(bad("não pode ter usuário e senha; use `storage.s3.access_key_id` e `secret_access_key`"));
        }
        if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
            return Err(bad("não pode ter caminho, consulta nem fragmento"));
        }
        let endpoint_host = url.host().ok_or_else(|| bad("não tem host"))?.to_owned();
        let port = url.port_or_known_default().ok_or_else(|| bad("não tem porta"))?;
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
        let prefix = if section.path_style { format!("/{}", section.bucket) } else { String::new() };
        Ok(Self {
            region: section.region.clone(),
            access_key_id: section.access_key_id.clone(),
            secret_access_key: section.secret_access_key.clone(),
            timeout,
            tls,
            host,
            port,
            authority,
            prefix,
        })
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
        let send =
            self.send_with(Method::GET, key, EMPTY_PAYLOAD_SHA256, Bytes::new(), &extra, STREAM_CONNECTION_LIMIT);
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
        self.send_with(method, key, payload, body, &[], self.timeout).await
    }

    /// `send` com cabeçalhos a mais, fora da assinatura (`Range`, `If-Match`), e o prazo da
    /// conexão: o da operação, ou mais longo para um corpo lido aos pedaços.
    async fn send_with(
        &self,
        method: Method,
        key: &StorageKey,
        payload: &str,
        body: Bytes,
        extra: &[(header::HeaderName, String)],
        connection_limit: Duration,
    ) -> Result<Reply, ErrorKind> {
        let path = format!("{}/{}", self.prefix, key.as_str());
        let amz_date = sigv4::amz_date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let authorization = sigv4::authorization(
            &Credentials { access_key_id: &self.access_key_id, secret_access_key: &self.secret_access_key },
            &Scope { region: &self.region, service: "s3" },
            &amz_date,
            &SignedRequest {
                method: method.as_str(),
                path: &path,
                query: &[],
                headers: &[("host", &self.authority), ("x-amz-content-sha256", payload), ("x-amz-date", &amz_date)],
                payload_sha256: payload,
            },
        );
        let mut request = Request::builder()
            .method(method)
            .uri(sigv4::encode_path(&path))
            .header(header::HOST, &self.authority)
            .header("x-amz-content-sha256", payload)
            .header("x-amz-date", &amz_date)
            .header(header::AUTHORIZATION, authorization)
            .header(header::USER_AGENT, concat!("rors-storage/", env!("CARGO_PKG_VERSION")));
        for (name, value) in extra {
            request = request.header(name, value);
        }
        let request = request.body(Full::new(body)).map_err(|_| ErrorKind::InvalidInput)?;
        let tcp = self.connect().await?;
        if self.tls {
            let name = self.server_name()?;
            let stream = connector()?.connect(name, tcp).await.map_err(|_| ErrorKind::ConnectionAborted)?;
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

/// O cliente TLS com as raízes públicas embutidas, montado uma vez.
fn connector() -> Result<tokio_rustls::TlsConnector, ErrorKind> {
    static CONNECTOR: OnceLock<Option<tokio_rustls::TlsConnector>> = OnceLock::new();
    CONNECTOR
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .ok()?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Some(tokio_rustls::TlsConnector::from(Arc::new(config)))
        })
        .clone()
        .ok_or(ErrorKind::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_bucket_goes_to_the_host_or_to_the_path() {
        let aws = S3::from_section(&section("", false), "production").unwrap();
        assert!(aws.tls);
        assert_eq!(
            (aws.authority.as_str(), aws.port, aws.prefix.as_str()),
            ("loja-arquivos.s3.us-east-1.amazonaws.com", 443, "")
        );

        let minio = S3::from_section(&section("http://minio.local:9000", true), "development").unwrap();
        assert!(!minio.tls);
        assert_eq!(
            (minio.authority.as_str(), minio.port, minio.prefix.as_str()),
            ("minio.local:9000", 9000, "/loja-arquivos")
        );

        let r2 = S3::from_section(&section("https://conta.r2.cloudflarestorage.com/", false), "production").unwrap();
        assert_eq!(r2.authority, "loja-arquivos.conta.r2.cloudflarestorage.com");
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
