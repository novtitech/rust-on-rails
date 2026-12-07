//! ACME de ponta a ponta (ADR 0064): uma autoridade falsa, em HTTPS com uma raiz de teste,
//! valida o desafio HTTP-01 no próprio proxy e emite o certificado, que o proxy passa a servir
//! sem reiniciar.
#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "teste: falhar cedo é a asserção")]

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use http_body_util::{BodyExt as _, Empty, Full};
use hyper::{Request, Response, StatusCode};
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use rors_proxy::{Proxy, ProxyConfig};
use rustls::pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// A raiz de teste, que assina o HTTPS da autoridade e os certificados emitidos.
struct TestCa {
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    pem: String,
    der: CertificateDer<'static>,
}

fn test_ca() -> TestCa {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params.distinguished_name.push(rcgen::DnType::CommonName, "raiz de teste do rors-proxy");
    let cert = params.self_signed(&key).unwrap();
    TestCa { pem: cert.pem(), der: cert.der().clone(), issuer: rcgen::Issuer::new(params, key) }
}

/// O que a autoridade falsa sabe de um pedido.
#[derive(Default)]
struct Ca {
    base: String,
    proxy_http: Option<SocketAddr>,
    hosts: Vec<String>,
    valid: HashMap<String, bool>,
    chain: Option<String>,
    nonce: u64,
    orders: u32,
}

fn token(host: &str) -> String {
    format!("tok-{}", host.replace('.', "-"))
}

fn payload(body: &[u8]) -> Value {
    let jws: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match jws.get("payload").and_then(Value::as_str) {
        Some(p) if !p.is_empty() => serde_json::from_slice(&URL_SAFE_NO_PAD.decode(p).unwrap()).unwrap(),
        _ => Value::Null,
    }
}

fn order_json(ca: &Ca) -> Value {
    let all_valid = !ca.hosts.is_empty() && ca.hosts.iter().all(|h| ca.valid.get(h) == Some(&true));
    let status = if ca.chain.is_some() {
        "valid"
    } else if ca.valid.values().any(|ok| !ok) {
        "invalid"
    } else if all_valid {
        "ready"
    } else {
        "pending"
    };
    let mut order = json!({
        "status": status,
        "identifiers": ca.hosts.iter().map(|h| json!({"type": "dns", "value": h})).collect::<Vec<_>>(),
        "authorizations": ca.hosts.iter().map(|h| format!("{}/authz/{h}", ca.base)).collect::<Vec<_>>(),
        "finalize": format!("{}/finalize/1", ca.base),
    });
    if ca.chain.is_some() {
        order.as_object_mut().unwrap().insert("certificate".into(), json!(format!("{}/cert/1", ca.base)));
    }
    order
}

/// Busca o desafio no proxy, como a autoridade faria pela internet.
async fn validate(proxy: SocketAddr, host: &str, token: &str) -> bool {
    let client = Client::builder(TokioExecutor::new()).build_http::<Empty<Bytes>>();
    let req = Request::get(format!("http://{proxy}/.well-known/acme-challenge/{token}"))
        .header("host", host)
        .body(Empty::new())
        .unwrap();
    let Ok(res) = client.request(req).await else { return false };
    let ok = res.status() == StatusCode::OK;
    let body = res.into_body().collect().await.unwrap().to_bytes();
    ok && body.starts_with(format!("{token}.").as_bytes())
}

async fn handle(state: Arc<Mutex<Ca>>, ca: Arc<TestCa>, req: Request<hyper::body::Incoming>) -> Response<Full<Bytes>> {
    let path = req.uri().path().to_owned();
    let body = req.into_body().collect().await.unwrap().to_bytes();
    let base = state.lock().unwrap().base.clone();
    let (status, location, content) = match path.as_str() {
        "/dir" => (
            StatusCode::OK,
            None,
            json!({"newNonce": format!("{base}/nonce"), "newAccount": format!("{base}/account"), "newOrder": format!("{base}/order")})
                .to_string(),
        ),
        "/nonce" => (StatusCode::OK, None, String::new()),
        "/account" => (StatusCode::CREATED, Some(format!("{base}/acct/1")), json!({"status": "valid"}).to_string()),
        "/order" => {
            let mut s = state.lock().unwrap();
            s.orders += 1;
            s.hosts = payload(&body)
                .get("identifiers")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["value"].as_str().unwrap().to_owned())
                .collect();
            s.valid.clear();
            s.chain = None;
            (StatusCode::CREATED, Some(format!("{base}/order/1")), order_json(&s).to_string())
        }
        "/order/1" => (StatusCode::OK, None, order_json(&state.lock().unwrap()).to_string()),
        "/finalize/1" => {
            let csr = URL_SAFE_NO_PAD.decode(payload(&body).get("csr").unwrap().as_str().unwrap()).unwrap();
            let csr = rcgen::CertificateSigningRequestParams::from_der(&csr.into()).unwrap();
            let leaf = csr.signed_by(&ca.issuer).unwrap();
            let mut s = state.lock().unwrap();
            s.chain = Some(format!("{}{}", leaf.pem(), ca.pem));
            (StatusCode::OK, None, order_json(&s).to_string())
        }
        "/cert/1" => (StatusCode::OK, None, state.lock().unwrap().chain.clone().unwrap_or_default()),
        p if p.starts_with("/authz/") => {
            let host = p.trim_start_matches("/authz/").to_owned();
            let valid = state.lock().unwrap().valid.get(&host) == Some(&true);
            let status = if valid { "valid" } else { "pending" };
            let authz = json!({
                "status": status,
                "identifier": {"type": "dns", "value": host},
                "challenges": [{"type": "http-01", "url": format!("{base}/chall/{host}"), "token": token(&host), "status": status}],
            });
            (StatusCode::OK, None, authz.to_string())
        }
        p if p.starts_with("/chall/") => {
            let host = p.trim_start_matches("/chall/").to_owned();
            let proxy = state.lock().unwrap().proxy_http.unwrap();
            let ok = validate(proxy, &host, &token(&host)).await;
            state.lock().unwrap().valid.insert(host.clone(), ok);
            let status = if ok { "valid" } else { "invalid" };
            let chall = json!({"type": "http-01", "url": format!("{base}/chall/{host}"), "token": token(&host), "status": status});
            (StatusCode::OK, None, chall.to_string())
        }
        _ => (StatusCode::NOT_FOUND, None, String::new()),
    };
    let nonce = {
        let mut s = state.lock().unwrap();
        s.nonce += 1;
        format!("nonce{}", s.nonce)
    };
    let mut res = Response::new(Full::new(Bytes::from(content)));
    *res.status_mut() = status;
    res.headers_mut().insert("replay-nonce", nonce.parse().unwrap());
    let kind = if path == "/cert/1" { "application/pem-certificate-chain" } else { "application/json" };
    res.headers_mut().insert("content-type", kind.parse().unwrap());
    if let Some(location) = location {
        res.headers_mut().insert("location", location.parse().unwrap());
    }
    res
}

/// Sobe a autoridade falsa em HTTPS, com um certificado para 127.0.0.1 assinado pela raiz.
async fn fake_ca(ca: Arc<TestCa>) -> (String, Arc<Mutex<Ca>>) {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap().signed_by(&key, &ca.issuer).unwrap();
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()))
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("https://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(Ca { base: base.clone(), ..Ca::default() }));
    let shared = Arc::clone(&state);
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let (acceptor, state, ca) = (acceptor.clone(), Arc::clone(&shared), Arc::clone(&ca));
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else { return };
                let service = hyper::service::service_fn(move |req| {
                    let (state, ca) = (Arc::clone(&state), Arc::clone(&ca));
                    async move { Ok::<_, Infallible>(handle(state, ca, req).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), service).await;
            });
        }
    });
    (format!("{base}/dir"), state)
}

/// Um handshake com `sni` que confia só na raiz de teste; devolve a resposta crua.
async fn https_get(addr: SocketAddr, root: &CertificateDer<'static>, sni: &str) -> std::io::Result<String> {
    let mut store = rustls::RootCertStore::empty();
    store.add(root.clone()).unwrap();
    let mut config =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(store)
            .with_no_client_auth();
    config.resumption = rustls::client::Resumption::disabled();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let tcp = tokio::net::TcpStream::connect(addr).await?;
    let mut tls = connector.connect(ServerName::try_from(sni.to_owned()).unwrap(), tcp).await?;
    tls.write_all(format!("GET /who HTTP/1.1\r\nHost: {sni}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let mut out = Vec::new();
    let _ = tls.read_to_end(&mut out).await;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Um app que responde `200 blog` em tudo.
async fn upstream() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(|_req| async {
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(b"blog"))))
                });
                let _ =
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
            });
        }
    });
    addr
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).unwrap().mode() & 0o777
}

#[tokio::test]
async fn the_proxy_issues_its_certificate_over_http_01_and_serves_it_without_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let ca = Arc::new(test_ca());
    std::fs::write(dir.path().join("ca.pem"), &ca.pem).unwrap();
    let (directory, state) = fake_ca(Arc::clone(&ca)).await;
    let app = upstream().await;
    let d = dir.path().display();
    let cfg = ProxyConfig::parse(&format!(
        "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n\
         [acme]\ndirectory = \"{directory}\"\ncontact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\n\
         dir = \"{d}/acme\"\nca_roots = \"{d}/ca.pem\"\ncheck_interval = \"1m\"\n\
         [[apps]]\nname = \"blog\"\nhosts = [\"blog.test\", \"www.blog.test\"]\nupstream = \"{app}\"\nacme = true\n"
    ))
    .unwrap();
    let proxy = Proxy::bind(&cfg).await.expect("sobe sem o certificado ainda");
    let http = proxy.http_addr().unwrap();
    let https = proxy.https_addr().unwrap().unwrap();
    state.lock().unwrap().proxy_http = Some(http);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(proxy.run(async {
        let _ = rx.await;
    }));

    let mut served = None;
    for _ in 0..200 {
        if let Ok(res) = https_get(https, &ca.der, "www.blog.test").await {
            served = Some(res);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let res = served.expect("o certificado emitido passa a ser servido");
    assert!(res.starts_with("HTTP/1.1 200") && res.ends_with("blog"), "{res}");
    assert!(https_get(https, &ca.der, "blog.test").await.unwrap().starts_with("HTTP/1.1 200"));
    assert_eq!(state.lock().unwrap().orders, 1);

    let acme = dir.path().join("acme");
    assert_eq!(mode(&acme), 0o700);
    assert_eq!(mode(&acme.join("blog")), 0o700);
    assert_eq!(mode(&acme.join("blog/key.pem")), 0o600, "a chave só do proxy");
    assert_eq!(mode(&acme.join("account.json")), 0o600, "a conta só do proxy");

    // O desafio sai quando o pedido termina; um token desconhecido não chega ao app.
    let client = Client::builder(TokioExecutor::new()).build_http::<Empty<Bytes>>();
    let req = Request::get(format!("http://{http}/.well-known/acme-challenge/{}", token("blog.test")))
        .header("host", "blog.test")
        .body(Empty::new())
        .unwrap();
    assert_eq!(client.request(req).await.unwrap().status(), StatusCode::NOT_FOUND);

    let _ = tx.send(());
    task.await.unwrap();

    // Reiniciado, o proxy carrega o certificado gravado e não pede outro.
    let proxy = Proxy::bind(&cfg).await.unwrap();
    let https = proxy.https_addr().unwrap().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(proxy.run(async {
        let _ = rx.await;
    }));
    assert!(https_get(https, &ca.der, "blog.test").await.unwrap().starts_with("HTTP/1.1 200"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(state.lock().unwrap().orders, 1, "o certificado válido não é pedido de novo");
    let _ = tx.send(());
    task.await.unwrap();
}

#[tokio::test]
async fn a_failed_validation_writes_nothing_and_keeps_the_proxy_up() {
    let dir = tempfile::tempdir().unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let ca = Arc::new(test_ca());
    std::fs::write(dir.path().join("ca.pem"), &ca.pem).unwrap();
    let (directory, state) = fake_ca(Arc::clone(&ca)).await;
    let app = upstream().await;
    // A autoridade busca o desafio num endereço onde o proxy não está.
    state.lock().unwrap().proxy_http = Some(app);
    let d = dir.path().display();
    let cfg = ProxyConfig::parse(&format!(
        "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n\
         [acme]\ndirectory = \"{directory}\"\ncontact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\n\
         dir = \"{d}/acme\"\nca_roots = \"{d}/ca.pem\"\n\
         [[apps]]\nname = \"blog\"\nhosts = [\"blog.test\"]\nupstream = \"{app}\"\nacme = true\n"
    ))
    .unwrap();
    let proxy = Proxy::bind(&cfg).await.unwrap();
    let http = proxy.http_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(proxy.run(async {
        let _ = rx.await;
    }));
    for _ in 0..100 {
        if state.lock().unwrap().valid.values().any(|ok| !ok) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(state.lock().unwrap().valid.values().any(|ok| !ok), "a validação falhou na autoridade");
    assert!(!dir.path().join("acme/blog/cert.pem").exists() && !dir.path().join("acme/blog/key.pem").exists());
    // O HTTP continua no ar (redireciona para o HTTPS).
    let client = Client::builder(TokioExecutor::new()).build_http::<Empty<Bytes>>();
    let req = Request::get(format!("http://{http}/")).header("host", "blog.test").body(Empty::new()).unwrap();
    assert_eq!(client.request(req).await.unwrap().status(), StatusCode::PERMANENT_REDIRECT);
    let _ = tx.send(());
    task.await.unwrap();
}
