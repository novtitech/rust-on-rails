//! HTTPS no proxy (ADR 0041): um certificado por app, escolhido pelo SNI, e o X25519MLKEM768
//! como troca de chaves preferida.

use std::path::Path;
use std::sync::Arc;

use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::ResolvesServerCertUsingSni;
use rustls::sign::CertifiedKey;
use tokio_rustls::TlsAcceptor;

use crate::config::ProxyConfig;

/// O aceitador TLS, se `server.https` está definido.
///
/// # Errors
///
/// A mensagem diz qual app e qual arquivo corrigir: certificado ou chave ilegível, chave que não
/// é a do certificado, ou certificado que não cobre um dos `hosts` do app.
pub(crate) fn acceptor(config: &ProxyConfig) -> Result<Option<TlsAcceptor>, String> {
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
    let mut resolver = ResolvesServerCertUsingSni::new();
    for app in &config.apps {
        let Some(tls) = &app.tls else {
            return Err(format!("app `{}` sem certificado", app.name));
        };
        let key = certified_key(&tls.cert, &tls.key, &provider).map_err(|e| format!("app `{}`: {e}", app.name))?;
        for host in &app.hosts {
            resolver.add(host, key.clone()).map_err(|e| {
                format!("app `{}`: o certificado {} não cobre o host `{host}` ({e})", app.name, tls.cert.display())
            })?;
        }
    }
    let versions: &[&rustls::SupportedProtocolVersion] = if config.server.min_tls == "1.3" {
        &[&rustls::version::TLS13]
    } else {
        &[&rustls::version::TLS13, &rustls::version::TLS12]
    };
    let mut server = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(|e| format!("combinação de versões e algoritmos recusada ({e})"))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(resolver));
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Some(TlsAcceptor::from(Arc::new(server))))
}

fn certified_key(cert: &Path, key: &Path, provider: &rustls::crypto::CryptoProvider) -> Result<CertifiedKey, String> {
    let chain = CertificateDer::pem_file_iter(cert)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .map_err(|_| format!("não foi possível ler a cadeia PEM de {}", cert.display()))?;
    if chain.is_empty() {
        return Err(format!("{} não tem nenhum certificado PEM", cert.display()));
    }
    warn_if_key_is_readable_by_others(key);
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

/// O grupo do proxy pode ler a chave (`0640`); outros usuários, não.
fn warn_if_key_is_readable_by_others(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = std::fs::metadata(path)
            && meta.permissions().mode() & 0o007 != 0
        {
            tracing::warn!(key = %path.display(), "a chave privada pode ser lida por outros usuários; use `chmod 640`");
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}
