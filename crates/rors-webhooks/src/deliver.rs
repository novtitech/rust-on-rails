//! Uma tentativa de entrega: resolve, confere os endereços, conecta, assina e faz o `POST`.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use hmac::{Hmac, KeyInit, Mac};
use http_body_util::Full;
use hyper::header::{CONTENT_TYPE, HOST, HeaderName, HeaderValue, USER_AGENT};
use hyper_util::rt::TokioIo;
use rors_core::config::OutgoingWebhookSection;
use rustls::pki_types::ServerName;
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::WebhookError;

/// Quantos endereços resolvidos a entrega confere e tenta, no máximo.
const MAX_ADDRESSES: usize = 16;

/// O que a entrega precisa de um webhook enfileirado.
pub(crate) struct Attempt<'a> {
    pub(crate) id: &'a str,
    pub(crate) event: &'a str,
    pub(crate) body: &'a str,
}

/// Faz uma tentativa de entrega dentro do prazo do destino. `Ok` com o status 2xx.
pub(crate) async fn deliver(dest: &OutgoingWebhookSection, attempt: &Attempt<'_>) -> Result<u16, WebhookError> {
    let timeout = dest.timeout.as_duration();
    match tokio::time::timeout(timeout, send(dest, attempt)).await {
        Ok(result) => result,
        Err(_) => Err(WebhookError::Delivery(format!("o prazo de {} estourou", dest.timeout))),
    }
}

async fn send(dest: &OutgoingWebhookSection, attempt: &Attempt<'_>) -> Result<u16, WebhookError> {
    let target = Target::parse(&dest.url)?;
    let addresses = target.resolve().await?;
    // Link-local (os metadados de nuvem) é recusado sempre; o resto que não é público, só sem
    // `allow_private_networks`.
    let refused = |ip| match dest.allow_private_networks {
        true => crate::net::is_link_local(ip),
        false => !crate::net::is_public(ip),
    };
    if addresses.iter().any(|a| refused(a.ip())) {
        return Err(WebhookError::PrivateAddress);
    }
    let tcp = connect(&addresses).await?;
    let request = target.request(dest, attempt)?;
    let deadline = dest.timeout.as_duration();
    if target.tls {
        let name = target.server_name()?;
        let stream = connector()?
            .connect(name, tcp)
            .await
            .map_err(|_| WebhookError::Delivery("o TLS com quem recebe falhou".into()))?;
        exchange(stream, request, deadline).await
    } else {
        exchange(tcp, request, deadline).await
    }
}

/// A URL do destino já conferida: esquema, host, porta e o caminho com a query.
struct Target {
    tls: bool,
    host: Host<String>,
    port: u16,
    authority: String,
    path: String,
}

impl Target {
    fn parse(raw: &str) -> Result<Self, WebhookError> {
        // As mensagens não repetem a URL: ela pode levar um token.
        let invalid = |what: &str| WebhookError::Invalid(format!("a URL do destino {what}"));
        let url = Url::parse(raw).map_err(|_| invalid("não é válida"))?;
        let tls = match url.scheme() {
            "https" => true,
            // O `http://` só passa pela configuração em `development` e `test`.
            "http" => false,
            _ => return Err(invalid("precisa ser `https://`")),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid("não pode ter usuário e senha"));
        }
        let host = url.host().ok_or_else(|| invalid("não tem host"))?.to_owned();
        let port = url.port_or_known_default().ok_or_else(|| invalid("não tem porta"))?;
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };
        let path = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        Ok(Self { tls, host, port, authority, path })
    }

    async fn resolve(&self) -> Result<Vec<SocketAddr>, WebhookError> {
        let ip = match &self.host {
            Host::Ipv4(ip) => IpAddr::V4(*ip),
            Host::Ipv6(ip) => IpAddr::V6(*ip),
            Host::Domain(name) => {
                let found = tokio::net::lookup_host((name.as_str(), self.port))
                    .await
                    .map_err(|_| WebhookError::Delivery("o host do destino não resolveu".into()))?;
                let addresses: Vec<SocketAddr> = found.take(MAX_ADDRESSES).collect();
                if addresses.is_empty() {
                    return Err(WebhookError::Delivery("o host do destino não resolveu".into()));
                }
                return Ok(addresses);
            }
        };
        Ok(vec![SocketAddr::new(ip, self.port)])
    }

    fn server_name(&self) -> Result<ServerName<'static>, WebhookError> {
        let name = match &self.host {
            Host::Domain(name) => ServerName::try_from(name.clone()).ok(),
            Host::Ipv4(ip) => Some(ServerName::from(IpAddr::V4(*ip))),
            Host::Ipv6(ip) => Some(ServerName::from(IpAddr::V6(*ip))),
        };
        name.ok_or_else(|| WebhookError::Invalid("o host da URL do destino não serve para o TLS".into()))
    }

    fn request(
        &self,
        dest: &OutgoingWebhookSection,
        attempt: &Attempt<'_>,
    ) -> Result<hyper::Request<Full<Bytes>>, WebhookError> {
        let header = HeaderName::from_bytes(dest.header.as_bytes())
            .map_err(|_| WebhookError::Invalid("o cabeçalho de assinatura não é um nome HTTP válido".into()))?;
        let signature = sign(dest.secret.as_bytes(), unix_now(), attempt.body.as_bytes());
        let value = |text: &str| {
            HeaderValue::from_str(text).map_err(|_| WebhookError::Invalid("valor de cabeçalho inválido".into()))
        };
        hyper::Request::post(self.path.as_str())
            .header(HOST, value(&self.authority)?)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .header(USER_AGENT, HeaderValue::from_static(concat!("rors-webhooks/", env!("CARGO_PKG_VERSION"))))
            .header("webhook-id", value(attempt.id)?)
            .header("webhook-event", value(attempt.event)?)
            .header(header, value(&signature)?)
            .body(Full::new(Bytes::copy_from_slice(attempt.body.as_bytes())))
            .map_err(|_| WebhookError::Invalid("a requisição do webhook não pôde ser montada".into()))
    }
}

/// Conecta no primeiro endereço que aceitar, sempre um dos já conferidos.
async fn connect(addresses: &[SocketAddr]) -> Result<TcpStream, WebhookError> {
    for address in addresses {
        if let Ok(stream) = TcpStream::connect(address).await {
            return Ok(stream);
        }
    }
    Err(WebhookError::Delivery("a conexão com quem recebe falhou".into()))
}

async fn exchange<S>(
    stream: S,
    request: hyper::Request<Full<Bytes>>,
    deadline: std::time::Duration,
) -> Result<u16, WebhookError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| WebhookError::Delivery("a conversa HTTP com quem recebe falhou".into()))?;
    tokio::spawn(async move {
        // A conexão termina com a resposta; um erro dela já aparece no `send_request`. O prazo
        // solta a conexão de quem nunca lê, para a task não ficar presa no fechamento.
        let _ = tokio::time::timeout(deadline, conn).await;
    });
    let response =
        sender.send_request(request).await.map_err(|_| WebhookError::Delivery("quem recebe não respondeu".into()))?;
    // Redirecionamentos não são seguidos: o destino é só a URL configurada.
    let status = response.status();
    if status.is_success() {
        Ok(status.as_u16())
    } else {
        Err(WebhookError::Delivery(format!("quem recebe respondeu {}", status.as_u16())))
    }
}

/// O cliente TLS com as raízes públicas embutidas, montado uma vez.
fn connector() -> Result<tokio_rustls::TlsConnector, WebhookError> {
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
        .ok_or_else(|| WebhookError::Delivery("o cliente TLS não pôde ser montado".into()))
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `t=<segundos>,v1=<hex>` com o HMAC-SHA256 de `<segundos>.<corpo>`: o formato que
/// `rors::webhook::verify` confere na entrada, assinado de novo a cada tentativa.
pub(crate) fn sign(secret: &[u8], unix_seconds: i64, body: &[u8]) -> String {
    use std::fmt::Write as _;

    let t = unix_seconds.to_string();
    let digest = match Hmac::<Sha256>::new_from_slice(secret) {
        Ok(mut mac) => {
            mac.update(t.as_bytes());
            mac.update(b".");
            mac.update(body);
            mac.finalize().into_bytes()
        }
        // O HMAC aceita chave de qualquer tamanho: este ramo não acontece.
        Err(_) => Default::default(),
    };
    let mut header = format!("t={t},v1=");
    for byte in digest {
        // Escrever numa `String` não falha.
        let _ = write!(header, "{byte:02x}");
    }
    header
}
