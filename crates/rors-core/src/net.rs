//! Regras de rede compartilhadas pelos serviços que falam com outro servidor.
//!
//! [`is_internal_host`] é a regra das chaves `allow_insecure_*` que aceitam um serviço sem TLS
//! na rede interna do app: o `storage.s3.allow_insecure_http` (ADR 0468) e o
//! `mailer.smtp.allow_insecure_plaintext` (ADR 0469). Uma regra só, para os dois não
//! divergirem.

use std::net::{IpAddr, Ipv6Addr};

/// Diz se `host` só existe dentro da rede do app, olhando só o texto, sem consultar o DNS.
///
/// Aceita:
/// - um nome sem ponto que começa por letra (o serviço de um Docker Compose, como `seaweedfs`
///   ou `mailpit`), com letras, dígitos, `-` e `_`;
/// - um IPv4 privado (`10/8`, `172.16/12`, `192.168/16`) ou de loopback;
/// - um IPv6 de loopback ou local único (`fc00::/7`), com ou sem colchetes.
///
/// Recusa o link-local (`169.254/16`) e o `fd00:ec2::/32`, onde as nuvens servem as
/// credenciais da máquina, um IPv4 mapeado no IPv6 e um nome só de dígitos: o resolvedor do
/// sistema lê `134744072` como `8.8.8.8`. É uma barreira contra um endereço copiado errado,
/// não contra o DNS: um nome sem ponto ainda pode ser completado pelo `search` do
/// `resolv.conf`.
///
/// ```
/// use rors_core::net::is_internal_host;
///
/// assert!(is_internal_host("mailpit"));
/// assert!(is_internal_host("10.0.1.7"));
/// assert!(!is_internal_host("smtp.exemplo.com"));
/// assert!(!is_internal_host("169.254.169.254"));
/// ```
#[must_use]
pub fn is_internal_host(host: &str) -> bool {
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.is_unique_local() && !is_cloud_metadata(ip)),
        Err(_) if bare.len() != host.len() => false,
        Err(_) => is_service_name(bare),
    }
}

/// O `fd00:ec2::/32`, onde a AWS serve as credenciais da máquina pelo IPv6.
fn is_cloud_metadata(ip: Ipv6Addr) -> bool {
    ip.segments().starts_with(&[0xfd00, 0x0ec2])
}

/// Um nome de uma parte só, que começa por letra: `localhost`, `seaweedfs`, `mail-pit_1`.
fn is_service_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::is_internal_host;

    #[test]
    fn service_names_private_and_loopback_addresses_are_internal() {
        for host in [
            "seaweedfs",
            "mailpit",
            "localhost",
            "LOCALHOST",
            "mail-pit_1",
            "10.0.1.7",
            "172.20.0.3",
            "192.168.1.10",
            "127.0.0.1",
            "::1",
            "[::1]",
            "fd00::7",
            "[fd00::7]",
        ] {
            assert!(is_internal_host(host), "{host}");
        }
    }

    #[test]
    fn public_metadata_and_ambiguous_hosts_are_not_internal() {
        for host in [
            "",
            "smtp.exemplo.com",
            "seaweedfs.",
            "8.8.8.8",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "2001:db8::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "fd00:ec2::254",
            "[fd00:ec2::254]",
            "134744072",
            "0x8080808",
            "-mailpit",
            "mail pit",
            "mailpit:1025",
            "[mailpit]",
            "maílpit",
        ] {
            assert!(!is_internal_host(host), "{host:?}");
        }
    }
}
