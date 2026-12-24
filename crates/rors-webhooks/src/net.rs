//! Quais endereços contam como públicos: a defesa contra SSRF da entrega (ADR 0426).
//!
//! A entrega resolve o host uma vez, confere todos os endereços e conecta num deles; sem nova
//! resolução, um DNS que muda de resposta entre a conferência e a conexão não muda o destino.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// `true` quando `ip` é um endereço público da internet: fora de loopback, redes privadas,
/// link-local, CGNAT, multicast, faixas reservadas e de documentação. Os formatos IPv6 que
/// carregam um IPv4 (mapeado, NAT64 e 6to4) valem pelo IPv4 que carregam; o Teredo é recusado.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let blocked = a == 0                                  // 0.0.0.0/8, "esta rede"
        || a == 10                                        // 10.0.0.0/8, privada
        || a == 127                                       // 127.0.0.0/8, loopback
        || (a == 100 && (64..=127).contains(&b))          // 100.64.0.0/10, CGNAT
        || (a == 169 && b == 254)                         // 169.254.0.0/16, link-local e metadados de nuvem
        || (a == 172 && (16..=31).contains(&b))           // 172.16.0.0/12, privada
        || (a == 192 && b == 0 && c == 0)                 // 192.0.0.0/24, IETF
        || (a == 192 && b == 0 && c == 2)                 // 192.0.2.0/24, documentação
        || (a == 192 && b == 88 && c == 99)               // 192.88.99.0/24, relay 6to4
        || (a == 192 && b == 168)                         // 192.168.0.0/16, privada
        || (a == 198 && (18..=19).contains(&b))           // 198.18.0.0/15, benchmark
        || (a == 198 && b == 51 && c == 100)              // 198.51.100.0/24, documentação
        || (a == 203 && b == 0 && c == 113)               // 203.0.113.0/24, documentação
        || a >= 224; // 224.0.0.0/4 multicast, 240.0.0.0/4 reservada e o broadcast
    !blocked
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [s0, s1, s2, s3, s4, s5, s6, s7] = ip.segments();
    // `::ffff:a.b.c.d`: o endereço é o IPv4.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    // NAT64 `64:ff9b::/96`: o IPv4 vai nos últimos 32 bits.
    if [s0, s1, s2, s3, s4, s5] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return is_public_v4(embedded_v4(s6, s7));
    }
    // 6to4 `2002::/16`: o IPv4 vai nos bits 16 a 48.
    if s0 == 0x2002 {
        return is_public_v4(embedded_v4(s1, s2));
    }
    // Só o unicast global `2000::/3` sai para a internet; fora dele ficam `::`, `::1`, o
    // `::/96` compatível, `64:ff9b:1::/48`, `100::/64`, ULA `fc00::/7`, link-local `fe80::/10`,
    // o `fec0::/10` antigo e o multicast `ff00::/8`.
    if s0 & 0xe000 != 0x2000 {
        return false;
    }
    let blocked = (s0 == 0x2001 && s1 == 0)            // 2001::/32, Teredo
        || (s0 == 0x2001 && s1 == 0x0db8)              // 2001:db8::/32, documentação
        || (s0 == 0x2001 && s1 == 0x0002 && s2 == 0) // 2001:2::/48, benchmark
        || (s0 == 0x2001 && (s1 & 0xfff0) == 0x0010)   // 2001:10::/28, ORCHID
        || (s0 == 0x2001 && (s1 & 0xfff0) == 0x0020)   // 2001:20::/28, ORCHIDv2
        || (s0 & 0xfff0) == 0x3ff0; // 3ff0::/12, com a documentação 3fff::/20 (o resto não é alocado)
    !blocked
}

/// `true` para link-local, onde ficam os metadados de nuvem (`169.254.169.254`), também dentro
/// das formas IPv6 que carregam um IPv4. Recusado mesmo com `allow_private_networks`.
pub(crate) fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => {
            let [s0, s1, s2, s3, s4, s5, s6, s7] = v6.segments();
            let carried = if [s0, s1, s2, s3, s4, s5] == [0x64, 0xff9b, 0, 0, 0, 0] {
                Some(embedded_v4(s6, s7))
            } else if s0 == 0x2002 {
                Some(embedded_v4(s1, s2))
            } else {
                v6.to_ipv4()
            };
            carried.is_some_and(|v4| v4.is_link_local()) || (s0 & 0xffc0) == 0xfe80
        }
    }
}

fn embedded_v4(high: u16, low: u16) -> Ipv4Addr {
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(text: &str) -> bool {
        is_public(text.parse().expect("IP de teste"))
    }

    #[test]
    fn internet_addresses_are_public() {
        for ip in ["8.8.8.8", "1.1.1.1", "93.184.216.34", "172.32.0.1", "100.128.0.1", "2606:4700:4700::1111"] {
            assert!(public(ip), "{ip}");
        }
    }

    #[test]
    fn loopback_private_link_local_and_reserved_addresses_are_not() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "192.0.2.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "2001:0:4136:e378::1",
            "::127.0.0.1",
        ] {
            assert!(!public(ip), "{ip}");
        }
    }

    #[test]
    fn link_local_is_recognized_in_every_form_that_carries_it() {
        for ip in [
            "169.254.169.254",
            "fe80::1",
            "febf::1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "2002:a9fe:a9fe::1",
        ] {
            assert!(is_link_local(ip.parse().expect("IP de teste")), "{ip}");
        }
        for ip in ["10.0.0.1", "127.0.0.1", "fc00::1", "8.8.8.8", "::1"] {
            assert!(!is_link_local(ip.parse().expect("IP de teste")), "{ip}");
        }
    }

    #[test]
    fn ipv6_forms_that_carry_an_ipv4_are_judged_by_that_ipv4() {
        assert!(!public("::ffff:127.0.0.1"));
        assert!(!public("::ffff:169.254.169.254"));
        assert!(public("::ffff:8.8.8.8"));
        assert!(!public("64:ff9b::10.0.0.1"));
        assert!(public("64:ff9b::8.8.8.8"));
        assert!(!public("2002:c0a8:0101::1"), "6to4 de 192.168.1.1");
        assert!(public("2002:0808:0808::1"), "6to4 de 8.8.8.8");
    }
}
