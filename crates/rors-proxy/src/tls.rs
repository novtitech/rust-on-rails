//! HTTPS no proxy (ADR 0041): um certificado por app, escolhido pelo SNI, e o X25519MLKEM768
//! como troca de chaves preferida.

use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert, ResolvesServerCertUsingSni};
use rustls::sign::CertifiedKey;
use tokio_rustls::TlsAcceptor;

use crate::config::ProxyConfig;

/// O aceitador TLS, se `server.https` está definido, e a recarga dos certificados.
///
/// # Errors
///
/// A mensagem diz qual app e qual arquivo corrigir: certificado ou chave ilegível, chave que não
/// é a do certificado, ou certificado que não cobre um dos `hosts` do app.
pub(crate) fn acceptor(config: &ProxyConfig) -> Result<Option<(TlsAcceptor, CertReloader)>, String> {
    if config.https.is_none() {
        return Ok(None);
    }
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = if config.server.key_exchange == "hybrid_only" {
        vec![kx_group::X25519MLKEM768]
    } else {
        vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]
    };
    let provider = Arc::new(provider);
    let resolver = Arc::new(Reloadable { current: RwLock::new(Arc::new(sni_resolver(config, &provider)?)) });
    let versions: &[&rustls::SupportedProtocolVersion] = if config.server.min_tls == "1.3" {
        &[&rustls::version::TLS13]
    } else {
        &[&rustls::version::TLS13, &rustls::version::TLS12]
    };
    let mut server = ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(versions)
        .map_err(|e| format!("combinação de versões e algoritmos recusada ({e})"))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    let reloader = CertReloader { resolver, provider, config: config.clone() };
    Ok(Some((TlsAcceptor::from(Arc::new(server)), reloader)))
}

/// Os certificados de todos os apps, um por host, conferidos.
fn sni_resolver(
    config: &ProxyConfig,
    provider: &rustls::crypto::CryptoProvider,
) -> Result<ResolvesServerCertUsingSni, String> {
    let mut resolver = ResolvesServerCertUsingSni::new();
    for app in &config.apps {
        let Some(tls) = &app.tls else {
            return Err(format!("app `{}` sem certificado", app.name));
        };
        // Um app ACME ainda sem certificado emitido fica fora até a emissão: o handshake dos
        // hosts dele falha, e os demais apps sobem normalmente (ADR 0064).
        if app.acme && !tls.cert.exists() && !tls.key.exists() {
            tracing::info!(app = %app.name, "certificado ACME ainda não emitido");
            continue;
        }
        let loaded = app_hosts(app, tls, config, provider);
        let hosts = match loaded {
            Ok(hosts) => hosts,
            // Arquivos ACME que não servem (um host acrescentado ao app, uma queda entre a
            // gravação da chave e a do certificado) deixam o app fora até o emissor refazê-los.
            // Recusar o início pararia também o emissor, e nada os consertaria.
            Err(error) if app.acme => {
                tracing::warn!(app = %app.name, %error, "certificado ACME inutilizável; o app fica sem HTTPS até a nova emissão");
                continue;
            }
            Err(error) => return Err(error),
        };
        for (host, key) in hosts {
            resolver.add(&host, key).map_err(|e| format!("app `{}`: host `{host}`: {e}", app.name))?;
        }
    }
    Ok(resolver)
}

/// O certificado de um app para cada um dos seus hosts, conferido antes de entrar no conjunto:
/// um app que falha não deixa hosts pela metade.
fn app_hosts(
    app: &crate::config::App,
    tls: &crate::config::AppTls,
    config: &ProxyConfig,
    provider: &rustls::crypto::CryptoProvider,
) -> Result<Vec<(String, CertifiedKey)>, String> {
    check_key_access(&tls.key, config.server.control.parent()).map_err(|e| format!("app `{}`: {e}", app.name))?;
    let key = certified_key(&tls.cert, &tls.key, provider).map_err(|e| format!("app `{}`: {e}", app.name))?;
    let mut scratch = ResolvesServerCertUsingSni::new();
    for host in &app.hosts {
        scratch.add(host, key.clone()).map_err(|e| {
            format!("app `{}`: o certificado {} não cobre o host `{host}` ({e})", app.name, tls.cert.display())
        })?;
    }
    Ok(app.hosts.iter().map(|host| (host.clone(), key.clone())).collect())
}

/// O conjunto de certificados em uso, trocado inteiro na recarga.
#[derive(Debug)]
struct Reloadable {
    current: RwLock<Arc<ResolvesServerCertUsingSni>>,
}

impl ResolvesServerCert for Reloadable {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let current = Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner));
        current.resolve(client_hello)
    }
}

/// Recarrega os certificados dos mesmos arquivos, sem reiniciar o proxy (`SIGHUP`).
///
/// As conexões abertas continuam com o certificado do handshake; as novas recebem o recarregado.
#[derive(Debug, Clone)]
pub struct CertReloader {
    resolver: Arc<Reloadable>,
    provider: Arc<rustls::crypto::CryptoProvider>,
    config: ProxyConfig,
}

impl CertReloader {
    /// Lê e confere de novo o certificado e a chave de cada app e troca todos de uma vez.
    ///
    /// # Errors
    ///
    /// As mesmas conferências do início (`RORS-PROXY-001`). Com erro, nenhum certificado muda:
    /// o proxy continua com os que já estavam em uso.
    pub fn reload(&self) -> Result<(), crate::ProxyError> {
        let fresh = Arc::new(sni_resolver(&self.config, &self.provider).map_err(crate::ProxyError::Tls)?);
        *self.resolver.current.write().unwrap_or_else(PoisonError::into_inner) = fresh;
        Ok(())
    }
}

pub(crate) fn certified_key(
    cert: &Path,
    key: &Path,
    provider: &rustls::crypto::CryptoProvider,
) -> Result<CertifiedKey, String> {
    let chain = CertificateDer::pem_file_iter(cert)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .map_err(|_| format!("não foi possível ler a cadeia PEM de {}", cert.display()))?;
    if chain.is_empty() {
        return Err(format!("{} não tem nenhum certificado PEM", cert.display()));
    }
    let private = PrivateKeyDer::from_pem_file(key)
        .map_err(|_| format!("não foi possível ler a chave PEM de {}", key.display()))?;
    let signing = provider
        .key_provider
        .load_private_key(private)
        .map_err(|_| format!("a chave de {} não é suportada", key.display()))?;
    let certified = CertifiedKey::new(chain, signing);
    certified
        .keys_match()
        .map_err(|_| format!("a chave {} não é a do certificado {}", key.display(), cert.display()))?;
    Ok(certified)
}

/// Recusa uma chave que outros usuários, ou o grupo do socket de controle, podem ler.
///
/// O usuário do deploy entra no grupo do socket (ADR 0039). Se esse grupo também lê as chaves,
/// a chave SSH do deploy de um app vale as chaves privadas de todos os apps do proxy. As chaves
/// ficam num grupo próprio (`rors-proxy-tls`, ADR 0041).
fn check_key_access(key: &Path, control_dir: Option<&Path>) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta =
            std::fs::metadata(key).map_err(|_| format!("não foi possível ler a chave PEM de {}", key.display()))?;
        let mode = meta.mode();
        if mode & 0o007 != 0 {
            return Err(format!(
                "a chave {} pode ser lida por outros usuários (modo {:o}); use `chmod 640` e o grupo `rors-proxy-tls`",
                key.display(),
                mode & 0o777
            ));
        }
        let control_gid = control_dir.and_then(|dir| std::fs::metadata(dir).ok()).map(|m| m.gid());
        if mode & 0o040 != 0 && control_gid == Some(meta.gid()) {
            return Err(format!(
                "a chave {} pode ser lida pelo grupo do socket de controle, onde fica o usuário do deploy; \
                 ponha as chaves num grupo só do proxy (`chgrp rors-proxy-tls`, `SupplementaryGroups=rors-proxy-tls`) ou use `chmod 600`",
                key.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = (key, control_dir);
    Ok(())
}
