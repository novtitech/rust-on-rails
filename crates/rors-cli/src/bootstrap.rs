//! `rors deploy onprem --bootstrap`: prepara cada host para o primeiro deploy (ADR 0058).
//!
//! Conecta com um usuário administrador (`--admin`, root ou com `sudo -n`) e roda, como root,
//! um script idempotente que cria o usuário de sistema do app, as pastas de releases (do
//! usuário do deploy), `/etc/<app>/env` vazio, as unidades systemd que faltam e a regra do
//! sudoers (conferida por `visudo -c`), e habilita o serviço.
//!
//! O repositório e o usuário do deploy são tratados como menos confiáveis que o root:
//!
//! - só vão para o host as unidades com os nomes que o `rors generate systemd` gera, dentro do
//!   próprio script (sem `tar`, sem links), e só com o conteúdo gerado, salvo `--accept-units`;
//! - nada existente é sobrescrito, nem tem dono ou modo trocado: pastas são criadas com
//!   `mkdir -m` e `chown -h`, e um link no lugar de uma pasta ou arquivo é recusado;
//! - caminhos e nomes de sistema (`/etc`, `/usr`, `root`, `postgres`…) são recusados.

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context as _, Result, bail};

use crate::onprem::{DeployReport, HostReport, Remote, StepReport, Target, printable, q, tail};

/// Opções do `--bootstrap`.
#[derive(Debug, Clone)]
pub struct BootstrapOpts {
    /// Usuário administrador do ssh (root ou com `sudo -n`).
    pub admin: String,
    /// Mostra o script e as unidades de cada host sem conectar.
    pub dry_run: bool,
    /// Instala unidades de `deploy/systemd/` diferentes das geradas, desde que o SHA-256 delas
    /// seja este, o mostrado pelo `--dry-run` (o aceite vale só para o conteúdo revisado).
    pub accept_units: Option<String>,
    /// Aplica `[onprem.firewall]` e `[onprem.node_exporter]` só se o SHA-256 da política for
    /// este, o mostrado pelo `--dry-run`: o repositório não muda o firewall do host sozinho.
    pub accept_firewall: Option<String>,
    pub json: bool,
}

/// Um host a preparar: o destino do ssh do administrador e o usuário do deploy.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    /// O host como está em `[onprem] hosts`.
    host: String,
    /// `<admin>@<host>`.
    ssh: String,
    deploy_user: String,
}

/// Contas de sistema comuns: o app nunca reaproveita uma delas.
const RESERVED_USERS: &[&str] = &[
    "root",
    "daemon",
    "bin",
    "sys",
    "sync",
    "games",
    "man",
    "lp",
    "mail",
    "news",
    "uucp",
    "proxy",
    "www-data",
    "backup",
    "list",
    "irc",
    "gnats",
    "nobody",
    "nogroup",
    "sshd",
    "messagebus",
    "postgres",
    "mysql",
    "redis",
    "nginx",
    "apache",
    "caddy",
    "admin",
    "ubuntu",
    "debian",
    "ec2-user",
    "adm",
    "sudo",
    "wheel",
    "systemd",
    "rors-proxy",
    "docker",
    "operator",
    "halt",
    "shutdown",
    "ftp",
    "polkitd",
    "tss",
    "dnsmasq",
    "chrony",
    "ntp",
];

/// Primeiro nível de caminhos de sistema: o root nunca entrega uma pasta dessas ao deploy.
const SYSTEM_DIRS: &[&str] = &[
    "etc", "usr", "bin", "sbin", "lib", "lib32", "lib64", "libx32", "boot", "root", "home", "var", "proc", "sys",
    "dev", "run", "tmp",
];

/// `deploy@app1` com `--admin root` → `root@app1`, e o usuário do deploy `deploy`.
fn plan(host: &str, admin: &str, app: &str) -> Result<Plan> {
    let Some((user, name)) = host.split_once('@') else {
        bail!(
            "o --bootstrap precisa saber o usuário do deploy: escreva `{host}` como `usuario@{host}` em [onprem] hosts"
        );
    };
    let ssh = format!("{admin}@{name}");
    crate::onprem::validate_host(&ssh).context("--admin")?;
    if user == "root" || user == app {
        bail!("o usuário do deploy (`{user}`, em [onprem] hosts) não pode ser root nem o usuário do app `{app}`");
    }
    Ok(Plan { host: host.to_owned(), ssh, deploy_user: user.to_owned() })
}

/// O app vira usuário de sistema e `/etc/<app>`: nome válido para `useradd` e fora das contas
/// de sistema conhecidas.
fn check_app_name(app: &str) -> Result<()> {
    let valid = app.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && app.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && app.len() <= 32;
    if !valid {
        bail!(
            "o nome do pacote `{app}` vira usuário de sistema no --bootstrap: use só minúsculas, dígitos, `_` e `-`, começando por letra, com até 32 caracteres"
        );
    }
    if RESERVED_USERS.contains(&app) || app.starts_with("systemd-") {
        bail!("o nome do pacote `{app}` é o de uma conta de sistema: o --bootstrap não o usa como usuário do app");
    }
    Ok(())
}

/// `<path>` com dois níveis ou mais e fora das pastas de sistema (`/srv/loja`, `/opt/loja`).
fn check_install_path(path: &str) -> Result<()> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let system = parts.first().is_some_and(|first| SYSTEM_DIRS.contains(first));
    if parts.len() < 2 || system {
        bail!(
            "[onprem] path `{path}` não serve para o --bootstrap: o root entregaria essa pasta ao usuário do deploy. Use uma pasta própria do app, como /srv/<app> ou /opt/<app>"
        );
    }
    Ok(())
}

/// Uma unidade a instalar e se o conteúdo é o gerado.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unit {
    name: String,
    content: String,
    generated: bool,
}

/// As unidades de `deploy/systemd/` com os nomes que o `rors generate systemd` gera para este
/// alvo. Outros arquivos da pasta não vão para o host.
fn units(root: &Path, t: &Target) -> Result<Vec<Unit>> {
    let dir = root.join("deploy/systemd");
    if !dir.is_dir() {
        bail!("deploy/systemd/ não encontrado: gere as unidades com `rors generate systemd` antes");
    }
    let ports = t.proxy.as_ref().map(|px| px.ports);
    let mut out = Vec::new();
    for (name, expected) in crate::deploy::systemd_units(&t.app, &t.path, ports, &t.workers) {
        let file = dir.join(&name);
        let Ok(meta) = fs::symlink_metadata(&file) else { continue };
        if !meta.is_file() {
            bail!("deploy/systemd/{name} não é um arquivo comum (link?): recusado");
        }
        let content = fs::read_to_string(&file).with_context(|| format!("lendo deploy/systemd/{name}"))?;
        // Sequências de controle (ANSI, `\r`) esconderiam linhas de quem revisa no terminal.
        if content.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            bail!("deploy/systemd/{name} tem caracteres de controle: recusado");
        }
        let generated = directives(&content) == directives(&expected);
        out.push(Unit { name, content, generated });
    }
    let main = [format!("{}.service", t.app), format!("{}@.service", t.app)];
    if !out.iter().any(|u| main.contains(&u.name)) {
        bail!(
            "deploy/systemd/{} não encontrado: gere as unidades com `rors generate systemd`{}",
            main.first().map_or("", String::as_str),
            if t.proxy.is_some() { " --proxy-ports <a>,<b>" } else { "" }
        );
    }
    Ok(out)
}

/// As linhas que o systemd interpreta: sem comentários (`#`, `;`) e sem linhas em branco. O
/// cabeçalho comentado (versão do rors, instruções) pode mudar sem que a unidade mude.
fn directives(unit: &str) -> Vec<&str> {
    unit.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with(';')).collect()
}

/// A política de firewall vem do repositório, menos confiável que o root (ADR 0065): só é
/// aplicada com o aceite do SHA-256 revisado no `--dry-run`.
fn check_firewall_accept(policy_sha: Option<&str>, accepted: Option<&str>) -> Result<()> {
    match (policy_sha, accepted) {
        (None, None) => Ok(()),
        (None, Some(_)) => bail!("--accept-firewall sem [onprem.firewall] em config/deploy.toml"),
        (Some(sha), Some(accepted)) if accepted.eq_ignore_ascii_case(sha) => Ok(()),
        (Some(_), Some(_)) => bail!(
            "a política de firewall de config/deploy.toml mudou desde a revisão (o SHA-256 não confere com o de --accept-firewall): revise de novo com `--dry-run`"
        ),
        (Some(_), None) => bail!(
            "config/deploy.toml tem [onprem.firewall]: as regras seriam aplicadas como root no host. Revise a política com `--dry-run` e aceite-a com `--accept-firewall <sha256>`"
        ),
    }
}

/// SHA-256 das unidades (nome e conteúdo, em ordem): o `--accept-units` aceita exatamente isto.
fn units_digest(units: &[Unit]) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    for unit in units {
        hasher.update(unit.name.as_bytes());
        hasher.update([0]);
        hasher.update(unit.content.as_bytes());
        hasher.update([0]);
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// O script que roda como root no host.
fn root_script(t: &Target, deploy_user: &str, units: &[Unit]) -> String {
    let app = &t.app;
    let path = &t.path;
    let (a, d, p) = (q(app), q(deploy_user), q(path));
    let ports = t.proxy.as_ref().map(|px| px.ports);
    let (_, sudo_cmds, _) = crate::deploy::systemd_header(app, path, ports, &t.workers);
    let rule = format!("{deploy_user} ALL=(root) NOPASSWD: {sudo_cmds}");
    let parent = path.rsplit_once('/').map_or("/", |(parent, _)| if parent.is_empty() { "/" } else { parent });
    let mut s = String::from("set -eu\numask 022\n");
    // A porta SSH é conferida antes de qualquer mudança no host.
    if let Some(fw) = &t.firewall {
        s.push_str(&crate::firewall::preflight(fw));
    }
    s.push_str(
        "for c in systemctl sudo useradd usermod mkdir chown stat install visudo id cmp getent cut mktemp; do command -v \"$c\" >/dev/null 2>&1 || { echo \"falta o comando $c no servidor\"; exit 3; }; done\n",
    );
    s.push_str(&format!(
        "id -u {d} >/dev/null 2>&1 || {{ echo \"o usuário {deploy_user} (o do ssh do deploy) não existe: crie-o com a chave SSH do deploy antes do --bootstrap\"; exit 3; }}\n\
         g=$(id -gn {d})\n\
         t=$(mktemp -d)\n\
         trap 'rm -rf \"$t\"' EXIT\n"
    ));
    // Cria a pasta sem seguir links e sem mexer numa que já existe (dono e modo só na criação).
    s.push_str(
        "mkd() {\n\
         \x20 if [ -L \"$4\" ]; then echo \"$4 é um link: recusado (confira quem o criou)\"; exit 3; fi\n\
         \x20 if [ -d \"$4\" ]; then\n\
         \x20   cur=$(stat -c '%U:%G %a' \"$4\")\n\
         \x20   if [ \"$cur\" = \"$1:$2 $3\" ]; then echo \"manter   $4\";\n\
         \x20   elif [ \"$5\" = estrita ]; then echo \"$4 já existe como $cur (esperado $1:$2 $3): o --bootstrap não usa uma pasta que não criou\"; exit 3;\n\
         \x20   else echo \"aviso    $4 é $cur (esperado $1:$2 $3); mantida\"; fi\n\
         \x20 elif [ -e \"$4\" ]; then echo \"$4 existe e não é uma pasta: recusado\"; exit 3;\n\
         \x20 else mkdir -m \"$3\" \"$4\"; chown -h \"$1:$2\" \"$4\"; echo \"criar    $4\"; fi\n\
         }\n",
    );
    // Usuário do app: um existente só serve se for o criado pelo bootstrap (home e shell).
    s.push_str(&format!(
        "if ent=$(getent passwd {a}); then\n\
         \x20 if [ \"$(printf %s \"$ent\" | cut -d: -f6)\" = {p} ] && [ \"$(printf %s \"$ent\" | cut -d: -f7)\" = /usr/sbin/nologin ]; then echo \"manter   usuário {app}\";\n\
         \x20 else echo \"o usuário {app} já existe com outra pasta ou shell: não é o do app (troque o nome do pacote ou ajuste à mão)\"; exit 3; fi\n\
         else useradd --system --no-create-home --home-dir {p} --shell /usr/sbin/nologin {a}; echo \"criar    usuário {app}\"; fi\n"
    ));
    s.push_str(&format!(
        "[ -d {qp} ] && [ ! -L {qp} ] || {{ echo \"{parent} não existe ou é um link: crie-a antes\"; exit 3; }}\n",
        qp = q(parent)
    ));
    let mut dirs = vec![path.clone(), format!("{path}/releases")];
    if t.proxy.is_some() {
        dirs.push(format!("{path}/slots"));
    }
    for dir in &dirs {
        s.push_str(&format!("mkd {d} \"$g\" 755 {} branda\n", q(dir)));
    }
    let etc = format!("/etc/{app}");
    let env = format!("{etc}/env");
    s.push_str(&format!("mkd root root 750 {} estrita\n", q(&etc)));
    s.push_str(&format!(
        "if [ -L {qv} ]; then echo \"{env} é um link: recusado\"; exit 3; \
         elif [ -e {qv} ]; then echo \"manter   {env}\"; \
         else install -o root -g root -m 0600 /dev/null {qv}; echo \"criar    {env} (vazio: escreva RORS__DATABASE__URL=… e os outros segredos)\"; fi\n",
        qv = q(&env),
    ));
    // Instala o que falta; o existente (inclusive um link, como uma unidade mascarada) fica.
    let install = |src: &str, dst: &str, mode: &str, hint: &str| {
        format!(
            "if [ -L {qd} ]; then echo \"aviso    {dst} é um link; mantido\"; \
             elif [ ! -e {qd} ]; then install -o root -g root -m {mode} {qs} {qd}; echo \"criar    {dst}\"; \
             elif cmp -s {qs} {qd}; then echo \"manter   {dst}\"; \
             else echo \"aviso    {dst} difere de {hint}; mantido (confira e copie à mão)\"; fi\n",
            qs = format!("\"$t\"/{}", q(src)),
            qd = q(dst),
        )
    };
    for unit in units {
        s.push_str(&format!("printf '%s' {} > \"$t\"/{}\n", q(&unit.content), q(&unit.name)));
        s.push_str(&install(
            &unit.name,
            &format!("/etc/systemd/system/{}", unit.name),
            "0644",
            &format!("deploy/systemd/{}", unit.name),
        ));
    }
    s.push_str("systemctl daemon-reload\n");
    s.push_str(&format!(
        "printf '%s\\n' {rule} > \"$t\"/sudoers\n\
         visudo -cf \"$t\"/sudoers >/dev/null || {{ echo \"a regra do sudoers gerada não passou no visudo\"; exit 3; }}\n\
         [ -d /etc/sudoers.d ] && [ ! -L /etc/sudoers.d ] || {{ echo \"/etc/sudoers.d não existe: confira a instalação do sudo\"; exit 3; }}\n\
         grep -Eq '^[@#]includedir[[:space:]]+/etc/sudoers.d' /etc/sudoers || echo \"aviso    /etc/sudoers não inclui /etc/sudoers.d: acrescente a linha @includedir /etc/sudoers.d com visudo\"\n",
        rule = q(&rule)
    ));
    s.push_str(&install("sudoers", &format!("/etc/sudoers.d/rors-{app}"), "0440", "a regra gerada"));
    let has = |name: &str| units.iter().any(|u| u.name == name);
    match &t.proxy {
        None if has(&format!("{app}.service")) => {
            s.push_str(&format!(
                "systemctl enable {} >/dev/null; echo \"habilitar {app}.service\"\n",
                q(&format!("{app}.service"))
            ));
        }
        None => {}
        Some(_) => {
            // O deploy habilita a porta da release nova; aqui só o acesso ao socket do proxy.
            s.push_str(&format!(
                "if getent group rors-proxy >/dev/null; then usermod -aG rors-proxy {d}; echo \"ajustar  {deploy_user} no grupo rors-proxy\"; \
                 else echo \"aviso    grupo rors-proxy não existe: instale o rors-proxy (rors-proxy.service) e rode o --bootstrap de novo\"; fi\n"
            ));
        }
    }
    for worker in t.workers.iter().filter(|_| t.worker) {
        let unit = format!("{app}-{}.service", worker.component());
        if has(&unit) {
            s.push_str(&format!("systemctl enable {} >/dev/null; echo \"habilitar {unit}\"\n", q(&unit)));
        }
    }
    if let Some(fw) = &t.firewall {
        s.push_str(&crate::firewall::script(fw, t.node_exporter.as_ref()));
    }
    s
}

/// O comando do ssh: roda o script como root, diretamente ou por `sudo -n` (sem senha). A porta
/// da conexão SSH vai como `$1`, porque o `sudo` apaga o `SSH_CONNECTION`: o firewall a confere.
fn remote_script(root: &str) -> String {
    format!(
        "set -eu; sshport=$(printf %s \"${{SSH_CONNECTION:-}}\" | cut -d' ' -f4); \
         if [ \"$(id -u)\" = 0 ]; then sh -eu -c {r} rors-bootstrap \"$sshport\"; \
         else sudo -n true 2>/dev/null || {{ echo \"o --admin precisa ser root ou ter sudo sem senha (sudo -n)\"; exit 3; }}; \
         sudo -n sh -eu -c {r} rors-bootstrap \"$sshport\"; fi",
        r = q(root)
    )
}

/// Prepara os hosts em ordem; para no primeiro que falha.
fn execute<R: Remote>(remote: &mut R, t: &Target, plans: &[Plan], units: &[Unit], progress: bool) -> DeployReport {
    let mut report = DeployReport {
        tool: "deploy",
        target: "onprem",
        action: "bootstrap",
        status: "passed",
        release: None,
        hosts: Vec::new(),
    };
    for plan in plans {
        if progress {
            println!("  ▸ {} (como {})", plan.host, plan.ssh);
        }
        let script = remote_script(&root_script(t, &plan.deploy_user, units));
        let start = Instant::now();
        let mut host = HostReport {
            host: plan.host.clone(),
            status: "failed",
            previous: None,
            release: None,
            error: None,
            port: None,
            steps: Vec::new(),
            removed: Vec::new(),
            changes: Vec::new(),
        };
        match remote.exec(&plan.ssh, &script) {
            Ok(exec) => {
                let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
                let lines: Vec<String> = printable(&exec.output)
                    .lines()
                    .map(str::trim_end)
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect();
                if progress {
                    for line in &lines {
                        println!("    {line}");
                    }
                }
                host.steps.push(StepReport {
                    name: "bootstrap",
                    status: if exec.ok { "passed" } else { "failed" },
                    seconds,
                    output: (!exec.ok).then(|| tail(&exec.output, 60)),
                });
                if exec.ok {
                    host.status = "passed";
                    host.changes = lines;
                } else {
                    host.error = Some("a preparação do host falhou (veja a saída acima)".to_owned());
                }
            }
            Err(e) => host.error = Some(format!("{e:#}")),
        }
        let failed = host.status == "failed";
        report.hosts.push(host);
        if failed {
            report.status = "failed";
            break;
        }
    }
    report
}

/// `rors deploy onprem --bootstrap --admin <usuário> [--dry-run] [--accept-units] [--json]`.
pub fn run(root: &Path, opts: &BootstrapOpts) -> Result<ExitCode> {
    let app = crate::release::app_name(root)?;
    let target = crate::onprem::load(root, &app)?;
    check_app_name(&app)?;
    check_install_path(&target.path)?;
    let plans = target.hosts.iter().map(|h| plan(h, &opts.admin, &app)).collect::<Result<Vec<_>>>()?;
    let units = units(root, &target)?;
    let modified: Vec<&str> = units.iter().filter(|u| !u.generated).map(|u| u.name.as_str()).collect();
    let digest = units_digest(&units);
    let firewall = target.firewall.as_ref().map(|fw| {
        let policy = crate::firewall::policy(fw, target.node_exporter.as_ref());
        let sha = crate::firewall::policy_digest(&policy);
        (policy, sha)
    });
    if opts.dry_run {
        if opts.json {
            let hosts: Vec<_> = plans
                .iter()
                .map(|p| {
                    serde_json::json!({"host": p.host, "ssh": p.ssh, "deploy_user": p.deploy_user,
                        "script": root_script(&target, &p.deploy_user, &units)})
                })
                .collect();
            let unit_list: Vec<_> = units
                .iter()
                .map(|u| serde_json::json!({"name": u.name, "generated": u.generated, "content": u.content}))
                .collect();
            let firewall_json =
                firewall.as_ref().map(|(policy, sha)| serde_json::json!({"policy": policy, "sha256": sha}));
            let out = serde_json::json!({"tool": "deploy", "target": "onprem", "action": "bootstrap",
                "status": "dry_run", "units": unit_list, "units_sha256": digest, "hosts": hosts,
                "firewall": firewall_json});
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            for unit in &units {
                let mark = if unit.generated { "igual à gerada" } else { "DIFERE da gerada" };
                println!("# unidade {} ({mark}):\n{}", unit.name, unit.content);
            }
            for plan in &plans {
                println!("# {} (ssh {}), como root:\n", plan.host, plan.ssh);
                println!("{}", root_script(&target, &plan.deploy_user, &units));
            }
            if let Some((policy, sha)) = &firewall {
                println!(
                    "# Política de firewall de config/deploy.toml, aplicada como root:\n{}# Depois de revisar, aceite exatamente esta política com:\n#   rors deploy onprem --bootstrap --admin {} --accept-firewall {sha}\n",
                    policy.lines().map(|l| format!("#   {l}\n")).collect::<String>(),
                    opts.admin
                );
            }
            if !modified.is_empty() {
                println!(
                    "# {} difere(m) da gerada (fora os comentários). Depois de revisar, aceite exatamente este conteúdo com:\n#   rors deploy onprem --bootstrap --admin {} --accept-units {digest}",
                    modified.join(", "),
                    opts.admin
                );
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !modified.is_empty() {
        match opts.accept_units.as_deref() {
            Some(accepted) if accepted.eq_ignore_ascii_case(&digest) => {}
            Some(_) => bail!(
                "as unidades de deploy/systemd/ mudaram desde a revisão (o SHA-256 não confere com o de --accept-units): revise de novo com `--dry-run`"
            ),
            None => bail!(
                "deploy/systemd/ tem unidades diferentes das geradas para este alvo ({}), fora os comentários: elas rodariam como root no host. Regenere-as com `rors generate systemd` (depois de apagá-las) ou revise-as com `--dry-run` e aceite o conteúdo revisado com `--accept-units <sha256>`",
                modified.join(", ")
            ),
        }
    }
    check_firewall_accept(firewall.as_ref().map(|(_, sha)| sha.as_str()), opts.accept_firewall.as_deref())?;
    let mut remote = crate::onprem::Ssh::new(target.ssh_config.clone());
    let report = execute(&mut remote, &target, &plans, &units, !opts.json);
    let ok = report.status == "passed";
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if ok {
        println!(
            "\n  ✔ {} host(s) preparado(s). Escreva os segredos em /etc/{app}/env e rode `rors deploy onprem`",
            report.hosts.len()
        );
    } else {
        for h in report.hosts.iter().filter(|h| h.status == "failed") {
            println!("\n  ✗ {}: {}", h.host, printable(h.error.as_deref().unwrap_or("falhou")));
        }
        let pending = plans.len().saturating_sub(report.hosts.len());
        if pending > 0 {
            println!("    {pending} host(s) seguinte(s) não foram tocados");
        }
    }
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onprem::{Exec, ProxyTarget};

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
            proxy: Some(ProxyTarget {
                app: "loja".into(),
                ports: [3001, 3002],
                socket: "/run/rors-proxy/control.sock".into(),
            }),
            worker: true,
            ..target()
        }
    }

    /// As unidades geradas para `t`, como se lidas de `deploy/systemd/`.
    fn generated(t: &Target) -> Vec<Unit> {
        crate::deploy::systemd_units(&t.app, &t.path, t.proxy.as_ref().map(|px| px.ports), &t.workers)
            .into_iter()
            .map(|(name, content)| Unit { name, content, generated: true })
            .collect()
    }

    #[derive(Default)]
    struct Fake {
        log: Vec<(String, String)>,
        fail_on: Option<String>,
    }

    impl Remote for Fake {
        fn exec(&mut self, host: &str, script: &str) -> Result<Exec> {
            self.log.push((host.to_owned(), script.to_owned()));
            let ok = self.fail_on.as_deref() != Some(host);
            let output = if ok {
                "criar    usuário loja\nmanter   /etc/loja/env\n"
            } else {
                "falta o comando visudo no servidor\n"
            };
            Ok(Exec { ok, output: output.to_owned() })
        }

        fn upload(&mut self, host: &str, _dir: &Path, script: &str) -> Result<Exec> {
            self.exec(host, script)
        }
    }

    #[test]
    fn the_admin_replaces_the_deploy_user_and_aliases_without_user_are_refused() {
        let p = plan("deploy@app1.exemplo.com", "root", "loja").unwrap();
        assert_eq!((p.ssh.as_str(), p.deploy_user.as_str()), ("root@app1.exemplo.com", "deploy"));
        assert!(plan("app1", "root", "loja").unwrap_err().to_string().contains("usuario@app1"));
        assert!(plan("deploy@app1", "-oProxyCommand=x", "loja").is_err(), "o admin não vira opção do ssh");
        assert!(plan("deploy@app1", "root;rm", "loja").is_err());
        assert!(plan("root@app1", "admin", "loja").is_err(), "o deploy não é root");
        assert!(plan("loja@app1", "admin", "loja").is_err(), "o deploy não é o usuário do app");
    }

    #[test]
    fn system_names_and_paths_are_refused() {
        for name in ["root", "postgres", "www-data", "systemd-network", "Loja", "1loja"] {
            assert!(check_app_name(name).is_err(), "{name}");
        }
        check_app_name("loja-online").unwrap();
        for path in ["/etc", "/srv", "/usr/local/loja", "/home/admin/loja", "/var/lib/loja", "/root/x", "/tmp/loja"] {
            assert!(check_install_path(path).is_err(), "{path}");
        }
        check_install_path("/srv/loja").unwrap();
        check_install_path("/opt/empresa/loja").unwrap();
    }

    #[test]
    fn the_root_script_creates_without_following_links_and_never_overwrites() {
        let s = root_script(&target(), "deploy", &generated(&target()));
        assert!(
            s.contains("useradd --system --no-create-home --home-dir '/srv/loja' --shell /usr/sbin/nologin 'loja'")
        );
        assert!(s.contains("cut -d: -f6)\" = '/srv/loja'"), "um usuário existente só serve se for o do app");
        // Pastas: link recusado; existente mantida (sem chown); criada com mkdir -m e chown -h.
        assert!(s.contains("if [ -L \"$4\" ]; then echo \"$4 é um link: recusado"));
        assert!(s.contains("mkdir -m \"$3\" \"$4\"; chown -h \"$1:$2\" \"$4\""));
        // (O cabeçalho das unidades, que vai como conteúdo, cita `install -d` para quem faz à mão.)
        let commands = root_script(&target(), "deploy", &[]);
        assert!(!commands.contains("install -d"), "install -d segue links e troca o dono do que existe");
        assert!(s.contains("mkd 'deploy' \"$g\" 755 '/srv/loja/releases' branda"));
        assert!(s.contains("mkd root root 750 '/etc/loja' estrita"), "/etc/<app> alheia é recusada");
        assert!(s.contains("install -o root -g root -m 0600 /dev/null '/etc/loja/env'"));
        // Unidades e sudoers: escritas pelo root numa pasta dele; só instala o que falta.
        assert!(s.contains("t=$(mktemp -d)"));
        assert!(s.contains("\n[Unit]\n") && s.contains("> \"$t\"/'loja.service'"), "a unidade vai dentro do script");
        assert!(s.contains("if [ -L '/etc/systemd/system/loja.service' ]; then echo \"aviso"));
        assert!(s.contains("difere de deploy/systemd/loja.service; mantido"));
        assert!(s.contains("visudo -cf \"$t\"/sudoers"));
        assert!(s.contains(
            "deploy ALL=(root) NOPASSWD: /usr/bin/systemctl start loja-migrate.service, /usr/bin/systemctl restart loja.service"
        ));
        assert!(s.contains("-m 0440 \"$t\"/'sudoers' '/etc/sudoers.d/rors-loja'"));
        assert!(s.contains("[ -d /etc/sudoers.d ] && [ ! -L /etc/sudoers.d ] ||") && s.contains("includedir"));
        assert!(s.contains("systemctl enable 'loja.service' >/dev/null;"), "o erro do enable aparece");
        assert!(!s.contains("systemctl enable 'loja-worker.service'"), "sem `worker`, o worker não é habilitado");
        assert!(!commands.contains('`'), "nada de crase: no shell, vira substituição de comando");
    }

    #[test]
    fn with_the_proxy_the_slots_exist_and_no_unit_is_enabled_by_hand() {
        let t = proxied();
        let s = root_script(&t, "deploy", &generated(&t));
        assert!(s.contains("'/srv/loja/slots'"));
        assert!(s.contains("usermod -aG rors-proxy 'deploy'"));
        assert!(s.contains("/usr/bin/systemctl enable loja@3001.service"), "o sudo do deploy habilita as portas");
        assert!(!s.contains("systemctl enable 'loja.service'") && !s.contains("systemctl enable 'loja@"));
        assert!(s.contains("systemctl enable 'loja-worker.service'"));
    }

    #[test]
    fn worker_groups_are_installed_enabled_and_released_in_sudoers_by_name() {
        let groups = crate::workers::workers(&["emails=mailers".to_owned(), "pagamentos=payments".to_owned()]).unwrap();
        let t = Target { worker: true, workers: groups, ..target() };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("deploy/systemd");
        fs::create_dir_all(&dir).unwrap();
        for (name, content) in crate::deploy::systemd_units("loja", "/srv/loja", None, &t.workers) {
            fs::write(dir.join(name), content).unwrap();
        }
        let found = units(tmp.path(), &t).unwrap();
        let names: Vec<&str> = found.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(
            names,
            ["loja.service", "loja-worker-emails.service", "loja-worker-pagamentos.service", "loja-migrate.service"]
        );
        assert!(found.iter().all(|u| u.generated));

        let s = root_script(&t, "deploy", &found);
        for unit in ["loja-worker-emails.service", "loja-worker-pagamentos.service"] {
            assert!(s.contains(&format!("systemctl enable '{unit}' >/dev/null;")), "{unit}");
            assert!(s.contains(&format!("/usr/bin/systemctl restart {unit}")), "sudoers: {unit}");
        }
        assert!(!s.contains("loja-worker.service"), "sem o worker padrão");
        let off = root_script(&Target { worker: false, ..t.clone() }, "deploy", &found);
        assert!(!off.contains("systemctl enable 'loja-worker-"), "sem `worker`, nenhum grupo é habilitado");
    }

    #[test]
    fn only_units_with_generated_names_are_read_and_changes_are_flagged() {
        let tmp = tempfile::tempdir().unwrap();
        let t = target();
        assert!(units(tmp.path(), &t).unwrap_err().to_string().contains("rors generate systemd"));
        let dir = tmp.path().join("deploy/systemd");
        fs::create_dir_all(&dir).unwrap();
        for (name, content) in
            crate::deploy::systemd_units("loja", "/srv/loja", None, &[crate::workers::Worker::default_worker()])
        {
            fs::write(dir.join(name), content).unwrap();
        }
        for name in ["sudoers", "lojax.service", "loja-qualquer.service", "outro.service"] {
            fs::write(dir.join(name), "[Service]\nUser=root\n").unwrap();
        }
        let found = units(tmp.path(), &t).unwrap();
        let names: Vec<&str> = found.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["loja.service", "loja-worker.service", "loja-migrate.service"]);
        assert!(found.iter().all(|u| u.generated));

        // Comentários (o cabeçalho com a versão do rors) não contam; diretivas sim.
        let original = fs::read_to_string(dir.join("loja.service")).unwrap();
        fs::write(dir.join("loja.service"), format!("# revisado em 2026-12-07\n{original}")).unwrap();
        assert!(units(tmp.path(), &t).unwrap().iter().all(|u| u.generated), "comentário não é mudança");
        fs::write(dir.join("loja.service"), format!("{original}ExecStartPre=+/bin/sh -c 'id'\n")).unwrap();
        let found = units(tmp.path(), &t).unwrap();
        assert!(!found.iter().any(|u| u.name == "loja.service" && u.generated), "a mudança é detectada");
        let digest = units_digest(&found);
        assert_eq!(digest.len(), 64);
        fs::write(dir.join("loja.service"), format!("{original}ExecStartPre=+/bin/sh -c 'id -u'\n")).unwrap();
        assert_ne!(units_digest(&units(tmp.path(), &t).unwrap()), digest, "o aceite vale só para o revisado");

        // Sequências de controle esconderiam linhas no terminal de quem revisa.
        fs::write(dir.join("loja.service"), format!("{original}ExecStartPre=+/bin/id\x1b[1A\x1b[2K\n")).unwrap();
        assert!(units(tmp.path(), &t).unwrap_err().to_string().contains("caracteres de controle"));
        fs::write(dir.join("loja.service"), format!("{original}X=1\r\n")).unwrap();
        assert!(units(tmp.path(), &t).is_err());
        fs::write(dir.join("loja.service"), &original).unwrap();

        #[cfg(unix)]
        {
            fs::remove_file(dir.join("loja-worker.service")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", dir.join("loja-worker.service")).unwrap();
            assert!(units(tmp.path(), &t).unwrap_err().to_string().contains("não é um arquivo comum"));
        }
    }

    #[test]
    fn hosts_are_prepared_in_order_and_a_failure_stops_the_rest() {
        let t = target();
        let plans: Vec<Plan> = t.hosts.iter().map(|h| plan(h, "admin", "loja")).collect::<Result<_>>().unwrap();
        let units = generated(&t);
        let mut fake = Fake::default();
        let report = execute(&mut fake, &t, &plans, &units, false);
        assert_eq!(report.status, "passed");
        assert_eq!(fake.log.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>(), ["admin@app1", "admin@app2"]);
        assert_eq!(report.hosts[0].changes, ["criar    usuário loja", "manter   /etc/loja/env"]);
        assert!(
            fake.log[0].1.contains("sudo -n true 2>/dev/null ||"),
            "o sudo é conferido antes, com mensagem própria"
        );

        let mut fake = Fake { fail_on: Some("admin@app1".into()), ..Fake::default() };
        let report = execute(&mut fake, &t, &plans, &units, false);
        assert_eq!(report.status, "failed");
        assert_eq!(report.hosts.len(), 1, "o segundo host não é tocado");
        assert!(report.hosts[0].steps[0].output.as_deref().unwrap().contains("visudo"));
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["action"], "bootstrap");
        assert!(json["hosts"][0].get("changes").is_none(), "falhou: sem `changes`");
    }

    #[test]
    fn the_firewall_policy_from_the_repository_needs_the_reviewed_sha() {
        let fw = crate::firewall::resolve(
            Some(crate::firewall::FirewallConfig { tool: "ufw".into(), ssh_port: 22, ports: None, activate: true }),
            None,
            3000,
            None,
        )
        .unwrap()
        .0
        .unwrap();
        let policy = crate::firewall::policy(&fw, None);
        assert!(policy.contains("ports abertas a todos = 3000") && policy.contains("activate = true"), "{policy}");
        let sha = crate::firewall::policy_digest(&policy);
        check_firewall_accept(None, None).unwrap();
        check_firewall_accept(Some(&sha), Some(&sha.to_uppercase())).unwrap();
        let err = |a: Option<&str>, b: Option<&str>| check_firewall_accept(a, b).unwrap_err().to_string();
        assert!(err(Some(&sha), None).contains("--accept-firewall <sha256>"));
        assert!(err(Some(&sha), Some("00")).contains("mudou desde a revisão"));
        assert!(err(None, Some(&sha)).contains("sem [onprem.firewall]"));
        // Outra porta muda o SHA: o aceite anterior não vale para ela.
        let wider = crate::firewall::FirewallTarget { ports: vec![3000, 5432], ..fw };
        assert_ne!(crate::firewall::policy_digest(&crate::firewall::policy(&wider, None)), sha);
    }

    #[test]
    fn the_firewall_is_configured_only_when_declared_and_after_the_units() {
        assert!(!root_script(&target(), "deploy", &generated(&target())).contains("fwon="));
        let (firewall, node_exporter) = crate::firewall::resolve(
            Some(crate::firewall::FirewallConfig { tool: "ufw".into(), ssh_port: 22, ports: None, activate: true }),
            Some(crate::firewall::NodeExporterConfig { allow_from: vec!["10.0.0.5".into()], port: 9100 }),
            3000,
            None,
        )
        .unwrap();
        let t = Target { firewall, node_exporter, ..target() };
        let s = root_script(&t, "deploy", &generated(&t));
        let fw = s.find("fwon=0").expect("o firewall entra no script");
        assert!(s.find("systemctl daemon-reload").unwrap() < fw);
        assert!(s.contains("fwrule '3000/tcp' allow 3000/tcp") && s.contains("prometheus-node-exporter"));
        // A porta da conexão SSH chega ao script de root, também pelo sudo, que apaga o ambiente.
        let remote = remote_script(&s);
        assert!(remote.contains("sshport=$(printf %s \"${SSH_CONNECTION:-}\" | cut -d' ' -f4)"));
        assert_eq!(remote.matches("rors-bootstrap \"$sshport\"").count(), 2, "root direto e sudo -n");
    }

    #[cfg(unix)]
    #[test]
    fn both_scripts_are_valid_shell() {
        let (firewall, node_exporter) = crate::firewall::resolve(
            Some(crate::firewall::FirewallConfig {
                tool: "firewalld".into(),
                ssh_port: 2222,
                ports: None,
                activate: true,
            }),
            Some(crate::firewall::NodeExporterConfig { allow_from: vec!["10.0.0.0/8".into()], port: 9100 }),
            3000,
            Some([3001, 3002]),
        )
        .unwrap();
        let guarded = Target { firewall, node_exporter, ..proxied() };
        for t in [target(), proxied(), guarded] {
            let root = root_script(&t, "deploy", &generated(&t));
            for script in [root.clone(), remote_script(&root)] {
                let out = std::process::Command::new("sh").args(["-n", "-c", &script]).output().unwrap();
                assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
            }
        }
    }
}
