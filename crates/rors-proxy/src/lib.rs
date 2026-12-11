//! `rors-proxy`: proxy reverso HTTP na frente dos apps do Rust on Rails, com troca blue/green
//! do upstream de cada app depois do `/ready` (ADR 0038).
//!
//! - roteia pelo `Host` para o upstream ativo do app;
//! - `rors-proxy switch <app> <IP:porta>` (pelo socket de controle) só troca quando o
//!   `/ready` do upstream novo responde `200`, e grava a troca antes de aplicá-la;
//! - no desligamento, espera as requisições em andamento.
//!
//! O socket de controle é Unix: o proxy roda em Linux.

#[cfg(unix)]
mod acme;
pub mod config;
#[cfg(unix)]
pub mod control;
#[cfg(unix)]
mod proxy;
#[cfg(unix)]
mod state;
#[cfg(unix)]
mod tls;
pub mod unit;

pub use config::{ConfigError, ProxyConfig};
#[cfg(unix)]
pub use proxy::{Proxy, ProxyError};
#[cfg(unix)]
pub use tls::CertReloader;

/// Carrega os certificados de cada app como o `run` faria, sem abrir portas.
///
/// # Errors
///
/// `RORS-PROXY-001` com o app e o arquivo a corrigir.
#[cfg(unix)]
pub fn check_tls(config: &ProxyConfig) -> Result<(), ProxyError> {
    tls::acceptor(config).map(drop).map_err(ProxyError::Tls)
}
