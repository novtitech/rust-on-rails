//! `rors deploy onprem`: envia o pacote do `rors build` por SSH, migra, troca a release e
//! confere o `/ready`, com rollback (ADR 0033).
//!
//! Todo valor que entra num comando remoto (hosts, caminhos, nome do app, id da release) é
//! validado antes, e os scripts usam aspas simples. O host nunca começa com `-` e vem depois de
//! `--`, para não virar opção do `ssh`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rors_core::HumanDuration;
use serde::{Deserialize, Serialize};

use crate::release::{FileEntry, MANIFEST, Manifest};

/// Arquivo de configuração do deploy, relativo à raiz do projeto.
pub const CONFIG_FILE: &str = "config/deploy.toml";

/// Prazo de cada comando remoto (o envio do pacote pode ser lento).
const REMOTE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

const CONFIG_EXAMPLE: &str = "[onprem]\nhosts = [\"deploy@app1.exemplo.com\"]   # destinos do ssh\n# path = \"/srv/<app>\"                 # o mesmo do `rors generate systemd --path`";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeployFile {
    onprem: Option<OnpremConfig>,
}

/// Seção `[onprem]` de `config/deploy.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnpremConfig {
    /// Destinos do `ssh` (`usuario@host` ou um `Host` do `ssh_config`), em ordem.
    pub hosts: Vec<String>,
    /// Pasta de instalação no servidor (padrão `/srv/<app>`).
    #[serde(default)]
    pub path: Option<String>,
    /// Porta HTTP do app no servidor, para o `/ready` (padrão: `server.port` de produção).
    #[serde(default)]
    pub port: Option<u16>,
    /// Releases guardadas em cada host, contando a ativa.
    #[serde(default = "default_keep")]
    pub keep_releases: usize,
    /// Roda as migrations (`<app>-migrate.service`) no primeiro host.
    #[serde(default = "yes")]
    pub migrate: bool,
    /// Reinicia também `<app>-worker.service` ou, com grupos (ADR 0233), cada
    /// `<app>-worker-<nome>.service` de `deploy/systemd/`.
    #[serde(default)]
    pub worker: bool,
    /// Quanto esperar o `/ready` depois do reinício.
    #[serde(default = "default_ready_timeout")]
    pub ready_timeout: HumanDuration,
    /// `ssh_config` próprio (`ssh -F`), relativo à raiz do projeto.
    #[serde(default)]
    pub ssh_config: Option<String>,
    /// `/ready` por HTTPS (`curl -k`, só no loopback). Padrão: ligado quando `server.tls.cert`
    /// está em `config/production.toml` ou no `rors.toml`.
    #[serde(default)]
    pub https: Option<bool>,
    /// Troca sem janela de indisponibilidade pelo `rors-proxy` (ADR 0039).
    #[serde(default)]
    pub proxy: Option<OnpremProxy>,
    /// Firewall do host, configurado pelo `--bootstrap` (ADR 0065).
    #[serde(default)]
    pub firewall: Option<crate::firewall::FirewallConfig>,
    /// Node exporter da distribuição, instalado pelo `--bootstrap` (ADR 0065).
    #[serde(default)]
    pub node_exporter: Option<crate::firewall::NodeExporterConfig>,
    /// Testes de fumaça depois do `/ready` da release nova, como `"GET /products"` (ADR 0230).
    #[serde(default)]
    pub smoke: Vec<String>,
    /// Plataforma do binário, como `aarch64-unknown-linux-gnu` (ADR 0239): o build do deploy usa
    /// `rors build --target`. Sem ela, a da máquina que faz o deploy.
    #[serde(default)]
    pub target: Option<String>,
}

/// Seção `[onprem.proxy]`: duas portas no loopback e o `rors-proxy` escolhendo a ativa.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnpremProxy {
    /// As duas portas do blue/green (`<app>@<porta>.service`).
    pub ports: Vec<u16>,
    /// O nome do app no `proxy.toml` (padrão: o nome do pacote).
    #[serde(default)]
    pub app: Option<String>,
    /// O socket de controle do proxy (padrão `/run/rors-proxy/control.sock`).
    #[serde(default)]
    pub socket: Option<String>,
}

/// O `rors-proxy` de um [`Target`], já validado.
#[derive(Debug, Clone)]
pub struct ProxyTarget {
    pub app: String,
    pub ports: [u16; 2],
    pub socket: String,
}

/// Socket de controle padrão do `rors-proxy` (ADR 0038).
const DEFAULT_PROXY_SOCKET: &str = "/run/rors-proxy/control.sock";

fn default_keep() -> usize {
    5
}

fn yes() -> bool {
    true
}

fn default_ready_timeout() -> HumanDuration {
    HumanDuration::from_secs(60)
}

/// Configuração validada, pronta para virar comandos.
#[derive(Debug, Clone)]
pub struct Target {
    pub app: String,
    pub path: String,
    pub port: u16,
    pub hosts: Vec<String>,
    pub keep: usize,
    pub migrate: bool,
    pub worker: bool,
    /// Os workers das unidades de `deploy/systemd/`: o padrão ou os grupos (ADR 0233).
    pub workers: Vec<crate::workers::Worker>,
    pub ready_secs: u64,
    pub ssh_config: Option<PathBuf>,
    pub https: bool,
    pub proxy: Option<ProxyTarget>,
    pub firewall: Option<crate::firewall::FirewallTarget>,
    pub node_exporter: Option<crate::firewall::NodeExporterTarget>,
    /// Os testes de fumaça (`GET`), já conferidos.
    pub smoke: Vec<Smoke>,
    /// A plataforma do build (`[onprem] target`, ADR 0239), já conferida.
    pub build_target: Option<String>,
    /// Os `uname -m` aceitos para o pacote que vai ser enviado (ADR 0239); vazio, sem conferência
    /// (no `--rollback`, ou numa arquitetura que o deploy não conhece).
    pub machines: Vec<&'static str>,
    /// A plataforma musl a sugerir quando o pacote precisa da glibc e o servidor não a tem
    /// (ADR 0324); `None`, sem conferência (pacote musl, outra plataforma ou `--rollback`).
    pub musl_alternative: Option<String>,
}

/// Os `uname -m` que rodam um binário da arquitetura da plataforma `target` (a primeira parte,
/// como `aarch64`) ou, sem ela, da máquina que fez o build. Vazio para uma arquitetura que o
/// deploy não conhece.
pub(crate) fn machines_for(target: Option<&str>) -> Vec<&'static str> {
    let arch = target.and_then(|t| t.split('-').next()).unwrap_or(std::env::consts::ARCH);
    match arch {
        "x86_64" => vec!["x86_64", "amd64"],
        "aarch64" => vec!["aarch64", "arm64"],
        "riscv64" | "riscv64gc" => vec!["riscv64"],
        "x86" | "i586" | "i686" => vec!["i386", "i486", "i586", "i686"],
        "arm" | "armv7" => vec!["armv7l", "armv8l"],
        _ => Vec::new(),
    }
}

/// A plataforma musl equivalente de um pacote ligado à glibc (ADR 0324): a `target` com `-linux-gnu`
/// trocado por `-linux-musl` ou, sem ela, a da máquina do build quando ela é Linux com glibc. `None`
/// para um pacote musl ou de outro sistema, que não precisa da glibc do servidor.
pub(crate) fn musl_alternative(target: Option<&str>) -> Option<String> {
    match target {
        Some(target) => target.contains("-linux-gnu").then(|| target.replacen("-linux-gnu", "-linux-musl", 1)),
        None => cfg!(all(target_os = "linux", target_env = "gnu"))
            .then(|| format!("{}-unknown-linux-musl", std::env::consts::ARCH)),
    }
}

/// Limite de testes de fumaça: cada um é uma requisição a mais por host no deploy.
const MAX_SMOKE: usize = 20;

/// Maior texto esperado no corpo de um teste de fumaça.
const MAX_SMOKE_TEXT: usize = 200;

/// Um teste de fumaça: `GET <caminho> [<status>] [<texto>]` (ADRs 0230 e 0298).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Smoke {
    pub path: String,
    /// O status exato; sem ele, qualquer 2xx ou 3xx passa.
    pub status: Option<u16>,
    /// Um texto que o corpo precisa conter (comparação literal).
    pub text: Option<String>,
}

impl Smoke {
    /// Como aparece no aviso de falha: a entrada da configuração.
    fn label(&self) -> String {
        let mut label = format!("GET {}", self.path);
        if let Some(status) = self.status {
            label.push_str(&format!(" {status}"));
        }
        if let Some(text) = &self.text {
            label.push(' ');
            label.push_str(text);
        }
        label
    }
}

/// Lê `"GET /caminho [status] [texto]"`: só `GET` (o teste não pode mudar dados), caminho
/// absoluto com caracteres de URL comuns, sem espaço, `#` nem nada que o shell ou o `curl` leiam
/// diferente. Depois do caminho, um número de três dígitos é o status exato (100 a 599), e o
/// resto é o texto esperado no corpo, sem caracteres de controle.
fn smoke_entry(entry: &str) -> Result<Smoke> {
    let invalid = || {
        anyhow::anyhow!(
            "[onprem] smoke: `{entry}` inválido; use `GET /caminho [status] [texto]`, como \"GET /products\" ou \"GET /products 200 Produtos\" (só GET: o teste não muda dados)"
        )
    };
    let rest = entry.strip_prefix("GET ").ok_or_else(invalid)?;
    let (path, tail) = match rest.split_once(' ') {
        Some((path, tail)) => (path, Some(tail)),
        None => (rest, None),
    };
    let path_ok = path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 512
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.~?=&%+,:@".contains(&b));
    if !path_ok {
        return Err(invalid());
    }
    let (status, text) = match tail {
        None => (None, None),
        Some(tail) => {
            let (head, after) = match tail.split_once(' ') {
                Some((head, after)) => (head, Some(after)),
                None => (tail, None),
            };
            if head.len() == 3 && head.bytes().all(|b| b.is_ascii_digit()) {
                let status: u16 = head.parse().map_err(|_| invalid())?;
                if !(100..=599).contains(&status) {
                    return Err(invalid());
                }
                (Some(status), after)
            } else {
                (None, Some(tail))
            }
        }
    };
    if let Some(text) = text {
        let text_ok = !text.trim().is_empty()
            && text.trim() == text
            && text.len() <= MAX_SMOKE_TEXT
            && !text.chars().any(char::is_control);
        if !text_ok {
            return Err(invalid());
        }
    }
    Ok(Smoke { path: path.to_owned(), status, text: text.map(str::to_owned) })
}

/// Lê e valida `config/deploy.toml`.
pub fn load(root: &Path, app: &str) -> Result<Target> {
    let file = root.join(CONFIG_FILE);
    let text = fs::read_to_string(&file)
        .with_context(|| format!("{CONFIG_FILE} não encontrado. Crie com, por exemplo:\n\n{CONFIG_EXAMPLE}\n"))?;
    let parsed: DeployFile = toml::from_str(&text).with_context(|| format!("{CONFIG_FILE} inválido"))?;
    let cfg =
        parsed.onprem.with_context(|| format!("{CONFIG_FILE} sem a seção [onprem]. Exemplo:\n\n{CONFIG_EXAMPLE}\n"))?;
    resolve(root, app, cfg)
}

fn resolve(root: &Path, app: &str, cfg: OnpremConfig) -> Result<Target> {
    crate::deploy::validate_package_name(app)?;
    if cfg.hosts.is_empty() {
        bail!("[onprem] hosts está vazio: liste ao menos um destino, como \"deploy@app1.exemplo.com\"");
    }
    for host in &cfg.hosts {
        validate_host(host)?;
    }
    let path = match &cfg.path {
        Some(p) => crate::deploy::validate_install_path(p)?,
        None => format!("{}/{app}", crate::deploy::DEFAULT_INSTALL_PATH),
    };
    if !(1..=50).contains(&cfg.keep_releases) {
        bail!("[onprem] keep_releases precisa estar entre 1 e 50 (veio {})", cfg.keep_releases);
    }
    let ready_secs = cfg.ready_timeout.0.as_secs();
    if !(1..=600).contains(&ready_secs) {
        bail!("[onprem] ready_timeout precisa estar entre 1s e 10min");
    }
    let proxy = match &cfg.proxy {
        None => None,
        Some(px) => {
            if cfg.port.is_some() {
                bail!("[onprem] port e [onprem.proxy] não combinam: com o proxy, o app atende nas portas de `ports`");
            }
            let ports = crate::deploy::validate_proxy_ports(&px.ports).context("[onprem.proxy] ports")?;
            let name = px.app.clone().unwrap_or_else(|| app.to_owned());
            crate::deploy::validate_package_name(&name).context("[onprem.proxy] app")?;
            let socket = match &px.socket {
                Some(s) => crate::deploy::validate_install_path(s).context("[onprem.proxy] socket")?,
                None => DEFAULT_PROXY_SOCKET.to_owned(),
            };
            Some(ProxyTarget { app: name, ports, socket })
        }
    };
    let port = match cfg.port {
        Some(0) => bail!("[onprem] port não pode ser 0"),
        Some(p) => p,
        None => crate::deploy::server_port(root),
    };
    let (firewall, node_exporter) =
        crate::firewall::resolve(cfg.firewall, cfg.node_exporter, port, proxy.as_ref().map(|px| px.ports))?;
    if cfg.smoke.len() > MAX_SMOKE {
        bail!("[onprem] smoke tem {} testes; o limite é {MAX_SMOKE}", cfg.smoke.len());
    }
    let smoke = cfg.smoke.iter().map(|entry| smoke_entry(entry)).collect::<Result<Vec<_>>>()?;
    let build_target = cfg.target;
    if let Some(target) = &build_target {
        crate::release::validate_target(target).context("[onprem] target")?;
    }
    let ssh_config = match &cfg.ssh_config {
        None => None,
        Some(rel) => {
            let p = root.join(rel);
            if !p.is_file() {
                bail!("[onprem] ssh_config `{rel}` não existe");
            }
            Some(p)
        }
    };
    Ok(Target {
        app: app.to_owned(),
        path,
        port,
        hosts: cfg.hosts,
        keep: cfg.keep_releases,
        migrate: cfg.migrate,
        worker: cfg.worker,
        workers: crate::workers::systemd_workers(root, app)?,
        ready_secs,
        ssh_config,
        https: cfg.https.unwrap_or_else(|| tls_configured(root)),
        proxy,
        firewall,
        node_exporter,
        smoke,
        build_target,
        machines: Vec::new(),
        musl_alternative: None,
    })
}

/// `server.tls.cert` definido em `config/production.toml` ou no `rors.toml`.
fn tls_configured(root: &Path) -> bool {
    ["config/production.toml", "rors.toml"].iter().any(|rel| {
        fs::read_to_string(root.join(rel))
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
            .and_then(|doc| {
                let cert = doc.get("server")?.get("tls")?.get("cert")?.as_str()?.trim().to_owned();
                Some(!cert.is_empty())
            })
            .unwrap_or(false)
    })
}

/// `usuario@host` ou um nome do `ssh_config`: sem espaços, aspas nem `-` no começo (seria uma
/// opção do `ssh`).
pub(crate) fn validate_host(host: &str) -> Result<()> {
    let (user, name) = match host.split_once('@') {
        Some((u, n)) => (Some(u), n),
        None => (None, host),
    };
    let user_ok = user.is_none_or(|u| {
        u.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    });
    let name_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    if !user_ok || !name_ok || host.len() > 255 {
        bail!(
            "host `{host}` inválido em [onprem] hosts: use `usuario@host` ou um nome do ssh_config (letras, dígitos, `.`, `-`, `_`, `:`). A porta vai no ssh_config"
        );
    }
    Ok(())
}

/// Aspas simples para o shell remoto. Os valores já foram validados; as aspas são defesa extra.
pub(crate) fn q(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Id da release: data UTC seguida da versão, para que a ordem alfabética seja a cronológica.
pub fn release_id(now: time::OffsetDateTime, version: &str) -> Result<String> {
    let valid = !version.is_empty()
        && version.len() <= 64
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'));
    if !valid {
        bail!("versão `{version}` inválida para o id da release");
    }
    let now = now.to_offset(time::UtcOffset::UTC);
    Ok(format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z-{version}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    ))
}

/// Um id de release gerado pelo `rors deploy` (o prefixo de data permite ordenar).
fn is_release_id(name: &str) -> bool {
    let Some((stamp, version)) = name.split_once("Z-") else { return false };
    stamp.len() == 15
        && stamp.get(8..9) == Some("T")
        && stamp.chars().enumerate().all(|(i, c)| if i == 8 { c == 'T' } else { c.is_ascii_digit() })
        && !version.is_empty()
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
}

/// Nome de pasta de release que pode entrar num comando: o id do `rors deploy` ou uma release
/// instalada à mão (`releases/v1`), sem `/`, espaço nem `.` no começo.
fn is_safe_release_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
}

/// A release para a qual `current` aponta (`releases/<nome>`, relativo ou absoluto).
fn current_release(target: &Target, link: &str) -> Option<String> {
    let link = link.trim();
    let rest = link.strip_prefix(&format!("{}/", target.path)).unwrap_or(link);
    let name = rest.strip_prefix("releases/")?;
    is_safe_release_name(name).then(|| name.to_owned())
}

/// Marca, dentro da release, de que ela passou no `/ready` ao menos uma vez.
const OK_MARKER: &str = ".rors-ok";

/// O que o `preflight` encontrou no host.
#[derive(Debug, Clone, Default)]
struct Listing {
    current: Option<String>,
    /// Releases do `rors deploy` que já ficaram prontas (com a marca).
    ok: Vec<String>,
    /// As demais (falharam ou ficaram pela metade).
    other: Vec<String>,
    /// A porta ativa no `rors-proxy`, quando é uma das duas do blue/green.
    active_port: Option<u16>,
}

/// Releases a apagar: as do `rors deploy` que nunca ficaram prontas e as prontas além de
/// `keep`. Nunca as de `protect` (a ativa, a anterior e a recém-instalada).
fn prune_list(listing: &Listing, keep: usize, protect: &[&str]) -> Vec<String> {
    let mut ok: Vec<&String> = listing.ok.iter().filter(|n| is_release_id(n)).collect();
    ok.sort();
    ok.reverse();
    let failed = listing.other.iter().filter(|n| is_release_id(n));
    let mut out: Vec<String> =
        ok.into_iter().skip(keep).chain(failed).filter(|n| !protect.contains(&n.as_str())).cloned().collect();
    out.sort();
    out.dedup();
    out
}

/// A release pronta mais nova anterior a `current`; releases que falharam nunca são escolhidas.
fn previous_release(ok: &[String], current: &str) -> Option<String> {
    let mut ids: Vec<&String> = ok.iter().filter(|n| is_release_id(n) && n.as_str() < current).collect();
    ids.sort();
    ids.pop().cloned()
}

/// Tira caracteres de controle (menos quebra de linha e tab) da saída remota antes de mostrá-la:
/// um servidor comprometido não pode mandar sequências ANSI/OSC para o terminal.
pub(crate) fn printable(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '?' } else { c }).collect()
}

/// Resultado de um comando remoto.
#[derive(Debug, Clone)]
pub struct Exec {
    pub ok: bool,
    pub output: String,
}

/// Como os comandos chegam aos hosts: `ssh` de verdade ou um falso nos testes.
pub trait Remote {
    /// Roda `script` no shell do host.
    fn exec(&mut self, host: &str, script: &str) -> Result<Exec>;
    /// Envia o conteúdo de `dir` (por `tar`) e roda `script` com ele na entrada padrão.
    fn upload(&mut self, host: &str, dir: &Path, script: &str) -> Result<Exec>;
}

/// `ssh` do sistema, sem senha interativa (`BatchMode`), com prazo de conexão.
pub struct Ssh {
    config: Option<PathBuf>,
}

impl Ssh {
    pub(crate) fn new(config: Option<PathBuf>) -> Self {
        Self { config }
    }

    fn command(&self, host: &str, script: &str) -> Command {
        let mut cmd = Command::new("ssh");
        if let Some(config) = &self.config {
            cmd.arg("-F").arg(config);
        }
        cmd.args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "--",
            host,
            script,
        ]);
        cmd
    }

    fn finish(out: Option<std::process::Output>) -> Result<Exec> {
        let out = out.context("o comando remoto passou do prazo de 30 min")?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        Ok(Exec { ok: out.status.success(), output: text })
    }
}

impl Remote for Ssh {
    fn exec(&mut self, host: &str, script: &str) -> Result<Exec> {
        let out = crate::process::output_with_timeout(self.command(host, script), REMOTE_TIMEOUT)
            .context("não foi possível executar `ssh` (está no PATH?)")?;
        Self::finish(out)
    }

    fn upload(&mut self, host: &str, dir: &Path, script: &str) -> Result<Exec> {
        let mut tar = Command::new("tar")
            .arg("-C")
            .arg(dir)
            .args(["-cf", "-", "."])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Erros do tar vão direto para o terminal: um pipe sem leitor poderia travá-lo.
            .stderr(Stdio::inherit())
            .spawn()
            .context("não foi possível executar `tar` (está no PATH?)")?;
        let pipe = tar.stdout.take().context("saída do tar indisponível")?;
        let out = crate::process::output_with_stdin(self.command(host, script), Stdio::from(pipe), REMOTE_TIMEOUT)
            .context("não foi possível executar `ssh` (está no PATH?)");
        let tar_status = tar.wait().context("esperando o tar")?;
        let exec = Self::finish(out?)?;
        if !tar_status.success() {
            return Ok(Exec {
                ok: false,
                output: format!("o tar local falhou (veja a mensagem acima)\n{}", exec.output),
            });
        }
        Ok(exec)
    }
}

/// Uma etapa num host.
#[derive(Debug, Serialize)]
pub struct StepReport {
    pub name: &'static str,
    pub status: &'static str,
    pub seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// O que aconteceu num host.
#[derive(Debug, Serialize)]
pub struct HostReport {
    pub host: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Com o `rors-proxy`: a porta que ficou com o tráfego.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub steps: Vec<StepReport>,
    pub removed: Vec<String>,
    /// `--bootstrap`: o que foi criado, ajustado ou mantido no host (ADR 0058).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
}

/// Saída do `rors deploy onprem`.
#[derive(Debug, Serialize)]
pub struct DeployReport {
    pub tool: &'static str,
    pub target: &'static str,
    pub action: &'static str,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    pub hosts: Vec<HostReport>,
}

/// Executa as etapas de um host, registrando cada uma; para na primeira falha.
struct HostRun<'a, R: Remote> {
    remote: &'a mut R,
    host: String,
    report: HostReport,
    progress: bool,
}

impl<'a, R: Remote> HostRun<'a, R> {
    fn new(remote: &'a mut R, host: &str, progress: bool) -> Self {
        let report = HostReport {
            host: host.to_owned(),
            status: "failed",
            previous: None,
            release: None,
            error: None,
            port: None,
            steps: Vec::new(),
            removed: Vec::new(),
            changes: Vec::new(),
        };
        Self { remote, host: host.to_owned(), report, progress }
    }

    fn record(&mut self, name: &'static str, start: Instant, exec: &Exec) {
        let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let status = if exec.ok { "passed" } else { "failed" };
        if self.progress {
            let mark = if exec.ok { "✔" } else { "✗" };
            println!("    {name:<10}{mark} {seconds}s");
            if !exec.ok {
                println!("{}", printable(&tail(&exec.output, 30)));
            }
        }
        let output = (!exec.ok).then(|| tail(&exec.output, 60));
        self.report.steps.push(StepReport { name, status, seconds, output });
    }

    fn run(&mut self, name: &'static str, script: &str) -> Result<Exec> {
        let start = Instant::now();
        let exec = self.remote.exec(&self.host, script)?;
        self.record(name, start, &exec);
        Ok(exec)
    }

    fn step(&mut self, name: &'static str, script: &str, failure: &str) -> Result<Exec> {
        let exec = self.run(name, script)?;
        if !exec.ok {
            bail!("{failure}");
        }
        Ok(exec)
    }
}

pub(crate) fn tail(text: &str, lines: usize) -> String {
    let total = text.lines().count();
    text.lines().skip(total.saturating_sub(lines)).collect::<Vec<_>>().join("\n")
}

/// Confere que o host tem as ferramentas e a pasta de releases gravável; devolve o `current`
/// e as releases, separadas pela marca de pronta.
fn preflight<R: Remote>(run: &mut HostRun<'_, R>, t: &Target) -> Result<Listing> {
    let p = q(&t.path);
    let proxy_status = t.proxy.as_ref().map_or_else(String::new, |px| {
        format!(
            "; command -v rors-proxy >/dev/null 2>&1 || {{ echo \"falta o comando rors-proxy no servidor\"; exit 3; }}; \
             st=$(rors-proxy status --json --socket {s}) || {{ echo \"o rors-proxy não respondeu em {socket} (ele está rodando? o usuário do ssh está no grupo do socket?)\"; exit 3; }}; \
             echo \"proxy=$(printf %s \"$st\" | tr -d '\\n')\"",
            s = q(&px.socket),
            socket = px.socket,
        )
    });
    // A arquitetura do servidor precisa rodar o binário do pacote (ADR 0239).
    let machine = if t.machines.is_empty() {
        String::new()
    } else {
        format!(
            "m=$(uname -m); case \"$m\" in {accepted}) ;; *) echo \"o servidor é $m, e o pacote é para {first}: \
             ajuste [onprem] target em config/deploy.toml\"; exit 3;; esac; ",
            accepted = t.machines.join("|"),
            first = t.machines.first().copied().unwrap_or_default(),
        )
    };
    // Um binário ligado à glibc não sobe num servidor musl (Alpine): `getconf GNU_LIBC_VERSION`
    // só responde com a glibc (ADR 0324).
    let libc = t.musl_alternative.as_deref().map_or_else(String::new, |musl| {
        format!(
            "getconf GNU_LIBC_VERSION >/dev/null 2>&1 || {{ echo \"o servidor não tem a glibc (Alpine e outras \
             distribuições com musl), e o pacote precisa dela: use [onprem] target = \\\"{musl}\\\" em \
             config/deploy.toml\"; exit 3; }}; "
        )
    });
    let script = format!(
        "set -u; {machine}{libc}for c in tar sha256sum curl sudo systemctl; do command -v \"$c\" >/dev/null 2>&1 || {{ echo \"falta o comando $c no servidor\"; exit 3; }}; done; \
         test -d {p}/releases -a -w {p}/releases || {{ echo \"{path}/releases não existe ou não é gravável pelo usuário do ssh (veja o topo de deploy/systemd/{app}.service)\"; exit 3; }}; \
         echo \"current=$(readlink {p}/current 2>/dev/null)\"; \
         for d in {p}/releases/*; do [ -d \"$d\" ] || continue; n=${{d##*/}}; \
         if [ -e \"$d/{OK_MARKER}\" ]; then echo \"ok:$n\"; else echo \"new:$n\"; fi; done{proxy_status}",
        path = t.path,
        app = t.app,
    );
    let exec = run.step("preflight", &script, "o servidor não está pronto para o deploy")?;
    let mut listing = Listing::default();
    for line in exec.output.lines() {
        let line = line.trim();
        if let Some(link) = line.strip_prefix("current=") {
            listing.current = current_release(t, link);
        } else if let Some(name) = line.strip_prefix("ok:") {
            listing.ok.push(name.to_owned());
        } else if let Some(name) = line.strip_prefix("new:") {
            listing.other.push(name.to_owned());
        } else if let (Some(json), Some(px)) = (line.strip_prefix("proxy="), &t.proxy) {
            listing.active_port = active_port(px, json)?;
        }
    }
    // A release ativa está no ar: conta como pronta, mesmo sem a marca (instalada à mão).
    if let Some(current) = &listing.current
        && let Some(i) = listing.other.iter().position(|n| n == current)
    {
        let name = listing.other.remove(i);
        listing.ok.push(name);
    }
    Ok(listing)
}

/// Apaga uma release que não chegou a ficar pronta, nunca a ativa nem uma já marcada.
fn discard_script(t: &Target, id: &str) -> String {
    let d = q(&format!("{}/releases/{id}", t.path));
    let link = q(&format!("releases/{id}"));
    format!(
        "d={d}; [ -e \"$d/{OK_MARKER}\" ] || [ \"$(readlink {p}/current 2>/dev/null)\" = {link} ] || rm -rf -- \"$d\"",
        p = q(&t.path)
    )
}

/// Confere o SHA-256 de cada arquivo enviado contra o manifest.
fn verify_hashes(files: &[FileEntry], remote_output: &str) -> std::result::Result<(), String> {
    let mut remote: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for line in remote_output.lines() {
        let Some((hash, path)) = line.split_once("  ") else { continue };
        let path = path.strip_prefix("./").unwrap_or(path);
        if path != MANIFEST {
            remote.insert(path.to_owned(), hash.to_owned());
        }
    }
    for f in files {
        match remote.remove(&f.path) {
            Some(hash) if hash == f.sha256 => {}
            Some(_) => return Err(format!("{} chegou diferente do build (SHA-256)", f.path)),
            None => return Err(format!("{} não chegou ao servidor", f.path)),
        }
    }
    if let Some(extra) = remote.keys().next() {
        return Err(format!("{extra} está na release mas não no manifest"));
    }
    Ok(())
}

fn switch_script(t: &Target, link: &str, id: &str) -> String {
    let p = q(&t.path);
    let target = q(&format!("releases/{id}"));
    format!("set -eu; ln -sfn {target} {p}/{link}.tmp && mv -Tf {p}/{link}.tmp {p}/{link}")
}

fn restart_script(t: &Target) -> String {
    let mut script = format!("set -eu; sudo -n systemctl restart {}", q(&format!("{}.service", t.app)));
    if t.worker {
        script.push_str(&format!(" && {}", worker_restart(t)));
    }
    script
}

/// `sudo -n systemctl restart` de cada unidade de worker, uma por grupo (ADR 0233): os nomes
/// exatos que o sudoers do `--bootstrap` libera.
fn worker_restart(t: &Target) -> String {
    t.workers
        .iter()
        .map(|w| format!("sudo -n systemctl restart {}", q(&format!("{}-{}.service", t.app, w.component()))))
        .collect::<Vec<_>>()
        .join(" && ")
}

fn ready_script(t: &Target, port: u16) -> String {
    // Com TLS, o certificado é do nome público, não de 127.0.0.1: o `-k` só vale para esta
    // checagem local de prontidão.
    let (scheme, insecure) = if t.https { ("https", "-k ") } else { ("http", "") };
    let url = q(&format!("{scheme}://127.0.0.1:{port}/ready"));
    let unit = if t.proxy.is_some() { format!("{}@{port}.service", t.app) } else { format!("{}.service", t.app) };
    format!(
        "i=0; while [ \"$i\" -lt {n} ]; do curl -fsS {insecure}-o /dev/null --max-time 2 {url} && exit 0; i=$((i+1)); sleep 1; done; \
         echo \"o /ready não respondeu 200 em {n}s; veja: journalctl -u {unit}\"; exit 1",
        n = t.ready_secs,
    )
}

/// Os testes de fumaça na porta da release nova, um `curl` por teste; para no primeiro que
/// falha. Sem status nem texto, passa um 2xx ou 3xx; com status, só ele (um `302` para o login
/// não passa por um `200`); com texto, o corpo precisa contê-lo (ADR 0298).
fn smoke_script(t: &Target, port: u16) -> String {
    let (scheme, insecure) = if t.https { ("https", "-k ") } else { ("http", "") };
    let checks: Vec<String> = t
        .smoke
        .iter()
        .map(|smoke| {
            let url = q(&format!("{scheme}://127.0.0.1:{port}{}", smoke.path));
            let label = q(&smoke.label());
            if smoke.status.is_none() && smoke.text.is_none() {
                return format!(
                    "curl -fsS {insecure}-o /dev/null --max-time 10 {url} || {{ echo \"teste de fumaça falhou: \"{label}; exit 1; }}"
                );
            }
            let fail = |why: &str| format!("{{ rm -f \"$f\"; echo \"teste de fumaça falhou: \"{label}\"{why}\"; exit 1; }}");
            // O corpo vai para um arquivo temporário, com tamanho limitado, só para o `grep`.
            let mut check = format!(
                "f=$(mktemp) && code=$(curl -sS {insecure}-o \"$f\" -w '%{{http_code}}' --max-time 10 --max-filesize 1048576 {url}) || {}",
                fail("")
            );
            match smoke.status {
                Some(status) => {
                    check.push_str(&format!("; [ \"$code\" = {status} ] || {}", fail(" (status $code)")))
                }
                None => check.push_str(&format!("; case \"$code\" in 2??|3??) ;; *) {};; esac", fail(" (status $code)"))),
            }
            if let Some(text) = &smoke.text {
                check.push_str(&format!("; grep -qF -e {} \"$f\" || {}", q(text), fail(" (sem o texto esperado)")));
            }
            check.push_str("; rm -f \"$f\"");
            check
        })
        .collect();
    format!("set -u; {}", checks.join("; "))
}

/// Quais testes rodar: os de fumaça só na release nova do deploy. A volta automática e o
/// `--rollback` levam a uma release que já passou neles.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Checks {
    ReadyAndSmoke,
    ReadyOnly,
}

/// O `/ready` e, se pedido e configurado, os testes de fumaça na `port`.
fn check_release<R: Remote>(run: &mut HostRun<'_, R>, t: &Target, port: u16, checks: Checks) -> Result<()> {
    run.step("ready", &ready_script(t, port), "a release não ficou pronta (/ready)")?;
    if checks == Checks::ReadyAndSmoke && !t.smoke.is_empty() {
        run.step("smoke", &smoke_script(t, port), "a release não passou nos testes de fumaça ([onprem] smoke)")?;
    }
    Ok(())
}

/// Troca para `id`, reinicia e espera o `/ready` (e os testes de fumaça).
fn activate<R: Remote>(run: &mut HostRun<'_, R>, t: &Target, id: &str, checks: Checks) -> Result<()> {
    run.step("switch", &switch_script(t, "current", id), "não foi possível trocar o link current")?;
    run.step("restart", &restart_script(t), "o systemctl restart falhou (confira o sudo do usuário do ssh)")?;
    check_release(run, t, t.port, checks)
}

/// A porta ativa no `rors-proxy`, lida do `status --json` (saída do servidor, não confiável):
/// só vale se for uma das duas do blue/green, no loopback.
fn active_port(px: &ProxyTarget, json: &str) -> Result<Option<u16>> {
    #[derive(Deserialize)]
    struct Status {
        apps: Vec<AppStatus>,
    }
    #[derive(Deserialize)]
    struct AppStatus {
        name: String,
        upstream: String,
    }
    let status: Status =
        serde_json::from_str(json).context("o `rors-proxy status --json` do servidor veio num formato inesperado")?;
    let app = status.apps.iter().find(|a| a.name == px.app).with_context(|| {
        format!("o app `{}` não está no proxy.toml do servidor; confira [onprem.proxy] app", px.app)
    })?;
    let upstream: std::net::SocketAddr = app.upstream.parse().context("upstream inválido no rors-proxy")?;
    Ok((upstream.ip().is_loopback() && px.ports.contains(&upstream.port())).then_some(upstream.port()))
}

/// Pelo `rors-proxy`: sobe `id` na porta livre, espera o `/ready`, troca o upstream e só então
/// desliga a porta antiga. Se algo falha antes da troca, o tráfego nunca saiu da release ativa.
fn activate_slot<R: Remote>(
    run: &mut HostRun<'_, R>,
    t: &Target,
    px: &ProxyTarget,
    id: &str,
    active: Option<u16>,
    checks: Checks,
) -> Result<()> {
    let [a, b] = px.ports;
    let port = if active == Some(a) { b } else { a };
    let p = q(&t.path);
    let unit = q(&format!("{}@{port}.service", t.app));
    let slot = format!(
        "set -eu; mkdir -p {p}/slots && ln -sfn {target} {p}/slots/{port}.tmp && mv -Tf {p}/slots/{port}.tmp {p}/slots/{port}",
        target = q(&format!("../releases/{id}")),
    );
    let started = run.step("slot", &slot, "não foi possível apontar a porta livre para a release").and_then(|_| {
        run.step(
            "start",
            &format!("set -eu; sudo -n systemctl restart {unit} && sudo -n systemctl enable {unit}"),
            "o systemctl restart/enable falhou (confira o sudo do usuário do ssh)",
        )?;
        // Antes da troca: com uma falha aqui, o tráfego nunca chegou à release nova.
        check_release(run, t, port, checks)?;
        run.step(
            "proxy",
            &format!(
                "rors-proxy switch {app} {upstream} --timeout {secs}s --socket {socket}",
                app = q(&px.app),
                upstream = q(&format!("127.0.0.1:{port}")),
                secs = t.ready_secs,
                socket = q(&px.socket),
            ),
            "o rors-proxy recusou a troca",
        )
    });
    if let Err(e) = started {
        // O tráfego continua onde estava; a instância nova não fica ligada nem habilitada.
        let _ = run.run("cleanup", &format!("sudo -n systemctl disable --now {unit}"))?;
        let note = active.map_or_else(
            || "o tráfego continua no upstream anterior".to_owned(),
            |old| format!("o tráfego continua em 127.0.0.1:{old}"),
        );
        bail!("{e}; {note}");
    }
    run.report.port = Some(port);
    run.step(
        "switch",
        &switch_script(t, "current", id),
        &format!("o tráfego já está na porta {port}, mas o link current não foi trocado"),
    )?;
    if t.worker {
        run.step("worker", &worker_restart(t), "o tráfego já está na release nova, mas o worker não reiniciou")?;
    }
    if let Some(old) = active {
        // As requisições em andamento terminam: o app drena no SIGTERM. Uma falha aqui deixa a
        // porta antiga ligada, sem tráfego, e fica registrada.
        let _ =
            run.run("stop", &format!("sudo -n systemctl disable --now {}", q(&format!("{}@{old}.service", t.app))))?;
    }
    Ok(())
}

/// Instala `bundle` como a release `id` num host.
fn deploy_host<R: Remote>(
    run: &mut HostRun<'_, R>,
    t: &Target,
    bundle: &Path,
    manifest: &Manifest,
    id: &str,
    migrate: bool,
) -> Result<()> {
    let listing = preflight(run, t)?;
    let previous = listing.current.clone();
    run.report.previous.clone_from(&previous);
    run.report.release = Some(id.to_owned());
    let dest = q(&format!("{}/releases/{id}", t.path));

    let start = Instant::now();
    let exec = run.remote.upload(&run.host, bundle, &format!("set -eu; mkdir {dest} && tar -xf - -C {dest}"))?;
    run.record("upload", start, &exec);
    if !exec.ok {
        // Um `tar -x` interrompido deixa a pasta pela metade.
        let _ = run.remote.exec(&run.host, &discard_script(t, id));
        bail!("o envio do pacote falhou");
    }

    let start = Instant::now();
    let exec = run.remote.exec(&run.host, &format!("set -eu; cd {dest} && find . -type f -exec sha256sum {{}} +"))?;
    let checked = if exec.ok { verify_hashes(&manifest.files, &exec.output) } else { Err(exec.output.clone()) };
    let ok = checked.is_ok();
    run.record("verify", start, &Exec { ok, output: checked.clone().err().unwrap_or_default() });
    if let Err(e) = checked {
        // A release incompleta não deve ficar disponível para um rollback.
        let _ = run.remote.exec(&run.host, &discard_script(t, id));
        bail!("o pacote no servidor não confere com o build: {e}");
    }

    if migrate {
        let script = format!(
            "{} && sudo -n systemctl start {}",
            switch_script(t, "next", id),
            q(&format!("{}-migrate.service", t.app))
        );
        let failure =
            format!("as migrations falharam (veja: journalctl -u {}-migrate.service); nada foi trocado", t.app);
        run.step("migrate", &script, &failure)?;
    }

    if let Some(px) = &t.proxy {
        activate_slot(run, t, px, id, listing.active_port, Checks::ReadyAndSmoke)?;
    } else if let Err(e) = activate(run, t, id, Checks::ReadyAndSmoke) {
        let Some(prev) = previous else { return Err(e) };
        if run.progress {
            println!("    ↩ voltando para {prev}");
        }
        let back = activate(run, t, &prev, Checks::ReadyOnly);
        let note =
            if back.is_ok() { format!("voltou para {prev}") } else { format!("e a volta para {prev} também falhou") };
        bail!("{e}; {note}");
    }

    // Pronta: a release pode ser escolhida por um rollback. A que estava ativa também estava no
    // ar, então ganha a marca (pode ter sido instalada à mão ou antes da marca existir).
    let mut mark = format!("touch {dest}/{OK_MARKER}");
    if let Some(prev) = &previous {
        let prev_dir = q(&format!("{}/releases/{prev}", t.path));
        mark.push_str(&format!(" && {{ [ ! -d {prev_dir} ] || touch {prev_dir}/{OK_MARKER}; }}"));
    }
    run.step("mark", &mark, "não foi possível marcar a release como pronta")?;

    let protect: Vec<&str> = [Some(id), previous.as_deref()].into_iter().flatten().collect();
    let mut listing = listing;
    listing.ok.push(id.to_owned());
    let old = prune_list(&listing, t.keep, &protect);
    if !old.is_empty() {
        let paths: Vec<String> = old.iter().map(|n| q(&format!("{}/releases/{n}", t.path))).collect();
        // Limpeza: uma falha aqui não desfaz o deploy, só fica registrada.
        let exec = run.run("prune", &format!("rm -rf -- {}", paths.join(" ")))?;
        if exec.ok {
            run.report.removed = old;
        }
    }
    Ok(())
}

/// Volta um host para a release pronta anterior à ativa; se ela não sobe, volta para a ativa.
fn rollback_host<R: Remote>(run: &mut HostRun<'_, R>, t: &Target) -> Result<()> {
    let listing = preflight(run, t)?;
    let current = listing.current.clone().context("current não aponta para uma release; nada a desfazer")?;
    if !is_release_id(&current) {
        bail!("current aponta para releases/{current}, que não foi instalada pelo rors deploy: troque à mão");
    }
    let prev = previous_release(&listing.ok, &current)
        .with_context(|| format!("não há release pronta anterior a {current} em {}/releases", t.path))?;
    run.report.previous = Some(current.clone());
    run.report.release = Some(prev.clone());
    if let Some(px) = &t.proxy {
        return activate_slot(run, t, px, &prev, listing.active_port, Checks::ReadyOnly);
    }
    if let Err(e) = activate(run, t, &prev, Checks::ReadyOnly) {
        if run.progress {
            println!("    ↩ voltando para {current}");
        }
        let back = activate(run, t, &current, Checks::ReadyOnly);
        let note = if back.is_ok() {
            format!("voltou para {current}")
        } else {
            format!("e a volta para {current} também falhou")
        };
        bail!("{e}; {note}");
    }
    Ok(())
}

/// Deploy ou rollback em todos os hosts, em ordem; para no primeiro que falha.
pub fn execute<R: Remote>(
    remote: &mut R,
    t: &Target,
    bundle: Option<(&Path, &Manifest)>,
    id: Option<&str>,
    progress: bool,
) -> DeployReport {
    let action = if bundle.is_some() { "deploy" } else { "rollback" };
    let mut report = DeployReport {
        tool: "deploy",
        target: "onprem",
        action,
        status: "passed",
        release: id.map(str::to_owned),
        hosts: Vec::new(),
    };
    for (i, host) in t.hosts.iter().enumerate() {
        if progress {
            println!("  ▸ {host}");
        }
        let mut run = HostRun::new(remote, host, progress);
        let result = match (bundle, id) {
            (Some((dir, manifest)), Some(id)) => deploy_host(&mut run, t, dir, manifest, id, t.migrate && i == 0),
            _ => rollback_host(&mut run, t),
        };
        let mut host_report = run.report;
        match result {
            Ok(()) => host_report.status = "passed",
            Err(e) => {
                host_report.error = Some(e.to_string());
                report.status = "failed";
            }
        }
        let failed = host_report.status == "failed";
        report.hosts.push(host_report);
        if failed {
            break;
        }
    }
    report
}

/// Opções do `rors deploy onprem`.
#[derive(Debug, Clone, Copy)]
pub struct DeployOpts {
    pub rollback: bool,
    pub skip_build: bool,
    pub skip_verify: bool,
    /// Aceita um build com mudanças não commitadas (ADR 0313).
    pub allow_dirty: bool,
    pub json: bool,
}

/// Recusa o deploy de um build com mudanças não commitadas (ADR 0313): o `commit` que o
/// `/metrics` e os logs mostram não descreveria o código que roda. `--allow-dirty` aceita.
fn check_clean(dirty: bool, allow_dirty: bool, what: &str) -> Result<()> {
    if dirty && !allow_dirty {
        bail!(
            "{what} tem mudanças não commitadas, e o commit no /metrics e nos logs não descreveria o código \
             publicado: faça o commit (ou o `git stash`) e rode de novo, ou aceite com --allow-dirty"
        );
    }
    Ok(())
}

/// O pacote do `--skip-build` precisa ser da plataforma de `[onprem] target` (ADR 0239).
fn check_bundle_target(manifest: &crate::release::Manifest, wanted: Option<&str>) -> Result<()> {
    if manifest.target.as_deref() == wanted {
        return Ok(());
    }
    let shown = |t: Option<&str>| t.map_or_else(|| "a plataforma local".to_owned(), |t| format!("`{t}`"));
    bail!(
        "o pacote é para {}, e [onprem] target pede {}: rode `rors build{}` ou tire o --skip-build",
        shown(manifest.target.as_deref()),
        shown(wanted),
        wanted.map_or_else(String::new, |t| format!(" --target {t}")),
    )
}

pub fn run(root: &Path, opts: DeployOpts) -> Result<ExitCode> {
    let app = crate::release::app_name(root)?;
    let mut target = load(root, &app)?;
    let mut remote = Ssh { config: target.ssh_config.clone() };
    let progress = !opts.json;
    let report = if opts.rollback {
        execute(&mut remote, &target, None, None, progress)
    } else {
        let (dir, manifest) = if opts.skip_build {
            crate::release::existing_bundle(root)?
        } else {
            // Antes de compilar: um build marcado seria recusado no fim, depois de minutos.
            check_clean(crate::release::git_state(root).1, opts.allow_dirty, "o projeto")?;
            crate::release::build_for_deploy(root, opts.skip_verify, target.build_target.as_deref())?
        };
        check_clean(manifest.dirty, opts.allow_dirty, "o pacote do `rors build`")?;
        check_bundle_target(&manifest, target.build_target.as_deref())?;
        target.machines = machines_for(manifest.target.as_deref());
        target.musl_alternative = musl_alternative(manifest.target.as_deref());
        let id = release_id(time::OffsetDateTime::now_utc(), &manifest.version)?;
        if progress {
            println!("\n  release {id}");
        }
        execute(&mut remote, &target, Some((&dir, &manifest)), Some(&id), progress)
    };
    let ok = report.status == "passed";
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if ok {
        let what = if opts.rollback { "rollback" } else { "deploy" };
        println!("\n  ✔ {what} concluído em {} host(s)", report.hosts.len());
    } else {
        for h in report.hosts.iter().filter(|h| h.status == "failed") {
            println!("\n  ✗ {}: {}", h.host, printable(h.error.as_deref().unwrap_or("falhou")));
        }
        let pending = target.hosts.len().saturating_sub(report.hosts.len());
        if pending > 0 {
            println!("    {pending} host(s) seguinte(s) não foram tocados");
        }
    }
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target {
            app: "loja".into(),
            path: "/srv/loja".into(),
            port: 3000,
            hosts: vec!["deploy@app1".into(), "deploy@app2".into()],
            keep: 3,
            migrate: true,
            worker: false,
            workers: vec![crate::workers::Worker::default_worker()],
            ready_secs: 5,
            ssh_config: None,
            https: false,
            proxy: None,
            firewall: None,
            node_exporter: None,
            smoke: Vec::new(),
            build_target: None,
            machines: Vec::new(),
            musl_alternative: None,
        }
    }

    fn proxied() -> Target {
        Target {
            proxy: Some(ProxyTarget { app: "loja".into(), ports: [3001, 3002], socket: DEFAULT_PROXY_SOCKET.into() }),
            ..target()
        }
    }

    fn status_json(upstream: &str) -> String {
        format!(
            r#"proxy={{"ok":true,"apps":[{{"name":"loja","hosts":["loja.test"],"upstream":"{upstream}","in_flight":0,"requests":9}}]}}"#
        )
    }

    fn proxied_fake(upstream: &str) -> Fake {
        Fake::default()
            .on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n{}\n", status_json(upstream)))
            .on("*", "sha256sum {}", true, "aa  ./loja\n")
    }

    #[test]
    fn with_the_proxy_the_new_release_comes_up_on_the_free_port_before_the_switch() {
        let mut fake = proxied_fake("127.0.0.1:3001");
        let report = deploy(&mut fake, &proxied());
        assert_eq!(report.status, "passed", "{report:#?}");
        let names: Vec<&str> = report.hosts[0].steps.iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            ["preflight", "upload", "verify", "migrate", "slot", "start", "ready", "proxy", "switch", "stop", "mark"]
        );
        let h = "deploy@app1";
        assert!(fake.ran(h, "rors-proxy status --json --socket '/run/rors-proxy/control.sock'") == 1);
        assert_eq!(fake.ran(h, &format!("ln -sfn '../releases/{ID}' '/srv/loja'/slots/3002.tmp")), 1);
        assert_eq!(
            fake.ran(
                h,
                "sudo -n systemctl restart 'loja@3002.service' && sudo -n systemctl enable 'loja@3002.service'"
            ),
            1
        );
        assert_eq!(fake.ran(h, "http://127.0.0.1:3002/ready"), 1);
        assert_eq!(
            fake.ran(
                h,
                "rors-proxy switch 'loja' '127.0.0.1:3002' --timeout 5s --socket '/run/rors-proxy/control.sock'"
            ),
            1
        );
        assert_eq!(
            fake.ran(h, "sudo -n systemctl disable --now 'loja@3001.service'"),
            1,
            "a porta antiga desliga depois"
        );
        assert_eq!(fake.ran(h, "systemctl restart 'loja.service'"), 0, "nada de reiniciar a unidade única");
        assert_eq!(report.hosts[0].port, Some(3002));
        // A ordem importa: a antiga só desliga depois da troca no proxy.
        let log: Vec<&str> = fake.log.iter().filter(|(host, _)| host == h).map(|(_, s)| s.as_str()).collect();
        let at = |needle: &str| log.iter().position(|s| s.contains(needle)).unwrap();
        assert!(at("/ready") < at("rors-proxy switch") && at("rors-proxy switch") < at("loja@3001.service"));
    }

    #[test]
    fn with_the_proxy_each_worker_group_restarts_after_the_switch() {
        let workers =
            crate::workers::workers(&["emails=mailers".to_owned(), "pagamentos=payments".to_owned()]).unwrap();
        let t = Target { worker: true, workers, ..proxied() };
        let mut fake = proxied_fake("127.0.0.1:3001");
        let report = deploy(&mut fake, &t);
        assert_eq!(report.status, "passed", "{report:#?}");
        let names: Vec<&str> = report.hosts[0].steps.iter().map(|s| s.name).collect();
        let switch = names.iter().position(|n| *n == "switch").unwrap();
        assert_eq!(names.get(switch + 1), Some(&"worker"), "{names:?}");
        assert_eq!(
            fake.ran(
                "deploy@app1",
                "sudo -n systemctl restart 'loja-worker-emails.service' && sudo -n systemctl restart 'loja-worker-pagamentos.service'"
            ),
            1
        );
        assert_eq!(fake.ran("deploy@app1", "'loja-worker.service'"), 0);
    }

    #[test]
    fn with_the_proxy_a_release_that_is_not_ready_never_gets_traffic() {
        let mut fake = proxied_fake("127.0.0.1:3002").on("*", "/ready", false, "503");
        let report = deploy(&mut fake, &proxied());
        assert_eq!(report.status, "failed");
        assert_eq!(report.hosts.len(), 1);
        let h = "deploy@app1";
        assert_eq!(fake.ran(h, "rors-proxy switch"), 0, "o proxy não é tocado");
        assert_eq!(
            fake.ran(h, "sudo -n systemctl disable --now 'loja@3001.service'"),
            1,
            "a instância nova é desligada"
        );
        assert_eq!(fake.ran(h, "loja@3002.service"), 0, "a ativa continua");
        assert_eq!(fake.ran(h, "current.tmp"), 0, "current não muda");
        assert_eq!(fake.ran(h, ".rors-ok'"), 0);
        let error = report.hosts[0].error.as_deref().unwrap();
        assert!(error.contains("o tráfego continua em 127.0.0.1:3002"), "{error}");
    }

    #[test]
    fn with_the_proxy_a_refused_switch_keeps_the_traffic_where_it_was() {
        let mut fake = proxied_fake("127.0.0.1:3001").on("*", "rors-proxy switch", false, "✗ [RORS-PROXY-002]");
        let report = deploy(&mut fake, &proxied());
        assert_eq!(report.status, "failed");
        let h = "deploy@app1";
        assert_eq!(fake.ran(h, "disable --now 'loja@3002.service'"), 1);
        assert_eq!(fake.ran(h, "disable --now 'loja@3001.service'"), 0);
        assert!(report.hosts[0].steps.iter().any(|s| s.name == "proxy" && s.status == "failed"));
    }

    #[test]
    fn with_the_proxy_an_unknown_upstream_starts_on_the_first_port_and_stops_nothing() {
        let mut fake = proxied_fake("127.0.0.1:3000");
        let report = deploy(&mut fake, &proxied());
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(report.hosts[0].port, Some(3001));
        assert_eq!(fake.ran("deploy@app1", "disable --now"), 0);
    }

    #[test]
    fn with_the_proxy_rollback_brings_the_previous_release_up_beside_the_active_one() {
        let mut fake = Fake::default().on(
            "*",
            "command -v",
            true,
            &format!("current=releases/{ID}\nok:{OLD}\nok:{ID}\n{}\n", status_json("127.0.0.1:3002")),
        );
        let report = execute(&mut fake, &proxied(), None, None, false);
        assert_eq!(report.status, "passed", "{report:#?}");
        let h = "deploy@app1";
        assert_eq!(fake.ran(h, &format!("ln -sfn '../releases/{OLD}' '/srv/loja'/slots/3001.tmp")), 1);
        assert_eq!(fake.ran(h, "rors-proxy switch 'loja' '127.0.0.1:3001'"), 1);
        assert_eq!(fake.ran(h, "disable --now 'loja@3002.service'"), 1);
    }

    #[test]
    fn the_proxy_status_from_the_server_is_checked() {
        let px = ProxyTarget { app: "loja".into(), ports: [3001, 3002], socket: DEFAULT_PROXY_SOCKET.into() };
        let json = |up: &str| status_json(up).trim_start_matches("proxy=").to_owned();
        assert_eq!(active_port(&px, &json("127.0.0.1:3002")).unwrap(), Some(3002));
        assert_eq!(active_port(&px, &json("10.0.0.9:3002")).unwrap(), None, "fora do loopback não é um slot");
        assert_eq!(active_port(&px, &json("127.0.0.1:4000")).unwrap(), None);
        assert!(active_port(&px, "lixo").is_err());
        let other = ProxyTarget { app: "blog".into(), ..px };
        assert!(active_port(&other, &json("127.0.0.1:3001")).unwrap_err().to_string().contains("`blog`"));
    }

    #[test]
    fn proxy_config_is_validated() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "").unwrap();
        let cfg = |text: &str| -> OnpremConfig { toml::from_str::<DeployFile>(text).unwrap().onprem.unwrap() };
        let t = resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"a\"]\n[onprem.proxy]\nports = [3001, 3002]\n"))
            .unwrap();
        let px = t.proxy.unwrap();
        assert_eq!((px.app.as_str(), px.ports, px.socket.as_str()), ("loja", [3001, 3002], DEFAULT_PROXY_SOCKET));
        for (text, expected) in [
            ("[onprem.proxy]\nports = [3001]\n", "ports"),
            ("[onprem.proxy]\nports = [3001, 3001]\n", "ports"),
            ("[onprem.proxy]\nports = [3001, 3002]\napp = \"a b\"\n", "app"),
            ("[onprem.proxy]\nports = [3001, 3002]\nsocket = \"run/x.sock\"\n", "socket"),
            ("port = 3000\n[onprem.proxy]\nports = [3001, 3002]\n", "não combinam"),
        ] {
            let text = format!("[onprem]\nhosts = [\"a\"]\n{text}");
            let err = format!("{:#}", resolve(dir.path(), "loja", cfg(&text)).unwrap_err());
            assert!(err.contains(expected), "{text}: {err}");
        }
    }

    #[test]
    fn firewall_and_node_exporter_sections_are_read_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "").unwrap();
        let cfg = |text: &str| -> OnpremConfig { toml::from_str::<DeployFile>(text).unwrap().onprem.unwrap() };
        let t = resolve(
            dir.path(),
            "loja",
            cfg("[onprem]\nhosts = [\"a\"]\n[onprem.proxy]\nports = [3001, 3002]\n\
                 [onprem.firewall]\ntool = \"ufw\"\nactivate = true\n\
                 [onprem.node_exporter]\nallow_from = [\"10.0.0.5\"]\n"),
        )
        .unwrap();
        let fw = t.firewall.unwrap();
        assert_eq!((fw.ports, fw.ssh_port, fw.activate), (vec![80, 443], 22, true));
        assert_eq!(t.node_exporter.unwrap().allow_from, vec!["10.0.0.5/32"]);
        for (text, expected) in [
            ("[onprem.firewall]\ntool = \"ufw\"\nextra = 1\n", "extra"),
            ("[onprem.node_exporter]\nallow_from = [\"10.0.0.5\"]\n", "exige [onprem.firewall]"),
        ] {
            let text = format!("[onprem]\nhosts = [\"a\"]\n{text}");
            let err = match toml::from_str::<DeployFile>(&text) {
                Err(e) => e.to_string(),
                Ok(parsed) => format!("{:#}", resolve(dir.path(), "loja", parsed.onprem.unwrap()).unwrap_err()),
            };
            assert!(err.contains(expected), "{text}: {err}");
        }
    }

    fn manifest() -> Manifest {
        Manifest {
            app: "loja".into(),
            version: "0.1.0".into(),
            rors: "0.4.0".into(),
            commit: None,
            dirty: false,
            built_at: String::new(),
            target: None,
            files: vec![FileEntry { path: "loja".into(), bytes: 3, sha256: "aa".into() }],
        }
    }

    /// Remoto falso: responde por regra (trecho do script → resultado) e grava o que rodou.
    #[derive(Default)]
    struct Fake {
        log: Vec<(String, String)>,
        rules: Vec<(String, String, bool, String)>,
    }

    impl Fake {
        fn on(mut self, host: &str, contains: &str, ok: bool, output: &str) -> Self {
            self.rules.push((host.into(), contains.into(), ok, output.into()));
            self
        }

        fn answer(&mut self, host: &str, script: &str) -> Exec {
            self.log.push((host.to_owned(), script.to_owned()));
            self.rules.iter().find(|(h, c, _, _)| (h == "*" || h == host) && script.contains(c.as_str())).map_or(
                Exec { ok: true, output: String::new() },
                |(_, _, ok, out)| Exec { ok: *ok, output: out.clone() },
            )
        }

        fn ran(&self, host: &str, contains: &str) -> usize {
            self.log.iter().filter(|(h, s)| h == host && s.contains(contains)).count()
        }
    }

    impl Remote for Fake {
        fn exec(&mut self, host: &str, script: &str) -> Result<Exec> {
            Ok(self.answer(host, script))
        }

        fn upload(&mut self, host: &str, _dir: &Path, script: &str) -> Result<Exec> {
            Ok(self.answer(host, script))
        }
    }

    const ID: &str = "20261207T130000Z-0.1.0";
    const OLD: &str = "20261201T090000Z-0.0.9";

    fn healthy() -> Fake {
        Fake::default().on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n")).on(
            "*",
            "sha256sum {}",
            true,
            "aa  ./loja\nbb  ./build-manifest.json\n",
        )
    }

    fn deploy(fake: &mut Fake, t: &Target) -> DeployReport {
        let m = manifest();
        execute(fake, t, Some((Path::new("/tmp/pacote"), &m)), Some(ID), false)
    }

    #[test]
    fn deploy_migrates_only_on_the_first_host_then_switches_restarts_and_waits_for_ready() {
        let mut fake = healthy();
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(fake.ran("deploy@app1", "loja-migrate.service"), 1);
        assert_eq!(fake.ran("deploy@app2", "loja-migrate.service"), 0);
        for host in ["deploy@app1", "deploy@app2"] {
            assert_eq!(fake.ran(host, &format!("mkdir '/srv/loja/releases/{ID}'")), 1);
            assert_eq!(fake.ran(host, "mv -Tf '/srv/loja'/current.tmp '/srv/loja'/current"), 1);
            assert_eq!(fake.ran(host, "sudo -n systemctl restart 'loja.service'"), 1);
            assert_eq!(fake.ran(host, "http://127.0.0.1:3000/ready"), 1);
        }
        let names: Vec<&str> = report.hosts[0].steps.iter().map(|s| s.name).collect();
        assert_eq!(names, ["preflight", "upload", "verify", "migrate", "switch", "restart", "ready", "mark"]);
        assert_eq!(fake.ran("deploy@app1", &format!("touch '/srv/loja/releases/{ID}'/.rors-ok")), 1);
        assert_eq!(
            fake.ran("deploy@app1", &format!("touch '/srv/loja/releases/{OLD}'/.rors-ok")),
            1,
            "a anterior também"
        );
        assert_eq!(report.hosts[0].previous.as_deref(), Some(OLD));
    }

    #[test]
    fn a_failed_ready_rolls_the_host_back_and_stops_before_the_next_host() {
        let mut fake = Fake::default()
            .on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n"))
            .on("*", "sha256sum {}", true, "aa  ./loja\n")
            .on("*", "/ready", false, "o /ready não respondeu");
        // A volta também cai no /ready falso; o importante é que o link volta e o app2 não é tocado.
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "failed");
        assert_eq!(report.hosts.len(), 1, "o segundo host não pode ser tocado");
        assert_eq!(fake.ran("deploy@app1", &format!("ln -sfn 'releases/{OLD}'")), 1, "voltou o link");
        assert_eq!(fake.ran("deploy@app2", ""), 0);
        assert_eq!(fake.ran("deploy@app1", ".rors-ok'"), 0, "a release que falhou não ganha a marca");
        let error = report.hosts[0].error.as_deref().unwrap();
        assert!(error.contains("/ready") && error.contains(OLD), "{error}");
    }

    #[test]
    fn a_failed_migration_changes_nothing() {
        let mut fake = healthy().on("*", "loja-migrate.service", false, "erro de SQL");
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "failed");
        assert_eq!(fake.ran("deploy@app1", "current.tmp"), 0, "current não pode mudar");
        assert_eq!(fake.ran("deploy@app1", "systemctl restart"), 0);
    }

    #[test]
    fn a_hash_mismatch_removes_the_upload_and_stops() {
        let mut fake =
            Fake::default().on("*", "command -v", true, "current=\n").on("*", "sha256sum {}", true, "ff  ./loja\n");
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "failed");
        assert!(report.hosts[0].error.as_deref().unwrap().contains("SHA-256"));
        assert_eq!(fake.ran("deploy@app1", &format!("d='/srv/loja/releases/{ID}'; [ -e \"$d/.rors-ok\" ]")), 1);
        assert_eq!(fake.ran("deploy@app1", "systemctl restart"), 0);
        assert_eq!(fake.ran("deploy@app1", "systemctl start"), 0);
    }

    #[test]
    fn verify_hashes_catches_missing_changed_and_extra_files() {
        let files = vec![
            FileEntry { path: "loja".into(), bytes: 1, sha256: "aa".into() },
            FileEntry { path: "config/production.toml".into(), bytes: 1, sha256: "bb".into() },
        ];
        assert!(verify_hashes(&files, "aa  ./loja\nbb  ./config/production.toml\ncc  ./build-manifest.json\n").is_ok());
        assert!(verify_hashes(&files, "aa  ./loja\n").unwrap_err().contains("não chegou"));
        assert!(verify_hashes(&files, "aa  ./loja\nzz  ./config/production.toml\n").unwrap_err().contains("diferente"));
        assert!(
            verify_hashes(&files, "aa  ./loja\nbb  ./config/production.toml\ncc  ./intruso\n")
                .unwrap_err()
                .contains("intruso")
        );
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn prune_keeps_the_newest_ready_releases_and_drops_failed_ones() {
        let listing = Listing {
            current: Some("20260401T000000Z-0.1.3".into()),
            ok: names(&["20260101T000000Z-0.1.0", "20260201T000000Z-0.1.1", "20260401T000000Z-0.1.3", "v1-manual"]),
            other: names(&["20260301T000000Z-0.1.2", "lost+found"]),
            active_port: None,
        };
        assert_eq!(
            prune_list(&listing, 2, &[]),
            ["20260101T000000Z-0.1.0", "20260301T000000Z-0.1.2"],
            "a que falhou sai sempre; das prontas ficam as 2 mais novas; nomes fora do padrão nunca"
        );
        assert_eq!(prune_list(&listing, 2, &["20260301T000000Z-0.1.2"]), ["20260101T000000Z-0.1.0"]);
        assert_eq!(prune_list(&listing, 10, &[]), ["20260301T000000Z-0.1.2"]);
    }

    #[test]
    fn rollback_never_picks_a_release_that_failed() {
        // A pronta, B falhou no /ready, C é a ativa: o rollback vai para A, não para B.
        let a = "20261101T000000Z-0.1.0";
        let b = "20261102T000000Z-0.1.1";
        let c = "20261103T000000Z-0.1.2";
        let mut fake =
            Fake::default().on("*", "command -v", true, &format!("current=releases/{c}\nok:{a}\nnew:{b}\nok:{c}\n"));
        let report = execute(&mut fake, &target(), None, None, false);
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(report.hosts[0].release.as_deref(), Some(a));
        assert_eq!(fake.ran("deploy@app1", &format!("'releases/{b}'")), 0);
    }

    #[test]
    fn a_rollback_that_does_not_come_up_returns_to_the_active_release() {
        let mut fake = Fake::default()
            .on("*", "command -v", true, &format!("current=releases/{ID}\nok:{OLD}\nok:{ID}\n"))
            .on("*", "/ready", false, "nada");
        let report = execute(&mut fake, &target(), None, None, false);
        assert_eq!(report.status, "failed");
        assert_eq!(fake.ran("deploy@app1", &format!("ln -sfn 'releases/{ID}'")), 1, "voltou para a ativa");
        assert!(report.hosts[0].error.as_deref().unwrap().contains(ID));
    }

    #[test]
    fn a_hand_installed_current_is_the_rollback_target_of_a_failed_deploy() {
        let mut fake = Fake::default()
            .on("*", "command -v", true, "current=/srv/loja/releases/v1\nnew:v1\n")
            .on("*", "sha256sum {}", true, "aa  ./loja\n")
            .on("*", &format!("ln -sfn 'releases/{ID}' '/srv/loja'/current.tmp"), false, "falhou");
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "failed");
        assert_eq!(report.hosts[0].previous.as_deref(), Some("v1"));
        assert_eq!(fake.ran("deploy@app1", "ln -sfn 'releases/v1'"), 1);
    }

    #[test]
    fn a_failed_upload_discards_the_partial_release() {
        let mut fake = healthy().on("*", "tar -xf -", false, "conexão perdida");
        let report = deploy(&mut fake, &target());
        assert_eq!(report.status, "failed");
        assert_eq!(fake.ran("deploy@app1", &format!("d='/srv/loja/releases/{ID}'")), 1);
        assert_eq!(fake.ran("deploy@app1", "sha256sum {}"), 0);
    }

    #[test]
    fn remote_output_cannot_drive_the_terminal() {
        assert_eq!(printable("ok\x1b]0;título\x07\nlinha\tfim\r"), "ok?]0;título?\nlinha\tfim?");
    }

    #[test]
    fn release_names_from_the_server_are_checked() {
        let t = target();
        assert_eq!(current_release(&t, "releases/v1").as_deref(), Some("v1"));
        assert_eq!(current_release(&t, &format!("/srv/loja/releases/{ID}")).as_deref(), Some(ID));
        for bad in ["releases/../etc", "releases/a b", "releases/.oculta", "/etc/passwd", "releases/x;rm"] {
            assert_eq!(current_release(&t, bad), None, "{bad}");
        }
    }

    #[test]
    fn rollback_goes_to_the_release_before_current() {
        let mut fake = Fake::default().on(
            "*",
            "command -v",
            true,
            &format!("current=/srv/loja/releases/{ID}\nok:{OLD}\nok:{ID}\nok:20261101T000000Z-0.0.8\n"),
        );
        let report = execute(&mut fake, &target(), None, None, false);
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(report.action, "rollback");
        assert_eq!(report.hosts[0].release.as_deref(), Some(OLD));
        assert_eq!(fake.ran("deploy@app1", &format!("ln -sfn 'releases/{OLD}'")), 1);
        assert_eq!(fake.ran("deploy@app1", "migrate"), 0, "rollback não roda migrations");
    }

    #[test]
    fn rollback_without_an_older_release_fails_clearly() {
        let mut fake = Fake::default().on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n"));
        let report = execute(&mut fake, &target(), None, None, false);
        assert_eq!(report.status, "failed");
        assert!(report.hosts[0].error.as_deref().unwrap().contains("não há release pronta anterior"));
    }

    #[test]
    fn ready_uses_https_when_tls_is_configured() {
        let mut t = target();
        assert!(ready_script(&t, 3000).contains("curl -fsS -o /dev/null --max-time 2 'http://127.0.0.1:3000/ready'"));
        t.https = true;
        assert!(
            ready_script(&t, 3000).contains("curl -fsS -k -o /dev/null --max-time 2 'https://127.0.0.1:3000/ready'")
        );
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "").unwrap();
        assert!(!tls_configured(dir.path()));
        fs::create_dir_all(dir.path().join("config")).unwrap();
        fs::write(
            dir.path().join("config/production.toml"),
            "[server.tls]\ncert = \"certs/a.pem\"\nkey = \"certs/a.key\"\n",
        )
        .unwrap();
        assert!(tls_configured(dir.path()));
        let cfg: OnpremConfig =
            toml::from_str::<DeployFile>("[onprem]\nhosts = [\"a\"]\nhttps = false\n").unwrap().onprem.unwrap();
        assert!(!resolve(dir.path(), "loja", cfg).unwrap().https, "a chave explícita vence a detecção");
    }

    #[test]
    fn worker_is_restarted_only_when_configured() {
        let mut t = target();
        assert!(!restart_script(&t).contains("worker"));
        t.worker = true;
        assert!(restart_script(&t).contains("sudo -n systemctl restart 'loja-worker.service'"));
        t.workers = crate::workers::workers(&["emails=mailers".to_owned(), "pagamentos=payments".to_owned()]).unwrap();
        let script = restart_script(&t);
        assert!(
            script.ends_with(
                " && sudo -n systemctl restart 'loja-worker-emails.service' && sudo -n systemctl restart 'loja-worker-pagamentos.service'"
            ),
            "{script}"
        );
        assert!(!script.contains("'loja-worker.service'"));
    }

    #[test]
    fn hosts_that_could_become_ssh_options_or_shell_are_refused() {
        for ok in ["deploy@app1.exemplo.com", "app1", "deploy@10.0.0.5", "deploy@fe80::1", "prod_web-1"] {
            assert!(validate_host(ok).is_ok(), "{ok}");
        }
        for bad in
            ["-oProxyCommand=id", "deploy@-x", "de ploy@h", "deploy@h;id", "deploy@h$(id)", "Deploy@h", "", "deploy@"]
        {
            assert!(validate_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn release_ids_sort_by_time_and_reject_odd_versions() {
        let t = time::OffsetDateTime::from_unix_timestamp(1_796_648_709).unwrap();
        let id = release_id(t, "0.1.0").unwrap();
        assert_eq!(id, "20261207T130509Z-0.1.0");
        assert!(is_release_id(&id));
        assert!(release_id(t, "1.0;rm").is_err());
        assert!(!is_release_id("current"));
        assert!(!is_release_id("2026120XT130509Z-0.1.0"));
    }

    #[test]
    fn config_validation_reports_each_problem() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "[server]\nport = 4000\n").unwrap();
        let cfg = |text: &str| -> OnpremConfig { toml::from_str::<DeployFile>(text).unwrap().onprem.unwrap() };
        let t = resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"deploy@a\"]\n")).unwrap();
        assert_eq!(
            (t.path.as_str(), t.port, t.keep, t.migrate, t.worker, t.ready_secs),
            ("/srv/loja", 4000, 5, true, false, 60)
        );
        for (text, expected) in [
            ("[onprem]\nhosts = []\n", "vazio"),
            ("[onprem]\nhosts = [\"-x\"]\n", "inválido"),
            ("[onprem]\nhosts = [\"a\"]\npath = \"srv\"\n", "inválido"),
            ("[onprem]\nhosts = [\"a\"]\nkeep_releases = 0\n", "keep_releases"),
            ("[onprem]\nhosts = [\"a\"]\nready_timeout = \"1h\"\n", "ready_timeout"),
            ("[onprem]\nhosts = [\"a\"]\nssh_config = \"nao-existe\"\n", "ssh_config"),
        ] {
            let err = resolve(dir.path(), "loja", cfg(text)).unwrap_err().to_string();
            assert!(err.contains(expected), "{text}: {err}");
        }
        assert!(toml::from_str::<DeployFile>("[onprem]\nhosts = [\"a\"]\nhots = 1\n").is_err(), "chave desconhecida");

        // Os grupos de worker vêm das unidades de deploy/systemd/ (ADR 0233).
        assert_eq!(t.workers, [crate::workers::Worker::default_worker()]);
        fs::create_dir_all(dir.path().join("deploy/systemd")).unwrap();
        let unit = dir.path().join("deploy/systemd/loja-worker-emails.service");
        fs::write(&unit, "[Service]\nExecStart=/srv/loja/current/loja worker --queues mailers\n").unwrap();
        let t = resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"deploy@a\"]\n")).unwrap();
        assert_eq!(t.workers, crate::workers::workers(&["emails=mailers".to_owned()]).unwrap());
        fs::write(&unit, "[Service]\nExecStart=/srv/loja/current/loja worker\n").unwrap();
        assert!(resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"deploy@a\"]\n")).is_err());
    }

    #[test]
    fn the_server_architecture_must_run_the_package() {
        assert_eq!(machines_for(Some("aarch64-unknown-linux-gnu")), ["aarch64", "arm64"]);
        assert_eq!(machines_for(Some("x86_64-unknown-linux-musl")), ["x86_64", "amd64"]);
        assert!(machines_for(Some("wasm32-wasip1")).is_empty(), "arquitetura desconhecida: sem conferência");
        assert_eq!(machines_for(None), machines_for(Some(&format!("{}-x", std::env::consts::ARCH))));

        let t = Target { machines: machines_for(Some("aarch64-unknown-linux-gnu")), ..target() };
        let mut fake = Fake::default().on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n")).on(
            "*",
            "sha256sum {}",
            true,
            "aa  ./loja\n",
        );
        let report = deploy(&mut fake, &t);
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(
            fake.ran(
                "deploy@app1",
                "m=$(uname -m); case \"$m\" in aarch64|arm64) ;; *) echo \"o servidor é $m, e o pacote é para aarch64"
            ),
            1,
            "a conferência roda no preflight, antes do envio"
        );
        let mut plain = Fake::default().on("*", "command -v", true, &format!("current=releases/{OLD}\nok:{OLD}\n")).on(
            "*",
            "sha256sum {}",
            true,
            "aa  ./loja\n",
        );
        deploy(&mut plain, &target());
        assert_eq!(plain.ran("deploy@app1", "uname -m"), 0, "sem pacote (o --rollback), sem conferência");
    }

    #[test]
    fn a_glibc_package_needs_a_server_with_glibc() {
        assert_eq!(musl_alternative(Some("aarch64-unknown-linux-gnu")).as_deref(), Some("aarch64-unknown-linux-musl"));
        assert_eq!(
            musl_alternative(Some("armv7-unknown-linux-gnueabihf")).as_deref(),
            Some("armv7-unknown-linux-musleabihf")
        );
        assert_eq!(musl_alternative(Some("x86_64-unknown-linux-musl")), None, "o musl não precisa da glibc");
        assert_eq!(musl_alternative(Some("x86_64-unknown-freebsd")), None);
        if cfg!(all(target_os = "linux", target_env = "gnu")) {
            assert_eq!(musl_alternative(None), Some(format!("{}-unknown-linux-musl", std::env::consts::ARCH)));
        }

        let t = Target { musl_alternative: Some("x86_64-unknown-linux-musl".into()), ..target() };
        let mut alpine = Fake::default()
            .on(
                "*",
                "getconf GNU_LIBC_VERSION",
                false,
                "o servidor não tem a glibc (Alpine e outras distribuições com musl), e o pacote precisa dela",
            )
            .on("*", "sha256sum {}", true, "aa  ./loja\n");
        let report = deploy(&mut alpine, &t);
        assert_eq!(report.status, "failed");
        assert_eq!(alpine.ran("deploy@app1", "sha256sum {}"), 0, "parou no preflight, antes do envio");
        assert_eq!(alpine.log.len(), 1, "só o preflight rodou: {:?}", alpine.log);
        assert_eq!(alpine.ran("deploy@app2", ""), 0, "o segundo host não é tocado");
        let preflight = &alpine.log[0].1;
        assert!(
            preflight.contains(
                "getconf GNU_LIBC_VERSION >/dev/null 2>&1 || { echo \"o servidor não tem a glibc (Alpine e outras \
                 distribuições com musl), e o pacote precisa dela: use [onprem] target = \\\"x86_64-unknown-linux-musl\\\" \
                 em config/deploy.toml\"; exit 3; }"
            ),
            "{preflight}"
        );

        let mut plain = healthy();
        assert_eq!(deploy(&mut plain, &target()).status, "passed");
        assert_eq!(plain.ran("deploy@app1", "getconf"), 0, "um pacote musl (ou o --rollback) não confere a libc");
    }

    #[test]
    fn a_prebuilt_bundle_must_match_the_configured_target() {
        let mut m = manifest();
        assert!(check_bundle_target(&m, None).is_ok());
        let err = check_bundle_target(&m, Some("aarch64-unknown-linux-gnu")).unwrap_err().to_string();
        assert!(err.contains("rors build --target aarch64-unknown-linux-gnu"), "{err}");
        m.target = Some("aarch64-unknown-linux-gnu".into());
        assert!(check_bundle_target(&m, Some("aarch64-unknown-linux-gnu")).is_ok());
        let err = check_bundle_target(&m, None).unwrap_err().to_string();
        assert!(err.contains("`aarch64-unknown-linux-gnu`") && err.contains("a plataforma local"), "{err}");
    }

    #[test]
    fn the_configured_target_is_validated() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "").unwrap();
        let cfg = |text: &str| -> OnpremConfig { toml::from_str::<DeployFile>(text).unwrap().onprem.unwrap() };
        let t =
            resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"d@a\"]\ntarget = \"aarch64-unknown-linux-gnu\"\n"))
                .unwrap();
        assert_eq!(t.build_target.as_deref(), Some("aarch64-unknown-linux-gnu"));
        let err = format!(
            "{:#}",
            resolve(dir.path(), "loja", cfg("[onprem]\nhosts = [\"d@a\"]\ntarget = \"x;id\"\n")).unwrap_err()
        );
        assert!(err.contains("[onprem] target") && err.contains("inválido"), "{err}");
    }

    fn smoked(base: Target) -> Target {
        let smoke = |path: &str| Smoke { path: path.into(), status: None, text: None };
        Target { smoke: vec![smoke("/up"), smoke("/products?page=1")], ..base }
    }

    #[test]
    fn smoke_tests_run_after_ready_on_the_new_release() {
        let mut fake = healthy();
        let report = deploy(&mut fake, &smoked(target()));
        assert_eq!(report.status, "passed", "{report:#?}");
        let names: Vec<&str> = report.hosts[0].steps.iter().map(|s| s.name).collect();
        assert_eq!(names, ["preflight", "upload", "verify", "migrate", "switch", "restart", "ready", "smoke", "mark"]);
        for host in ["deploy@app1", "deploy@app2"] {
            assert_eq!(fake.ran(host, "curl -fsS -o /dev/null --max-time 10 'http://127.0.0.1:3000/up' || "), 1);
            assert_eq!(fake.ran(host, "'http://127.0.0.1:3000/products?page=1'"), 1);
        }
        // Cada teste para o script no primeiro que falha: `exit 1` depois do aviso. Conferido num
        // shell de verdade contra um servidor local no desenvolvimento (ADR 0230).
        let script = smoke_script(&smoked(target()), 3000);
        assert_eq!(script.matches("curl -fsS").count(), 2);
        assert_eq!(script.matches("|| { echo \"teste de fumaça falhou: \"'GET ").count(), 2, "{script}");
        assert_eq!(script.matches("; exit 1; }").count(), 2, "{script}");
        // Sem `smoke`, nenhum passo a mais.
        let mut plain = healthy();
        let report = deploy(&mut plain, &target());
        assert!(report.hosts[0].steps.iter().all(|s| s.name != "smoke"));
    }

    #[test]
    fn a_failed_smoke_test_rolls_back_without_smoking_the_old_release() {
        let mut fake = healthy().on("*", "teste de fumaça", false, "teste de fumaça falhou: GET /products?page=1");
        let report = deploy(&mut fake, &smoked(target()));
        assert_eq!(report.status, "failed");
        assert_eq!(report.hosts.len(), 1, "o segundo host não pode ser tocado");
        let h = "deploy@app1";
        assert_eq!(fake.ran(h, &format!("ln -sfn 'releases/{OLD}'")), 1, "voltou o link");
        assert_eq!(fake.ran(h, "teste de fumaça"), 1, "a anterior volta só com o /ready");
        assert_eq!(fake.ran(h, "/ready"), 2);
        assert_eq!(fake.ran(h, ".rors-ok'"), 0, "a release que falhou não ganha a marca");
        let error = report.hosts[0].error.as_deref().unwrap();
        assert!(error.contains("testes de fumaça") && error.contains(&format!("voltou para {OLD}")), "{error}");
    }

    #[test]
    fn with_the_proxy_a_release_that_fails_smoke_never_gets_traffic() {
        let mut fake = proxied_fake("127.0.0.1:3001").on("*", "teste de fumaça", false, "falhou");
        let report = deploy(&mut fake, &smoked(proxied()));
        assert_eq!(report.status, "failed");
        let h = "deploy@app1";
        assert_eq!(fake.ran(h, "'http://127.0.0.1:3002/up'"), 1, "na porta nova, antes da troca");
        assert_eq!(fake.ran(h, "rors-proxy switch"), 0, "o proxy não é tocado");
        assert_eq!(fake.ran(h, "sudo -n systemctl disable --now 'loja@3002.service'"), 1, "a nova é desligada");
        assert_eq!(fake.ran(h, "current.tmp"), 0);

        let mut ok = proxied_fake("127.0.0.1:3001");
        assert_eq!(deploy(&mut ok, &smoked(proxied())).status, "passed");
        let log: Vec<&str> = ok.log.iter().filter(|(host, _)| host == h).map(|(_, s)| s.as_str()).collect();
        let at = |needle: &str| log.iter().position(|s| s.contains(needle)).unwrap();
        assert!(at("/ready") < at("teste de fumaça") && at("teste de fumaça") < at("rors-proxy switch"));
    }

    #[test]
    fn rollback_does_not_run_the_smoke_tests() {
        let mut fake = Fake::default().on(
            "*",
            "command -v",
            true,
            &format!("current=/srv/loja/releases/{ID}\nok:{OLD}\nok:{ID}\n"),
        );
        let report = execute(&mut fake, &smoked(target()), None, None, false);
        assert_eq!(report.status, "passed", "{report:#?}");
        assert_eq!(fake.ran("deploy@app1", "teste de fumaça"), 0);
    }

    #[test]
    fn smoke_tests_can_require_an_exact_status_and_a_text_in_the_body() {
        let entry = |e: &str| smoke_entry(e).unwrap();
        assert_eq!(entry("GET /up 200"), Smoke { path: "/up".into(), status: Some(200), text: None });
        assert_eq!(
            entry("GET /products 200 Lista de produtos"),
            Smoke { path: "/products".into(), status: Some(200), text: Some("Lista de produtos".into()) }
        );
        assert_eq!(
            entry("GET /status Tudo certo: 'ok'"),
            Smoke { path: "/status".into(), status: None, text: Some("Tudo certo: 'ok'".into()) }
        );
        assert_eq!(entry("GET /login 302"), Smoke { path: "/login".into(), status: Some(302), text: None });

        let t = Target {
            smoke: vec![
                entry("GET /up"),
                entry("GET /products 200 Lista de produtos"),
                entry("GET /status Tudo certo: 'ok'"),
            ],
            ..target()
        };
        let script = smoke_script(&t, 3000);
        // O teste sem status nem texto continua o de antes.
        assert!(script.contains("curl -fsS -o /dev/null --max-time 10 'http://127.0.0.1:3000/up' || "), "{script}");
        // Com status: o código exato, sem seguir redirecionamentos.
        assert!(
            script.contains("-w '%{http_code}' --max-time 10 --max-filesize 1048576 'http://127.0.0.1:3000/products')"),
            "{script}"
        );
        assert!(
            script.contains(
                r#"[ "$code" = 200 ] || { rm -f "$f"; echo "teste de fumaça falhou: "'GET /products 200 Lista de produtos'" (status $code)"; exit 1; }"#
            ),
            "{script}"
        );
        assert!(script.contains(r#"grep -qF -e 'Lista de produtos' "$f""#), "{script}");
        // Sem status: 2xx ou 3xx; o texto com aspas simples vai escapado.
        assert!(script.contains(r#"case "$code" in 2??|3??) ;;"#), "{script}");
        assert!(script.contains(r#"grep -qF -e 'Tudo certo: '\''ok'\''' "$f""#), "{script}");
        // Cada falha apaga o corpo; cada teste com corpo também, no fim.
        assert_eq!(script.matches(r#"rm -f "$f"; echo"#).count(), 6, "{script}");
        assert_eq!(script.matches(r#"rm -f "$f"; "#).count() + usize::from(script.ends_with(r#"rm -f "$f""#)), 8);
    }

    #[test]
    fn a_dirty_build_is_refused_unless_allowed() {
        assert!(check_clean(false, false, "o projeto").is_ok(), "limpo, segue");
        assert!(check_clean(true, true, "o projeto").is_ok(), "com --allow-dirty, segue");
        assert!(check_clean(false, true, "o projeto").is_ok());
        let err = check_clean(true, false, "o pacote do `rors build`").unwrap_err().to_string();
        assert!(err.starts_with("o pacote do `rors build` tem mudanças não commitadas"), "{err}");
        assert!(err.contains("--allow-dirty") && err.contains("faça o commit"), "diz como seguir: {err}");
    }

    #[test]
    fn smoke_entries_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rors.toml"), "").unwrap();
        let cfg = |text: &str| -> OnpremConfig { toml::from_str::<DeployFile>(text).unwrap().onprem.unwrap() };
        let t = resolve(
            dir.path(),
            "loja",
            cfg("[onprem]\nhosts = [\"a\"]\nsmoke = [\"GET /up\", \"GET /a/b?c=1&d=%20\"]\n"),
        )
        .unwrap();
        let paths: Vec<&str> = t.smoke.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["/up", "/a/b?c=1&d=%20"]);
        assert!(t.smoke.iter().all(|s| s.status.is_none() && s.text.is_none()));
        for bad in [
            "POST /orders",
            "/up",
            "GET up",
            "GET //evil.com/x",
            "GET /a\tb",
            "GET /a'b",
            "GET /up 600",
            "GET /up 099",
            "GET /up 200 ",
            "GET /up  ok",
            "GET /up 200 a\nb",
            "GET /a;rm",
            "GET /a#b",
            "GET /a$(x)",
            "get /up",
            "GET  /up",
        ] {
            let text = format!("[onprem]\nhosts = [\"a\"]\nsmoke = [{}]\n", toml::Value::String(bad.into()));
            let err = format!("{:#}", resolve(dir.path(), "loja", cfg(&text)).unwrap_err());
            assert!(err.contains("smoke") && err.contains("GET /caminho [status] [texto]"), "{bad}: {err}");
        }
        let many: Vec<String> = (0..=MAX_SMOKE).map(|i| format!("\"GET /{i}\"")).collect();
        let text = format!("[onprem]\nhosts = [\"a\"]\nsmoke = [{}]\n", many.join(", "));
        assert!(format!("{:#}", resolve(dir.path(), "loja", cfg(&text)).unwrap_err()).contains("limite"));
    }
}
