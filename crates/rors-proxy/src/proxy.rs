//! O proxy: aceita conexões HTTP/1.1, escolhe o app pelo `Host` e repassa ao upstream ativo.
//! Uma requisição WebSocket (`Upgrade: websocket`) vira um túnel com o upstream (ADR 0325).

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt as _, Empty, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode, Uri};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream, UnixListener};
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

use crate::config::{App, ProxyConfig, normalize_host};
use crate::state::{self, State};

pub(crate) type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(crate) type Body = BoxBody<Bytes, BoxError>;

/// Prazo de cada tentativa do `/ready` durante o `switch`.
const READY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Intervalo entre as tentativas do `/ready`.
const READY_PROBE_INTERVAL: Duration = Duration::from_millis(250);

/// Cabeçalhos de uma conexão só (RFC 9110 §7.6.1), nunca repassados.
const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Cabeçalhos de encaminhamento vindos do cliente: falsificáveis, então o proxy os descarta e
/// escreve os próprios.
const CLIENT_FORWARDING: [&str; 5] =
    ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip"];

/// Falha ao subir o proxy.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("[RORS-PROXY-001] não foi possível escutar em {addr}: {source}")]
    Listen { addr: String, source: std::io::Error },
    #[error("[RORS-PROXY-001] socket de controle {path}: {reason}")]
    Control { path: String, reason: String },
    #[error("[RORS-PROXY-001] HTTPS: {0}")]
    Tls(String),
}

/// Um app em execução.
#[derive(Debug)]
pub(crate) struct AppRuntime {
    pub name: String,
    pub hosts: Vec<String>,
    pub ready_path: String,
    /// Certificado por ACME: o HTTP responde os desafios dos hosts deste app.
    acme: bool,
    active: RwLock<SocketAddr>,
    in_flight: AtomicU64,
    requests: AtomicU64,
    /// Túneis WebSocket abertos agora, em qualquer upstream (ADR 0327).
    tunnels: AtomicU64,
}

impl AppRuntime {
    pub(crate) fn active(&self) -> SocketAddr {
        *self.active.read().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Situação de um app, para o `status`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppStatus {
    pub name: String,
    pub hosts: Vec<String>,
    pub upstream: SocketAddr,
    /// Requisições esperando a resposta do upstream agora.
    pub in_flight: u64,
    /// Requisições atendidas desde o início do processo.
    pub requests: u64,
    /// Túneis WebSocket abertos agora (ADR 0327). Depois de um `switch`, os do upstream antigo
    /// continuam contando até fecharem.
    pub tunnels: u64,
}

/// Estado compartilhado entre as conexões e o controle.
#[derive(Debug)]
pub(crate) struct Shared {
    apps: Vec<Arc<AppRuntime>>,
    by_host: HashMap<String, usize>,
    client: Client<HttpConnector, Body>,
    upstream_timeout: Duration,
    state_path: PathBuf,
    /// Uma troca por vez: o estado gravado é sempre o de uma troca inteira.
    switching: tokio::sync::Mutex<()>,
    /// Desafios ACME HTTP-01 pendentes (ADR 0064).
    pub(crate) challenges: Arc<crate::acme::Challenges>,
}

/// Recusa de um `switch`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SwitchError {
    UnknownApp(String),
    NotReady { upstream: SocketAddr, waited: Duration },
    State(String),
}

impl SwitchError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::UnknownApp(_) => "RORS-PROXY-003",
            Self::NotReady { .. } => "RORS-PROXY-002",
            Self::State(_) => "RORS-PROXY-004",
        }
    }

    pub(crate) fn message(&self) -> String {
        match self {
            Self::UnknownApp(app) => format!("app `{app}` não existe no proxy.toml"),
            Self::NotReady { upstream, waited } => format!(
                "o upstream {upstream} não respondeu 200 no readiness em {}; nada foi trocado",
                rors_core::HumanDuration(*waited)
            ),
            Self::State(e) => format!("não foi possível gravar o estado ({e}); nada foi trocado"),
        }
    }
}

impl Shared {
    fn new(config: &ProxyConfig, state: &State) -> Self {
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(config.server.connect_timeout.as_duration()));
        connector.set_nodelay(true);
        connector.enforce_http(true);
        let client = Client::builder(TokioExecutor::new())
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_timer(TokioTimer::new())
            .build(connector);
        let mut by_host = HashMap::new();
        let apps = config
            .apps
            .iter()
            .enumerate()
            .map(|(i, app): (usize, &App)| {
                for host in &app.hosts {
                    by_host.insert(host.clone(), i);
                }
                let active = state.apps.get(&app.name).copied().unwrap_or(app.upstream);
                Arc::new(AppRuntime {
                    name: app.name.clone(),
                    hosts: app.hosts.clone(),
                    ready_path: app.ready_path.clone(),
                    acme: app.acme,
                    active: RwLock::new(active),
                    in_flight: AtomicU64::new(0),
                    requests: AtomicU64::new(0),
                    tunnels: AtomicU64::new(0),
                })
            })
            .collect();
        Self {
            apps,
            by_host,
            client,
            upstream_timeout: config.server.upstream_timeout.as_duration(),
            state_path: config.server.state.clone(),
            switching: tokio::sync::Mutex::new(()),
            challenges: Arc::default(),
        }
    }

    pub(crate) fn status(&self) -> Vec<AppStatus> {
        self.apps
            .iter()
            .map(|a| AppStatus {
                name: a.name.clone(),
                hosts: a.hosts.clone(),
                upstream: a.active(),
                in_flight: a.in_flight.load(Ordering::Relaxed),
                requests: a.requests.load(Ordering::Relaxed),
                tunnels: a.tunnels.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// Troca o upstream de `app` depois que o readiness do novo responde `200` dentro de
    /// `timeout`. Grava o estado antes de trocar: se a gravação falha, nada muda. Devolve o
    /// upstream anterior.
    pub(crate) async fn switch(
        &self,
        app: &str,
        upstream: SocketAddr,
        timeout: Duration,
    ) -> Result<SocketAddr, SwitchError> {
        let runtime =
            self.apps.iter().find(|a| a.name == app).ok_or_else(|| SwitchError::UnknownApp(app.to_owned()))?;
        let _one_at_a_time = self.switching.lock().await;
        if !self.wait_ready(upstream, &runtime.ready_path, timeout).await {
            return Err(SwitchError::NotReady { upstream, waited: timeout });
        }
        let apps: BTreeMap<String, SocketAddr> =
            self.apps.iter().map(|a| (a.name.clone(), if a.name == app { upstream } else { a.active() })).collect();
        state::save(&self.state_path, &State { version: 1, apps })
            .await
            .map_err(|e| SwitchError::State(e.to_string()))?;
        let previous =
            std::mem::replace(&mut *runtime.active.write().unwrap_or_else(PoisonError::into_inner), upstream);
        tracing::info!(app, %previous, %upstream, "upstream trocado");
        Ok(previous)
    }

    async fn wait_ready(&self, upstream: SocketAddr, path: &str, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.probe(upstream, path).await {
                return true;
            }
            if tokio::time::Instant::now() + READY_PROBE_INTERVAL >= deadline {
                return false;
            }
            tokio::time::sleep(READY_PROBE_INTERVAL).await;
        }
    }

    async fn probe(&self, upstream: SocketAddr, path: &str) -> bool {
        let Ok(uri) = format!("http://{upstream}{path}").parse::<Uri>() else { return false };
        let Ok(req) = Request::get(uri).header(header::HOST, upstream.to_string()).body(empty()) else {
            return false;
        };
        matches!(
            tokio::time::timeout(READY_PROBE_TIMEOUT, self.client.request(req)).await,
            Ok(Ok(res)) if res.status() == StatusCode::OK
        )
    }

    /// Atende uma requisição de cliente. Um WebSocket aceito pelo upstream (`101`) deixa em
    /// `tunnel` a tarefa que liga as duas pontas (ADR 0325).
    async fn handle(
        &self,
        peer: SocketAddr,
        proto: Proto,
        mut req: Request<Incoming>,
        tunnel: &Tunnel,
    ) -> Response<Body> {
        if req.method() == hyper::Method::CONNECT {
            return text(StatusCode::METHOD_NOT_ALLOWED, "rors-proxy: CONNECT não é aceito\n");
        }
        let (host, host_header) = match request_host(&req) {
            Ok(pair) => pair,
            Err(reason) => return text(StatusCode::BAD_REQUEST, reason),
        };
        let Some((index, app)) = self.by_host.get(&host).and_then(|i| Some((*i, self.apps.get(*i)?))) else {
            return text(StatusCode::NOT_FOUND, "rors-proxy: host desconhecido\n");
        };
        // O desafio HTTP-01 chega pelo HTTP, antes do redirecionamento, e só para os hosts de um
        // app ACME. O token não pendente recebe `404`, sem passar para a aplicação.
        if let (true, Proto::Http { .. }, Some(token)) =
            (app.acme, proto, req.uri().path().strip_prefix(crate::acme::CHALLENGE_PREFIX))
        {
            return match self.challenges.answer(&host, token).filter(|_| crate::acme::valid_token(token)) {
                Some(answer) => {
                    let mut res = Response::new(Full::new(Bytes::from(answer)).map_err(|never| match never {}).boxed());
                    res.headers_mut()
                        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
                    res
                }
                None => text(StatusCode::NOT_FOUND, "rors-proxy: desafio ACME desconhecido\n"),
            };
        }
        match proto {
            Proto::Http { redirect_to: Some(port) } => return redirect_to_https(&host, port, req.uri()),
            // O certificado foi escolhido pelo SNI: um `Host` de outro app na mesma conexão
            // (domain fronting) não passa.
            Proto::Https { sni_app } if sni_app != Some(index) => {
                return text(StatusCode::MISDIRECTED_REQUEST, "rors-proxy: o Host não é o do certificado da conexão\n");
            }
            _ => {}
        }
        let upstream = app.active();
        // O `on` tira a promessa do upgrade das extensões: ela não vai junto para o upstream.
        let websocket = wants_websocket(&req).then(|| hyper::upgrade::on(&mut req));
        let (mut parts, body) = req.into_parts();
        let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
        let Ok(uri) = format!("http://{upstream}{path}").parse::<Uri>() else {
            return text(StatusCode::BAD_REQUEST, "rors-proxy: caminho inválido\n");
        };
        parts.uri = uri;
        parts.version = hyper::Version::HTTP_11;
        forwarding_headers(&mut parts.headers, peer, &host, proto.scheme());
        // `Connection: host` tiraria o `Host` acima; o app recebe sempre o do cliente.
        parts.headers.insert(header::HOST, host_header);
        if websocket.is_some() {
            // Os cabeçalhos de conexão saíram com os demais; o WebSocket volta a pedi-los.
            parts.headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
            parts.headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        }
        let req = Request::from_parts(parts, body.map_err(|e| Box::new(e) as BoxError).boxed());

        app.requests.fetch_add(1, Ordering::Relaxed);
        app.in_flight.fetch_add(1, Ordering::Relaxed);
        let _in_flight = InFlight(&app.in_flight);
        match tokio::time::timeout(self.upstream_timeout, self.client.request(req)).await {
            Ok(Ok(res)) if res.status() == StatusCode::SWITCHING_PROTOCOLS => match websocket {
                Some(client) if upgrades_to_websocket(res.headers()) => {
                    open_tunnel(Arc::clone(app), client, res, tunnel)
                }
                _ => {
                    tracing::warn!(app = %app.name, %upstream, "upstream respondeu 101 sem um WebSocket pedido");
                    text(StatusCode::BAD_GATEWAY, "rors-proxy: a aplicação trocou de protocolo sem pedido\n")
                }
            },
            Ok(Ok(res)) => {
                let (mut parts, body) = res.into_parts();
                strip_hop_by_hop(&mut parts.headers);
                Response::from_parts(parts, body.map_err(|e| Box::new(e) as BoxError).boxed())
            }
            Ok(Err(error)) => {
                tracing::warn!(app = %app.name, %upstream, %error, "upstream não respondeu");
                text(StatusCode::BAD_GATEWAY, "rors-proxy: a aplicação não respondeu\n")
            }
            Err(_) => {
                tracing::warn!(app = %app.name, %upstream, "upstream passou do prazo");
                text(StatusCode::GATEWAY_TIMEOUT, "rors-proxy: a aplicação demorou demais\n")
            }
        }
    }
}

/// O que cada conexão segura até fechar: o aviso de desligamento e um remetente do canal que o
/// `run` espera esvaziar (ADR 0325).
#[derive(Debug)]
struct Drain {
    stop: tokio::sync::watch::Receiver<bool>,
    _alive: tokio::sync::mpsc::Sender<()>,
}

/// A tarefa do túnel WebSocket de uma conexão, se houver: o HTTP/1.1 não atende outra
/// requisição depois do upgrade, então cabe uma só.
type Tunnel = Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>;

/// Um pedido de WebSocket (RFC 6455 §4.1): `GET` em HTTP/1.1, `Connection` com `upgrade` e um
/// único `Upgrade: websocket`. Outros protocolos (`h2c`) não sobem: o cabeçalho sai, como antes.
fn wants_websocket<B>(req: &Request<B>) -> bool {
    req.method() == hyper::Method::GET
        && req.version() == hyper::Version::HTTP_11
        && connection_has_upgrade(req.headers())
        && single_websocket_upgrade(req.headers())
}

/// A resposta `101` do upstream troca mesmo para WebSocket.
fn upgrades_to_websocket(headers: &HeaderMap) -> bool {
    connection_has_upgrade(headers) && single_websocket_upgrade(headers)
}

fn connection_has_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
}

fn single_websocket_upgrade(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(header::UPGRADE).iter();
    matches!((values.next(), values.next()), (Some(v), None) if v.as_bytes().eq_ignore_ascii_case(b"websocket"))
}

/// Responde o `101` ao cliente e deixa em `tunnel` a tarefa que, com as duas conexões trocadas,
/// copia os bytes nos dois sentidos até uma ponta fechar. Os cabeçalhos do WebSocket
/// (`Sec-WebSocket-Accept`, `-Protocol`, `-Extensions`) seguem; os de conexão são os do proxy.
fn open_tunnel(
    app: Arc<AppRuntime>,
    client: hyper::upgrade::OnUpgrade,
    mut res: Response<Incoming>,
    tunnel: &Tunnel,
) -> Response<Body> {
    let upstream = hyper::upgrade::on(&mut res);
    let task = tokio::spawn(async move {
        let (client, upstream) = match tokio::try_join!(client, upstream) {
            Ok(pair) => pair,
            Err(error) => {
                tracing::debug!(%error, "o upgrade para WebSocket não se completou");
                return;
            }
        };
        // Conta no `status` enquanto o túnel vive; a guarda desconta também no `abort`.
        app.tunnels.fetch_add(1, Ordering::Relaxed);
        let _open = InFlight(&app.tunnels);
        let (mut client, mut upstream) = (TokioIo::new(client), TokioIo::new(upstream));
        if let Err(error) = tokio::io::copy_bidirectional(&mut client, &mut upstream).await {
            tracing::debug!(%error, "túnel WebSocket encerrado com erro");
        }
    });
    *tunnel.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
    let (mut parts, _) = res.into_parts();
    strip_hop_by_hop(&mut parts.headers);
    parts.headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    parts.headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    Response::from_parts(parts, empty())
}

/// Por onde a requisição chegou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proto {
    /// HTTP; com `redirect_to`, tudo vira `308` para o HTTPS nessa porta.
    Http { redirect_to: Option<u16> },
    /// HTTPS; `sni_app` é o app do certificado escolhido no handshake.
    Https { sni_app: Option<usize> },
}

impl Proto {
    fn scheme(self) -> &'static str {
        match self {
            Self::Http { .. } => "http",
            Self::Https { .. } => "https",
        }
    }
}

/// `308` para o mesmo caminho em `https://`, só para hosts conhecidos (o `host` já foi
/// validado e normalizado, então não vira um redirecionamento aberto).
fn redirect_to_https(host: &str, port: u16, uri: &Uri) -> Response<Body> {
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    let authority = if port == 443 { host.to_owned() } else { format!("{host}:{port}") };
    let mut res = text(StatusCode::PERMANENT_REDIRECT, "rors-proxy: use HTTPS\n");
    if let Ok(location) = HeaderValue::from_str(&format!("https://{authority}{path}")) {
        res.headers_mut().insert(header::LOCATION, location);
    }
    res
}

/// O host da requisição, normalizado, e o cabeçalho `Host` original.
///
/// Exige exatamente um `Host` válido. Se a URI vem na forma absoluta, a authority precisa
/// apontar para o mesmo host: um app e o proxy nunca podem discordar de quem é o destino.
fn request_host<B>(req: &Request<B>) -> Result<(String, HeaderValue), &'static str> {
    let mut values = req.headers().get_all(header::HOST).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return Err("rors-proxy: a requisição precisa de exatamente um cabeçalho Host\n");
    };
    let host = value.to_str().ok().and_then(normalize_host).ok_or("rors-proxy: cabeçalho Host inválido\n")?;
    if let Some(authority) = req.uri().authority()
        && normalize_host(authority.as_str()).as_deref() != Some(host.as_str())
    {
        return Err("rors-proxy: a URI e o cabeçalho Host apontam para hosts diferentes\n");
    }
    Ok((host, value.clone()))
}

/// Desconta a requisição em andamento (ou o túnel aberto) mesmo se o future for cancelado.
struct InFlight<'a>(&'a AtomicU64);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Atividade de uma conexão, para fechar a que fica parada: cliente que não manda nada entre
/// requisições ou que para de ler a resposta.
#[derive(Debug)]
struct Activity {
    since: tokio::time::Instant,
    /// Milissegundos desde `since` do último byte lido ou escrito.
    last: AtomicU64,
    /// Requisições esperando o upstream: a espera é medida por `server.upstream_timeout`.
    waiting: AtomicUsize,
}

impl Activity {
    fn new() -> Self {
        Self { since: tokio::time::Instant::now(), last: AtomicU64::new(0), waiting: AtomicUsize::new(0) }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn touch(&self) {
        self.last.store(self.elapsed_ms(), Ordering::Relaxed);
    }

    fn idle_longer_than(&self, limit: Duration) -> bool {
        let idle = self.elapsed_ms().saturating_sub(self.last.load(Ordering::Relaxed));
        self.waiting.load(Ordering::Relaxed) == 0 && u128::from(idle) > limit.as_millis()
    }
}

/// Marca a conexão como esperando o upstream enquanto vive.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(counter)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// O socket do cliente, registrando cada leitura e escrita que avançou.
struct Tracked {
    inner: TcpStream,
    activity: Arc<Activity>,
}

impl AsyncRead for Tracked {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.activity.touch();
        }
        polled
    }
}

impl AsyncWrite for Tracked {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        if matches!(polled, Poll::Ready(Ok(n)) if n > 0) {
            self.activity.touch();
        }
        polled
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        if matches!(polled, Poll::Ready(Ok(n)) if n > 0) {
            self.activity.touch();
        }
        polled
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Conexões abertas por IP de cliente.
#[derive(Debug, Default)]
struct PerIp(Mutex<HashMap<IpAddr, usize>>);

impl PerIp {
    /// Reserva uma conexão para `ip`, ou `None` se ele já está no limite.
    fn acquire(self: &Arc<Self>, ip: IpAddr, limit: usize) -> Option<IpSlot> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = map.entry(ip).or_insert(0);
        if *count >= limit {
            return None;
        }
        *count += 1;
        Some(IpSlot { per_ip: Arc::clone(self), ip })
    }
}

/// Libera a conexão do IP quando ela fecha.
struct IpSlot {
    per_ip: Arc<PerIp>,
    ip: IpAddr,
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut map = self.per_ip.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = map.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// O limite flexível de arquivos abertos (`Max open files` de `/proc/self/limits`); `None` se
/// ilimitado ou ilegível.
fn soft_nofile(limits: &str) -> Option<u64> {
    let line = limits.lines().find(|l| l.starts_with("Max open files"))?;
    line.split_whitespace().nth(3)?.parse().ok()
}

/// Avisa se `server.max_connections` não cabe no limite de arquivos do processo: cada conexão
/// usa um descritor do cliente e, no máximo, um do upstream.
async fn warn_if_fd_limit_is_low(max_connections: usize) {
    let Ok(limits) = tokio::fs::read_to_string("/proc/self/limits").await else { return };
    let Some(soft) = soft_nofile(&limits) else { return };
    let needed = u64::try_from(max_connections).unwrap_or(u64::MAX).saturating_mul(2).saturating_add(64);
    if needed > soft {
        tracing::warn!(
            soft,
            needed,
            "o limite de arquivos abertos (RLIMIT_NOFILE) é menor que o necessário para `server.max_connections`; \
             aumente `LimitNOFILE` na unit do systemd ou reduza `server.max_connections`"
        );
    }
}

pub(crate) fn empty() -> Body {
    Empty::<Bytes>::new().map_err(|never| match never {}).boxed()
}

fn text(status: StatusCode, body: &'static str) -> Response<Body> {
    let mut res = Response::new(Full::new(Bytes::from_static(body.as_bytes())).map_err(|never| match never {}).boxed());
    *res.status_mut() = status;
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    res
}

fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let listed: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    for name in listed {
        headers.remove(name);
    }
    for name in HOP_BY_HOP {
        headers.remove(name);
    }
}

/// Tira os cabeçalhos de conexão e os de encaminhamento do cliente, e escreve os do proxy:
/// `X-Forwarded-For` com o IP da conexão (nunca o que o cliente mandou), `-Proto` e `-Host`.
fn forwarding_headers(headers: &mut HeaderMap, peer: SocketAddr, host: &str, scheme: &'static str) {
    strip_hop_by_hop(headers);
    for name in CLIENT_FORWARDING {
        headers.remove(name);
    }
    if let Ok(v) = HeaderValue::from_str(&peer.ip().to_canonical().to_string()) {
        headers.insert("x-forwarded-for", v);
    }
    headers.insert("x-forwarded-proto", HeaderValue::from_static(scheme));
    if let Ok(v) = HeaderValue::from_str(host) {
        headers.insert("x-forwarded-host", v);
    }
}

/// O socket HTTPS e o aceitador TLS.
struct Https {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl std::fmt::Debug for Https {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Https").field("listener", &self.listener).finish_non_exhaustive()
    }
}

/// O proxy com os sockets abertos, pronto para [`Proxy::run`].
#[derive(Debug)]
pub struct Proxy {
    shared: Arc<Shared>,
    http: TcpListener,
    https: Option<Https>,
    cert_reloader: Option<crate::tls::CertReloader>,
    /// Emissão e renovação ACME, se algum app tem `acme = true`.
    issuer: Option<crate::acme::Issuer>,
    redirect_http: bool,
    handshake_timeout: Duration,
    control: UnixListener,
    control_path: PathBuf,
    control_id: crate::control::SocketId,
    header_timeout: Duration,
    drain_timeout: Duration,
    idle_timeout: Duration,
    max_connections: usize,
    max_connections_per_ip: usize,
}

impl Proxy {
    /// Abre o socket HTTP e o de controle e carrega o estado.
    ///
    /// # Errors
    ///
    /// `RORS-PROXY-001`: porta em uso ou sem permissão, ou caminho do socket de controle
    /// ocupado por algo que não é um socket.
    pub async fn bind(config: &ProxyConfig) -> Result<Self, ProxyError> {
        let http = TcpListener::bind(config.http)
            .await
            .map_err(|source| ProxyError::Listen { addr: config.http.to_string(), source })?;
        let tls = crate::tls::acceptor(config).map_err(ProxyError::Tls)?;
        let (acceptor, cert_reloader) = tls.map_or((None, None), |(a, r)| (Some(a), Some(r)));
        let https = match (config.https, acceptor) {
            (Some(addr), Some(acceptor)) => Some(Https {
                listener: TcpListener::bind(addr)
                    .await
                    .map_err(|source| ProxyError::Listen { addr: addr.to_string(), source })?,
                acceptor,
            }),
            _ => None,
        };
        let control_path = config.server.control.clone();
        let (control, control_id) = crate::control::bind(&control_path)
            .map_err(|reason| ProxyError::Control { path: control_path.display().to_string(), reason })?;
        let state = state::load(&config.server.state);
        let shared = Arc::new(Shared::new(config, &state));
        let issuer = crate::acme::Issuer::new(config, Arc::clone(&shared.challenges), cert_reloader.clone());
        Ok(Self {
            shared,
            issuer,
            http,
            https,
            cert_reloader,
            redirect_http: config.server.redirect_http,
            handshake_timeout: config.server.handshake_timeout.as_duration(),
            control,
            control_path,
            control_id,
            header_timeout: config.server.header_timeout.as_duration(),
            drain_timeout: config.server.drain_timeout.as_duration(),
            idle_timeout: config.server.idle_timeout.as_duration(),
            max_connections: config.server.max_connections,
            max_connections_per_ip: config.server.max_connections_per_ip,
        })
    }

    /// O endereço HTTP de fato (útil com a porta `0`).
    ///
    /// # Errors
    ///
    /// Se o sistema não informa o endereço do socket.
    pub fn http_addr(&self) -> std::io::Result<SocketAddr> {
        self.http.local_addr()
    }

    /// O endereço HTTPS de fato, se `server.https` está definido.
    ///
    /// # Errors
    ///
    /// Se o sistema não informa o endereço do socket.
    pub fn https_addr(&self) -> std::io::Result<Option<SocketAddr>> {
        self.https.as_ref().map(|h| h.listener.local_addr()).transpose()
    }

    /// A recarga dos certificados sem reiniciar, se `server.https` está definido.
    pub fn cert_reloader(&self) -> Option<crate::tls::CertReloader> {
        self.cert_reloader.clone()
    }

    /// Os apps com o upstream ativo.
    pub fn status(&self) -> Vec<AppStatus> {
        self.shared.status()
    }

    /// Atende até `shutdown` terminar; depois para de aceitar conexões, espera as requisições
    /// em andamento por até `server.drain_timeout` e apaga o socket de controle.
    pub async fn run(self, shutdown: impl Future<Output = ()>) {
        // O desligamento gracioso à mão (ADR 0325): o `GracefulShutdown` do hyper-util não aceita
        // a conexão com upgrade. O `watch` avisa as conexões; o canal fecha quando a última sai.
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let (alive, mut drained) = tokio::sync::mpsc::channel::<()>(1);
        let redirect_to = match (&self.https, self.redirect_http) {
            (Some(h), true) => h.listener.local_addr().ok().map(|a| a.port()),
            _ => None,
        };
        let conns = Arc::new(Connections {
            shared: Arc::clone(&self.shared),
            permits: Arc::new(Semaphore::new(self.max_connections)),
            per_ip: Arc::new(PerIp::default()),
            max_per_ip: self.max_connections_per_ip,
            header_timeout: self.header_timeout,
            handshake_timeout: self.handshake_timeout,
            idle_timeout: self.idle_timeout,
            idle_check: (self.idle_timeout / 4).min(Duration::from_secs(1)),
            redirect_to,
        });
        warn_if_fd_limit_is_low(self.max_connections).await;
        let control = tokio::spawn(crate::control::serve(self.control, Arc::clone(&self.shared)));
        let issuer = self.issuer.map(|issuer| tokio::spawn(issuer.run()));
        let (https, acceptor) = match self.https {
            Some(Https { listener, acceptor }) => (Some(listener), Some(acceptor)),
            None => (None, None),
        };
        tokio::pin!(shutdown);
        loop {
            let (accepted, tls) = tokio::select! {
                () = &mut shutdown => break,
                accepted = self.http.accept() => (accepted, None),
                accepted = accept_optional(https.as_ref()) => (accepted, acceptor.clone()),
            };
            match accepted {
                Ok((stream, peer)) => {
                    conns.start(stream, peer, tls, Drain { stop: stop_rx.clone(), _alive: alive.clone() });
                }
                Err(error) => {
                    tracing::warn!(%error, "falha ao aceitar conexão");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
        drop(self.http);
        drop(https);
        stop.send_replace(true);
        drop((alive, stop_rx));
        // `recv` só devolve `None` quando toda conexão soltou o seu `Drain`.
        if tokio::time::timeout(self.drain_timeout, drained.recv()).await.is_err() {
            tracing::warn!("requisições ainda em andamento depois de `server.drain_timeout`");
        }
        control.abort();
        if let Some(issuer) = issuer {
            issuer.abort();
        }
        self.control_id.remove_if_ours(&self.control_path);
    }
}

async fn accept_optional(listener: Option<&TcpListener>) -> io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

/// O que cada conexão aceita precisa, HTTP ou HTTPS.
struct Connections {
    shared: Arc<Shared>,
    permits: Arc<Semaphore>,
    per_ip: Arc<PerIp>,
    max_per_ip: usize,
    header_timeout: Duration,
    handshake_timeout: Duration,
    idle_timeout: Duration,
    idle_check: Duration,
    redirect_to: Option<u16>,
}

impl Connections {
    /// Aplica os limites de conexões e atende a conexão numa tarefa própria. O handshake TLS
    /// acontece na tarefa, com prazo, e conta nos mesmos limites: um cliente lento não segura o
    /// `accept`.
    fn start(self: &Arc<Self>, stream: TcpStream, peer: SocketAddr, tls: Option<TlsAcceptor>, drain: Drain) {
        let Ok(permit) = Arc::clone(&self.permits).try_acquire_owned() else {
            tracing::warn!(%peer, "limite de conexões (`server.max_connections`) atingido; conexão fechada");
            return;
        };
        let Some(slot) = self.per_ip.acquire(peer.ip().to_canonical(), self.max_per_ip) else {
            tracing::debug!(%peer, "limite por IP (`server.max_connections_per_ip`) atingido; conexão fechada");
            return;
        };
        let conns = Arc::clone(self);
        tokio::spawn(async move {
            let _slots = (permit, slot);
            let activity = Arc::new(Activity::new());
            let io = Tracked { inner: stream, activity: Arc::clone(&activity) };
            match tls {
                None => {
                    let proto = Proto::Http { redirect_to: conns.redirect_to };
                    conns.serve(TokioIo::new(io), peer, proto, activity, drain).await;
                }
                Some(acceptor) => {
                    let stream = match tokio::time::timeout(conns.handshake_timeout, acceptor.accept(io)).await {
                        Ok(Ok(stream)) => stream,
                        Ok(Err(error)) => {
                            tracing::debug!(%peer, %error, "handshake TLS recusado");
                            return;
                        }
                        Err(_) => {
                            tracing::debug!(%peer, "handshake TLS passou de `server.handshake_timeout`");
                            return;
                        }
                    };
                    let sni_app = stream
                        .get_ref()
                        .1
                        .server_name()
                        .and_then(normalize_host)
                        .and_then(|h| conns.shared.by_host.get(&h).copied());
                    conns.serve(TokioIo::new(stream), peer, Proto::Https { sni_app }, activity, drain).await;
                }
            }
        });
    }

    async fn serve<I>(&self, io: TokioIo<I>, peer: SocketAddr, proto: Proto, activity: Arc<Activity>, mut drain: Drain)
    where
        I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let shared = Arc::clone(&self.shared);
        let service_activity = Arc::clone(&activity);
        let tunnel = Tunnel::default();
        let service_tunnel = Arc::clone(&tunnel);
        let service = hyper::service::service_fn(move |req| {
            let shared = Arc::clone(&shared);
            let activity = Arc::clone(&service_activity);
            let tunnel = Arc::clone(&service_tunnel);
            async move {
                let _waiting = Waiting::new(&activity.waiting);
                Ok::<_, Infallible>(shared.handle(peer, proto, req, &tunnel).await)
            }
        });
        let mut builder = hyper::server::conn::http1::Builder::new();
        builder.timer(TokioTimer::new()).header_read_timeout(self.header_timeout);
        let conn = builder.serve_connection(io, service).with_upgrades();
        tokio::pin!(conn);
        let mut check = tokio::time::interval(self.idle_check);
        let mut stopping = false;
        loop {
            tokio::select! {
                done = &mut conn => {
                    if let Err(error) = done {
                        tracing::debug!(%peer, %error, "conexão encerrada com erro");
                    }
                    break;
                }
                // No desligamento, a conexão parada fecha e a requisição em andamento termina.
                _ = drain.stop.changed(), if !stopping => {
                    stopping = true;
                    conn.as_mut().graceful_shutdown();
                }
                _ = check.tick() => if activity.idle_longer_than(self.idle_timeout) {
                    tracing::debug!(%peer, "conexão parada além de `server.idle_timeout`; fechada");
                    break;
                },
            }
        }
        // Um túnel WebSocket continua nesta tarefa (ADR 0325): segue contando nos limites de
        // conexões, e o `server.idle_timeout` o fecha quando nenhum byte passa.
        let task = tunnel.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut task) = task {
            // O desligamento pode ter começado com o pedido esperando o `101`: o túnel não abre.
            if stopping || *drain.stop.borrow() {
                task.abort();
                return;
            }
            loop {
                tokio::select! {
                    _ = &mut task => break,
                    // Um WebSocket não tem fim natural: no desligamento, o túnel fecha e o cliente
                    // se reconecta, em vez de segurar o `server.drain_timeout` inteiro.
                    _ = drain.stop.changed(), if !stopping => {
                        task.abort();
                        break;
                    }
                    _ = check.tick() => if activity.idle_longer_than(self.idle_timeout) {
                        tracing::debug!(%peer, "túnel WebSocket parado além de `server.idle_timeout`; fechado");
                        task.abort();
                        break;
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_websocket_get_over_http_1_1_is_upgraded() {
        let req = |method: &str, version: hyper::Version, headers: &[(&str, &str)]| {
            let mut builder = Request::builder().method(method).uri("/ws").version(version);
            for (name, value) in headers {
                builder = builder.header(*name, *value);
            }
            builder.body(()).unwrap()
        };
        let v11 = hyper::Version::HTTP_11;
        let ok = [("connection", "keep-alive, Upgrade"), ("upgrade", "WebSocket")];
        assert!(wants_websocket(&req("GET", v11, &ok)), "tokens e nomes sem diferença de caixa");
        assert!(!wants_websocket(&req("POST", v11, &ok)));
        assert!(!wants_websocket(&req("GET", hyper::Version::HTTP_10, &ok)));
        assert!(!wants_websocket(&req("GET", v11, &[("upgrade", "websocket")])), "sem Connection: upgrade");
        assert!(!wants_websocket(&req("GET", v11, &[("connection", "upgrade"), ("upgrade", "h2c")])));
        assert!(!wants_websocket(&req("GET", v11, &[("connection", "upgrade"), ("upgrade", "websocket, h2c")])));
        let twice = [("connection", "upgrade"), ("upgrade", "websocket"), ("upgrade", "websocket")];
        assert!(!wants_websocket(&req("GET", v11, &twice)), "um Upgrade só");
    }

    #[test]
    fn hop_by_hop_and_spoofed_forwarding_headers_are_replaced() {
        let mut h = HeaderMap::new();
        h.insert("connection", HeaderValue::from_static("keep-alive, x-secreto"));
        h.insert("x-secreto", HeaderValue::from_static("1"));
        h.insert("upgrade", HeaderValue::from_static("websocket"));
        h.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
        h.insert("forwarded", HeaderValue::from_static("for=1.2.3.4"));
        h.insert("x-real-ip", HeaderValue::from_static("1.2.3.4"));
        h.insert("cookie", HeaderValue::from_static("a=1"));
        forwarding_headers(&mut h, "[::ffff:203.0.113.9]:5000".parse().unwrap(), "loja.exemplo.com", "http");
        for gone in ["connection", "x-secreto", "upgrade", "forwarded", "x-real-ip"] {
            assert!(!h.contains_key(gone), "{gone}");
        }
        assert_eq!(h["x-forwarded-for"], "203.0.113.9");
        assert_eq!(h["x-forwarded-proto"], "http");
        assert_eq!(h["x-forwarded-host"], "loja.exemplo.com");
        assert_eq!(h["cookie"], "a=1", "o resto passa");
    }

    fn req(uri: &str, hosts: &[&str]) -> Request<()> {
        let mut b = Request::get(uri);
        for h in hosts {
            b = b.header(header::HOST, *h);
        }
        b.body(()).unwrap()
    }

    #[test]
    fn the_host_must_be_single_valid_and_agree_with_the_uri() {
        let (host, original) = request_host(&req("/", &["Loja.Test:8080"])).unwrap();
        assert_eq!(host, "loja.test");
        assert_eq!(original, "Loja.Test:8080");
        assert!(request_host(&req("http://loja.test/x", &["loja.test"])).is_ok());
        for bad in [
            req("/", &[]),
            req("/", &["loja.test", "admin.test"]),
            req("/", &["loja.test:abc"]),
            req("http://admin.test/x", &["loja.test"]),
            req("http://admin.test/x", &[]),
        ] {
            assert!(request_host(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_soft_open_files_limit_is_read_from_proc() {
        let limits = "Limit                     Soft Limit           Hard Limit           Units     \n\
                      Max cpu time              unlimited            unlimited            seconds   \n\
                      Max open files            1024                 524288               files     \n";
        assert_eq!(soft_nofile(limits), Some(1024));
        assert_eq!(soft_nofile("Max open files            unlimited            unlimited            files\n"), None);
        assert_eq!(soft_nofile(""), None);
    }

    #[test]
    fn the_per_ip_cap_is_released_when_the_connection_closes() {
        let per_ip = Arc::new(PerIp::default());
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        let a = per_ip.acquire(ip, 2).unwrap();
        let _b = per_ip.acquire(ip, 2).unwrap();
        assert!(per_ip.acquire(ip, 2).is_none());
        assert!(per_ip.acquire("203.0.113.10".parse().unwrap(), 2).is_some(), "outro IP tem a própria cota");
        drop(a);
        assert!(per_ip.acquire(ip, 2).is_some());
    }

    #[test]
    fn switch_errors_have_stable_codes() {
        assert_eq!(SwitchError::UnknownApp("x".into()).code(), "RORS-PROXY-003");
        let not_ready =
            SwitchError::NotReady { upstream: "127.0.0.1:1".parse().unwrap(), waited: Duration::from_secs(2) };
        assert_eq!(not_ready.code(), "RORS-PROXY-002");
        assert!(not_ready.message().contains("nada foi trocado"));
        assert_eq!(SwitchError::State("x".into()).code(), "RORS-PROXY-004");
    }
}
