//! Socket de controle (Unix): uma linha de JSON por pedido e uma por resposta.
//!
//! Quem pode escrever no socket controla o tráfego. Ele é criado com permissão `0660`: dono e
//! grupo (o usuário do deploy) apenas.

use std::net::SocketAddr;
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::proxy::{AppStatus, Shared};

/// Pedido maior que isto é recusado.
const MAX_REQUEST: u64 = 64 * 1024;
/// Prazo para o cliente mandar o pedido.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Prazo padrão e máximo do readiness no `switch`.
pub const DEFAULT_SWITCH_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_SWITCH_TIMEOUT: Duration = Duration::from_secs(600);

/// Um pedido ao proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum ControlRequest {
    /// Os apps e o upstream ativo de cada um.
    Status,
    /// Troca o upstream de `app` quando o readiness de `upstream` responder `200`.
    Switch {
        app: String,
        upstream: String,
        /// Espera pelo readiness, em ms (padrão 60 s, no máximo 10 min).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
}

/// A resposta do proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppStatusWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<SocketAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<SocketAddr>,
}

/// [`AppStatus`] no fio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppStatusWire {
    pub name: String,
    pub hosts: Vec<String>,
    pub upstream: SocketAddr,
    pub in_flight: u64,
    pub requests: u64,
    /// Túneis WebSocket abertos (ADR 0326); ausente na resposta de um proxy anterior, vale `0`.
    #[serde(default)]
    pub tunnels: u64,
}

impl From<AppStatus> for AppStatusWire {
    fn from(s: AppStatus) -> Self {
        Self {
            name: s.name,
            hosts: s.hosts,
            upstream: s.upstream,
            in_flight: s.in_flight,
            requests: s.requests,
            tunnels: s.tunnels,
        }
    }
}

impl ControlResponse {
    fn failure(code: &str, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            code: Some(code.to_owned()),
            error: Some(error.into()),
            apps: Vec::new(),
            previous: None,
            upstream: None,
        }
    }

    fn success() -> Self {
        Self { ok: true, code: None, error: None, apps: Vec::new(), previous: None, upstream: None }
    }
}

/// O socket criado por esta instância: só ele é apagado no desligamento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SocketId {
    dev: u64,
    ino: u64,
}

impl SocketId {
    fn of(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::symlink_metadata(path).ok()?;
        meta.file_type().is_socket().then(|| Self { dev: meta.dev(), ino: meta.ino() })
    }

    /// Apaga `path` se ainda é o socket criado por esta instância (e não o de uma instância
    /// nova que já ocupou o caminho).
    pub(crate) fn remove_if_ours(self, path: &Path) {
        if Self::of(path) == Some(self) {
            // Falhar aqui só deixa um socket morto, que o próximo início apaga.
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Abre o socket em `path` com permissão `0660`.
///
/// - A pasta precisa existir, ser uma pasta de verdade e não dar acesso a outros usuários
///   (ex.: `0750`): assim ninguém de fora alcança o socket, nem na janela entre a criação e o
///   `chmod`, nem trocando o arquivo por um link.
/// - Um socket esquecido por um processo que já acabou é apagado. Se ainda há um proxy
///   atendendo nele, é erro: duas instâncias não dividem o controle.
/// - Qualquer outro tipo de arquivo no caminho é erro.
pub(crate) fn bind(path: &Path) -> Result<(UnixListener, SocketId), String> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("pasta {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} precisa ser uma pasta (não um link)", dir.display()));
    }
    if meta.permissions().mode() & 0o007 != 0 {
        return Err(format!(
            "a pasta {} dá acesso a outros usuários (modo {:o}); use uma pasta só do proxy e do grupo do deploy, \
             como `install -d -m 0750 -g deploy {}`",
            dir.display(),
            meta.permissions().mode() & 0o7777,
            dir.display()
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            if std::os::unix::net::UnixStream::connect(path).is_ok() {
                return Err(
                    "outro rors-proxy já atende neste socket; pare-o antes ou use outro `server.control`".into()
                );
            }
            std::fs::remove_file(path).map_err(|e| format!("não foi possível apagar o socket antigo: {e}"))?;
        }
        Ok(_) => return Err("o caminho existe e não é um socket".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let listener = UnixListener::bind(path).map_err(|e| e.to_string())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660)).map_err(|e| e.to_string())?;
    let id = SocketId::of(path).ok_or_else(|| "o socket sumiu logo depois de criado".to_owned())?;
    Ok((listener, id))
}

pub(crate) async fn serve(listener: UnixListener, shared: Arc<Shared>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let shared = Arc::clone(&shared);
                tokio::spawn(async move {
                    if let Err(error) = connection(stream, &shared).await {
                        tracing::debug!(%error, "conexão de controle encerrada com erro");
                    }
                });
            }
            Err(error) => {
                tracing::warn!(%error, "falha ao aceitar no socket de controle");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

async fn connection(stream: UnixStream, shared: &Shared) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let mut reader = BufReader::new(read.take(MAX_REQUEST));
    let response = match tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut line)).await {
        Ok(Ok(_)) if line.ends_with('\n') => match serde_json::from_str::<ControlRequest>(&line) {
            Ok(request) => dispatch(request, shared).await,
            Err(e) => ControlResponse::failure("RORS-PROXY-003", format!("pedido inválido: {e}")),
        },
        Ok(Ok(_)) => ControlResponse::failure("RORS-PROXY-003", "pedido sem fim de linha ou grande demais"),
        Ok(Err(e)) => ControlResponse::failure("RORS-PROXY-003", format!("pedido ilegível: {e}")),
        Err(_) => ControlResponse::failure("RORS-PROXY-003", "o pedido não chegou a tempo"),
    };
    let mut out = serde_json::to_vec(&response).map_err(std::io::Error::other)?;
    out.push(b'\n');
    write.write_all(&out).await?;
    write.shutdown().await
}

async fn dispatch(request: ControlRequest, shared: &Shared) -> ControlResponse {
    match request {
        ControlRequest::Status => ControlResponse {
            apps: shared.status().into_iter().map(Into::into).collect(),
            ..ControlResponse::success()
        },
        ControlRequest::Switch { app, upstream, timeout_ms } => {
            let Ok(addr) = upstream.parse::<SocketAddr>() else {
                return ControlResponse::failure(
                    "RORS-PROXY-003",
                    format!("upstream {upstream:?} precisa ser `IP:porta` (ex.: \"127.0.0.1:3001\")"),
                );
            };
            let timeout = timeout_ms.map_or(DEFAULT_SWITCH_TIMEOUT, Duration::from_millis).min(MAX_SWITCH_TIMEOUT);
            match shared.switch(&app, addr, timeout).await {
                Ok(previous) => {
                    ControlResponse { previous: Some(previous), upstream: Some(addr), ..ControlResponse::success() }
                }
                Err(e) => ControlResponse::failure(e.code(), e.message()),
            }
        }
    }
}

/// Erro do lado do cliente do socket (`RORS-PROXY-005`).
#[derive(Debug, thiserror::Error)]
#[error("[RORS-PROXY-005] socket de controle {path}: {reason}")]
pub struct ClientError {
    pub path: String,
    pub reason: String,
}

/// Manda `request` ao proxy em `socket` e espera a resposta por até `timeout`.
///
/// # Errors
///
/// `RORS-PROXY-005`: o proxy não está rodando, sem permissão no socket, prazo estourado ou
/// resposta ilegível.
pub async fn request(
    socket: &Path,
    request: &ControlRequest,
    timeout: Duration,
) -> Result<ControlResponse, ClientError> {
    let fail = |reason: String| ClientError { path: socket.display().to_string(), reason };
    let exchange = async {
        let mut stream = UnixStream::connect(socket).await.map_err(|e| {
            fail(format!("{e}; o `rors-proxy run` está rodando e o seu usuário está no grupo do socket?"))
        })?;
        let mut line = serde_json::to_vec(request).map_err(|e| fail(e.to_string()))?;
        line.push(b'\n');
        stream.write_all(&line).await.map_err(|e| fail(e.to_string()))?;
        let mut reply = String::new();
        BufReader::new(stream.take(MAX_REQUEST)).read_line(&mut reply).await.map_err(|e| fail(e.to_string()))?;
        serde_json::from_str(&reply).map_err(|e| fail(format!("resposta ilegível: {e}")))
    };
    tokio::time::timeout(timeout, exchange).await.map_err(|_| fail("o proxy não respondeu a tempo".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_of_an_older_proxy_reads_with_no_tunnels() {
        let older = r#"{"name":"loja","hosts":["loja.test"],"upstream":"127.0.0.1:8080","in_flight":1,"requests":9}"#;
        let app: AppStatusWire = serde_json::from_str(older).unwrap();
        assert_eq!((app.in_flight, app.requests, app.tunnels), (1, 9, 0));
        let newer = r#"{"name":"loja","hosts":[],"upstream":"127.0.0.1:8080","in_flight":0,"requests":0,"tunnels":3}"#;
        assert_eq!(serde_json::from_str::<AppStatusWire>(newer).unwrap().tunnels, 3);
    }
}
