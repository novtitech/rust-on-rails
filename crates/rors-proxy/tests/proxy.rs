//! O proxy de ponta a ponta (ADR 0038): upstreams HTTP de verdade em portas efêmeras.
#![cfg(unix)]
#![expect(clippy::expect_used, clippy::unwrap_used, reason = "teste: falhar cedo é a asserção")]

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt as _, Empty, Full};
use hyper::{Request, Response, StatusCode};
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use rors_proxy::control::{self, ControlRequest};
use rors_proxy::{Proxy, ProxyConfig};
use tokio::net::TcpListener;

/// Um app de mentira: `/ready` com o status de `ready`, `/who` com o nome, `/headers` com os
/// cabeçalhos de encaminhamento, `/slow` depois de 300 ms, `/big` com 32 MiB, `/ws` um WebSocket
/// que devolve cada mensagem com o nome na frente (`/ws-lento`, o mesmo 300 ms depois) e
/// `/ws-errado` um `101` para outro protocolo.
async fn upstream(name: &'static str, ready: Arc<AtomicU16>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let ready = Arc::clone(&ready);
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |mut req: Request<hyper::body::Incoming>| {
                    let ready = Arc::clone(&ready);
                    async move {
                        if req.uri().path() == "/ws-lento" {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                        }
                        if let Some(res) = websocket(name, &mut req) {
                            return Ok::<_, Infallible>(res);
                        }
                        let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("-").to_owned();
                        let (status, body) = match req.uri().path() {
                            "/ready" => (StatusCode::from_u16(ready.load(Ordering::SeqCst)).unwrap(), String::new()),
                            "/who" => (StatusCode::OK, name.to_owned()),
                            "/headers" => (
                                StatusCode::OK,
                                format!(
                                    "host={} xff={} proto={} xhost={} upgrade={}",
                                    h("host"),
                                    h("x-forwarded-for"),
                                    h("x-forwarded-proto"),
                                    h("x-forwarded-host"),
                                    h("upgrade")
                                ),
                            ),
                            "/slow" => {
                                tokio::time::sleep(Duration::from_millis(300)).await;
                                (StatusCode::OK, format!("{name}-lento"))
                            }
                            "/big" => (StatusCode::OK, "x".repeat(BIG)),
                            _ => (StatusCode::NOT_FOUND, String::new()),
                        };
                        let mut res = Response::new(Full::new(Bytes::from(body)));
                        *res.status_mut() = status;
                        Ok::<_, Infallible>(res)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades()
                    .await;
            });
        }
    });
    addr
}

/// O `/ws` e o `/ws-errado` do app de mentira: o `101` e, no `/ws`, o eco `<nome>:<mensagem>`.
fn websocket(name: &'static str, req: &mut Request<hyper::body::Incoming>) -> Option<Response<Full<Bytes>>> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let protocol = match req.uri().path() {
        "/ws" | "/ws-lento" => "websocket",
        "/ws-errado" => "h2c",
        _ => return None,
    };
    let key = req.headers().get("sec-websocket-key").and_then(|v| v.to_str().ok()).unwrap_or("-").to_owned();
    let upgrade = hyper::upgrade::on(req);
    tokio::spawn(async move {
        let Ok(io) = upgrade.await else { return };
        let mut io = TokioIo::new(io);
        let mut buf = [0u8; 1024];
        while let Ok(n @ 1..) = io.read(&mut buf).await {
            let message = format!("{name}:{}", String::from_utf8_lossy(buf.get(..n).unwrap_or_default()));
            if io.write_all(message.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let mut res = Response::new(Full::new(Bytes::new()));
    *res.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    res.headers_mut().insert("connection", "upgrade".parse().unwrap());
    res.headers_mut().insert("upgrade", protocol.parse().unwrap());
    res.headers_mut().insert("sec-websocket-accept", format!("aceito-{key}").parse().unwrap());
    Some(res)
}

/// Pasta temporária sem acesso para outros usuários, como o socket de controle exige.
fn private_dir() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

const BIG: usize = 32 * 1024 * 1024;

struct Running {
    http: SocketAddr,
    socket: std::path::PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl Running {
    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.task.await.unwrap();
    }
}

fn config(dir: &Path, blue: SocketAddr) -> ProxyConfig {
    config_with(dir, blue, "")
}

/// A config de teste com chaves a mais em `[server]`.
fn config_with(dir: &Path, blue: SocketAddr, server: &str) -> ProxyConfig {
    ProxyConfig::parse(&format!(
        "[server]\nhttp = \"127.0.0.1:0\"\ncontrol = \"{}\"\nstate = \"{}\"\nupstream_timeout = \"2s\"\ndrain_timeout = \"5s\"\n{server}\n\
         [[apps]]\nname = \"loja\"\nhosts = [\"loja.test\", \"www.loja.test\"]\nupstream = \"{blue}\"\n",
        dir.join("control.sock").display(),
        dir.join("state.json").display(),
    ))
    .expect("config de teste")
}

async fn start(config: &ProxyConfig) -> Running {
    let proxy = Proxy::bind(config).await.expect("bind");
    let http = proxy.http_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(proxy.run(async {
        let _ = rx.await;
    }));
    Running { http, socket: config.server.control.clone(), stop: Some(tx), task }
}

async fn get(proxy: SocketAddr, host: &str, path: &str, extra: &[(&str, &str)]) -> (StatusCode, String) {
    let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
    let mut req = Request::get(format!("http://{proxy}{path}")).header("host", host);
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    let res = client.request(req.body(Empty::new()).unwrap()).await.expect("resposta do proxy");
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

async fn switch(socket: &Path, upstream: SocketAddr, timeout_ms: u64) -> control::ControlResponse {
    let req =
        ControlRequest::Switch { app: "loja".into(), upstream: upstream.to_string(), timeout_ms: Some(timeout_ms) };
    control::request(socket, &req, Duration::from_secs(10)).await.expect("socket de controle")
}

#[tokio::test]
async fn routes_by_host_and_switches_only_to_a_ready_upstream() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let green_ready = Arc::new(AtomicU16::new(503));
    let green = upstream("green", Arc::clone(&green_ready)).await;
    let proxy = start(&config(dir.path(), blue)).await;

    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await, (StatusCode::OK, "blue".into()));
    assert_eq!(get(proxy.http, "WWW.Loja.Test:8080", "/who", &[]).await.1, "blue", "host sem porta nem caixa");
    let (status, body) = get(proxy.http, "outro.test", "/who", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("host desconhecido"), "{body}");

    // Green ainda não está pronto: a troca é recusada e nada muda.
    let refused = switch(&proxy.socket, green, 600).await;
    assert!(!refused.ok);
    assert_eq!(refused.code.as_deref(), Some("RORS-PROXY-002"));
    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await.1, "blue");
    assert!(!dir.path().join("state.json").exists(), "nada gravado");

    // Fica pronto no meio da espera: a troca acontece.
    let ready_later = {
        let green_ready = Arc::clone(&green_ready);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            green_ready.store(200, Ordering::SeqCst);
        })
    };
    let done = switch(&proxy.socket, green, 5_000).await;
    ready_later.await.unwrap();
    assert!(done.ok, "{done:?}");
    assert_eq!((done.previous, done.upstream), (Some(blue), Some(green)));
    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await.1, "green");

    let status = control::request(&proxy.socket, &ControlRequest::Status, Duration::from_secs(5)).await.unwrap();
    let app = &status.apps[0];
    assert_eq!((app.name.as_str(), app.upstream, app.in_flight), ("loja", green, 0));
    assert!(app.requests >= 3, "{app:?}");
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(&proxy.socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o660, "só dono e grupo controlam o tráfego");

    // Pedido que não é JSON: recusado, e o proxy continua.
    {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut raw = tokio::net::UnixStream::connect(&proxy.socket).await.unwrap();
        raw.write_all(b"lixo\n").await.unwrap();
        let mut reply = String::new();
        raw.read_to_string(&mut reply).await.unwrap();
        assert!(reply.contains("RORS-PROXY-003"), "{reply}");
    }
    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await.1, "green");
    proxy.stop().await;
    assert!(!dir.path().join("control.sock").exists(), "o socket some no desligamento");
}

#[tokio::test]
async fn the_switch_survives_a_restart_through_the_state_file() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let green = upstream("green", Arc::new(AtomicU16::new(200))).await;
    let cfg = config(dir.path(), blue);

    let proxy = start(&cfg).await;
    assert!(switch(&proxy.socket, green, 2_000).await.ok);
    proxy.stop().await;

    let proxy = start(&cfg).await;
    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await.1, "green", "o proxy.toml ainda diz blue");
    proxy.stop().await;
}

#[tokio::test]
async fn forwarding_headers_come_from_the_proxy_not_the_client() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;
    let (_, body) = get(
        proxy.http,
        "loja.test",
        "/headers",
        // Um `Upgrade` que não é WebSocket (ADR 0325) continua não chegando ao app.
        &[("x-forwarded-for", "6.6.6.6"), ("connection", "upgrade"), ("upgrade", "h2c")],
    )
    .await;
    assert_eq!(body, "host=loja.test xff=127.0.0.1 proto=http xhost=loja.test upgrade=-");
    proxy.stop().await;
}

#[tokio::test]
async fn a_dead_upstream_is_a_502_and_bad_requests_are_refused() {
    let dir = private_dir();
    // Aplicação que derruba toda conexão sem responder. A porta fica presa ao teste: uma porta
    // apenas solta pode ser reaproveitada por outro teste rodando em paralelo.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    let proxy = start(&config(dir.path(), dead)).await;
    let (status, body) = get(proxy.http, "loja.test", "/who", &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body, "rors-proxy: a aplicação não respondeu\n", "sem detalhes internos");

    let unknown = control::request(
        &proxy.socket,
        &ControlRequest::Switch { app: "outra".into(), upstream: dead.to_string(), timeout_ms: None },
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(unknown.code.as_deref(), Some("RORS-PROXY-003"));
    let bad = control::request(
        &proxy.socket,
        &ControlRequest::Switch { app: "loja".into(), upstream: "localhost:3000".into(), timeout_ms: None },
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(bad.code.as_deref(), Some("RORS-PROXY-003"));
    assert!(bad.error.unwrap_or_default().contains("IP:porta"));
    proxy.stop().await;
}

#[tokio::test]
async fn a_request_in_flight_finishes_on_the_old_upstream_after_the_switch() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let green = upstream("green", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;

    let http = proxy.http;
    let slow = tokio::spawn(async move { get(http, "loja.test", "/slow", &[]).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(switch(&proxy.socket, green, 2_000).await.ok);
    assert_eq!(get(proxy.http, "loja.test", "/who", &[]).await.1, "green");
    assert_eq!(slow.await.unwrap(), (StatusCode::OK, "blue-lento".into()), "a antiga termina o que começou");
    proxy.stop().await;
}

#[tokio::test]
async fn shutdown_waits_for_requests_in_flight() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;
    let http = proxy.http;
    let slow = tokio::spawn(async move { get(http, "loja.test", "/slow", &[]).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    proxy.stop().await;
    assert_eq!(slow.await.unwrap(), (StatusCode::OK, "blue-lento".into()));
}

#[tokio::test]
async fn a_path_taken_by_a_regular_file_is_not_replaced() {
    let dir = private_dir();
    std::fs::write(dir.path().join("control.sock"), "não apague").unwrap();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let err = Proxy::bind(&config(dir.path(), blue)).await.expect_err("arquivo comum no caminho");
    assert!(err.to_string().contains("RORS-PROXY-001"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.path().join("control.sock")).unwrap(), "não apague");
}

/// Manda bytes crus e lê a resposta até o proxy fechar (ou 5 s).
async fn raw(proxy: SocketAddr, request: &str) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::net::TcpStream::connect(proxy).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn ambiguous_hosts_and_connect_are_refused() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;

    let two_hosts =
        raw(proxy.http, "GET /who HTTP/1.1\r\nHost: loja.test\r\nHost: admin.test\r\nConnection: close\r\n\r\n").await;
    assert!(two_hosts.starts_with("HTTP/1.1 400"), "{two_hosts}");
    let mismatch =
        raw(proxy.http, "GET http://admin.test/who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
    assert!(mismatch.starts_with("HTTP/1.1 400"), "{mismatch}");
    let absolute =
        raw(proxy.http, "GET http://loja.test/who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
    assert!(absolute.starts_with("HTTP/1.1 200") && absolute.ends_with("blue"), "{absolute}");
    let connect = raw(proxy.http, "CONNECT loja.test:443 HTTP/1.1\r\nHost: loja.test:443\r\n\r\n").await;
    assert!(connect.starts_with("HTTP/1.1 405"), "{connect}");

    // `Connection: host` não tira o Host que o app recebe.
    let (status, body) = get(proxy.http, "loja.test", "/headers", &[("connection", "host")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with("host=loja.test "), "{body}");
    proxy.stop().await;
}

#[tokio::test]
async fn one_ip_cannot_take_more_than_its_share_of_connections() {
    use tokio::io::AsyncReadExt as _;
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config_with(dir.path(), blue, "max_connections_per_ip = 2")).await;

    let first = tokio::net::TcpStream::connect(proxy.http).await.unwrap();
    let second = tokio::net::TcpStream::connect(proxy.http).await.unwrap();
    let mut third = tokio::net::TcpStream::connect(proxy.http).await.unwrap();
    let mut buf = [0_u8; 1];
    let read =
        tokio::time::timeout(Duration::from_secs(5), third.read(&mut buf)).await.expect("o proxy fecha a terceira");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");

    // Fechadas as duas, o IP volta a ter cota.
    drop((first, second));
    let mut ok = None;
    for _ in 0..50 {
        let res = raw(proxy.http, "GET /who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
        if res.starts_with("HTTP/1.1 200") {
            ok = Some(res);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ok.is_some(), "a cota foi liberada");
    proxy.stop().await;
}

#[tokio::test]
async fn idle_connections_and_clients_that_stop_reading_are_closed() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config_with(dir.path(), blue, "idle_timeout = \"1s\"")).await;

    // Sem mandar nada: fecha pelo `idle_timeout` (1 s), bem antes do `header_timeout` (10 s).
    let mut silent = tokio::net::TcpStream::connect(proxy.http).await.unwrap();
    let mut buf = [0_u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(5), silent.read(&mut buf)).await.expect("fechada pelo proxy");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");

    // Pede 32 MiB e para de ler: o proxy desiste em vez de segurar a conexão para sempre.
    let mut stalled = tokio::net::TcpStream::connect(proxy.http).await.unwrap();
    stalled.write_all(b"GET /big HTTP/1.1\r\nHost: loja.test\r\n\r\n").await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let mut got = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), stalled.read_to_end(&mut got)).await.expect("o proxy fechou");
    assert!(got.len() < BIG, "a resposta foi cortada ({} bytes)", got.len());
    proxy.stop().await;
}

#[tokio::test]
async fn a_live_control_socket_is_not_taken_over() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let cfg = config(dir.path(), blue);
    let first = start(&cfg).await;
    let err = Proxy::bind(&cfg).await.expect_err("outro proxy no mesmo socket");
    assert!(err.to_string().contains("já atende"), "{err}");
    // O primeiro continua atendendo pelo socket.
    let res = control::request(&first.socket, &ControlRequest::Status, Duration::from_secs(5)).await.unwrap();
    assert!(res.ok);
    first.stop().await;
    assert!(!dir.path().join("control.sock").exists(), "o socket desta instância é apagado ao parar");
}

#[tokio::test]
async fn a_control_directory_open_to_others_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = private_dir();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let err = Proxy::bind(&config(dir.path(), blue)).await.expect_err("pasta aberta a todos");
    assert!(err.to_string().contains("RORS-PROXY-001"), "{err}");
}

mod https {
    use super::*;
    use rustls::pki_types::{CertificateDer, ServerName};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    struct Certs {
        loja: CertificateDer<'static>,
        admin: CertificateDer<'static>,
    }

    /// Certificados autoassinados: `loja` cobre loja.test e www.loja.test; `admin`, admin.test.
    fn certs(dir: &Path) -> Certs {
        let mut der = Vec::new();
        for (name, hosts) in [("loja", vec!["loja.test", "www.loja.test"]), ("admin", vec!["admin.test"])] {
            let key = rcgen::KeyPair::generate().unwrap();
            let hosts: Vec<String> = hosts.into_iter().map(str::to_owned).collect();
            let cert = rcgen::CertificateParams::new(hosts).unwrap().self_signed(&key).unwrap();
            std::fs::write(dir.join(format!("{name}.pem")), cert.pem()).unwrap();
            std::fs::write(dir.join(format!("{name}.key")), key.serialize_pem()).unwrap();
            set_mode(&dir.join(format!("{name}.key")), 0o600);
            der.push(cert.der().clone());
        }
        let admin = der.pop().unwrap();
        Certs { loja: der.pop().unwrap(), admin }
    }

    fn tls_config(dir: &Path, upstream: SocketAddr, server: &str, loja_cert: &str) -> String {
        let d = dir.display();
        format!(
            "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n{server}\n\
             [[apps]]\nname = \"loja\"\nhosts = [\"loja.test\", \"www.loja.test\"]\nupstream = \"{upstream}\"\n\
             tls_cert = \"{d}/{loja_cert}.pem\"\ntls_key = \"{d}/{loja_cert}.key\"\n\
             [[apps]]\nname = \"admin\"\nhosts = [\"admin.test\"]\nupstream = \"{upstream}\"\n\
             tls_cert = \"{d}/admin.pem\"\ntls_key = \"{d}/admin.key\"\n"
        )
    }

    async fn start_tls(cfg: &ProxyConfig) -> (SocketAddr, SocketAddr, Running) {
        let proxy = Proxy::bind(cfg).await.expect("bind");
        let http = proxy.http_addr().unwrap();
        let https = proxy.https_addr().unwrap().expect("https");
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(proxy.run(async {
            let _ = rx.await;
        }));
        (http, https, Running { http, socket: cfg.server.control.clone(), stop: Some(tx), task })
    }

    fn client(
        roots: &[CertificateDer<'static>],
        groups: Option<Vec<&'static dyn rustls::crypto::SupportedKxGroup>>,
    ) -> tokio_rustls::TlsConnector {
        let mut store = rustls::RootCertStore::empty();
        for root in roots {
            store.add(root.clone()).unwrap();
        }
        let mut provider = rustls::crypto::aws_lc_rs::default_provider();
        if let Some(groups) = groups {
            provider.kx_groups = groups;
        }
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(store)
            .with_no_client_auth();
        // Cada conexão faz o handshake completo e valida o certificado servido agora: uma sessão
        // retomada não mostra um certificado recarregado.
        config.resumption = rustls::client::Resumption::disabled();
        tokio_rustls::TlsConnector::from(Arc::new(config))
    }

    /// Faz uma requisição por TLS com `sni` e o cabeçalho `host`; devolve a resposta crua e o
    /// grupo de troca de chaves negociado.
    async fn request(
        connector: &tokio_rustls::TlsConnector,
        addr: SocketAddr,
        sni: &str,
        host: &str,
        path: &str,
    ) -> std::io::Result<(String, String)> {
        let tcp = tokio::net::TcpStream::connect(addr).await?;
        let mut tls = connector.connect(ServerName::try_from(sni.to_owned()).unwrap(), tcp).await?;
        let group =
            tls.get_ref().1.negotiated_key_exchange_group().map(|g| format!("{:?}", g.name())).unwrap_or_default();
        tls.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
        let mut out = Vec::new();
        let _ = tls.read_to_end(&mut out).await;
        Ok((String::from_utf8_lossy(&out).into_owned(), group))
    }

    #[tokio::test]
    async fn serves_each_app_with_its_certificate_over_the_hybrid_key_exchange() {
        let dir = private_dir();
        let c = certs(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let cfg = ProxyConfig::parse(&tls_config(dir.path(), blue, "", "loja")).unwrap();
        let (http, https, proxy) = start_tls(&cfg).await;
        let connector = client(&[c.loja.clone(), c.admin.clone()], None);

        let (res, group) = request(&connector, https, "loja.test", "loja.test", "/headers").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200"), "{res}");
        assert!(res.contains("proto=https"), "o app sabe que veio por HTTPS: {res}");
        assert_eq!(group, "X25519MLKEM768");
        let (res, _) = request(&connector, https, "admin.test", "admin.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200"), "o certificado do admin: {res}");

        // Domain fronting: SNI da loja, Host do admin.
        let (res, _) = request(&connector, https, "loja.test", "admin.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 421"), "{res}");

        // HTTP vira 308 para o HTTPS, só para hosts conhecidos.
        let res = raw(http, "GET /a/b?c=1 HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
        assert!(res.starts_with("HTTP/1.1 308"), "{res}");
        assert!(res.contains(&format!("location: https://loja.test:{}/a/b?c=1\r\n", https.port())), "{res}");
        let res = raw(http, "GET / HTTP/1.1\r\nHost: outro.test\r\nConnection: close\r\n\r\n").await;
        assert!(res.starts_with("HTTP/1.1 404"), "sem redirecionamento aberto: {res}");
        proxy.stop().await;
    }

    /// Um certificado novo para a loja, nos mesmos arquivos.
    fn renew_loja(dir: &Path) -> CertificateDer<'static> {
        let key = rcgen::KeyPair::generate().unwrap();
        let hosts = vec!["loja.test".to_owned(), "www.loja.test".to_owned()];
        let cert = rcgen::CertificateParams::new(hosts).unwrap().self_signed(&key).unwrap();
        std::fs::write(dir.join("loja.pem"), cert.pem()).unwrap();
        std::fs::write(dir.join("loja.key"), key.serialize_pem()).unwrap();
        cert.der().clone()
    }

    #[tokio::test]
    async fn certificates_reload_without_a_restart_and_a_bad_reload_keeps_the_current_ones() {
        let dir = private_dir();
        let c = certs(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let cfg = ProxyConfig::parse(&tls_config(dir.path(), blue, "", "loja")).unwrap();
        let proxy = Proxy::bind(&cfg).await.expect("bind");
        let reloader = proxy.cert_reloader().expect("com HTTPS há recarga");
        let https = proxy.https_addr().unwrap().expect("https");
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(proxy.run(async {
            let _ = rx.await;
        }));
        let old = client(std::slice::from_ref(&c.loja), None);
        assert!(request(&old, https, "loja.test", "loja.test", "/who").await.is_ok());

        let renewed = renew_loja(dir.path());
        let new = client(&[renewed], None);
        assert!(
            request(&new, https, "loja.test", "loja.test", "/who").await.is_err(),
            "sem recarga, o certificado antigo continua"
        );
        reloader.reload().expect("recarga");
        let (res, _) = request(&new, https, "loja.test", "loja.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200"), "{res}");
        assert!(request(&old, https, "loja.test", "loja.test", "/who").await.is_err(), "o antigo saiu");

        // Uma chave que não é a do certificado: a recarga é recusada e nada muda.
        let other = rcgen::KeyPair::generate().unwrap();
        std::fs::write(dir.path().join("loja.key"), other.serialize_pem()).unwrap();
        let err = reloader.reload().unwrap_err();
        assert!(err.to_string().contains("RORS-PROXY-001") && err.to_string().contains("loja"), "{err}");
        let (res, _) = request(&new, https, "loja.test", "loja.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200"), "continua com o certificado em uso: {res}");
        let _ = tx.send(());
        task.await.unwrap();
    }

    #[tokio::test]
    async fn an_acme_app_without_a_certificate_yet_does_not_stop_the_others() {
        let dir = private_dir();
        let c = certs(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let d = dir.path().display();
        let text = format!(
            "{}\n[acme]\ncontact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\ndir = \"{d}/acme\"\n\
             [[apps]]\nname = \"blog\"\nhosts = [\"blog.test\"]\nupstream = \"{blue}\"\nacme = true\n",
            tls_config(dir.path(), blue, "", "loja")
        );
        let cfg = ProxyConfig::parse(&text).unwrap();
        rors_proxy::check_tls(&cfg).expect("o `check` aceita o app ACME sem certificado");
        let (_, https, proxy) = start_tls(&cfg).await;
        let connector = client(&[c.loja.clone(), c.admin.clone()], None);
        let (res, _) = request(&connector, https, "loja.test", "loja.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200"), "{res}");
        assert!(
            request(&connector, https, "blog.test", "blog.test", "/who").await.is_err(),
            "sem certificado emitido, o handshake do blog falha"
        );
        proxy.stop().await;

        // Arquivos ACME que não servem (um host acrescentado ao app, ou uma queda entre a gravação
        // da chave e a do certificado) também não impedem o início: o emissor os refaz.
        let blog = dir.path().join("acme/blog");
        std::fs::create_dir_all(&blog).unwrap();
        for (case, (cert, key)) in [("loja.pem", "loja.key"), ("admin.pem", "loja.key")].into_iter().enumerate() {
            std::fs::copy(dir.path().join(cert), blog.join("cert.pem")).unwrap();
            std::fs::copy(dir.path().join(key), blog.join("key.pem")).unwrap();
            // Pela posição do caso: a mensagem não carrega nomes de arquivos de chave.
            rors_proxy::check_tls(&cfg).unwrap_or_else(|e| panic!("caso nº {case} dos arquivos ACME: {e}"));
            let (_, https, proxy) = start_tls(&cfg).await;
            let (res, _) = request(&connector, https, "loja.test", "loja.test", "/who").await.unwrap();
            assert!(res.starts_with("HTTP/1.1 200"), "{res}");
            assert!(request(&connector, https, "blog.test", "blog.test", "/who").await.is_err());
            proxy.stop().await;
        }
    }

    #[tokio::test]
    async fn plain_http_has_no_certificates_to_reload() {
        let dir = private_dir();
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let proxy = Proxy::bind(&config(dir.path(), blue)).await.expect("bind");
        assert!(proxy.cert_reloader().is_none());
    }

    #[tokio::test]
    async fn hybrid_only_refuses_classic_clients_and_http_can_stay_plain() {
        let dir = private_dir();
        let c = certs(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let server = "key_exchange = \"hybrid_only\"\nmin_tls = \"1.3\"\nredirect_http = false";
        let cfg = ProxyConfig::parse(&tls_config(dir.path(), blue, server, "loja")).unwrap();
        let (http, https, proxy) = start_tls(&cfg).await;

        let classic = client(std::slice::from_ref(&c.loja), Some(vec![rustls::crypto::aws_lc_rs::kx_group::X25519]));
        assert!(request(&classic, https, "loja.test", "loja.test", "/who").await.is_err(), "só X25519 é recusado");
        let hybrid = client(std::slice::from_ref(&c.loja), None);
        let (res, group) = request(&hybrid, https, "loja.test", "loja.test", "/who").await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200") && group == "X25519MLKEM768", "{res} {group}");

        let res = raw(http, "GET /who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
        assert!(res.starts_with("HTTP/1.1 200") && res.ends_with("blue"), "{res}");
        proxy.stop().await;
    }

    #[tokio::test]
    async fn a_certificate_that_does_not_cover_the_hosts_or_a_wrong_key_stops_the_boot() {
        let dir = private_dir();
        certs(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        // O certificado do admin no lugar do da loja: não cobre loja.test.
        let cfg = ProxyConfig::parse(&tls_config(dir.path(), blue, "", "admin")).unwrap();
        let err = Proxy::bind(&cfg).await.expect_err("certificado de outro host").to_string();
        assert!(err.contains("RORS-PROXY-001") && err.contains("não cobre o host `loja.test`"), "{err}");

        // A chave do admin com o certificado da loja.
        std::fs::copy(dir.path().join("admin.key"), dir.path().join("loja.key")).unwrap();
        set_mode(&dir.path().join("loja.key"), 0o600);
        let cfg = ProxyConfig::parse(&tls_config(dir.path(), blue, "", "loja")).unwrap();
        let err = Proxy::bind(&cfg).await.expect_err("chave trocada").to_string();
        assert!(err.contains("não é a do certificado"), "{err}");
    }
}

mod https_hardening {
    use super::*;
    use rustls::pki_types::pem::PemObject as _;
    use tokio::io::AsyncReadExt as _;

    fn tls_files(dir: &Path) {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["loja.test".to_owned()]).unwrap().self_signed(&key).unwrap();
        std::fs::write(dir.join("loja.pem"), cert.pem()).unwrap();
        std::fs::write(dir.join("loja.key"), key.serialize_pem()).unwrap();
        mode(&dir.join("loja.key"), 0o600);
    }

    fn mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn cfg(dir: &Path, upstream: SocketAddr, server: &str) -> ProxyConfig {
        let d = dir.display();
        ProxyConfig::parse(&format!(
            "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n{server}\n\
             [[apps]]\nname = \"loja\"\nhosts = [\"loja.test\"]\nupstream = \"{upstream}\"\n\
             tls_cert = \"{d}/loja.pem\"\ntls_key = \"{d}/loja.key\"\n"
        ))
        .unwrap()
    }

    #[tokio::test]
    async fn a_key_readable_by_others_or_by_the_control_socket_group_stops_the_boot() {
        let dir = private_dir();
        tls_files(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let key = dir.path().join("loja.key");

        mode(&key, 0o644);
        let err = Proxy::bind(&cfg(dir.path(), blue, "")).await.expect_err("chave aberta").to_string();
        assert!(err.contains("outros usuários"), "{err}");

        // A pasta do socket e a chave têm o mesmo grupo: o usuário do deploy leria a chave.
        mode(&key, 0o640);
        let err = Proxy::bind(&cfg(dir.path(), blue, "")).await.expect_err("grupo do socket").to_string();
        assert!(err.contains("grupo do socket de controle") && err.contains("rors-proxy-tls"), "{err}");

        mode(&key, 0o600);
        Proxy::bind(&cfg(dir.path(), blue, "")).await.expect("só o dono lê a chave");
    }

    #[tokio::test]
    async fn a_client_that_never_sends_the_client_hello_is_dropped_and_counted_per_ip() {
        let dir = private_dir();
        tls_files(dir.path());
        let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
        let config = cfg(dir.path(), blue, "handshake_timeout = \"1s\"\nmax_connections_per_ip = 1");
        let proxy = Proxy::bind(&config).await.unwrap();
        let https = proxy.https_addr().unwrap().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(proxy.run(async {
            let _ = rx.await;
        }));

        let started = std::time::Instant::now();
        let mut silent = tokio::net::TcpStream::connect(https).await.unwrap();
        // O mesmo IP não abre outra conexão enquanto a muda ocupa a cota.
        let mut second = tokio::net::TcpStream::connect(https).await.unwrap();
        let mut buf = [0_u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(5), second.read(&mut buf)).await.expect("fechada");
        assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");

        // Outro cliente (127.0.0.2) faz uma requisição HTTPS completa enquanto isso: o accept
        // não travou.
        let cert = rustls::pki_types::CertificateDer::from_pem_file(dir.path().join("loja.pem")).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert).unwrap();
        let client =
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
        let tcp = socket.connect(https).await.unwrap();
        let name = rustls::pki_types::ServerName::try_from("loja.test").unwrap();
        let mut tls = tokio_rustls::TlsConnector::from(Arc::new(client)).connect(name, tcp).await.expect("handshake");
        use tokio::io::AsyncWriteExt as _;
        tls.write_all(b"GET /who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut res = String::new();
        tls.read_to_string(&mut res).await.unwrap();
        assert!(res.starts_with("HTTP/1.1 200") && res.ends_with("blue"), "{res}");

        // A muda cai pelo `handshake_timeout` (1 s), bem antes do `idle_timeout` (60 s).
        let read =
            tokio::time::timeout(Duration::from_secs(5), silent.read(&mut buf)).await.expect("fechada pelo prazo");
        assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
        assert!(started.elapsed() >= Duration::from_millis(900), "{:?}", started.elapsed());
        let _ = tx.send(());
        task.await.unwrap();
    }
}

/// Abre um WebSocket pelo proxy e devolve a conexão e o cabeçalho da resposta (até a linha vazia).
async fn ws_open(proxy: SocketAddr, path: &str) -> (tokio::net::TcpStream, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::net::TcpStream::connect(proxy).await.unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: loja.test\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte)).await.unwrap().unwrap();
        if n == 0 {
            break;
        }
        head.push(byte[0]);
    }
    (stream, String::from_utf8_lossy(&head).to_lowercase())
}

/// Manda uma mensagem pelo túnel e lê a resposta; vazio se a conexão fechou.
async fn ws_say(stream: &mut tokio::net::TcpStream, message: &str) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    if stream.write_all(message.as_bytes()).await.is_err() {
        return String::new();
    }
    let mut buf = [0u8; 1024];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await.unwrap().unwrap_or(0);
    String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned()
}

#[tokio::test]
async fn a_websocket_is_tunneled_and_stays_on_its_upstream_after_the_switch() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let green = upstream("green", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;

    let (mut old, head) = ws_open(proxy.http, "/ws").await;
    assert!(head.starts_with("http/1.1 101"), "{head}");
    assert!(head.contains("upgrade: websocket\r\n") && head.contains("connection: upgrade\r\n"), "{head}");
    assert!(head.contains("sec-websocket-accept: aceito-dghlihnhbxbszsbub25jzq==\r\n"), "a chave chega ao app: {head}");
    assert_eq!(ws_say(&mut old, "ola").await, "blue:ola");

    assert_eq!(tunnels(&proxy.socket).await, 1, "o status conta o túnel aberto");
    assert!(switch(&proxy.socket, green, 2_000).await.ok);
    assert_eq!(ws_say(&mut old, "de novo").await, "blue:de novo", "o túnel aberto fica no upstream antigo");
    assert_eq!(tunnels(&proxy.socket).await, 1, "o do upstream antigo continua contando");
    let (mut new, _) = ws_open(proxy.http, "/ws").await;
    assert_eq!(ws_say(&mut new, "oi").await, "green:oi");
    assert_eq!(tunnels(&proxy.socket).await, 2);
    drop((old, new));
    let mut open = 2;
    for _ in 0..50 {
        open = tunnels(&proxy.socket).await;
        if open == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(open, 0, "fechados, os túneis saem do status");
    proxy.stop().await;
}

/// Os túneis WebSocket abertos do app `loja`, pelo `status` (ADR 0327).
async fn tunnels(socket: &Path) -> u64 {
    let status = control::request(socket, &ControlRequest::Status, Duration::from_secs(5)).await.unwrap();
    status.apps.first().expect("o app loja").tunnels
}

#[tokio::test]
async fn a_websocket_counts_in_the_limits_and_closes_when_idle() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config_with(dir.path(), blue, "max_connections_per_ip = 1\nidle_timeout = \"1s\"")).await;

    let (mut tunnel, head) = ws_open(proxy.http, "/ws").await;
    assert!(head.starts_with("http/1.1 101"), "{head}");
    let refused = raw(proxy.http, "GET /who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
    assert_eq!(refused, "", "o túnel ocupa a conexão do IP");
    assert_eq!(ws_say(&mut tunnel, "ola").await, "blue:ola");

    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(ws_say(&mut tunnel, "ainda?").await, "", "parado além do idle_timeout, o túnel fecha");
    let after = raw(proxy.http, "GET /who HTTP/1.1\r\nHost: loja.test\r\nConnection: close\r\n\r\n").await;
    assert!(after.starts_with("HTTP/1.1 200") && after.ends_with("blue"), "a vaga voltou: {after}");
    proxy.stop().await;
}

#[tokio::test]
async fn a_switch_to_another_protocol_is_a_502() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;
    let (_, head) = ws_open(proxy.http, "/ws-errado").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    proxy.stop().await;
}

#[tokio::test]
async fn shutdown_closes_an_open_websocket_without_waiting_for_the_drain() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;
    let (mut tunnel, _) = ws_open(proxy.http, "/ws").await;
    assert_eq!(ws_say(&mut tunnel, "ola").await, "blue:ola");
    let started = std::time::Instant::now();
    proxy.stop().await;
    assert!(started.elapsed() < Duration::from_secs(3), "o drain_timeout é 5 s: {:?}", started.elapsed());
    assert_eq!(ws_say(&mut tunnel, "ainda?").await, "", "o túnel fechou");
}

#[tokio::test]
async fn a_websocket_accepted_during_the_shutdown_does_not_hold_the_drain() {
    let dir = private_dir();
    let blue = upstream("blue", Arc::new(AtomicU16::new(200))).await;
    let proxy = start(&config(dir.path(), blue)).await;
    let http = proxy.http;
    // O `101` do `/ws-lento` chega 300 ms depois: o desligamento começa no meio do handshake.
    let opening = tokio::spawn(async move { ws_open(http, "/ws-lento").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = std::time::Instant::now();
    proxy.stop().await;
    assert!(started.elapsed() < Duration::from_secs(3), "o drain_timeout é 5 s: {:?}", started.elapsed());
    let (mut tunnel, _) = opening.await.unwrap();
    assert_eq!(ws_say(&mut tunnel, "ainda?").await, "", "o túnel não ficou aberto");
}
