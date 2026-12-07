//! `proxy.toml`: onde o proxy escuta e quais apps ele atende (ADR 0038).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rors_core::HumanDuration;
use serde::Deserialize;

/// Caminho padrão do arquivo de configuração.
pub const DEFAULT_CONFIG: &str = "/etc/rors-proxy/proxy.toml";

/// Caminho padrão do socket de controle.
pub const DEFAULT_CONTROL: &str = "/run/rors-proxy/control.sock";

/// Configuração inválida (`RORS-PROXY-001`): o proxy não sobe.
#[derive(Debug, thiserror::Error)]
#[error("[RORS-PROXY-001] {0}")]
pub struct ConfigError(pub String);

fn invalid(msg: impl Into<String>) -> ConfigError {
    ConfigError(msg.into())
}

/// `[server]` do `proxy.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSection {
    /// Endereço HTTP (`0.0.0.0:80`).
    pub http: String,
    /// Socket de controle (Unix), usado por `rors-proxy switch` e `status`.
    pub control: PathBuf,
    /// Arquivo com o upstream ativo de cada app; sobrevive a reinícios.
    pub state: PathBuf,
    /// Prazo para conectar ao upstream.
    pub connect_timeout: HumanDuration,
    /// Prazo até os cabeçalhos da resposta do upstream.
    pub upstream_timeout: HumanDuration,
    /// Prazo para ler os cabeçalhos da requisição do cliente.
    pub header_timeout: HumanDuration,
    /// Espera pelas requisições em andamento no desligamento.
    pub drain_timeout: HumanDuration,
    /// Conexões simultâneas de clientes; as demais são fechadas.
    pub max_connections: usize,
    /// Conexões simultâneas de um mesmo IP; as demais são fechadas.
    pub max_connections_per_ip: usize,
    /// Conexão sem nenhum byte lido ou escrito por este prazo, sem esperar o upstream, é
    /// fechada (cliente que parou de ler a resposta, por exemplo).
    pub idle_timeout: HumanDuration,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            http: "0.0.0.0:80".into(),
            control: PathBuf::from(DEFAULT_CONTROL),
            state: PathBuf::from("/var/lib/rors-proxy/state.json"),
            connect_timeout: HumanDuration::from_secs(5),
            upstream_timeout: HumanDuration::from_secs(60),
            header_timeout: HumanDuration::from_secs(10),
            drain_timeout: HumanDuration::from_secs(30),
            max_connections: 10_000,
            max_connections_per_ip: 256,
            idle_timeout: HumanDuration::from_secs(60),
        }
    }
}

/// Um app atendido pelo proxy (`[[apps]]`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSection {
    /// Nome do app (`loja`), usado no `switch`.
    pub name: String,
    /// Hosts atendidos (`loja.exemplo.com`).
    pub hosts: Vec<String>,
    /// Upstream inicial (`127.0.0.1:3000`); o `switch` troca e o estado guarda a troca.
    pub upstream: String,
    /// Caminho do readiness do app.
    #[serde(default = "default_ready_path")]
    pub ready_path: String,
}

fn default_ready_path() -> String {
    "/ready".into()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    server: ServerSection,
    #[serde(default)]
    apps: Vec<AppSection>,
}

/// Configuração validada.
#[derive(Debug, Clone, PartialEq)]
pub struct ProxyConfig {
    pub server: ServerSection,
    pub http: SocketAddr,
    pub apps: Vec<App>,
}

/// Um app validado.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub hosts: Vec<String>,
    pub upstream: SocketAddr,
    pub ready_path: String,
}

impl ProxyConfig {
    /// Lê e valida `path`.
    ///
    /// # Errors
    ///
    /// `RORS-PROXY-001`: arquivo ilegível, TOML inválido, chave desconhecida ou valor fora das
    /// regras.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| invalid(format!("não foi possível ler {}: {e}", path.display())))?;
        Self::parse(&text)
    }

    /// Valida o texto de um `proxy.toml`.
    ///
    /// # Errors
    ///
    /// `RORS-PROXY-001`, como em [`ProxyConfig::load`].
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| invalid(format!("`proxy.toml` inválido: {e}")))?;
        let server = raw.server;
        let http: SocketAddr = server.http.parse().map_err(|_| {
            invalid(format!("`server.http = {:?}` precisa ser `IP:porta` (ex.: \"0.0.0.0:80\")", server.http))
        })?;
        check_range("server.connect_timeout", &server.connect_timeout, 1, 60)?;
        check_range("server.upstream_timeout", &server.upstream_timeout, 1, 3600)?;
        check_range("server.header_timeout", &server.header_timeout, 1, 300)?;
        check_range("server.drain_timeout", &server.drain_timeout, 1, 600)?;
        check_range("server.idle_timeout", &server.idle_timeout, 1, 3600)?;
        if !(1..=1_000_000).contains(&server.max_connections) {
            return Err(invalid("`server.max_connections` precisa ficar entre 1 e 1000000"));
        }
        if !(1..=server.max_connections).contains(&server.max_connections_per_ip) {
            return Err(invalid("`server.max_connections_per_ip` precisa ficar entre 1 e `server.max_connections`"));
        }
        if raw.apps.is_empty() {
            return Err(invalid("nenhum app: declare pelo menos um `[[apps]]` com `name`, `hosts` e `upstream`"));
        }
        let mut names = HashMap::new();
        let mut hosts: HashMap<String, String> = HashMap::new();
        let mut apps = Vec::with_capacity(raw.apps.len());
        for app in raw.apps {
            if !valid_name(&app.name) {
                return Err(invalid(format!(
                    "`apps.name = {:?}`: use letras minúsculas, dígitos, `-` e `_` (até 64)",
                    app.name
                )));
            }
            if names.insert(app.name.clone(), ()).is_some() {
                return Err(invalid(format!("app `{}` declarado duas vezes", app.name)));
            }
            let upstream: SocketAddr = app.upstream.parse().map_err(|_| {
                invalid(format!(
                    "app `{}`: `upstream = {:?}` precisa ser `IP:porta` (ex.: \"127.0.0.1:3000\"), sem nome de host",
                    app.name, app.upstream
                ))
            })?;
            let path = app.ready_path.as_str();
            if !path.starts_with('/') || path.contains(['?', '#', ' ', '{', '}']) || path.len() > 256 {
                return Err(invalid(format!(
                    "app `{}`: `ready_path = {path:?}` precisa ser um caminho fixo",
                    app.name
                )));
            }
            if app.hosts.is_empty() {
                return Err(invalid(format!("app `{}` sem `hosts`", app.name)));
            }
            let mut normalized = Vec::with_capacity(app.hosts.len());
            for host in &app.hosts {
                let h = normalize_host(host)
                    .filter(|h| valid_host(h))
                    .ok_or_else(|| invalid(format!("app `{}`: host {host:?} inválido", app.name)))?;
                if let Some(other) = hosts.insert(h.clone(), app.name.clone()) {
                    return Err(invalid(format!("host `{h}` está em dois apps (`{other}` e `{}`)", app.name)));
                }
                normalized.push(h);
            }
            apps.push(App { name: app.name, hosts: normalized, upstream, ready_path: app.ready_path });
        }
        Ok(Self { server, http, apps })
    }
}

fn check_range(key: &str, value: &HumanDuration, min_secs: u64, max_secs: u64) -> Result<(), ConfigError> {
    let d = value.as_duration();
    if d < Duration::from_secs(min_secs) || d > Duration::from_secs(max_secs) {
        return Err(invalid(format!("`{key}` precisa ficar entre {min_secs}s e {max_secs}s")));
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// O host sem a porta, em minúsculas e sem o ponto final (`Loja.Exemplo.com.:8080` →
/// `loja.exemplo.com`). IPv6 entre colchetes fica com os colchetes.
pub(crate) fn normalize_host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let host = if raw.starts_with('[') {
        let end = raw.find(']')?;
        raw.get(..=end)?
    } else {
        match raw.rsplit_once(':') {
            Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
            Some(_) => return None,
            None => raw,
        }
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "[[apps]]\nname = \"loja\"\nhosts = [\"Loja.Exemplo.com\"]\nupstream = \"127.0.0.1:3000\"\n";

    #[test]
    fn a_minimal_config_gets_safe_defaults() {
        let cfg = ProxyConfig::parse(MINIMAL).unwrap();
        assert_eq!(cfg.http, "0.0.0.0:80".parse().unwrap());
        assert_eq!(cfg.server.control, PathBuf::from(DEFAULT_CONTROL));
        assert_eq!(cfg.server.upstream_timeout, HumanDuration::from_secs(60));
        assert_eq!(cfg.server.header_timeout, HumanDuration::from_secs(10));
        assert_eq!(cfg.server.max_connections_per_ip, 256);
        assert_eq!(cfg.server.idle_timeout, HumanDuration::from_secs(60));
        let app = &cfg.apps[0];
        assert_eq!(app.hosts, ["loja.exemplo.com"]);
        assert_eq!(app.upstream, "127.0.0.1:3000".parse().unwrap());
        assert_eq!(app.ready_path, "/ready");
    }

    #[test]
    fn invalid_configs_are_refused_with_the_reason() {
        let cases = [
            ("", "nenhum app"),
            ("[server]\nhttp = \"80\"\n", "server.http"),
            ("[server]\nextra = 1\n", "extra"),
            (
                "[server]\nupstream_timeout = \"0s\"\n[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n",
                "upstream_timeout",
            ),
            (
                "[server]\nmax_connections = 0\n[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n",
                "max_connections",
            ),
            (
                "[server]\nmax_connections = 10\nmax_connections_per_ip = 11\n[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n",
                "max_connections_per_ip",
            ),
            (
                "[server]\nidle_timeout = \"0s\"\n[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n",
                "idle_timeout",
            ),
            ("[[apps]]\nname=\"Loja\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n", "apps.name"),
            ("[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"localhost:3000\"\n", "sem nome de host"),
            ("[[apps]]\nname=\"a\"\nhosts=[]\nupstream=\"127.0.0.1:1\"\n", "sem `hosts`"),
            ("[[apps]]\nname=\"a\"\nhosts=[\"a b\"]\nupstream=\"127.0.0.1:1\"\n", "inválido"),
            ("[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\nready_path=\"ready\"\n", "ready_path"),
            (
                "[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n[[apps]]\nname=\"b\"\nhosts=[\"A.b\"]\nupstream=\"127.0.0.1:2\"\n",
                "dois apps",
            ),
            (
                "[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n[[apps]]\nname=\"a\"\nhosts=[\"c.d\"]\nupstream=\"127.0.0.1:2\"\n",
                "duas vezes",
            ),
        ];
        for (text, needle) in cases {
            let err = ProxyConfig::parse(text).expect_err(text).to_string();
            assert!(err.starts_with("[RORS-PROXY-001]"), "{err}");
            assert!(err.contains(needle), "{text}: {err}");
        }
    }

    #[test]
    fn hosts_are_normalized_without_port_case_or_final_dot() {
        assert_eq!(normalize_host("Loja.Exemplo.com:8080").as_deref(), Some("loja.exemplo.com"));
        assert_eq!(normalize_host("loja.exemplo.com.").as_deref(), Some("loja.exemplo.com"));
        assert_eq!(normalize_host("[::1]:80").as_deref(), Some("[::1]"));
        assert_eq!(normalize_host("loja:abc"), None);
        assert_eq!(normalize_host("[::1"), None);
        assert_eq!(normalize_host(""), None);
    }
}
