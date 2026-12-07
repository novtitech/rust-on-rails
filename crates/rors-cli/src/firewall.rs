//! Firewall e node exporter no `rors deploy onprem --bootstrap` (ADR 0065).
//!
//! `[onprem.firewall]` libera no `ufw` ou no `firewalld` só o SSH e as portas públicas do app, e
//! `[onprem.node_exporter]` instala o node exporter da distribuição com a porta aberta só para as
//! redes do Prometheus. O bootstrap só acrescenta regras: nunca apaga nem troca as que existem.

use std::net::IpAddr;

use anyhow::{Result, bail};
use serde::Deserialize;

use crate::onprem::q;

/// `[onprem.firewall]` de `config/deploy.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirewallConfig {
    /// `ufw` ou `firewalld`: o firewall que a distribuição do host usa.
    pub tool: String,
    /// Porta do `sshd`, sempre liberada antes de ativar o firewall.
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    /// Portas TCP abertas a todos. Padrão: 80 e 443 com `[onprem.proxy]`, senão a `port` do app.
    #[serde(default)]
    pub ports: Option<Vec<u16>>,
    /// Ativa o firewall se estiver inativo (depois de liberar o SSH). Padrão: só avisa.
    #[serde(default)]
    pub activate: bool,
}

/// `[onprem.node_exporter]` de `config/deploy.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeExporterConfig {
    /// Redes (CIDR) que podem ler as métricas: o servidor do Prometheus.
    pub allow_from: Vec<String>,
    /// Porta em que o node exporter da distribuição escuta.
    #[serde(default = "default_node_exporter_port")]
    pub port: u16,
}

fn default_ssh_port() -> u16 {
    22
}

fn default_node_exporter_port() -> u16 {
    9100
}

/// Os firewalls que o bootstrap sabe configurar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Ufw,
    Firewalld,
}

/// `[onprem.firewall]` validado.
#[derive(Debug, Clone)]
pub struct FirewallTarget {
    pub tool: Tool,
    pub ssh_port: u16,
    pub ports: Vec<u16>,
    pub activate: bool,
}

/// `[onprem.node_exporter]` validado; as redes já normalizadas (`ip/prefixo`).
#[derive(Debug, Clone)]
pub struct NodeExporterTarget {
    pub allow_from: Vec<String>,
    pub port: u16,
}

/// Mais regras que isso num bootstrap é sinal de configuração errada.
const MAX_RULES: usize = 32;

/// Valida `[onprem.firewall]` e `[onprem.node_exporter]`. `app_port` é a porta pública do app
/// sem o proxy; `proxy_ports`, as do blue/green, que ficam só no loopback.
pub fn resolve(
    firewall: Option<FirewallConfig>,
    node_exporter: Option<NodeExporterConfig>,
    app_port: u16,
    proxy_ports: Option<[u16; 2]>,
) -> Result<(Option<FirewallTarget>, Option<NodeExporterTarget>)> {
    let firewall = firewall.map(|fw| resolve_firewall(fw, app_port, proxy_ports)).transpose()?;
    let node_exporter = match node_exporter {
        None => None,
        Some(ne) => {
            let Some(fw) = &firewall else {
                bail!(
                    "[onprem.node_exporter] exige [onprem.firewall]: o node exporter da distribuição escuta em todas as interfaces, e só o firewall limita quem lê as métricas do host"
                );
            };
            Some(resolve_node_exporter(ne, fw)?)
        }
    };
    Ok((firewall, node_exporter))
}

fn resolve_firewall(fw: FirewallConfig, app_port: u16, proxy_ports: Option<[u16; 2]>) -> Result<FirewallTarget> {
    let tool = match fw.tool.as_str() {
        "ufw" => Tool::Ufw,
        "firewalld" => Tool::Firewalld,
        other => bail!(
            "[onprem.firewall] tool = \"{other}\" não é suportado: use \"ufw\" (Debian, Ubuntu) ou \"firewalld\" (Fedora, RHEL)"
        ),
    };
    if fw.ssh_port == 0 {
        bail!("[onprem.firewall] ssh_port não pode ser 0");
    }
    let mut ports = fw.ports.unwrap_or_else(|| if proxy_ports.is_some() { vec![80, 443] } else { vec![app_port] });
    ports.sort_unstable();
    ports.dedup();
    if ports.contains(&0) {
        bail!("[onprem.firewall] ports não pode ter a porta 0");
    }
    if ports.len() > MAX_RULES {
        bail!("[onprem.firewall] ports tem {} portas; o limite é {MAX_RULES}", ports.len());
    }
    if let Some(p) = proxy_ports.and_then(|pp| pp.into_iter().find(|p| ports.contains(p))) {
        bail!(
            "[onprem.firewall] ports não pode abrir a porta {p}: com [onprem.proxy], as portas do blue/green ficam só no loopback e o tráfego entra pelo rors-proxy (80 e 443)"
        );
    }
    ports.retain(|p| *p != fw.ssh_port);
    Ok(FirewallTarget { tool, ssh_port: fw.ssh_port, ports, activate: fw.activate })
}

fn resolve_node_exporter(ne: NodeExporterConfig, fw: &FirewallTarget) -> Result<NodeExporterTarget> {
    if ne.port == 0 {
        bail!("[onprem.node_exporter] port não pode ser 0");
    }
    // O pacote escuta na 9100 se não foi configurado à mão: ela também nunca abre a todos.
    if let Some(p) =
        [ne.port, default_node_exporter_port()].into_iter().find(|p| *p == fw.ssh_port || fw.ports.contains(p))
    {
        bail!(
            "[onprem.node_exporter]: a porta {p} também está aberta a todos em [onprem.firewall]: as métricas do host ficariam públicas"
        );
    }
    if ne.allow_from.is_empty() {
        bail!("[onprem.node_exporter] allow_from está vazio: liste as redes do Prometheus, como [\"10.0.0.5/32\"]");
    }
    if ne.allow_from.len() > MAX_RULES {
        bail!("[onprem.node_exporter] allow_from tem {} redes; o limite é {MAX_RULES}", ne.allow_from.len());
    }
    let mut allow_from = ne.allow_from.iter().map(|n| cidr(n)).collect::<Result<Vec<_>>>()?;
    allow_from.sort();
    allow_from.dedup();
    Ok(NodeExporterTarget { allow_from, port: ne.port })
}

/// Menor prefixo aceito em `allow_from`: uma rede maior que isso é, na prática, a internet.
const MIN_PREFIX_V4: u8 = 8;
const MIN_PREFIX_V6: u8 = 32;

/// `ip` ou `ip/prefixo`, normalizado para a rede (`10.0.0.5/8` vira `10.0.0.0/8`). Recusa redes
/// mais amplas que `/8` (IPv4) ou `/32` (IPv6), que abririam as métricas a quase todos, e
/// IPv4 escrito como IPv6 (`::ffff:…`), que o firewall trataria à parte.
fn cidr(net: &str) -> Result<String> {
    let invalid = || {
        anyhow::anyhow!(
            "[onprem.node_exporter] allow_from: `{net}` não é uma rede: use `ip` ou `ip/prefixo`, como \"10.0.0.5/32\" ou \"fd00::/64\""
        )
    };
    let (ip, prefix) = net.split_once('/').map_or((net, None), |(ip, p)| (ip, Some(p)));
    let ip: IpAddr = ip.parse().map_err(|_| invalid())?;
    let (max, min) = if ip.is_ipv4() { (32, MIN_PREFIX_V4) } else { (128, MIN_PREFIX_V6) };
    let prefix = match prefix {
        None => max,
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => p.parse::<u8>().map_err(|_| invalid())?,
        Some(_) => return Err(invalid()),
    };
    if prefix > max {
        return Err(invalid());
    }
    if prefix < min {
        bail!(
            "[onprem.node_exporter] allow_from: `{net}` é amplo demais (o mínimo é /{min}) e abriria as métricas do host a quase toda a internet; liste só as redes do Prometheus"
        );
    }
    let network = match ip {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0);
            IpAddr::from(std::net::Ipv4Addr::from(u32::from(v4) & mask))
        }
        IpAddr::V6(v6) => {
            if v6.to_ipv4_mapped().is_some() {
                bail!("[onprem.node_exporter] allow_from: `{net}` é IPv4 escrito como IPv6; escreva o IPv4 direto");
            }
            let mask = u128::MAX.checked_shl(u32::from(128 - prefix)).unwrap_or(0);
            IpAddr::from(std::net::Ipv6Addr::from(u128::from(v6) & mask))
        }
    };
    Ok(format!("{network}/{prefix}"))
}

/// A política de firewall em texto canônico: o `--accept-firewall` aceita o SHA-256 dela.
pub fn policy(fw: &FirewallTarget, ne: Option<&NodeExporterTarget>) -> String {
    let tool = match fw.tool {
        Tool::Ufw => "ufw",
        Tool::Firewalld => "firewalld",
    };
    let ports: Vec<String> = fw.ports.iter().map(u16::to_string).collect();
    let mut text = format!(
        "tool = {tool}\nssh_port = {}\nports abertas a todos = {}\nactivate = {}\n",
        fw.ssh_port,
        ports.join(", "),
        fw.activate
    );
    if let Some(ne) = ne {
        text.push_str(&format!("node exporter: porta {} só para {}\n", ne.port, ne.allow_from.join(", ")));
    }
    text
}

/// SHA-256 de [`policy`].
pub fn policy_digest(policy: &str) -> String {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(policy.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// O começo do script de root, antes de qualquer mudança no host: confere a porta da conexão
/// SSH do bootstrap (`$1`, porque o `sudo` apaga o `SSH_CONNECTION`) contra `ssh_port`.
pub fn preflight(fw: &FirewallTarget) -> String {
    let ssh = fw.ssh_port;
    let mut s = format!(
        "if [ -n \"${{1:-}}\" ] && [ \"$1\" != {ssh} ]; then echo \"firewall: esta conexão SSH usa a porta $1, mas [onprem.firewall] ssh_port = {ssh}: ajuste ssh_port para não perder o acesso\"; exit 3; fi\n"
    );
    if fw.activate {
        s.push_str(
            "if [ -z \"${1:-}\" ]; then echo \"firewall: a porta da conexão SSH não chegou (SSH_CONNECTION vazio); sem ela, ativar o firewall poderia cortar o acesso\"; exit 3; fi\n",
        );
    }
    s
}

/// O trecho do script de root que configura o firewall e, se pedido, o node exporter. Define
/// `fwon=1` quando o firewall fica ativo.
pub fn script(fw: &FirewallTarget, ne: Option<&NodeExporterTarget>) -> String {
    let mut s = String::from("fwon=0\n");
    let mut open: Vec<(u16, String)> = vec![(fw.ssh_port, format!("{}/tcp (ssh)", fw.ssh_port))];
    open.extend(fw.ports.iter().map(|p| (*p, format!("{p}/tcp"))));
    match fw.tool {
        Tool::Ufw => ufw(&mut s, fw, &open, ne),
        Tool::Firewalld => firewalld(&mut s, fw, &open, ne),
    }
    if let Some(ne) = ne {
        node_exporter(&mut s, ne);
    }
    s
}

fn ufw(s: &mut String, fw: &FirewallTarget, open: &[(u16, String)], ne: Option<&NodeExporterTarget>) {
    s.push_str(
        "command -v ufw >/dev/null 2>&1 || { echo \"firewall: o ufw não está instalado (apt-get install ufw), ou use tool = \\\"firewalld\\\"\"; exit 3; }\n\
         fwrule() {\n\
         \x20 d=$1; shift\n\
         \x20 out=$(LC_ALL=C ufw \"$@\" 2>&1) || { echo \"firewall: ufw $* falhou: $out\"; exit 3; }\n\
         \x20 case \"$out\" in *Skipping*) echo \"manter   firewall $d\";; *) echo \"criar    firewall $d\";; esac\n\
         }\n",
    );
    for (port, label) in open {
        s.push_str(&format!("fwrule {} allow {port}/tcp\n", q(label)));
    }
    if let Some(ne) = ne {
        for net in &ne.allow_from {
            let label = format!("{}/tcp de {net} (node exporter)", ne.port);
            s.push_str(&format!("fwrule {} allow from {} to any port {} proto tcp\n", q(&label), q(net), ne.port));
        }
    }
    s.push_str(
        "if LC_ALL=C ufw status | grep -q '^Status: active'; then fwon=1; echo \"manter   firewall ativo (ufw)\"\n",
    );
    if fw.activate {
        s.push_str("else LC_ALL=C ufw --force enable >/dev/null; fwon=1; echo \"ativar   firewall (ufw)\"\n");
    } else {
        s.push_str("else echo \"aviso    firewall inativo: as regras estão prontas; ative com ufw enable ou activate = true\"\n");
    }
    s.push_str("fi\nfwdeny=0\n");
    s.push_str(
        "if LC_ALL=C ufw status verbose | grep -Eq 'Default: (deny|reject) \\(incoming\\)'; then fwdeny=1; \
         elif [ \"$fwon\" = 1 ]; then echo \"aviso    o ufw aceita conexões de entrada por padrão: ufw default deny incoming\"; fi\n",
    );
    if let Some(ne) = ne {
        // Uma regra antiga que já abre a porta a todos anularia o `allow_from`.
        s.push_str(&format!(
            "if LC_ALL=C ufw status | grep -Eq '^{port}(/tcp)?([[:space:]]+\\(v6\\))?[[:space:]]+ALLOW[[:space:]]+(IN[[:space:]]+)?Anywhere'; then echo \"firewall: a porta {port} já está aberta a todos no ufw (ufw status): remova a regra antes do node exporter\"; exit 3; fi\n",
            port = ne.port
        ));
    }
}

fn firewalld(s: &mut String, fw: &FirewallTarget, open: &[(u16, String)], ne: Option<&NodeExporterTarget>) {
    // Com o serviço rodando, cada regra entra no runtime e na configuração permanente, sem
    // `--reload` (que descartaria as regras só de runtime de quem administra). Parado, entra na
    // permanente pelo modo offline.
    s.push_str(
        "command -v firewall-cmd >/dev/null 2>&1 || { echo \"firewall: o firewalld não está instalado (dnf install firewalld), ou use tool = \\\"ufw\\\"\"; exit 3; }\n\
         if LC_ALL=C firewall-cmd --state 2>/dev/null | grep -qx running; then fwon=1; fwq() { firewall-cmd --permanent \"$@\"; }; fwz=$(firewall-cmd --get-default-zone)\n\
         else command -v firewall-offline-cmd >/dev/null 2>&1 || { echo \"firewall: o firewalld está parado e falta o firewall-offline-cmd\"; exit 3; }; fwq() { firewall-offline-cmd \"$@\"; }; fwz=$(firewall-offline-cmd --get-default-zone); fi\n\
         fwadd() {\n\
         \x20 d=$1; kind=$2; rule=$3; new=0\n\
         \x20 if ! fwq --query-$kind=\"$rule\" >/dev/null 2>&1; then\n\
         \x20   out=$(fwq --add-$kind=\"$rule\" 2>&1) || { echo \"firewall: firewalld --add-$kind falhou: $out\"; exit 3; }; new=1\n\
         \x20 fi\n\
         \x20 if [ \"$fwon\" = 1 ] && ! firewall-cmd --query-$kind=\"$rule\" >/dev/null 2>&1; then\n\
         \x20   out=$(firewall-cmd --add-$kind=\"$rule\" 2>&1) || { echo \"firewall: firewalld --add-$kind falhou: $out\"; exit 3; }; new=1\n\
         \x20 fi\n\
         \x20 if [ \"$new\" = 1 ]; then echo \"criar    firewall $d\"; else echo \"manter   firewall $d\"; fi\n\
         }\n",
    );
    for (port, label) in open {
        s.push_str(&format!("fwadd {} port {}\n", q(label), q(&format!("{port}/tcp"))));
    }
    if let Some(ne) = ne {
        // Uma regra antiga que já abre a porta a todos anularia o `allow_from`.
        s.push_str(&format!(
            "if fwq --query-port={port}/tcp >/dev/null 2>&1; then echo \"firewall: a porta {port} já está aberta a todos na zona $fwz: remova-a (firewall-cmd --permanent --remove-port={port}/tcp) antes do node exporter\"; exit 3; fi\n",
            port = ne.port
        ));
        for net in &ne.allow_from {
            let family = if net.contains(':') { "ipv6" } else { "ipv4" };
            let rule = format!(
                "rule family=\"{family}\" source address=\"{net}\" port port=\"{}\" protocol=\"tcp\" accept",
                ne.port
            );
            let label = format!("{}/tcp de {net} (node exporter)", ne.port);
            s.push_str(&format!("fwadd {} rich-rule {}\n", q(&label), q(&rule)));
        }
    }
    s.push_str("if [ \"$fwon\" = 1 ]; then echo \"manter   firewall ativo (firewalld)\"\n");
    if fw.activate {
        s.push_str(
            "else systemctl enable --now firewalld >/dev/null; fwon=1; echo \"ativar   firewall (firewalld)\"\n",
        );
    } else {
        s.push_str(
            "else echo \"aviso    firewall inativo: as regras estão prontas; ative com systemctl enable --now firewalld ou activate = true\"\n",
        );
    }
    // A zona padrão com alvo ACCEPT aceita tudo: as regras não limitam nada.
    s.push_str(
        "fi\nfwdeny=1\n\
         if [ \"$(fwq --zone=\"$fwz\" --get-target 2>/dev/null)\" = ACCEPT ]; then fwdeny=0; echo \"aviso    a zona $fwz do firewalld aceita tudo (target ACCEPT): use uma zona como public\"; fi\n",
    );
}

fn node_exporter(s: &mut String, ne: &NodeExporterTarget) {
    s.push_str(&format!(
        "if [ \"$fwon\" != 1 ]; then echo \"o node exporter escuta em todas as interfaces: ative o firewall antes (activate = true em [onprem.firewall])\"; exit 3; fi\n\
         if [ \"$fwdeny\" != 1 ]; then echo \"o firewall aceita conexões de entrada por padrão, e o node exporter ficaria público: negue a entrada por padrão antes\"; exit 3; fi\n\
         ne=\n\
         for u in prometheus-node-exporter.service node_exporter.service node-exporter.service; do\n\
         \x20 if systemctl cat \"$u\" >/dev/null 2>&1; then ne=$u; break; fi\n\
         done\n\
         if [ -n \"$ne\" ]; then echo \"manter   $ne\"\n\
         elif command -v apt-get >/dev/null 2>&1; then\n\
         \x20 out=$(DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends prometheus-node-exporter 2>&1) || {{ echo \"apt-get install prometheus-node-exporter falhou:\"; printf '%s\\n' \"$out\" | tail -n 5; exit 3; }}\n\
         \x20 ne=prometheus-node-exporter.service; echo \"instalar prometheus-node-exporter (porta {port}, só para as redes de allow_from)\"\n\
         else echo \"o node exporter não está instalado, e o --bootstrap só o instala com apt-get: instale o pacote da distribuição (por exemplo, dnf install golang-github-prometheus-node-exporter) e rode o --bootstrap de novo\"; exit 3; fi\n\
         systemctl enable --now \"$ne\" >/dev/null; echo \"habilitar $ne\"\n",
        port = ne.port
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fw(tool: &str) -> FirewallConfig {
        FirewallConfig { tool: tool.into(), ssh_port: 22, ports: None, activate: false }
    }

    fn ne(nets: &[&str]) -> NodeExporterConfig {
        NodeExporterConfig { allow_from: nets.iter().map(|n| (*n).to_owned()).collect(), port: 9100 }
    }

    #[test]
    fn the_public_ports_default_to_the_proxy_or_the_app_port() {
        let (fw_t, _) = resolve(Some(fw("ufw")), None, 3000, None).unwrap();
        assert_eq!(fw_t.unwrap().ports, vec![3000]);
        let (fw_t, _) = resolve(Some(fw("firewalld")), None, 3000, Some([3001, 3002])).unwrap();
        let fw_t = fw_t.unwrap();
        assert_eq!((fw_t.tool, fw_t.ports), (Tool::Firewalld, vec![80, 443]));
        let custom = FirewallConfig { ports: Some(vec![443, 22, 443, 80]), ..fw("ufw") };
        assert_eq!(resolve(Some(custom), None, 3000, None).unwrap().0.unwrap().ports, vec![80, 443]);
    }

    #[test]
    fn unsafe_firewall_and_node_exporter_configs_are_refused() {
        let err = |fw: Option<FirewallConfig>, ne: Option<NodeExporterConfig>, proxy: Option<[u16; 2]>| {
            resolve(fw, ne, 3000, proxy).unwrap_err().to_string()
        };
        assert!(err(Some(fw("iptables")), None, None).contains("não é suportado"));
        assert!(err(Some(FirewallConfig { ssh_port: 0, ..fw("ufw") }), None, None).contains("ssh_port"));
        let open_slot = FirewallConfig { ports: Some(vec![443, 3001]), ..fw("ufw") };
        assert!(err(Some(open_slot), None, Some([3001, 3002])).contains("só no loopback"));
        assert!(err(None, Some(ne(&["10.0.0.5"])), None).contains("exige [onprem.firewall]"));
        assert!(err(Some(fw("ufw")), Some(ne(&[])), None).contains("allow_from está vazio"));
        for wide in ["0.0.0.0/0", "::/0", "0.0.0.0/1", "128.0.0.0/1", "::/1", "10.0.0.0/7", "fd00::/31"] {
            assert!(err(Some(fw("ufw")), Some(ne(&[wide])), None).contains("amplo demais"), "{wide}");
        }
        assert!(err(Some(fw("ufw")), Some(ne(&["::ffff:10.0.0.5"])), None).contains("IPv4 escrito como IPv6"));
        // A 9100 do pacote nunca abre a todos, mesmo com outra `port` declarada.
        let moved = NodeExporterConfig { port: 9200, ..ne(&["10.0.0.5"]) };
        let open_9100 = FirewallConfig { ports: Some(vec![443, 9100]), ..fw("ufw") };
        assert!(err(Some(open_9100), Some(moved), None).contains("a porta 9100"));
        for bad in ["10.0.0.5/33", "fd00::/129", "10.0.0.5/", "10.0.0.5/+8", "rede", "10.0.0.5/8 ; reboot"] {
            assert!(err(Some(fw("ufw")), Some(ne(&[bad])), None).contains("não é uma rede"), "{bad}");
        }
        let public = NodeExporterConfig { port: 3000, ..ne(&["10.0.0.5"]) };
        assert!(err(Some(fw("ufw")), Some(public), None).contains("ficariam públicas"));
        let (_, ne_t) = resolve(Some(fw("ufw")), Some(ne(&["10.0.0.5", "fd00::/64"])), 3000, None).unwrap();
        assert_eq!(ne_t.unwrap().allow_from, vec!["10.0.0.5/32", "fd00::/64"]);
        // Normalizadas para a rede, em ordem e sem repetição.
        let (_, ne_t) =
            resolve(Some(fw("ufw")), Some(ne(&["10.9.8.7/8", "10.0.0.0/8", "fd00::1/64"])), 3000, None).unwrap();
        assert_eq!(ne_t.unwrap().allow_from, vec!["10.0.0.0/8", "fd00::/64"]);
    }

    #[test]
    fn ufw_allows_ssh_first_and_activates_only_when_asked() {
        let (fw_t, ne_t) = resolve(
            Some(FirewallConfig { activate: true, ..fw("ufw") }),
            Some(ne(&["10.0.0.5"])),
            3000,
            Some([3001, 3002]),
        )
        .unwrap();
        let s = script(&fw_t.unwrap(), ne_t.as_ref());
        let ssh = s.find("fwrule '22/tcp (ssh)' allow 22/tcp").expect("ssh liberado");
        let enable = s.find("ufw --force enable").expect("ativa");
        assert!(ssh < enable, "o SSH é liberado antes de ativar o firewall");
        assert!(s.contains("fwrule '80/tcp' allow 80/tcp") && s.contains("fwrule '443/tcp' allow 443/tcp"));
        assert!(s.contains("allow from '10.0.0.5/32' to any port 9100 proto tcp"));
        assert!(!s.contains("allow 9100"), "o node exporter nunca é aberto a todos");
        assert!(!s.contains("3001"), "as portas do blue/green ficam no loopback");
        let node = s.find("prometheus-node-exporter.service node_exporter").unwrap();
        assert!(enable < node, "o node exporter só depois do firewall ativo");
        assert!(s.contains("if [ \"$fwon\" != 1 ]; then echo \"o node exporter escuta em todas as interfaces"));
        let passive = script(&resolve(Some(fw("ufw")), None, 3000, None).unwrap().0.unwrap(), None);
        assert!(!passive.contains("--force enable") && passive.contains("aviso    firewall inativo"));
        assert!(!passive.contains("apt-get install -y"), "sem [onprem.node_exporter], nada é instalado");
    }

    #[test]
    fn firewalld_uses_permanent_rules_and_rich_rules_for_the_metrics() {
        let (fw_t, ne_t) =
            resolve(Some(FirewallConfig { activate: true, ..fw("firewalld") }), Some(ne(&["fd00::/64"])), 3000, None)
                .unwrap();
        let s = script(&fw_t.unwrap(), ne_t.as_ref());
        assert!(s.contains("fwq() { firewall-cmd --permanent \"$@\"; }") && s.contains("firewall-offline-cmd \"$@\""));
        assert!(s.contains("fwadd '22/tcp (ssh)' port '22/tcp'") && s.contains("fwadd '3000/tcp' port '3000/tcp'"));
        assert!(s.contains(
            "'rule family=\"ipv6\" source address=\"fd00::/64\" port port=\"9100\" protocol=\"tcp\" accept'"
        ));
        assert!(!s.contains("--reload"), "o reload descartaria as regras só de runtime de quem administra");
        assert!(s.contains("firewall-cmd --query-$kind=") && s.contains("firewall-cmd --add-$kind="), "runtime também");
        assert!(s.contains("systemctl enable --now firewalld"));
        assert!(s.find("fwadd '22/tcp").unwrap() < s.find("systemctl enable --now firewalld").unwrap());
    }

    /// Roda `script` com `ufw`, `firewall-cmd`, `systemctl` e `apt-get` falsos, que guardam o
    /// estado em `state/` e registram cada chamada em `log`.
    #[cfg(unix)]
    fn run_with_fakes(dir: &std::path::Path, script: &str, port: &str) -> (bool, String, String) {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let fakes = [
            (
                "ufw",
                "echo \"ufw $*\" >> \"$LOG\"\ncase \"$1\" in\n\
                 status) if [ -f \"$ST/active\" ]; then echo 'Status: active'; else echo 'Status: inactive'; fi\n\
                 \x20 if [ -f \"$ST/allow_in\" ]; then echo 'Default: allow (incoming), allow (outgoing)'; else echo 'Default: deny (incoming), allow (outgoing)'; fi\n\
                 \x20 if [ -f \"$ST/open9100\" ]; then echo '9100/tcp                   ALLOW       Anywhere'; fi;;\n\
                 --force) touch \"$ST/active\";;\n\
                 allow) k=$(echo \"$*\" | tr ' /:' '___'); if [ -f \"$ST/$k\" ]; then echo 'Skipping adding existing rule'; else touch \"$ST/$k\"; echo 'Rule added'; fi;;\n\
                 esac\n",
            ),
            (
                "firewall-cmd",
                "echo \"firewall-cmd $*\" >> \"$LOG\"\n[ \"$1\" = --permanent ] && shift\ncase \"$1\" in --zone=*) shift;; esac\ncase \"$1\" in\n\
                 --get-default-zone) echo public;;\n\
                 --get-target) if [ -f \"$ST/accept\" ]; then echo ACCEPT; else echo default; fi;;\n\
                 --state) [ -f \"$ST/active\" ] && echo running || { echo 'not running'; exit 252; };;\n\
                 --query-*) k=$(echo \"${1#--query-}\" | tr -c 'a-z0-9' '_'); [ -f \"$ST/$k\" ];;\n\
                 --add-*) k=$(echo \"${1#--add-}\" | tr -c 'a-z0-9' '_'); touch \"$ST/$k\";;\n\
                 esac\n",
            ),
            ("firewall-offline-cmd", "echo \"offline $*\" >> \"$LOG\"\nexec firewall-cmd \"$@\"\n"),
            (
                "systemctl",
                "echo \"systemctl $*\" >> \"$LOG\"\ncase \"$1\" in\n\
                 cat) [ -f \"$ST/ne\" ];;\n\
                 enable) [ \"$3\" = firewalld ] && touch \"$ST/active\"; true;;\n\
                 esac\n",
            ),
            ("apt-get", "echo \"apt-get $*\" >> \"$LOG\"\ntouch \"$ST/ne\"\n"),
        ];
        for (name, body) in fakes {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = std::process::Command::new("sh")
            .args(["-eu", "-c", script, "rors-bootstrap", port])
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("LOG", dir.join("log"))
            .env("ST", dir.join("state"))
            .output()
            .unwrap();
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), log)
    }

    #[cfg(unix)]
    #[test]
    fn the_script_runs_twice_without_changes_and_opens_ssh_before_activating() {
        for tool in ["ufw", "firewalld"] {
            let dir = tempfile::tempdir().unwrap();
            let (fw_t, ne_t) = resolve(
                Some(FirewallConfig { activate: true, ..fw(tool) }),
                Some(ne(&["10.0.0.5"])),
                3000,
                Some([3001, 3002]),
            )
            .unwrap();
            let s = script(&fw_t.unwrap(), ne_t.as_ref());
            let (ok, first, log) = run_with_fakes(dir.path(), &s, "22");
            assert!(ok, "{tool}: {first}\n{log}");
            for line in [
                "criar    firewall 22/tcp (ssh)",
                "criar    firewall 443/tcp",
                "ativar   firewall",
                "instalar prometheus-node-exporter",
            ] {
                assert!(first.contains(line), "{tool}: falta `{line}`:\n{first}");
            }
            let ssh = log.find("22/tcp").unwrap();
            let activate = log.find("--force enable").or_else(|| log.find("enable --now firewalld")).unwrap();
            assert!(ssh < activate, "{tool}: o SSH é liberado antes de ativar:\n{log}");
            assert!(log.find("apt-get").unwrap() > activate, "{tool}: o node exporter só com o firewall ativo");

            let (ok, second, _) = run_with_fakes(dir.path(), &s, "22");
            assert!(ok, "{tool}: {second}");
            assert!(
                second.lines().all(|l| l.starts_with("manter") || l.starts_with("habilitar")),
                "{tool}: a segunda execução não muda nada:\n{second}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_node_exporter_is_refused_while_the_firewall_is_inactive() {
        let dir = tempfile::tempdir().unwrap();
        let (fw_t, ne_t) = resolve(Some(fw("ufw")), Some(ne(&["10.0.0.5"])), 3000, None).unwrap();
        let (ok, out, log) = run_with_fakes(dir.path(), &script(&fw_t.unwrap(), ne_t.as_ref()), "");
        assert!(!ok, "{out}");
        assert!(out.contains("aviso    firewall inativo") && out.contains("ative o firewall antes"), "{out}");
        assert!(!log.contains("apt-get") && !log.contains("--force enable"), "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn a_different_ssh_port_stops_before_any_rule() {
        let dir = tempfile::tempdir().unwrap();
        let fw_t = resolve(Some(FirewallConfig { activate: true, ..fw("ufw") }), None, 3000, None).unwrap().0.unwrap();
        let full = format!("{}{}", preflight(&fw_t), script(&fw_t, None));
        let (ok, out, log) = run_with_fakes(dir.path(), &full, "2222");
        assert!(!ok && out.contains("usa a porta 2222, mas [onprem.firewall] ssh_port = 22"), "{out}");
        assert!(log.is_empty(), "nenhuma regra e nenhuma ativação: {log}");
        // Sem a porta da conexão, ativar é recusado; sem `activate`, as regras podem ir.
        let (ok, out, log) = run_with_fakes(dir.path(), &full, "");
        assert!(!ok && out.contains("SSH_CONNECTION vazio") && log.is_empty(), "{out}");
        let passive = resolve(Some(fw("ufw")), None, 3000, None).unwrap().0.unwrap();
        let (ok, out, _) =
            run_with_fakes(dir.path(), &format!("{}{}", preflight(&passive), script(&passive, None)), "");
        assert!(ok, "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn the_node_exporter_needs_incoming_denied_and_its_port_closed_to_everyone() {
        let cases: [(&str, &str, &str); 3] = [
            ("ufw", "allow_in", "aceita conexões de entrada por padrão"),
            ("ufw", "open9100", "já está aberta a todos no ufw"),
            ("firewalld", "accept", "aceita conexões de entrada por padrão"),
        ];
        for (tool, state, expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("state")).unwrap();
            std::fs::write(dir.path().join("state").join(state), "").unwrap();
            let (fw_t, ne_t) =
                resolve(Some(FirewallConfig { activate: true, ..fw(tool) }), Some(ne(&["10.0.0.5"])), 3000, None)
                    .unwrap();
            let (ok, out, log) = run_with_fakes(dir.path(), &script(&fw_t.unwrap(), ne_t.as_ref()), "22");
            assert!(!ok && out.contains(expected), "{tool}/{state}: {out}");
            assert!(!log.contains("apt-get") && !log.contains("systemctl enable --now prometheus"), "{tool}: {log}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_scripts_are_valid_shell() {
        for tool in ["ufw", "firewalld"] {
            for activate in [false, true] {
                let (fw_t, ne_t) = resolve(
                    Some(FirewallConfig { activate, ..fw(tool) }),
                    Some(ne(&["10.0.0.0/8", "fd00::1"])),
                    3000,
                    None,
                )
                .unwrap();
                let s = script(&fw_t.unwrap(), ne_t.as_ref());
                let out = std::process::Command::new("sh").args(["-n", "-c", &s]).output().unwrap();
                assert!(out.status.success(), "{}\n{s}", String::from_utf8_lossy(&out.stderr));
                assert!(!s.contains('`'), "nada de crase: no shell, vira substituição de comando");
            }
        }
    }
}
