//! `<app> health` (ADR 0466): o healthcheck de um contêiner sem `curl`.
//!
//! A imagem gerada é distroless, sem shell nem cliente HTTP, e o `healthcheck` do Docker Compose
//! (o do Coolify, por exemplo) roda um comando dentro do contêiner. O próprio binário faz o
//! `GET` em `web.ready_path` na instância desta máquina e sai com 0 só com `200`. Com `--live`
//! (ADR 0478), sonda o `web.health_path`: o processo responde, mesmo sem o banco ou com
//! migrations pendentes.
//!
//! Lê só a configuração, sem os ganchos de boot: roda a cada poucos segundos e não abre conexão
//! com o banco nem toca no storage. Quem confere o banco é o `/ready`, no processo do servidor.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::AppBuilder;

/// Prazo da sonda inteira, da conexão à linha de status.
const TIMEOUT: Duration = Duration::from_secs(3);

/// Quanto da resposta é lido: só a linha de status interessa.
const MAX_HEAD: usize = 1024;

/// O que o `health` confere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
    /// `GET web.ready_path` (o padrão): banco, migrations e fora do desligamento (ADR 0029).
    Ready,
    /// `--live`, `GET web.health_path`: o processo responde (ADR 0478).
    Live,
}

impl Probe {
    fn path(self, web: &rors_core::config::WebSection) -> &str {
        match self {
            Self::Ready => &web.ready_path,
            Self::Live => &web.health_path,
        }
    }

    /// A linha de sucesso e o começo da de falha.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Ready => ("pronta", "não está pronta"),
            Self::Live => ("no ar", "não está no ar"),
        }
    }
}

pub(crate) async fn run(builder: AppBuilder, probe_kind: Probe) -> ExitCode {
    let config = match builder.load_config() {
        Ok(config) => config,
        Err(e) => {
            eprintln!("✗ a configuração não pôde ser lida\n{e}");
            return ExitCode::FAILURE;
        }
    };
    let server = &config.framework().server;
    let path = probe_kind.path(&config.framework().web);
    if !server.tls.cert.is_empty() || !server.tls.key.is_empty() {
        eprintln!(
            "✗ `health` fala só HTTP, e o servidor embutido usa TLS (`server.tls`): aponte a sonda do orquestrador \
             para GET {path} em https"
        );
        return ExitCode::FAILURE;
    }
    let (ok, not_ok) = probe_kind.words();
    match tokio::time::timeout(TIMEOUT, probe(&server.host, server.port, path)).await {
        Ok(Ok(200)) => {
            println!("✔ {ok} (GET {path} → 200)");
            ExitCode::SUCCESS
        }
        Ok(Ok(status)) => {
            eprintln!("✗ {not_ok} (GET {path} → {status}); o motivo está no log do servidor");
            ExitCode::FAILURE
        }
        Ok(Err(e)) => {
            eprintln!("✗ o servidor não respondeu em {}:{} ({e})", server.host, server.port);
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!("✗ o servidor não respondeu em {}s (GET {path})", TIMEOUT.as_secs());
            ExitCode::FAILURE
        }
    }
}

/// O endereço que a sonda usa para `host`: o de escuta, ou o de loopback quando o servidor
/// escuta em todos (`0.0.0.0`, `::`).
fn target(host: &str, port: u16) -> Option<SocketAddr> {
    let ip: IpAddr = host.trim_start_matches('[').trim_end_matches(']').parse().ok()?;
    let ip = match ip {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        other => other,
    };
    Some(SocketAddr::new(ip, port))
}

/// O status do `GET path` em `host:port`.
async fn probe(host: &str, port: u16, path: &str) -> std::io::Result<u16> {
    let mut stream = match target(host, port) {
        Some(addr) => tokio::net::TcpStream::connect(addr).await?,
        None => tokio::net::TcpStream::connect((host, port)).await?,
    };
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: rors-health\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut head = Vec::with_capacity(128);
    let mut buf = [0_u8; 256];
    while !head.windows(2).any(|w| w == b"\r\n") && head.len() < MAX_HEAD {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(buf.get(..n).unwrap_or_default());
    }
    status_of(&head).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "resposta HTTP inválida"))
}

/// O código da linha de status (`HTTP/1.1 200 OK`).
fn status_of(head: &[u8]) -> Option<u16> {
    let line = head.split(|b| *b == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?;
    let mut parts = line.split(' ');
    parts.next().filter(|v| v.starts_with("HTTP/1."))?;
    parts.next()?.trim().parse().ok().filter(|code| (100..=599).contains(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_goes_to_loopback_when_the_server_listens_everywhere() {
        assert_eq!(target("0.0.0.0", 3000), Some(SocketAddr::from(([127, 0, 0, 1], 3000))));
        assert_eq!(target("::", 3000), Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 3000)));
        assert_eq!(target("[::]", 80), Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 80)));
        assert_eq!(target("10.0.0.5", 8080), Some(SocketAddr::from(([10, 0, 0, 5], 8080))));
        assert_eq!(target("localhost", 3000), None, "um nome é resolvido na conexão");
    }

    #[test]
    fn live_probes_the_health_path() {
        let web = rors_core::config::WebSection {
            health_path: "/up".into(),
            ready_path: "/pronto".into(),
            ..Default::default()
        };
        assert_eq!(Probe::Ready.path(&web), "/pronto");
        assert_eq!(Probe::Live.path(&web), "/up");
    }

    #[test]
    fn only_a_well_formed_status_line_counts() {
        assert_eq!(status_of(b"HTTP/1.1 200 OK\r\n"), Some(200));
        assert_eq!(status_of(b"HTTP/1.1 503 Service Unavailable\r\ncontent-type: x\r\n"), Some(503));
        assert_eq!(status_of(b"HTTP/1.0 204\r\n"), Some(204));
        assert_eq!(status_of(b"SSH-2.0-OpenSSH\r\n"), None);
        assert_eq!(status_of(b"RTSP/1.0 200 OK\r\n"), None, "só HTTP/1.x");
        assert_eq!(status_of(b"HTTP/1.1 abc\r\n"), None);
        assert_eq!(status_of(b"HTTP/1.1 999 x\r\n"), None);
        assert_eq!(status_of(b""), None);
    }

    #[tokio::test]
    async fn the_probe_reads_the_status_of_the_ready_path() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0_u8; 512];
            let n = socket.read(&mut request).await.unwrap();
            socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n").await.unwrap();
            String::from_utf8_lossy(request.get(..n).unwrap()).into_owned()
        });
        assert_eq!(probe("0.0.0.0", port, "/ready").await.unwrap(), 503);
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /ready HTTP/1.1\r\n"), "{request}");
    }
}
