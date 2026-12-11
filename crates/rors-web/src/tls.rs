//! HTTPS no servidor embutido (ADR 0027): `[server.tls]` com troca de chaves híbrida
//! X25519MLKEM768 pelo `rustls` com `aws-lc-rs`, atrás da feature `tls`.

use std::path::Path;

use rors_core::config::TlsSection;

/// Carrega o TLS no boot. `Ok(None)` sem `[server.tls]`.
///
/// # Errors
///
/// `RORS-TLS-001` com certificado ou chave inválidos; `RORS-TLS-002` com TLS configurado num
/// binário sem a feature `tls`.
pub(crate) fn from_config(cfg: &TlsSection, root: &Path) -> Result<Option<Tls>, String> {
    if !cfg.enabled() {
        return Ok(None);
    }
    imp::load(cfg, root).map(Some)
}

pub(crate) use imp::Tls;

#[cfg(all(test, not(feature = "tls")))]
mod tests {
    #[test]
    fn tls_without_the_feature_fails_at_boot() {
        let mut cfg = rors_core::config::TlsSection::default();
        cfg.cert = "cert.pem".into();
        cfg.key = "key.pem".into();
        let err = super::from_config(&cfg, std::path::Path::new(".")).unwrap_err();
        assert!(err.contains("RORS-TLS-002") && err.contains("feature `tls`"), "{err}");
    }
}

#[cfg(not(feature = "tls"))]
mod imp {
    use std::path::Path;

    use rors_core::config::TlsSection;

    /// Sem a feature `tls`, nunca é construído.
    #[derive(Debug)]
    pub(crate) enum Tls {}

    pub(crate) fn load(_cfg: &TlsSection, _root: &Path) -> Result<Tls, String> {
        Err("[RORS-TLS-002] `[server.tls]` está definido, mas o binário foi compilado sem HTTPS: ative a feature \
             `tls` do `rors` no Cargo.toml ou remova `server.tls.cert` e `server.tls.key`"
            .into())
    }
}

#[cfg(feature = "tls")]
pub(crate) use imp::TlsListener;

#[cfg(feature = "tls")]
mod imp {
    use std::collections::HashMap;
    use std::fmt;
    use std::net::{IpAddr, Ipv6Addr, SocketAddr};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError, RwLock};
    use std::time::Duration;

    use rors_core::config::TlsSection;
    use rustls::ServerConfig;
    use rustls::crypto::CryptoProvider;
    use rustls::crypto::aws_lc_rs::{self, kx_group};
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use rustls::server::{ClientHello, ResolvesServerCert};
    use rustls::sign::CertifiedKey;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{Semaphore, mpsc};
    use tokio_rustls::TlsAcceptor;
    use tokio_rustls::server::TlsStream;

    /// Configuração TLS pronta para aceitar conexões.
    #[derive(Clone)]
    pub(crate) struct Tls {
        pub(crate) acceptor: TlsAcceptor,
        pub(crate) handshake_timeout: Duration,
        pub(crate) key_exchange: &'static str,
        pub(crate) max_handshakes: u32,
        pub(crate) max_handshakes_per_ip: u32,
        reloader: CertReloader,
    }

    /// O certificado em uso, trocado inteiro na recarga (ADR 0244): as conexões abertas seguem
    /// com o do handshake, e as novas recebem o recarregado.
    #[derive(Debug)]
    struct Reloadable {
        current: RwLock<Arc<CertifiedKey>>,
    }

    impl ResolvesServerCert for Reloadable {
        fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
            Some(Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner)))
        }
    }

    /// Relê o certificado e a chave dos mesmos arquivos do boot.
    #[derive(Clone)]
    #[cfg_attr(
        not(any(unix, test)),
        expect(dead_code, reason = "só o `SIGHUP` do Unix e os testes recarregam o certificado")
    )]
    struct CertReloader {
        resolver: Arc<Reloadable>,
        provider: Arc<CryptoProvider>,
        cert_path: PathBuf,
        key_path: PathBuf,
        /// Os valores de `server.tls.cert` e `server.tls.key`, para as mensagens.
        cert: String,
        key: String,
    }

    impl CertReloader {
        /// Relê `server.tls.cert` e `server.tls.key` e troca o certificado das conexões novas.
        /// Com erro (`RORS-TLS-004`), nada muda: o certificado em uso continua.
        #[cfg_attr(
            not(any(unix, test)),
            expect(dead_code, reason = "só o `SIGHUP` do Unix e os testes recarregam o certificado")
        )]
        fn reload(&self) -> Result<(), String> {
            let fresh = certified_key(&self.cert_path, &self.key_path, &self.cert, &self.key, &self.provider)
                .map_err(|e| format!("[RORS-TLS-004] recarga recusada, o certificado em uso continua: {e}"))?;
            *self.resolver.current.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(fresh);
            Ok(())
        }
    }

    impl fmt::Debug for Tls {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Tls")
                .field("key_exchange", &self.key_exchange)
                .field("handshake_timeout", &self.handshake_timeout)
                .finish_non_exhaustive()
        }
    }

    fn resolve(root: &Path, path: &str) -> PathBuf {
        let path = Path::new(path.trim());
        if path.is_absolute() { path.to_path_buf() } else { root.join(path) }
    }

    /// O par certificado e chave dos arquivos, conferido: a cadeia PEM não vazia, a chave
    /// suportada e do certificado. A mensagem de erro não tem o conteúdo dos arquivos.
    fn certified_key(
        cert_path: &Path,
        key_path: &Path,
        cert: &str,
        key: &str,
        provider: &CryptoProvider,
    ) -> Result<CertifiedKey, String> {
        // Os caminhos vêm da configuração, não de requisições; aparecem na mensagem para o
        // operador saber qual arquivo corrigir.
        let chain = CertificateDer::pem_file_iter(cert_path)
            .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
            .map_err(|_| format!("não foi possível ler a cadeia PEM de `server.tls.cert` ({cert})"))?;
        if chain.is_empty() {
            return Err(format!("`server.tls.cert` ({cert}) não tem nenhum certificado PEM"));
        }
        warn_if_key_is_readable_by_others(key_path, key);
        let private = PrivateKeyDer::from_pem_file(key_path)
            .map_err(|_| format!("não foi possível ler a chave PEM de `server.tls.key` ({key})"))?;
        let mismatch =
            || "a chave de `server.tls.key` não é válida ou não é a do certificado de `server.tls.cert`".to_owned();
        let signing = provider.key_provider.load_private_key(private).map_err(|_| mismatch())?;
        let certified = CertifiedKey::new(chain, signing);
        certified.keys_match().map_err(|_| mismatch())?;
        Ok(certified)
    }

    pub(crate) fn load(cfg: &TlsSection, root: &Path) -> Result<Tls, String> {
        let invalid = |what: &str| format!("[RORS-TLS-001] {what}");
        let cert_path = resolve(root, &cfg.cert);
        let key_path = resolve(root, &cfg.key);

        let mut provider = aws_lc_rs::default_provider();
        let (groups, key_exchange) = match cfg.key_exchange.as_str() {
            "hybrid_only" => (vec![kx_group::X25519MLKEM768], "hybrid_only"),
            _ => (vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1], "hybrid"),
        };
        provider.kx_groups = groups;
        let versions: &[&rustls::SupportedProtocolVersion] = if cfg.min_version == "1.3" {
            &[&rustls::version::TLS13]
        } else {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        };
        let provider = Arc::new(provider);
        let certified =
            certified_key(&cert_path, &key_path, &cfg.cert, &cfg.key, &provider).map_err(|e| invalid(&e))?;
        let resolver = Arc::new(Reloadable { current: RwLock::new(Arc::new(certified)) });
        let mut config = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(versions)
            .map_err(|e| invalid(&format!("combinação de versões e algoritmos recusada ({e})")))?
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let reloader =
            CertReloader { resolver, provider, cert_path, key_path, cert: cfg.cert.clone(), key: cfg.key.clone() };
        Ok(Tls {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            handshake_timeout: cfg.handshake_timeout.as_duration(),
            key_exchange,
            max_handshakes: cfg.max_handshakes,
            max_handshakes_per_ip: cfg.max_handshakes_per_ip,
            reloader,
        })
    }

    /// Em Unix, avisa quando a chave pode ser lida por grupo ou outros (modo além de `0600`).
    fn warn_if_key_is_readable_by_others(path: &Path, configured: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if let Ok(meta) = std::fs::metadata(path)
                && meta.permissions().mode() & 0o077 != 0
            {
                tracing::warn!(
                    target: "rors.tls",
                    code = "RORS-TLS-003",
                    key = configured,
                    "a chave privada pode ser lida por outros usuários da máquina; use `chmod 600`"
                );
            }
        }
        #[cfg(not(unix))]
        let _ = (path, configured);
    }

    /// Handshakes em andamento por origem: um host não ocupa todas as vagas. IPv6 conta por
    /// prefixo `/64`, que costuma ser de um único cliente.
    struct PerIp {
        counts: Mutex<HashMap<IpAddr, u32>>,
        max: u32,
    }

    /// Vaga de um handshake da origem `ip`; devolvida no `Drop`.
    struct IpSlot {
        per_ip: Arc<PerIp>,
        ip: IpAddr,
    }

    fn origin(ip: IpAddr) -> IpAddr {
        match ip {
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => IpAddr::V4(v4),
                None => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
            },
            v4 => v4,
        }
    }

    impl PerIp {
        fn try_take(self: &Arc<Self>, ip: IpAddr) -> Option<IpSlot> {
            let ip = origin(ip);
            // Sem pânico com o lock envenenado: os contadores continuam coerentes.
            let mut counts = self.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let count = counts.entry(ip).or_insert(0);
            if *count >= self.max {
                return None;
            }
            *count += 1;
            Some(IpSlot { per_ip: Arc::clone(self), ip })
        }
    }

    impl Drop for IpSlot {
        fn drop(&mut self) {
            let mut counts = self.per_ip.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(count) = counts.get_mut(&self.ip) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    counts.remove(&self.ip);
                }
            }
        }
    }

    /// `Listener` do Axum que entrega conexões já com o handshake TLS concluído.
    ///
    /// Os handshakes correm em tarefas próprias, com prazo e limite de concorrência: um cliente
    /// lento não segura o `accept` dos outros.
    pub(crate) struct TlsListener {
        rx: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
        local: SocketAddr,
        task: tokio::task::JoinHandle<()>,
        reload: Option<tokio::task::JoinHandle<()>>,
    }

    impl TlsListener {
        pub(crate) fn new(tcp: TcpListener, tls: Tls) -> std::io::Result<Self> {
            let local = tcp.local_addr()?;
            let (tx, rx) = mpsc::channel(64);
            let reload = reload_on_sighup(tls.reloader.clone());
            let task = tokio::spawn(accept_loop(tcp, tls, tx));
            Ok(Self { rx, local, task, reload })
        }
    }

    impl Drop for TlsListener {
        fn drop(&mut self) {
            self.task.abort();
            if let Some(reload) = &self.reload {
                reload.abort();
            }
        }
    }

    /// Em Unix, `SIGHUP` relê o certificado e a chave (ADR 0244), como no `rors-proxy`
    /// (ADR 0063). Um erro aparece no log e mantém o certificado em uso.
    #[cfg(unix)]
    fn reload_on_sighup(reloader: CertReloader) -> Option<tokio::task::JoinHandle<()>> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut hangup = match signal(SignalKind::hangup()) {
            Ok(hangup) => hangup,
            Err(error) => {
                tracing::warn!(target: "rors.tls", %error, "sem o tratador de SIGHUP: trocar o certificado exige reiniciar");
                return None;
            }
        };
        Some(tokio::spawn(async move {
            while hangup.recv().await.is_some() {
                match reloader.reload() {
                    Ok(()) => tracing::info!(target: "rors.tls", "certificado TLS recarregado"),
                    Err(error) => tracing::error!(target: "rors.tls", code = "RORS-TLS-004", %error),
                }
            }
        }))
    }

    #[cfg(not(unix))]
    fn reload_on_sighup(_reloader: CertReloader) -> Option<tokio::task::JoinHandle<()>> {
        None
    }

    async fn accept_loop(tcp: TcpListener, tls: Tls, tx: mpsc::Sender<(TlsStream<TcpStream>, SocketAddr)>) {
        let slots = Arc::new(Semaphore::new(usize::try_from(tls.max_handshakes).unwrap_or(1024)));
        let per_ip = Arc::new(PerIp { counts: Mutex::new(HashMap::new()), max: tls.max_handshakes_per_ip });
        loop {
            let (stream, peer) = match tcp.accept().await {
                Ok(accepted) => accepted,
                Err(e) => {
                    // Como o `axum::serve`: erros de conexão são da conexão; os demais (falta de
                    // descritores) pedem uma pausa antes de tentar de novo.
                    if !matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionRefused
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::ConnectionReset
                    ) {
                        tracing::error!(target: "rors.tls", error = %e, "falha ao aceitar conexão");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    continue;
                }
            };
            if tx.is_closed() {
                return;
            }
            // Sem vaga, a conexão é fechada na hora: esperar por uma deixaria a fila do kernel
            // encher, e um host mudo travaria todos os outros.
            let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
                tracing::debug!(target: "rors.tls", %peer, "limite de handshakes simultâneos; conexão fechada");
                continue;
            };
            let Some(ip_slot) = per_ip.try_take(peer.ip()) else {
                tracing::debug!(target: "rors.tls", %peer, "limite de handshakes por IP; conexão fechada");
                continue;
            };
            let (acceptor, timeout, tx) = (tls.acceptor.clone(), tls.handshake_timeout, tx.clone());
            tokio::spawn(async move {
                let handshake = tokio::time::timeout(timeout, acceptor.accept(stream)).await;
                drop((permit, ip_slot));
                match handshake {
                    Ok(Ok(stream)) => {
                        // Erro aqui é o servidor encerrando: a conexão é descartada.
                        let _ = tx.send((stream, peer)).await;
                    }
                    // Clientes sem TLS, varreduras e certificados recusados: comum, só depuração.
                    Ok(Err(e)) => tracing::debug!(target: "rors.tls", %peer, error = %e, "handshake TLS falhou"),
                    Err(_) => tracing::debug!(target: "rors.tls", %peer, "handshake TLS passou do prazo"),
                }
            });
        }
    }

    impl axum::serve::Listener for TlsListener {
        type Io = TlsStream<TcpStream>;
        type Addr = SocketAddr;

        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            match self.rx.recv().await {
                Some(conn) => conn,
                // A tarefa de accept terminou: nada mais chega.
                None => std::future::pending().await,
            }
        }

        fn local_addr(&self) -> std::io::Result<Self::Addr> {
            Ok(self.local)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use axum::Router;
        use axum::extract::ConnectInfo;
        use axum::routing::get;
        use axum::serve::ListenerExt as _;
        use rustls::pki_types::ServerName;
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        struct Fixture {
            _dir: tempfile::TempDir,
            root: PathBuf,
            ca: CertificateDer<'static>,
        }

        fn fixture() -> Fixture {
            let key = rcgen::KeyPair::generate().unwrap();
            let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap().self_signed(&key).unwrap();
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
            std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
            Fixture { root: dir.path().to_path_buf(), ca: cert.der().clone(), _dir: dir }
        }

        fn section(key_exchange: &str, min_version: &str) -> TlsSection {
            let mut cfg = TlsSection::default();
            cfg.cert = "cert.pem".into();
            cfg.key = "key.pem".into();
            cfg.key_exchange = key_exchange.into();
            cfg.min_version = min_version.into();
            cfg
        }

        async fn serve(tls: Tls) -> SocketAddr {
            let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let listener = TlsListener::new(tcp, tls).unwrap();
            let addr = axum::serve::Listener::local_addr(&listener).unwrap();
            let router = Router::new().route(
                "/",
                get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { format!("ok {}", peer.ip()) }),
            );
            tokio::spawn(async move {
                axum::serve(listener.tap_io(|_| {}), router.into_make_service_with_connect_info::<SocketAddr>())
                    .await
                    .unwrap();
            });
            addr
        }

        /// GET / por HTTPS; devolve o grupo negociado e a resposta.
        /// Tenta `check` até ele dar `true`, por até 5 s: a espera fixa falharia sob carga.
        async fn eventually<F, Fut>(mut check: F) -> bool
        where
            F: FnMut() -> Fut,
            Fut: std::future::Future<Output = bool>,
        {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                if check().await {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        }

        async fn get_with(
            addr: SocketAddr,
            ca: &CertificateDer<'static>,
            groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
        ) -> std::io::Result<(String, String)> {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(ca.clone()).unwrap();
            let mut provider = aws_lc_rs::default_provider();
            provider.kx_groups = groups;
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
            let tcp = TcpStream::connect(addr).await?;
            let mut tls = connector.connect(ServerName::try_from("localhost").unwrap(), tcp).await?;
            let group = format!("{:?}", tls.get_ref().1.negotiated_key_exchange_group().map(|g| g.name()));
            tls.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await?;
            let mut response = String::new();
            tls.read_to_string(&mut response).await?;
            Ok((group, response))
        }

        #[tokio::test]
        async fn serves_https_preferring_the_hybrid_key_exchange() {
            let fx = fixture();
            let addr = serve(load(&section("hybrid", "1.2"), &fx.root).unwrap()).await;
            let all = aws_lc_rs::default_provider().kx_groups;
            let (group, response) = get_with(addr, &fx.ca, all).await.unwrap();
            assert_eq!(group, "Some(X25519MLKEM768)");
            assert!(response.starts_with("HTTP/1.1 200") && response.ends_with("ok 127.0.0.1"), "{response}");
            // Cliente sem ML-KEM: cai no X25519 clássico.
            let (group, _) = get_with(addr, &fx.ca, vec![kx_group::X25519]).await.unwrap();
            assert_eq!(group, "Some(X25519)");
        }

        #[tokio::test]
        async fn hybrid_only_refuses_classic_clients() {
            let fx = fixture();
            let addr = serve(load(&section("hybrid_only", "1.3"), &fx.root).unwrap()).await;
            assert!(get_with(addr, &fx.ca, vec![kx_group::X25519]).await.is_err());
            let (group, _) = get_with(addr, &fx.ca, vec![kx_group::X25519MLKEM768]).await.unwrap();
            assert_eq!(group, "Some(X25519MLKEM768)");
        }

        #[tokio::test]
        async fn a_silent_client_does_not_block_the_others() {
            let fx = fixture();
            let mut tls = load(&section("hybrid", "1.2"), &fx.root).unwrap();
            // Prazo de handshake longo e uma folga curta para o cliente bom: se o `accept` esperasse
            // o handshake do silencioso, o bom só passaria depois dos 10 s, e a folga estouraria.
            // Um prazo curto no servidor tornaria o teste dependente da carga da máquina (o
            // handshake híbrido em debug pode passar de 200 ms).
            tls.handshake_timeout = Duration::from_secs(10);
            let addr = serve(tls).await;
            // Abre a conexão e não manda nada.
            let _silent = TcpStream::connect(addr).await.unwrap();
            let all = aws_lc_rs::default_provider().kx_groups;
            let (_, response) = tokio::time::timeout(Duration::from_secs(3), get_with(addr, &fx.ca, all))
                .await
                .expect("o cliente silencioso travou os outros")
                .unwrap();
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        }

        #[tokio::test]
        async fn one_host_cannot_take_every_handshake_slot() {
            let fx = fixture();
            let mut tls = load(&section("hybrid", "1.2"), &fx.root).unwrap();
            tls.max_handshakes_per_ip = 2;
            let addr = serve(tls).await;
            let all = aws_lc_rs::default_provider().kx_groups;
            let silent = [TcpStream::connect(addr).await.unwrap(), TcpStream::connect(addr).await.unwrap()];
            // Tenta até o servidor aceitar as duas silenciosas (sob carga, pode demorar): sem o
            // limite por IP, a terceira nunca seria fechada e o prazo estouraria.
            assert!(
                eventually(|| async { get_with(addr, &fx.ca, all.clone()).await.is_err() }).await,
                "terceira conexão do mesmo IP é fechada"
            );
            drop(silent);
            assert!(
                eventually(|| async {
                    get_with(addr, &fx.ca, all.clone()).await.is_ok_and(|(_, r)| r.starts_with("HTTP/1.1 200"))
                })
                .await,
                "as vagas voltam"
            );
        }

        #[tokio::test]
        async fn connections_over_the_global_limit_are_closed_not_queued() {
            let fx = fixture();
            let mut tls = load(&section("hybrid", "1.2"), &fx.root).unwrap();
            tls.max_handshakes = 1;
            let addr = serve(tls).await;
            let _silent = TcpStream::connect(addr).await.unwrap();
            let all = aws_lc_rs::default_provider().kx_groups;
            // Cada tentativa é fechada na hora (sem fila), assim que o servidor aceitou a silenciosa.
            let closed_at_once = || async {
                let started = std::time::Instant::now();
                get_with(addr, &fx.ca, all.clone()).await.is_err() && started.elapsed() < Duration::from_secs(5)
            };
            assert!(eventually(closed_at_once).await, "fechada na hora, sem esperar o prazo");
        }

        #[test]
        fn ipv6_counts_by_64_prefix() {
            let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
            let b: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
            let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
            assert_eq!(origin(a), origin(b));
            assert_ne!(origin(a), origin(c));
            let mapped: IpAddr = "::ffff:10.0.0.1".parse().unwrap();
            assert_eq!(origin(mapped), "10.0.0.1".parse::<IpAddr>().unwrap());
        }

        /// Um certificado novo para `localhost`, gravado sobre os arquivos da fixture.
        fn rotate(fx: &Fixture) -> CertificateDer<'static> {
            let key = rcgen::KeyPair::generate().unwrap();
            let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap().self_signed(&key).unwrap();
            std::fs::write(fx.root.join("cert.pem"), cert.pem()).unwrap();
            std::fs::write(fx.root.join("key.pem"), key.serialize_pem()).unwrap();
            cert.der().clone()
        }

        fn all_groups() -> Vec<&'static dyn rustls::crypto::SupportedKxGroup> {
            aws_lc_rs::default_provider().kx_groups
        }

        #[tokio::test]
        async fn reloading_swaps_the_certificate_for_new_connections() {
            let fx = fixture();
            let tls = load(&section("hybrid", "1.2"), &fx.root).unwrap();
            let addr = serve(tls.clone()).await;
            assert!(get_with(addr, &fx.ca, all_groups()).await.is_ok());
            let new_ca = rotate(&fx);
            // Sem conferir que o antigo continua antes da recarga: o `SIGHUP` de outro teste
            // deste processo também recarregaria este listener.
            tls.reloader.reload().unwrap();
            assert!(get_with(addr, &fx.ca, all_groups()).await.is_err(), "o certificado antigo saiu");
            let (_, response) = get_with(addr, &new_ca, all_groups()).await.unwrap();
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        }

        #[tokio::test]
        async fn a_refused_reload_keeps_the_certificate_in_use() {
            let fx = fixture();
            let tls = load(&section("hybrid", "1.2"), &fx.root).unwrap();
            let addr = serve(tls.clone()).await;
            let other = rcgen::KeyPair::generate().unwrap();
            std::fs::write(fx.root.join("key.pem"), other.serialize_pem()).unwrap();
            let err = tls.reloader.reload().unwrap_err();
            assert!(err.contains("RORS-TLS-004") && err.contains("não é a do certificado"), "{err}");
            assert!(!err.contains("BEGIN"), "sem conteúdo da chave na mensagem: {err}");
            std::fs::write(fx.root.join("cert.pem"), "").unwrap();
            assert!(tls.reloader.reload().unwrap_err().contains("nenhum certificado PEM"));
            assert!(get_with(addr, &fx.ca, all_groups()).await.is_ok(), "o certificado em uso continua");
        }

        #[cfg(unix)]
        #[tokio::test]
        async fn sighup_reloads_the_certificate() {
            let fx = fixture();
            let addr = serve(load(&section("hybrid", "1.2"), &fx.root).unwrap()).await;
            let new_ca = rotate(&fx);
            // O `kill` do sistema, para não usar `unsafe`; o tratador já está instalado pelo
            // `TlsListener`, então o sinal não encerra o processo dos testes.
            let status =
                std::process::Command::new("kill").args(["-HUP", &std::process::id().to_string()]).status().unwrap();
            assert!(status.success());
            let swapped = eventually(|| {
                let ca = new_ca.clone();
                async move { get_with(addr, &ca, all_groups()).await.is_ok() }
            })
            .await;
            assert!(swapped, "o SIGHUP trocou o certificado");
        }

        #[test]
        fn invalid_files_fail_with_a_code() {
            let fx = fixture();
            let mut cfg = section("hybrid", "1.2");
            cfg.cert = "nao-existe.pem".into();
            assert!(load(&cfg, &fx.root).unwrap_err().contains("RORS-TLS-001"));
            let other = rcgen::KeyPair::generate().unwrap();
            std::fs::write(fx.root.join("other.pem"), other.serialize_pem()).unwrap();
            let mut cfg = section("hybrid", "1.2");
            cfg.key = "other.pem".into();
            let err = load(&cfg, &fx.root).unwrap_err();
            assert!(err.contains("RORS-TLS-001") && err.contains("não é a do certificado"), "{err}");
            assert!(!err.contains("BEGIN"), "sem conteúdo da chave na mensagem: {err}");
        }
    }
}
