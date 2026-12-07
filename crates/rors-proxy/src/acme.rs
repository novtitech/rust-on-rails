//! ACME no `rors-proxy` (ADR 0064): desafios HTTP-01 servidos pelo próprio proxy e emissão e
//! renovação dos certificados dos apps com `acme = true`.

use std::collections::HashMap;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use hyper_util::rt::TokioIo;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse, ChallengeType, HttpClient,
    Identifier, NewAccount, NewOrder, OrderStatus, RetryPolicy,
};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, ServerName};
use serde::{Deserialize, Serialize};

use crate::config::{AcmeSection, App, ProxyConfig};
use crate::tls::CertReloader;

/// Prefixo do caminho dos desafios HTTP-01 (RFC 8555 §8.3).
pub(crate) const CHALLENGE_PREFIX: &str = "/.well-known/acme-challenge/";

/// Limite de desafios pendentes ao mesmo tempo: um por host de cada pedido em andamento.
const MAX_PENDING: usize = 1_024;

/// Desafios pendentes: o token e a autorização de chave, por host.
#[derive(Debug, Default)]
pub(crate) struct Challenges {
    pending: RwLock<HashMap<(String, String), String>>,
}

impl Challenges {
    /// A resposta do desafio `token` para `host`, se pendente.
    pub(crate) fn answer(&self, host: &str, token: &str) -> Option<String> {
        let pending = self.pending.read().unwrap_or_else(PoisonError::into_inner);
        pending.get(&(host.to_owned(), token.to_owned())).cloned()
    }

    /// Publica o desafio até [`Challenges::remove`]. Recusa além de [`MAX_PENDING`].
    pub(crate) fn publish(&self, host: &str, token: &str, key_authorization: &str) -> bool {
        let mut pending = self.pending.write().unwrap_or_else(PoisonError::into_inner);
        if pending.len() >= MAX_PENDING {
            return false;
        }
        pending.insert((host.to_owned(), token.to_owned()), key_authorization.to_owned());
        true
    }

    pub(crate) fn remove(&self, host: &str, token: &str) {
        let mut pending = self.pending.write().unwrap_or_else(PoisonError::into_inner);
        pending.remove(&(host.to_owned(), token.to_owned()));
    }
}

/// Um token ACME válido: base64url, sem `=` (RFC 8555 §8.1), com tamanho limitado.
pub(crate) fn valid_token(token: &str) -> bool {
    (1..=128).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Prazo de cada requisição à autoridade.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Maior resposta aceita da autoridade (a cadeia de certificados cabe com folga).
const MAX_RESPONSE: usize = 1 << 20;

/// Cliente HTTPS da autoridade: uma conexão por requisição, só `https://`, com as raízes
/// públicas embutidas ou as de `acme.ca_roots`.
struct AcmeHttp {
    tls: tokio_rustls::TlsConnector,
}

impl AcmeHttp {
    fn new(ca_roots: Option<&Path>) -> Result<Self, String> {
        let mut roots = rustls::RootCertStore::empty();
        match ca_roots {
            Some(path) => {
                let certs = CertificateDer::pem_file_iter(path)
                    .and_then(|c| c.collect::<Result<Vec<_>, _>>())
                    .map_err(|_| format!("não foi possível ler as raízes PEM de {}", path.display()))?;
                let (added, _) = roots.add_parsable_certificates(certs);
                if added == 0 {
                    return Err(format!("{} não tem nenhuma raiz válida", path.display()));
                }
            }
            None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        }
        let config =
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| format!("TLS do cliente ACME: {e}"))?
                .with_root_certificates(roots)
                .with_no_client_auth();
        Ok(Self { tls: tokio_rustls::TlsConnector::from(Arc::new(config)) })
    }

    async fn send(
        tls: tokio_rustls::TlsConnector,
        req: hyper::Request<BodyWrapper<Bytes>>,
    ) -> Result<BytesResponse, String> {
        let uri = req.uri().clone();
        if uri.scheme_str() != Some("https") {
            return Err(format!("a autoridade ACME mandou para uma URL sem HTTPS: {uri}"));
        }
        let host = uri.host().ok_or("URL da autoridade sem host")?.to_owned();
        let port = uri.port_u16().unwrap_or(443);
        let name = ServerName::try_from(host.trim_start_matches('[').trim_end_matches(']').to_owned())
            .map_err(|_| format!("host inválido na URL da autoridade: {host}"))?;
        let tcp = tokio::net::TcpStream::connect((host.as_str(), port)).await.map_err(|e| e.to_string())?;
        let stream = tls.connect(name, tcp).await.map_err(|e| e.to_string())?;
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            // A conexão termina com a resposta; um erro aqui já aparece no `send_request`.
            let _ = conn.await;
        });
        let res = sender.send_request(req).await.map_err(|e| e.to_string())?;
        let (parts, body) = res.into_parts();
        let body = http_body_util::Limited::new(body, MAX_RESPONSE);
        let bytes = http_body_util::BodyExt::collect(body).await.map_err(|e| e.to_string())?.to_bytes();
        Ok(BytesResponse::from(hyper::Response::from_parts(parts, http_body_util::Full::new(bytes))))
    }
}

impl HttpClient for AcmeHttp {
    fn request(
        &self,
        req: hyper::Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, instant_acme::Error>> + Send>> {
        let tls = self.tls.clone();
        Box::pin(async move {
            match tokio::time::timeout(REQUEST_TIMEOUT, Self::send(tls, req)).await {
                Ok(Ok(res)) => Ok(res),
                Ok(Err(e)) => Err(instant_acme::Error::Other(e.into())),
                Err(_) => Err(instant_acme::Error::Str("a autoridade ACME não respondeu no prazo")),
            }
        })
    }
}

/// A conta guardada em `<acme.dir>/account.json`, presa ao diretório da autoridade.
#[derive(Serialize, Deserialize)]
struct StoredAccount {
    directory: String,
    credentials: AccountCredentials,
}

/// Emite e renova os certificados dos apps ACME (ADR 0064).
pub(crate) struct Issuer {
    acme: AcmeSection,
    apps: Vec<App>,
    challenges: Arc<Challenges>,
    reloader: CertReloader,
    account: Option<Account>,
    /// Falhas seguidas de cada app e quando tentar de novo.
    failures: HashMap<String, (u32, tokio::time::Instant)>,
    /// Um certificado emitido que a recarga ainda não pôs em uso.
    reload_pending: bool,
}

impl std::fmt::Debug for Issuer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Issuer").field("apps", &self.apps.len()).finish_non_exhaustive()
    }
}

/// Maior espera entre tentativas depois de falhas seguidas.
const MAX_BACKOFF: Duration = Duration::from_secs(86_400);

/// Quanto esperar pela validação e pelo certificado de um pedido.
const ORDER_TIMEOUT: Duration = Duration::from_secs(300);

/// A espera depois de `failures` falhas seguidas: `interval`, o dobro a cada falha, até 24 h
/// (ou até `interval`, se maior). Protege dos limites de validações falhas da autoridade.
pub(crate) fn backoff(interval: Duration, failures: u32) -> Duration {
    let factor = 2u32.saturating_pow(failures.saturating_sub(1).min(16));
    interval.saturating_mul(factor).min(MAX_BACKOFF.max(interval))
}

/// Roda `f` numa thread de I/O bloqueante, fora das que atendem o tráfego.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| format!("tarefa de disco interrompida: {e}"))
}

impl Issuer {
    /// O emissor, se há `[acme]` e algum app com `acme = true`.
    pub(crate) fn new(
        config: &ProxyConfig,
        challenges: Arc<Challenges>,
        reloader: Option<CertReloader>,
    ) -> Option<Self> {
        let acme = config.acme.clone()?;
        let apps: Vec<App> = config.apps.iter().filter(|a| a.acme).cloned().collect();
        if apps.is_empty() {
            return None;
        }
        Some(Self {
            acme,
            apps,
            challenges,
            reloader: reloader?,
            account: None,
            failures: HashMap::new(),
            reload_pending: false,
        })
    }

    /// Confere os apps agora e depois a cada `acme.check_interval`, até a tarefa ser cancelada.
    pub(crate) async fn run(mut self) {
        let interval = self.acme.check_interval.as_duration();
        loop {
            self.check_all().await;
            tokio::time::sleep(interval).await;
        }
    }

    /// Emite o certificado de cada app que não tem um, que vence em breve ou que não cobre os
    /// `hosts` atuais, respeitando o recuo depois de falhas. Recarrega os certificados se
    /// emitiu algum ou se uma recarga anterior falhou.
    pub(crate) async fn check_all(&mut self) {
        let renew_before = self.acme.renew_before.as_duration();
        let interval = self.acme.check_interval.as_duration();
        for app in self.apps.clone() {
            let now = tokio::time::Instant::now();
            if self.failures.get(&app.name).is_some_and(|(_, retry_at)| now < *retry_at) {
                continue;
            }
            let checked = app.clone();
            let reason = blocking(move || needs_certificate(&checked, renew_before, SystemTime::now()))
                .await
                .unwrap_or(Some("conferência interrompida"));
            let Some(reason) = reason else {
                self.failures.remove(&app.name);
                continue;
            };
            tracing::info!(app = %app.name, reason, "pedindo certificado por ACME");
            match self.issue(&app).await {
                Ok(()) => {
                    tracing::info!(app = %app.name, "certificado ACME emitido");
                    self.failures.remove(&app.name);
                    self.reload_pending = true;
                }
                Err(error) => {
                    let failures = self.failures.get(&app.name).map_or(1, |(n, _)| n.saturating_add(1));
                    let wait = backoff(interval, failures);
                    self.failures.insert(app.name.clone(), (failures, now + wait));
                    tracing::error!(
                        code = "RORS-PROXY-006",
                        app = %app.name,
                        %error,
                        failures,
                        retry_in_secs = wait.as_secs(),
                        "a emissão ACME falhou; o certificado em uso continua e há nova tentativa depois da espera"
                    );
                }
            }
        }
        if self.reload_pending {
            let reloader = self.reloader.clone();
            match blocking(move || reloader.reload().map_err(|e| e.to_string())).await.and_then(|r| r) {
                Ok(()) => self.reload_pending = false,
                Err(error) => tracing::error!(
                    code = "RORS-PROXY-006",
                    %error,
                    "o certificado emitido não pôde ser carregado; nova tentativa no próximo intervalo"
                ),
            }
        }
    }

    async fn account(&mut self) -> Result<Account, String> {
        if let Some(account) = &self.account {
            return Ok(account.clone());
        }
        let path = self.acme.dir.join("account.json");
        let http =
            || -> Result<Box<dyn HttpClient>, String> { Ok(Box::new(AcmeHttp::new(self.acme.ca_roots.as_deref())?)) };
        let read_path = path.clone();
        let stored = blocking(move || read_account(&read_path)).await??;
        let account = match stored {
            Some(stored) if stored.directory != self.acme.directory => {
                return Err(format!(
                    "{} é de uma conta em {}, não em `acme.directory` ({}); para trocar de autoridade, mova o arquivo e o proxy cria outra conta",
                    path.display(),
                    stored.directory,
                    self.acme.directory
                ));
            }
            Some(stored) => Account::builder_with_http(http()?)
                .from_credentials(stored.credentials)
                .await
                .map_err(|e| format!("conta ACME de {}: {e}", path.display()))?,
            None => {
                let contact = [self.acme.contact.as_str()];
                let (account, credentials) = Account::builder_with_http(http()?)
                    .create(
                        &NewAccount { contact: &contact, terms_of_service_agreed: true, only_return_existing: false },
                        self.acme.directory.clone(),
                        None,
                    )
                    .await
                    .map_err(|e| format!("criar a conta ACME em {}: {e}", self.acme.directory))?;
                let stored = StoredAccount { directory: self.acme.directory.clone(), credentials };
                let json = serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())?;
                blocking(move || write_private(&path, &json).map_err(|e| format!("gravar {}: {e}", path.display())))
                    .await??;
                account
            }
        };
        self.account = Some(account.clone());
        Ok(account)
    }

    async fn issue(&mut self, app: &App) -> Result<(), String> {
        let tls = app.tls.clone().ok_or("app ACME sem caminho de certificado")?;
        let app_dir = tls.cert.parent().ok_or("caminho do certificado sem pasta")?.to_path_buf();
        let acme_dir = self.acme.dir.clone();
        blocking(move || ensure_private_dir(&acme_dir).and_then(|()| ensure_private_dir(&app_dir))).await??;
        let account = self.account().await?;
        let identifiers: Vec<Identifier> = app.hosts.iter().cloned().map(Identifier::Dns).collect();
        let mut order =
            account.new_order(&NewOrder::new(&identifiers)).await.map_err(|e| format!("novo pedido: {e}"))?;
        let mut published = Published { challenges: &self.challenges, entries: Vec::new() };
        let mut authorizations = order.authorizations();
        while let Some(result) = authorizations.next().await {
            let mut authz = result.map_err(|e| format!("autorização: {e}"))?;
            match authz.status {
                AuthorizationStatus::Pending => {}
                AuthorizationStatus::Valid => continue,
                other => return Err(format!("autorização em estado {other:?}")),
            }
            let mut challenge =
                authz.challenge(ChallengeType::Http01).ok_or("a autoridade não ofereceu o desafio HTTP-01")?;
            let host = challenge.identifier().to_string();
            let token = challenge.token.clone();
            if !valid_token(&token) || !app.hosts.contains(&host) {
                return Err(format!("desafio inesperado para `{host}`"));
            }
            let key_authorization = challenge.key_authorization();
            if !self.challenges.publish(&host, &token, key_authorization.as_str()) {
                return Err("desafios pendentes demais".into());
            }
            published.entries.push((host, token));
            challenge.set_ready().await.map_err(|e| format!("desafio: {e}"))?;
        }
        let retry = RetryPolicy::new().timeout(ORDER_TIMEOUT);
        let status = order.poll_ready(&retry).await.map_err(|e| format!("validação: {e}"))?;
        drop(published);
        if status != OrderStatus::Ready {
            return Err(format!("a autoridade não validou os hosts (pedido {status:?})"));
        }
        let key_pem = order.finalize().await.map_err(|e| format!("finalizar: {e}"))?;
        let chain_pem = order.poll_certificate(&retry).await.map_err(|e| format!("certificado: {e}"))?;
        // A chave primeiro: um certificado novo com a chave antiga não carregaria. Uma queda
        // entre as duas gravações deixa um par que não combina, e `needs_certificate` pede outro.
        blocking(move || {
            write_private(&tls.key, key_pem.as_bytes()).map_err(|e| format!("gravar {}: {e}", tls.key.display()))?;
            write_private(&tls.cert, chain_pem.as_bytes()).map_err(|e| format!("gravar {}: {e}", tls.cert.display()))
        })
        .await?
    }
}

/// A conta guardada, `None` se ainda não existe. Um arquivo ilegível é erro: sobrescrevê-lo
/// perderia a conta.
fn read_account(path: &Path) -> Result<Option<StoredAccount>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| format!("{} ilegível; conserte-o ou mova-o para o proxy criar outra conta", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("ler {}: {e}", path.display())),
    }
}

/// Tira os desafios publicados quando o pedido termina, com sucesso ou não.
struct Published<'a> {
    challenges: &'a Challenges,
    entries: Vec<(String, String)>,
}

impl Drop for Published<'_> {
    fn drop(&mut self) {
        for (host, token) in &self.entries {
            self.challenges.remove(host, token);
        }
    }
}

/// Por que o app precisa de um certificado novo, ou `None` se o atual serve.
pub(crate) fn needs_certificate(app: &App, renew_before: Duration, now: SystemTime) -> Option<&'static str> {
    let Some(tls) = &app.tls else { return Some("sem caminho de certificado") };
    let Ok(pem) = std::fs::read(&tls.cert) else { return Some("ainda sem certificado") };
    if !tls.key.exists() {
        return Some("sem a chave");
    }
    let Some(der) = CertificateDer::pem_slice_iter(&pem).next().and_then(Result::ok) else {
        return Some("certificado ilegível");
    };
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(der.as_ref()) else {
        return Some("certificado ilegível");
    };
    let not_before = cert.validity().not_before.timestamp();
    let not_after = cert.validity().not_after.timestamp();
    // Renova com `renew_before` de folga, ou com um terço da vida do certificado se ela é curta:
    // um certificado de 24 h com `renew_before = 1d` seria pedido de novo a cada conferência.
    let lifetime_third = not_after.saturating_sub(not_before) / 3;
    let margin = i64::try_from(renew_before.as_secs()).unwrap_or(i64::MAX).min(lifetime_third);
    let renew_at = not_after.saturating_sub(margin);
    let now = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if i64::try_from(now).unwrap_or(i64::MAX) >= renew_at {
        return Some("vence em breve");
    }
    let names: Vec<String> = cert
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|san| {
            san.value
                .general_names
                .iter()
                .filter_map(|n| match n {
                    x509_parser::extensions::GeneralName::DNSName(d) => Some(d.to_ascii_lowercase()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    if app.hosts.iter().any(|h| !names.contains(h)) {
        return Some("não cobre todos os hosts");
    }
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    if crate::tls::certified_key(&tls.cert, &tls.key, &provider).is_err() {
        return Some("a chave não é a do certificado");
    }
    None
}

/// Cria a pasta com `0700`, ou confere que a existente não está aberta ao grupo e aos outros.
fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("criar {}: {e}", dir.display()))?;
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} não é uma pasta", dir.display()));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(format!("{} está aberta ao grupo ou a outros usuários; use `chmod 700`", dir.display()));
    }
    Ok(())
}

/// Grava `bytes` com `0600` num arquivo temporário e o põe no lugar com `rename`, atômico.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let tmp: PathBuf = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_are_answered_only_for_their_host_and_token() {
        let c = Challenges::default();
        assert!(c.publish("loja.test", "tok_1", "tok_1.thumb"));
        assert_eq!(c.answer("loja.test", "tok_1").as_deref(), Some("tok_1.thumb"));
        assert_eq!(c.answer("blog.test", "tok_1"), None, "outro host");
        assert_eq!(c.answer("loja.test", "tok_2"), None);
        c.remove("loja.test", "tok_1");
        assert_eq!(c.answer("loja.test", "tok_1"), None);
    }

    fn app_with(dir: &Path, hosts: &[&str], not_after: (i32, u8, u8), names: &[&str]) -> App {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params =
            rcgen::CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>()).unwrap();
        params.not_after = rcgen::date_time_ymd(not_after.0, not_after.1, not_after.2);
        let cert = params.self_signed(&key).unwrap();
        std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
        std::fs::write(dir.join("key.pem"), key.serialize_pem()).unwrap();
        App {
            name: "blog".into(),
            hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
            upstream: "127.0.0.1:3000".parse().unwrap(),
            ready_path: "/ready".into(),
            tls: Some(crate::config::AppTls { cert: dir.join("cert.pem"), key: dir.join("key.pem") }),
            acme: true,
        }
    }

    #[test]
    fn a_certificate_is_renewed_near_expiry_or_when_it_misses_a_host() {
        let dir = tempfile::tempdir().unwrap();
        let month = Duration::from_secs(30 * 86_400);
        // 2030-01-31; "agora" em 2030-01-01 e em 2029-12-01.
        let jan_1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_893_456_000);
        let dec_1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_890_777_600);
        let app = app_with(dir.path(), &["blog.test"], (2030, 1, 31), &["blog.test"]);
        assert_eq!(needs_certificate(&app, month, dec_1), None, "falta mais de um mês");
        assert_eq!(needs_certificate(&app, month, jan_1), Some("vence em breve"));
        let app = app_with(dir.path(), &["blog.test", "www.blog.test"], (2030, 1, 31), &["blog.test"]);
        assert_eq!(needs_certificate(&app, month, dec_1), Some("não cobre todos os hosts"));
        std::fs::write(dir.path().join("cert.pem"), "lixo").unwrap();
        assert_eq!(needs_certificate(&app, month, dec_1), Some("certificado ilegível"));
        std::fs::remove_file(dir.path().join("cert.pem")).unwrap();
        assert_eq!(needs_certificate(&app, month, dec_1), Some("ainda sem certificado"));
    }

    #[test]
    fn a_short_lived_certificate_is_renewed_at_two_thirds_of_its_life_not_in_a_loop() {
        let dir = tempfile::tempdir().unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["blog.test".to_owned()]).unwrap();
        // 24 h de vida, de 2030-01-01 a 2030-01-02, com `renew_before = 1d` (o mínimo).
        params.not_before = rcgen::date_time_ymd(2030, 1, 1);
        params.not_after = rcgen::date_time_ymd(2030, 1, 2);
        let cert = params.self_signed(&key).unwrap();
        let mut app = app_with(dir.path(), &["blog.test"], (2031, 1, 1), &["blog.test"]);
        std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
        std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
        let day = Duration::from_secs(86_400);
        let jan_1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_893_456_000);
        assert_eq!(needs_certificate(&app, day, jan_1 + Duration::from_secs(3_600)), None, "recém-emitido");
        assert_eq!(needs_certificate(&app, day, jan_1 + Duration::from_secs(17 * 3_600)), Some("vence em breve"));

        // A chave de outro par (queda entre as duas gravações) pede outro certificado.
        let other = rcgen::KeyPair::generate().unwrap();
        std::fs::write(dir.path().join("key.pem"), other.serialize_pem()).unwrap();
        assert_eq!(
            needs_certificate(&app, day, jan_1 + Duration::from_secs(3_600)),
            Some("a chave não é a do certificado")
        );
        app.tls = None;
        assert_eq!(needs_certificate(&app, day, jan_1), Some("sem caminho de certificado"));
    }

    #[tokio::test]
    async fn a_failed_reload_after_issuing_is_retried_on_the_next_check() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let blog = dir.path().join("acme/blog");
        std::fs::create_dir_all(&blog).unwrap();
        app_with(&blog, &["blog.test"], (2099, 1, 1), &["blog.test"]);
        let loja = rcgen::KeyPair::generate().unwrap();
        let loja_cert =
            rcgen::CertificateParams::new(vec!["loja.test".to_owned()]).unwrap().self_signed(&loja).unwrap();
        std::fs::write(dir.path().join("loja.pem"), loja_cert.pem()).unwrap();
        std::fs::write(dir.path().join("loja.key"), loja.serialize_pem()).unwrap();
        for key in [dir.path().join("loja.key"), blog.join("key.pem")] {
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let d = dir.path().display();
        let config = ProxyConfig::parse(&format!(
            "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n\
             [acme]\ncontact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\ndir = \"{d}/acme\"\n\
             [[apps]]\nname = \"blog\"\nhosts = [\"blog.test\"]\nupstream = \"127.0.0.1:9\"\nacme = true\n\
             [[apps]]\nname = \"loja\"\nhosts = [\"loja.test\"]\nupstream = \"127.0.0.1:9\"\n\
             tls_cert = \"{d}/loja.pem\"\ntls_key = \"{d}/loja.key\"\n"
        ))
        .unwrap();
        let (_, reloader) = crate::tls::acceptor(&config).unwrap().unwrap();
        let mut issuer = Issuer::new(&config, Arc::default(), Some(reloader)).unwrap();
        // Um certificado acabou de ser emitido, e a chave manual da loja quebrou no disco.
        issuer.reload_pending = true;
        std::fs::write(dir.path().join("loja.key"), "quebrada").unwrap();
        issuer.check_all().await;
        assert!(issuer.reload_pending, "a recarga falhou e fica pendente");
        std::fs::write(dir.path().join("loja.key"), loja.serialize_pem()).unwrap();
        issuer.check_all().await;
        assert!(!issuer.reload_pending, "a próxima conferência recarrega, sem pedir outro certificado");
    }

    #[tokio::test]
    async fn a_failed_issue_is_not_retried_before_its_backoff() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let d = dir.path().display();
        // Uma autoridade numa porta fechada: a emissão falha na hora, sem rede externa.
        let config = ProxyConfig::parse(&format!(
            "[server]\nhttp = \"127.0.0.1:0\"\nhttps = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n\
             [acme]\ndirectory = \"https://127.0.0.1:1/directory\"\ncontact = \"mailto:ops@exemplo.com\"\n\
             terms_of_service_agreed = true\ndir = \"{d}/acme\"\ncheck_interval = \"1m\"\n\
             [[apps]]\nname = \"blog\"\nhosts = [\"blog.test\"]\nupstream = \"127.0.0.1:9\"\nacme = true\n"
        ))
        .unwrap();
        let (_, reloader) = crate::tls::acceptor(&config).unwrap().unwrap();
        let mut issuer = Issuer::new(&config, Arc::default(), Some(reloader)).unwrap();
        issuer.check_all().await;
        let first = issuer.failures.get("blog").copied().expect("a falha fica registrada");
        assert_eq!(first.0, 1);
        issuer.check_all().await;
        assert_eq!(issuer.failures.get("blog").copied(), Some(first), "dentro da espera, não pede de novo");
        issuer.failures.insert("blog".into(), (1, tokio::time::Instant::now()));
        issuer.check_all().await;
        assert_eq!(issuer.failures.get("blog").map(|f| f.0), Some(2), "passada a espera, tenta e dobra o recuo");
    }

    #[test]
    fn failures_back_off_exponentially_up_to_a_day() {
        let minute = Duration::from_secs(60);
        assert_eq!(backoff(minute, 1), minute);
        assert_eq!(backoff(minute, 2), 2 * minute);
        assert_eq!(backoff(minute, 5), 16 * minute);
        assert_eq!(backoff(minute, 40), MAX_BACKOFF);
        assert_eq!(backoff(Duration::from_secs(12 * 3_600), 3), MAX_BACKOFF);
        assert_eq!(backoff(Duration::from_secs(2 * 86_400), 9), Duration::from_secs(2 * 86_400));
    }

    #[test]
    fn an_unreadable_account_is_an_error_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("account.json");
        assert!(read_account(&path).unwrap().is_none(), "sem arquivo, cria a conta");
        std::fs::write(&path, "{ quebrado").unwrap();
        let err = read_account(&path).err().unwrap();
        assert!(err.contains("ilegível"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ quebrado");
    }

    #[test]
    fn private_files_are_written_with_0600_and_open_dirs_are_refused() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let dir = tempfile::tempdir().unwrap();
        let acme = dir.path().join("acme");
        ensure_private_dir(&acme).unwrap();
        assert_eq!(std::fs::metadata(&acme).unwrap().mode() & 0o777, 0o700);
        let file = acme.join("key.pem");
        write_private(&file, b"segredo").unwrap();
        write_private(&file, b"outro").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"outro");
        assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        std::fs::set_permissions(&acme, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(ensure_private_dir(&acme).unwrap_err().contains("chmod 700"));
    }

    #[test]
    fn pending_challenges_are_capped_and_tokens_validated() {
        let c = Challenges::default();
        for i in 0..MAX_PENDING {
            assert!(c.publish("loja.test", &format!("t{i}"), "k"));
        }
        assert!(!c.publish("loja.test", "extra", "k"));
        assert!(valid_token("LoqXcYV8q5ONbJQxbmR7SCTNo3tiAXDfowyjxAjEuX0"));
        for bad in ["", "a/b", "a.b", "..", "a b", "a=", &"x".repeat(129)] {
            assert!(!valid_token(bad), "{bad:?}");
        }
    }
}
