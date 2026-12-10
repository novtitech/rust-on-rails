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
    /// Endereço HTTPS (`0.0.0.0:443`). Vazio: sem TLS. Com ele, todo app precisa de
    /// `tls_cert` e `tls_key` (ADR 0041).
    pub https: String,
    /// Com HTTPS, o HTTP responde `308` para o mesmo caminho em `https://`.
    pub redirect_http: bool,
    /// `hybrid` (X25519MLKEM768 primeiro, clássicos como alternativa) ou `hybrid_only`.
    pub key_exchange: String,
    /// Versão mínima do TLS: `1.2` ou `1.3`.
    pub min_tls: String,
    /// Prazo do handshake TLS.
    pub handshake_timeout: HumanDuration,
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
            https: String::new(),
            redirect_http: true,
            key_exchange: "hybrid".into(),
            min_tls: "1.2".into(),
            handshake_timeout: HumanDuration::from_secs(10),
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
    /// Cadeia de certificados PEM que cobre todos os `hosts` (caminho absoluto).
    #[serde(default)]
    pub tls_cert: Option<PathBuf>,
    /// Chave privada PEM do certificado (caminho absoluto).
    #[serde(default)]
    pub tls_key: Option<PathBuf>,
    /// Certificado emitido e renovado pelo proxy por ACME (`[acme]`), no lugar de `tls_cert` e
    /// `tls_key` (ADR 0064).
    #[serde(default)]
    pub acme: bool,
}

/// Diretório ACME padrão (Let's Encrypt, produção).
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// `[acme]` do `proxy.toml`: emissão e renovação dos certificados dos apps com `acme = true`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AcmeSection {
    /// URL HTTPS do diretório ACME da autoridade certificadora.
    pub directory: String,
    /// Contato da conta na autoridade (`mailto:ops@exemplo.com`).
    pub contact: String,
    /// Os termos de uso da autoridade foram lidos e aceitos. Obrigatório: `true`.
    pub terms_of_service_agreed: bool,
    /// Pasta da conta e dos certificados emitidos (absoluta, só do proxy).
    pub dir: PathBuf,
    /// Renova quando falta menos que isto para o certificado vencer.
    pub renew_before: HumanDuration,
    /// Intervalo entre as conferências de vencimento (e as novas tentativas depois de um erro).
    pub check_interval: HumanDuration,
    /// Raízes PEM de uma autoridade privada (step-ca, por exemplo). Sem elas, valem as raízes
    /// públicas embutidas (`webpki-roots`).
    pub ca_roots: Option<PathBuf>,
}

impl Default for AcmeSection {
    fn default() -> Self {
        Self {
            directory: LETS_ENCRYPT.into(),
            contact: String::new(),
            terms_of_service_agreed: false,
            dir: PathBuf::from("/var/lib/rors-proxy/acme"),
            renew_before: HumanDuration::from_secs(30 * 86_400),
            check_interval: HumanDuration::from_secs(12 * 3_600),
            ca_roots: None,
        }
    }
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
    #[serde(default)]
    acme: Option<AcmeSection>,
}

/// Configuração validada.
#[derive(Debug, Clone, PartialEq)]
pub struct ProxyConfig {
    pub server: ServerSection,
    pub http: SocketAddr,
    /// Endereço HTTPS, se `server.https` foi definido.
    pub https: Option<SocketAddr>,
    pub apps: Vec<App>,
    /// `[acme]` validado, se declarado.
    pub acme: Option<AcmeSection>,
}

/// Certificado e chave de um app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppTls {
    pub cert: PathBuf,
    pub key: PathBuf,
}

/// Um app validado.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub hosts: Vec<String>,
    pub upstream: SocketAddr,
    pub ready_path: String,
    /// Com `acme`, os arquivos ficam em `<acme.dir>/<app>/` e podem ainda não existir.
    pub tls: Option<AppTls>,
    /// Certificado emitido pelo proxy por ACME.
    pub acme: bool,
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
        let https = match server.https.trim() {
            "" => None,
            addr => Some(addr.parse::<SocketAddr>().map_err(|_| {
                invalid(format!("`server.https = {addr:?}` precisa ser `IP:porta` (ex.: \"0.0.0.0:443\")"))
            })?),
        };
        if !matches!(server.key_exchange.as_str(), "hybrid" | "hybrid_only") {
            return Err(invalid("`server.key_exchange` precisa ser \"hybrid\" ou \"hybrid_only\""));
        }
        if !matches!(server.min_tls.as_str(), "1.2" | "1.3") {
            return Err(invalid("`server.min_tls` precisa ser \"1.2\" ou \"1.3\""));
        }
        check_range("server.handshake_timeout", &server.handshake_timeout, 1, 60)?;
        if raw.apps.is_empty() {
            return Err(invalid("nenhum app: declare pelo menos um `[[apps]]` com `name`, `hosts` e `upstream`"));
        }
        let acme = raw.acme.map(|a| check_acme(a, https.is_some())).transpose()?;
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
            let tls = if app.acme {
                let dir = acme.as_ref().map(|a| a.dir.join(&app.name)).ok_or_else(|| {
                    invalid(format!("app `{}` com `acme = true`, mas sem a seção `[acme]`", app.name))
                })?;
                if app.tls_cert.is_some() || app.tls_key.is_some() {
                    return Err(invalid(format!(
                        "app `{}`: use `acme = true` ou `tls_cert` e `tls_key`, não os dois",
                        app.name
                    )));
                }
                // Uma autoridade ACME só emite para nomes de domínio: um rótulo só (`intranet`)
                // ou um IP escrito como nome falhariam em toda conferência.
                if let Some(h) = normalized.iter().find(|h| {
                    h.rsplit('.').next().is_none_or(|tld| tld.is_empty() || tld.bytes().all(|b| b.is_ascii_digit()))
                        || !h.contains('.')
                }) {
                    return Err(invalid(format!(
                        "app `{}`: com `acme = true`, o host `{h}` precisa ser um nome de domínio público (ex.: loja.exemplo.com)",
                        app.name
                    )));
                }
                Some(AppTls { cert: dir.join("cert.pem"), key: dir.join("key.pem") })
            } else {
                app_tls(&app.name, app.tls_cert, app.tls_key, https.is_some())?
            };
            apps.push(App {
                name: app.name,
                hosts: normalized,
                upstream,
                ready_path: app.ready_path,
                tls,
                acme: app.acme,
            });
        }
        Ok(Self { server, http, https, apps, acme })
    }
}

/// Certificado e chave de um app: os dois ou nenhum, absolutos, e obrigatórios com HTTPS.
fn app_tls(app: &str, cert: Option<PathBuf>, key: Option<PathBuf>, https: bool) -> Result<Option<AppTls>, ConfigError> {
    match (cert, key) {
        (None, None) if https => Err(invalid(format!(
            "app `{app}` sem `tls_cert` e `tls_key`: com `server.https`, todo app precisa de certificado"
        ))),
        (None, None) => Ok(None),
        (Some(_), Some(_)) if !https => Err(invalid(format!(
            "app `{app}` tem `tls_cert`, mas `server.https` não está definido: defina o endereço HTTPS"
        ))),
        (Some(cert), Some(key)) if cert.is_absolute() && key.is_absolute() => Ok(Some(AppTls { cert, key })),
        (Some(_), Some(_)) => {
            Err(invalid(format!("app `{app}`: `tls_cert` e `tls_key` precisam ser caminhos absolutos")))
        }
        _ => Err(invalid(format!("app `{app}`: `tls_cert` e `tls_key` vão juntos"))),
    }
}

/// `[acme]` só com HTTPS, com os termos aceitos, contato `mailto:` e diretório em HTTPS.
fn check_acme(acme: AcmeSection, https: bool) -> Result<AcmeSection, ConfigError> {
    if !https {
        return Err(invalid("`[acme]` exige `server.https`: o certificado emitido é servido no HTTPS"));
    }
    if !acme.terms_of_service_agreed {
        return Err(invalid(
            "`acme.terms_of_service_agreed` precisa ser `true`: leia os termos de uso da autoridade certificadora antes de pedir certificados",
        ));
    }
    let email = acme.contact.strip_prefix("mailto:").unwrap_or_default();
    let valid_email = email.len() <= 254
        && email.split_once('@').is_some_and(|(user, domain)| !user.is_empty() && valid_host(domain))
        && !email.chars().any(|c| c.is_control() || c.is_whitespace() || c == ',');
    if !valid_email {
        return Err(invalid(format!(
            "`acme.contact = {:?}` precisa ser `mailto:` e um e-mail (ex.: \"mailto:ops@exemplo.com\")",
            acme.contact
        )));
    }
    let directory: hyper::Uri = acme
        .directory
        .parse()
        .map_err(|_| invalid(format!("`acme.directory = {:?}` não é uma URL", acme.directory)))?;
    if directory.scheme_str() != Some("https") || directory.host().is_none() {
        return Err(invalid(format!("`acme.directory = {:?}` precisa ser uma URL `https://`", acme.directory)));
    }
    if !acme.dir.is_absolute() {
        return Err(invalid("`acme.dir` precisa ser um caminho absoluto"));
    }
    if acme.ca_roots.as_ref().is_some_and(|p| !p.is_absolute()) {
        return Err(invalid("`acme.ca_roots` precisa ser um caminho absoluto"));
    }
    check_range("acme.renew_before", &acme.renew_before, 86_400, 60 * 86_400)?;
    check_range("acme.check_interval", &acme.check_interval, 60, 86_400)?;
    Ok(acme)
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

// O proxy só roda em Linux (ADR 0038) e a configuração valida caminhos do Linux: no Windows,
// `/var/lib/...` não é absoluto (falta a unidade), nem o `acme.dir` padrão. Fora do Unix o
// binário só explica isso e sai, sem ler configuração.
#[cfg(all(test, unix))]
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

    const ACME_SERVER: &str = "[server]\nhttps = \"0.0.0.0:443\"\n";
    const ACME_SECTION: &str = "[acme]\ncontact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\n";
    const ACME_APP: &str =
        "[[apps]]\nname = \"loja\"\nhosts = [\"loja.exemplo.com\"]\nupstream = \"127.0.0.1:3000\"\nacme = true\n";

    #[test]
    fn an_acme_app_gets_its_files_under_the_acme_dir_and_safe_defaults() {
        let cfg = ProxyConfig::parse(&format!("{ACME_SERVER}{ACME_SECTION}{ACME_APP}")).unwrap();
        let acme = cfg.acme.as_ref().unwrap();
        assert_eq!(acme.directory, LETS_ENCRYPT);
        assert_eq!(acme.renew_before, HumanDuration::from_secs(30 * 86_400));
        assert_eq!(acme.check_interval, HumanDuration::from_secs(12 * 3_600));
        assert!(acme.ca_roots.is_none());
        let app = &cfg.apps[0];
        assert!(app.acme);
        assert_eq!(
            app.tls,
            Some(AppTls {
                cert: PathBuf::from("/var/lib/rors-proxy/acme/loja/cert.pem"),
                key: PathBuf::from("/var/lib/rors-proxy/acme/loja/key.pem"),
            })
        );
    }

    #[test]
    fn invalid_acme_configs_are_refused_with_the_reason() {
        let with = |section: &str| format!("{ACME_SERVER}[acme]\n{section}\n{ACME_APP}");
        let ok = "contact = \"mailto:ops@exemplo.com\"\nterms_of_service_agreed = true\n";
        let cases = [
            (format!("{ACME_SECTION}{ACME_APP}"), "exige `server.https`"),
            (with("contact = \"mailto:ops@exemplo.com\""), "terms_of_service_agreed"),
            (with("contact = \"ops@exemplo.com\"\nterms_of_service_agreed = true"), "mailto:"),
            (with("contact = \"mailto:ops@\"\nterms_of_service_agreed = true"), "mailto:"),
            (with(&format!("{ok}directory = \"http://ca.test/dir\"")), "https://"),
            (with(&format!("{ok}dir = \"acme\"")), "acme.dir"),
            (with(&format!("{ok}ca_roots = \"roots.pem\"")), "acme.ca_roots"),
            (with(&format!("{ok}renew_before = \"12h\"")), "acme.renew_before"),
            (with(&format!("{ok}check_interval = \"2d\"")), "acme.check_interval"),
            (with(&format!("{ok}extra = 1")), "extra"),
            (format!("{ACME_SERVER}{ACME_APP}"), "sem a seção `[acme]`"),
            (
                format!("{ACME_SERVER}{ACME_SECTION}{ACME_APP}tls_cert = \"/c.pem\"\ntls_key = \"/k.pem\"\n"),
                "não os dois",
            ),
            (format!("{ACME_SERVER}{ACME_SECTION}{}", ACME_APP.replace("loja.exemplo.com", "intranet")), "intranet"),
            (format!("{ACME_SERVER}{ACME_SECTION}{}", ACME_APP.replace("loja.exemplo.com", "10.0.0.1")), "10.0.0.1"),
        ];
        for (text, reason) in cases {
            let err = ProxyConfig::parse(&text).unwrap_err().to_string();
            assert!(err.contains("RORS-PROXY-001") && err.contains(reason), "{reason}: {err}");
        }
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

    const APP: &str = "[[apps]]\nname=\"a\"\nhosts=[\"a.b\"]\nupstream=\"127.0.0.1:1\"\n";

    #[test]
    fn https_needs_a_certificate_for_every_app() {
        let cfg = ProxyConfig::parse(MINIMAL).unwrap();
        assert_eq!(cfg.https, None, "sem TLS por padrão");
        assert!(cfg.server.redirect_http);
        assert_eq!((cfg.server.key_exchange.as_str(), cfg.server.min_tls.as_str()), ("hybrid", "1.2"));
        assert_eq!(cfg.server.handshake_timeout, HumanDuration::from_secs(10));

        let ok =
            format!("[server]\nhttps = \"0.0.0.0:443\"\n{APP}tls_cert = \"/etc/c.pem\"\ntls_key = \"/etc/k.pem\"\n");
        let cfg = ProxyConfig::parse(&ok).unwrap();
        assert_eq!(cfg.https, Some("0.0.0.0:443".parse().unwrap()));
        assert_eq!(
            cfg.apps[0].tls,
            Some(AppTls { cert: PathBuf::from("/etc/c.pem"), key: PathBuf::from("/etc/k.pem") })
        );

        for (text, needle) in [
            (format!("[server]\nhttps = \"0.0.0.0:443\"\n{APP}"), "sem `tls_cert`"),
            (format!("[server]\nhttps = \"443\"\n{APP}"), "server.https"),
            (format!("{APP}tls_cert = \"/c\"\ntls_key = \"/k\"\n"), "não está definido"),
            (format!("[server]\nhttps = \"0.0.0.0:443\"\n{APP}tls_cert = \"/c\"\n"), "vão juntos"),
            (format!("[server]\nhttps = \"0.0.0.0:443\"\n{APP}tls_cert = \"c.pem\"\ntls_key = \"/k\"\n"), "absolutos"),
            (format!("[server]\nkey_exchange = \"classic\"\n{APP}"), "key_exchange"),
            (format!("[server]\nmin_tls = \"1.1\"\n{APP}"), "min_tls"),
            (format!("[server]\nhandshake_timeout = \"5m\"\n{APP}"), "handshake_timeout"),
        ] {
            let err = ProxyConfig::parse(&text).expect_err(&text).to_string();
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
