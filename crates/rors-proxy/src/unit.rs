//! A unidade systemd do proxy, impressa por `rors-proxy unit` (ADR 0040).

use std::path::Path;

use crate::config::ConfigError;

/// Onde o binário costuma ficar no servidor.
pub const DEFAULT_BINARY: &str = "/usr/local/bin/rors-proxy";

const UNIT: &str = r"# Gerado por `rors-proxy unit` (rors-proxy __VERSION__).
#
# Instalação no servidor (como root), uma vez:
#   useradd --system --no-create-home --shell /usr/sbin/nologin rors-proxy
#   install -m 0755 rors-proxy __BINARY__
#   install -d -m 0755 /etc/rors-proxy && editor __CONFIG__
#   __BINARY__ check --config __CONFIG__
#   __BINARY__ unit > /etc/systemd/system/rors-proxy.service
#   systemctl daemon-reload && systemctl enable --now rors-proxy.service
#   usermod -aG rors-proxy deploy      # o usuário do `rors deploy onprem` usa o socket de controle
#   # Com server.https, as chaves num grupo só do proxy: o usuário do deploy, que está no grupo
#   # rors-proxy por causa do socket, nunca lê as chaves privadas.
#   groupadd --system rors-proxy-tls
#   install -d -o root -g rors-proxy-tls -m 0750 /etc/rors-proxy/certs   # chaves root:rors-proxy-tls 0640
#
# O socket de controle fica em /run/rors-proxy (RuntimeDirectory, 0750): só o proxy e o grupo
# rors-proxy chegam nele, e quem está no grupo troca o tráfego dos apps. O estado das trocas fica
# em /var/lib/rors-proxy (StateDirectory); com [acme], a conta e os certificados emitidos ficam em
# /var/lib/rors-proxy/acme, só do proxy.

[Unit]
Description=rors-proxy (proxy reverso do Rust on Rails)
After=network-online.target
Wants=network-online.target

[Service]
Type=exec
User=rors-proxy
Group=rors-proxy
# Lê as chaves TLS; o grupo rors-proxy (socket de controle) não as lê.
SupplementaryGroups=rors-proxy-tls
ExecStartPre=__BINARY__ check --config __CONFIG__
ExecStart=__BINARY__ run --config __CONFIG__
# `systemctl reload rors-proxy` recarrega os certificados dos mesmos arquivos (um erro mantém os em uso).
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=2
# SIGTERM para de aceitar conexões e espera as requisições por até server.drain_timeout (30 s).
KillSignal=SIGTERM
TimeoutStopSec=45
# Dois descritores por conexão: comporta server.max_connections = 10000 com folga.
LimitNOFILE=65536
RuntimeDirectory=rors-proxy
RuntimeDirectoryMode=0750
StateDirectory=rors-proxy
StateDirectoryMode=0700
UMask=0027

# Só a capability de abrir as portas 80 e 443.
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
ProtectProc=invisible
ProcSubset=pid
RestrictSUIDSGID=yes
RestrictRealtime=yes
RestrictNamespaces=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
RemoveIPC=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallFilter=~@privileged @resources
SystemCallErrorNumber=EPERM

[Install]
WantedBy=multi-user.target
";

/// A unidade systemd para o binário em `binary`, lendo `config`.
///
/// # Errors
///
/// `RORS-PROXY-001` se um dos caminhos não é absoluto ou tem caracteres que o systemd
/// interpretaria (espaço, `%`, `$`, aspas, quebra de linha).
pub fn systemd_unit(binary: &Path, config: &Path) -> Result<String, ConfigError> {
    let binary = unit_path("--binary", binary)?;
    let config = unit_path("--config", config)?;
    Ok(UNIT
        .replace("__BINARY__", &binary)
        .replace("__CONFIG__", &config)
        .replace("__VERSION__", env!("CARGO_PKG_VERSION")))
}

fn unit_path(flag: &str, path: &Path) -> Result<String, ConfigError> {
    let text = path.to_str().unwrap_or_default();
    let safe = text.starts_with('/')
        && text.len() > 1
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
        && !text.split('/').any(|part| part == "..");
    if safe {
        Ok(text.to_owned())
    } else {
        Err(ConfigError(format!(
            "{flag} `{}` inválido: use um caminho absoluto só com letras, dígitos, `/`, `_`, `-` e `.`",
            path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_CONFIG;

    #[test]
    fn the_unit_runs_unprivileged_with_a_private_control_directory() {
        let unit = systemd_unit(Path::new(DEFAULT_BINARY), Path::new(DEFAULT_CONFIG)).unwrap();
        for line in [
            "User=rors-proxy",
            "SupplementaryGroups=rors-proxy-tls",
            "ExecStartPre=/usr/local/bin/rors-proxy check --config /etc/rors-proxy/proxy.toml",
            "ExecStart=/usr/local/bin/rors-proxy run --config /etc/rors-proxy/proxy.toml",
            "RuntimeDirectory=rors-proxy",
            "RuntimeDirectoryMode=0750",
            "StateDirectory=rors-proxy",
            "CapabilityBoundingSet=CAP_NET_BIND_SERVICE",
            "AmbientCapabilities=CAP_NET_BIND_SERVICE",
            "NoNewPrivileges=yes",
            "ProtectSystem=strict",
            "TimeoutStopSec=45",
            "LimitNOFILE=65536",
        ] {
            assert!(unit.lines().any(|l| l == line), "falta `{line}`");
        }
        assert!(!unit.contains("__"), "marcador sem substituir");
    }

    #[test]
    fn paths_that_systemd_would_interpret_are_refused() {
        assert!(systemd_unit(Path::new("/opt/proxy/bin/rors-proxy"), Path::new("/srv/p.toml")).is_ok());
        for bad in ["rors-proxy", "/usr/bin/rors proxy", "/x/%h", "/x/$(id)", "/x/../y", "/x\nExecStartPost=/bin/sh"] {
            let err = systemd_unit(Path::new(bad), Path::new(DEFAULT_CONFIG)).unwrap_err().to_string();
            assert!(err.contains("RORS-PROXY-001") && err.contains("--binary"), "{bad}: {err}");
        }
        assert!(systemd_unit(Path::new(DEFAULT_BINARY), Path::new("proxy.toml")).is_err());
    }
}
