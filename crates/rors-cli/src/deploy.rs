//! Geradores de deploy: `rors generate dockerfile` (ADR 0030).

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::data::Plan;
use crate::templates as t;

/// Plano do `generate dockerfile` e os avisos sobre o projeto.
#[derive(Debug)]
pub struct DockerPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// `rors generate dockerfile`: `Dockerfile` multi-stage e `.dockerignore`, sem sobrescrever nada.
pub fn dockerfile(root: &Path) -> Result<DockerPlan> {
    let manifest = fs::read_to_string(root.join("Cargo.toml")).context("lendo Cargo.toml")?;
    let doc: toml::Table = manifest.parse().context("Cargo.toml inválido")?;
    let bin = package_name(&doc)?;
    if !root.join("rors.toml").is_file() {
        bail!("rors.toml não encontrado: execute dentro de um projeto RoRs");
    }
    let fullstack = root.join("web/package.json").is_file();
    let port = server_port(root);

    let dockerfile = t::DOCKERFILE
        .replace("__WEB_STAGE__", if fullstack { t::DOCKERFILE_WEB_STAGE } else { "" })
        .replace("__WEB_COPY__", if fullstack { t::DOCKERFILE_WEB_COPY } else { "" })
        .replace("__RUST_VERSION__", t::DOCKER_RUST_VERSION)
        .replace("__PORT__", &port.to_string())
        .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
        .replace("__BIN__", &bin);

    let mut plan = Plan::default();
    plan.create(root, "Dockerfile", dockerfile)?;
    plan.create(root, ".dockerignore", t::DOCKERIGNORE.to_owned())?;

    let mut warnings: Vec<String> = outside_path_deps(&doc)
        .into_iter()
        .map(|(name, path)| {
            format!(
                "a dependência `{name}` usa `path = \"{path}\"`, fora do projeto: o `docker build` só enxerga a pasta \
                 do projeto e vai falhar. Use a versão publicada ou traga o código para dentro do projeto"
            )
        })
        .collect();
    if !root.join("Cargo.lock").is_file() {
        warnings.push(
            "sem Cargo.lock, a imagem resolve as versões das dependências na hora do build. Rode `cargo generate-lockfile` \
             e versione o arquivo para builds reproduzíveis"
                .to_owned(),
        );
    }
    Ok(DockerPlan { plan, warnings })
}

/// Um papel do binário como unidade systemd.
struct SystemdRole {
    suffix: &'static str,
    command: &'static str,
    description: &'static str,
    kind: &'static str,
    /// Link da release: `current` (ativa) ou `next` (a que o deploy está instalando).
    link: &'static str,
    restart: &'static str,
    install: &'static str,
}

const INSTALL: &str = "\n[Install]\nWantedBy=multi-user.target\n";

/// `serve` e `worker` rodam a release ativa; a migração roda a próxima, antes da troca (ADR 0033).
const SYSTEMD_ROLES: [SystemdRole; 3] = [
    SystemdRole {
        suffix: "",
        command: "serve",
        description: "servidor HTTP",
        kind: "exec",
        link: "current",
        restart: "Restart=on-failure\nRestartSec=2\n",
        install: INSTALL,
    },
    SystemdRole {
        suffix: "-worker",
        command: "worker",
        description: "jobs em segundo plano",
        kind: "exec",
        link: "current",
        restart: "Restart=on-failure\nRestartSec=2\n",
        install: INSTALL,
    },
    SystemdRole {
        suffix: "-migrate",
        command: "db migrate",
        description: "migrations da próxima release, iniciada pelo rors deploy onprem",
        kind: "oneshot",
        link: "next",
        restart: "TimeoutStartSec=15min\n",
        install: "",
    },
];

/// Pasta de instalação padrão no servidor.
pub const DEFAULT_INSTALL_PATH: &str = "/srv";

/// Portas do blue/green atrás do `rors-proxy` (ADR 0039): duas, diferentes e não nulas.
pub(crate) fn validate_proxy_ports(ports: &[u16]) -> Result<[u16; 2]> {
    match ports {
        [a, b] if *a != 0 && *b != 0 && a != b => Ok([*a, *b]),
        _ => bail!("as portas do blue/green precisam ser duas, diferentes e maiores que 0, como 3001,3002"),
    }
}

/// `rors generate systemd`: unidades de `serve`, `worker` e `db migrate` em `deploy/systemd/`.
///
/// Com `proxy_ports`, o `serve` vira a unidade modelo `<app>@.service`: uma instância por
/// porta (`<app>@3001.service`), cada uma com a própria release em `slots/<porta>`, para o
/// `rors deploy onprem` subir a nova ao lado da antiga e trocar pelo `rors-proxy` (ADR 0039).
pub fn systemd(root: &Path, install_path: Option<&str>, proxy_ports: Option<&[u16]>) -> Result<Plan> {
    let manifest = fs::read_to_string(root.join("Cargo.toml")).context("lendo Cargo.toml")?;
    let doc: toml::Table = manifest.parse().context("Cargo.toml inválido")?;
    let bin = package_name(&doc)?;
    if !root.join("rors.toml").is_file() {
        bail!("rors.toml não encontrado: execute dentro de um projeto RoRs");
    }
    let path = match install_path {
        Some(p) => validate_install_path(p)?,
        None => format!("{DEFAULT_INSTALL_PATH}/{bin}"),
    };
    let ports = proxy_ports.map(validate_proxy_ports).transpose()?;
    let mut plan = Plan::default();
    for (unit, content) in systemd_units(&bin, &path, ports) {
        plan.create(root, &format!("deploy/systemd/{unit}"), content)?;
    }
    Ok(plan)
}

/// As unidades de `rors generate systemd` (nome e conteúdo), sem gravar: o `--bootstrap` as
/// compara com as de `deploy/systemd/` antes de instalá-las como root (ADR 0058).
pub(crate) fn systemd_units(bin: &str, path: &str, ports: Option<[u16; 2]>) -> Vec<(String, String)> {
    let (enable, sudoers, layout) = systemd_header(bin, path, ports);
    let mut units = Vec::new();
    for role in SYSTEMD_ROLES {
        let slotted = ports.is_some() && role.command == "serve";
        let unit = if slotted { format!("{bin}@.service") } else { format!("{bin}{}.service", role.suffix) };
        let link = if slotted { "slots/%i" } else { role.link };
        let slot_env = if slotted {
            "# A porta vem do nome da instância; só o rors-proxy, no loopback, fala com o app.\n\
             Environment=RORS__SERVER__PORT=%i\nEnvironment=RORS__SERVER__HOST=127.0.0.1\n"
        } else {
            ""
        };
        let content = t::SYSTEMD_UNIT
            .replace("__ENABLE__", &enable)
            .replace("__SUDOERS__", &sudoers)
            .replace("__LAYOUT__", &layout)
            .replace("__SLOT_ENV__", slot_env)
            .replace("__ROLE_DESCRIPTION__", role.description)
            .replace("__ROLE__", role.command)
            .replace("__TYPE__", role.kind)
            .replace("__LINK__", link)
            .replace("__RESTART__", role.restart)
            .replace("__INSTALL__", role.install)
            .replace("__UNIT__", &unit)
            .replace("__PATH__", path)
            .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
            .replace("__BIN__", bin);
        units.push((unit, content));
    }
    units
}

/// As linhas do cabeçalho que mudam com o blue/green: `systemctl enable`, o sudo do deploy e a
/// organização das releases.
pub(crate) fn systemd_header(bin: &str, path: &str, ports: Option<[u16; 2]>) -> (String, String, String) {
    let systemctl = "/usr/bin/systemctl";
    let mut sudo = vec![format!("{systemctl} start {bin}-migrate.service")];
    let Some(ports) = ports else {
        sudo.push(format!("{systemctl} restart {bin}.service"));
        sudo.push(format!("{systemctl} restart {bin}-worker.service"));
        return (
            format!("#   systemctl enable {bin}.service              # e {bin}-worker.service, se o app tem jobs\n"),
            sudo.join(", "),
            format!(
                "# Cada release fica em {path}/releases/<id>. O deploy aponta {path}/next para ela, roda\n\
                 # {bin}-migrate.service e troca o link {path}/current.\n"
            ),
        );
    };
    // Sem curingas: no sudoers, `*` também casa espaços e liberaria outras unidades.
    for port in ports {
        let unit = format!("{bin}@{port}.service");
        sudo.push(format!("{systemctl} restart {unit}"));
        sudo.push(format!("{systemctl} enable {unit}"));
        sudo.push(format!("{systemctl} disable --now {unit}"));
    }
    sudo.push(format!("{systemctl} restart {bin}-worker.service"));
    let [a, b] = ports;
    (
        format!(
            "#   install -d -o deploy -g deploy -m 0755 {path}/slots\n\
             #   usermod -aG rors-proxy deploy                # acesso ao socket de controle do rors-proxy\n\
             #   # Não habilite {bin}@.service à mão: o deploy habilita a porta da release nova ({a} ou {b})\n\
             #   # e desabilita a antiga. Habilite {bin}-worker.service, se o app tem jobs.\n"
        ),
        sudo.join(", "),
        format!(
            "# Cada release fica em {path}/releases/<id>. O deploy aponta {path}/next para ela e roda\n\
             # {bin}-migrate.service; aponta {path}/slots/<porta> para ela na porta livre ({a} ou {b}),\n\
             # sobe {bin}@<porta>.service, espera o /ready, troca o upstream no rors-proxy, aponta\n\
             # {path}/current para ela e desliga a porta antiga.\n"
        ),
    )
}

/// Pasta de instalação: absoluta, sem `..`, só com caracteres que dispensam aspas no systemd.
pub(crate) fn validate_install_path(path: &str) -> Result<String> {
    let path = path.trim_end_matches('/');
    let safe = path.starts_with('/')
        && path.len() > 1
        && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
        && !path.split('/').any(|part| part == ".." || part == ".");
    if !safe {
        bail!(
            "--path `{path}` inválido: use um caminho absoluto só com letras, dígitos, `/`, `_`, `-` e `.` (sem `..`), como /srv/loja"
        );
    }
    Ok(path.to_owned())
}

/// Nome do pacote, que é o nome do binário. Só letras, dígitos, `-` e `_`: o nome vai para o
/// `Dockerfile` sem escape.
fn package_name(doc: &toml::Table) -> Result<String> {
    let name = doc
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .context("Cargo.toml sem [package] name")?;
    validate_package_name(name)?;
    Ok(name.to_owned())
}

/// O nome do pacote vai sem escape para o `Dockerfile`, a tag da imagem e o caminho do pacote:
/// só letras, dígitos, `-` e `_`.
pub(crate) fn validate_package_name(name: &str) -> Result<()> {
    let valid = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        bail!("nome de pacote `{name}` inválido para o Dockerfile: use só letras, dígitos, `-` e `_`");
    }
    Ok(())
}

/// Porta do servidor em produção: `config/production.toml`, senão `rors.toml`, senão 3000.
pub(crate) fn server_port(root: &Path) -> u16 {
    let port_in = |rel: &str| -> Option<u16> {
        let doc: toml::Table = fs::read_to_string(root.join(rel)).ok()?.parse().ok()?;
        let port = doc.get("server")?.get("port")?.as_integer()?;
        u16::try_from(port).ok().filter(|p| *p > 0)
    };
    port_in("config/production.toml").or_else(|| port_in("rors.toml")).unwrap_or(3000)
}

/// Dependências com `path` absoluto ou que sobe de pasta (`..`): ficam fora do contexto do build.
fn outside_path_deps(doc: &toml::Table) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for section in ["dependencies", "build-dependencies"] {
        let Some(deps) = doc.get(section).and_then(toml::Value::as_table) else { continue };
        for (name, spec) in deps {
            let Some(path) = spec.get("path").and_then(toml::Value::as_str) else { continue };
            let p = Path::new(path);
            let outside = p.is_absolute()
                || path.starts_with('/')
                || path.starts_with('\\')
                || p.components().any(|c| matches!(c, std::path::Component::ParentDir));
            if outside {
                out.push((name.clone(), path.to_owned()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(extra: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"loja-online\"\nversion = \"0.1.0\"\n\n[dependencies]\nrors = \"0.4\"\n",
        )
        .unwrap();
        fs::write(dir.path().join("rors.toml"), "[app]\nname = \"loja\"\n").unwrap();
        fs::write(dir.path().join("Cargo.lock"), "").unwrap();
        for (rel, content) in extra {
            let path = dir.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        dir
    }

    fn generated(dir: &Path) -> (String, String, Vec<String>) {
        let DockerPlan { plan, warnings } = dockerfile(dir).unwrap();
        let files = plan.preview();
        let get = |rel: &str| files.iter().find(|(p, _)| p == rel).map(|(_, c)| c.clone()).unwrap();
        (get("Dockerfile"), get(".dockerignore"), warnings)
    }

    #[test]
    fn api_project_gets_a_distroless_nonroot_image_without_node() {
        let dir = project(&[]);
        let (docker, ignore, warnings) = generated(dir.path());
        for marker in ["__BIN__", "__PORT__", "__VERSION__", "__RUST_VERSION__", "__WEB_STAGE__", "__WEB_COPY__"] {
            assert!(!docker.contains(marker), "{marker} sem substituir:\n{docker}");
        }
        assert!(docker.contains("cargo build --release --bin loja-online"));
        assert!(docker.contains("ENTRYPOINT [\"/app/loja-online\"]"));
        assert!(docker.contains("FROM gcr.io/distroless/cc-debian12:nonroot"));
        assert!(docker.contains("USER 65532:65532"));
        assert!(docker.contains("ENV RORS_ENV=production"));
        assert!(docker.contains("EXPOSE 3000"));
        assert!(!docker.contains("node:"), "sem web/, sem estágio do Node");
        assert!(!docker.contains("public/build"));
        for secret in [".env", "**/*.key", "**/*.pem", "target"] {
            assert!(ignore.lines().any(|l| l == secret), "{secret} fora do .dockerignore:\n{ignore}");
        }
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn fullstack_project_builds_the_frontend_in_a_node_stage() {
        let dir = project(&[("web/package.json", "{}")]);
        let (docker, ignore, _) = generated(dir.path());
        assert!(docker.contains("FROM node:22-bookworm-slim AS web"));
        assert!(docker.contains("RUN npm run build"));
        assert!(docker.contains("COPY --from=web /app/public/build /app/public/build"));
        assert!(ignore.lines().any(|l| l == "web/node_modules"));
    }

    #[test]
    fn port_comes_from_production_then_rors_toml() {
        let dir = project(&[("config/production.toml", "[server]\nport = 8080\n")]);
        assert!(generated(dir.path()).0.contains("EXPOSE 8080"));
        let dir = project(&[]);
        fs::write(dir.path().join("rors.toml"), "[server]\nport = 4000\n").unwrap();
        assert!(generated(dir.path()).0.contains("EXPOSE 4000"));
    }

    #[test]
    fn never_overwrites_an_existing_dockerfile_or_dockerignore() {
        for existing in ["Dockerfile", ".dockerignore"] {
            let dir = project(&[(existing, "FROM scratch\n")]);
            let err = dockerfile(dir.path()).unwrap_err().to_string();
            assert!(err.contains(existing) && err.contains("já existe"), "{err}");
            assert_eq!(fs::read_to_string(dir.path().join(existing)).unwrap(), "FROM scratch\n");
        }
    }

    #[test]
    fn warns_about_path_dependencies_outside_the_project_and_a_missing_lockfile() {
        let dir = project(&[]);
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"loja\"\n\n[dependencies]\nrors = { path = \"/opt/rors/crates/rors\" }\n\
             util = { path = \"../util\" }\ninterna = { path = \"crates/interna\" }\n",
        )
        .unwrap();
        fs::remove_file(dir.path().join("Cargo.lock")).unwrap();
        let (_, _, warnings) = generated(dir.path());
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("`rors`")));
        assert!(warnings.iter().any(|w| w.contains("`util`")));
        assert!(!warnings.iter().any(|w| w.contains("`interna`")));
        assert!(warnings.iter().any(|w| w.contains("Cargo.lock")));
    }

    #[test]
    fn rejects_package_names_that_would_inject_into_the_dockerfile() {
        let dir = project(&[]);
        fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\\nRUN curl evil\"\n").unwrap();
        let err = dockerfile(dir.path()).unwrap_err().to_string();
        assert!(err.contains("inválido"), "{err}");
    }

    fn units(dir: &Path, path: Option<&str>) -> Vec<(String, String)> {
        systemd(dir, path, None).unwrap().preview()
    }

    #[test]
    fn systemd_generates_hardened_units_for_serve_and_worker() {
        let dir = project(&[]);
        let files = units(dir.path(), None);
        let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            [
                "deploy/systemd/loja-online.service",
                "deploy/systemd/loja-online-worker.service",
                "deploy/systemd/loja-online-migrate.service"
            ]
        );
        let (_, serve) = &files[0];
        let (_, worker) = &files[1];
        let (_, migrate) = &files[2];
        for marker in [
            "__BIN__",
            "__PATH__",
            "__ROLE__",
            "__ROLE_DESCRIPTION__",
            "__UNIT__",
            "__VERSION__",
            "__TYPE__",
            "__LINK__",
            "__RESTART__",
            "__INSTALL__",
            "__ENABLE__",
            "__SUDOERS__",
            "__LAYOUT__",
            "__SLOT_ENV__",
        ] {
            for (_, unit) in &files {
                assert!(!unit.contains(marker), "{marker} sem substituir");
            }
        }
        assert!(migrate.contains("ExecStart=/srv/loja-online/next/loja-online db migrate\n"));
        assert!(migrate.contains("Type=oneshot\n") && migrate.contains("TimeoutStartSec=15min\n"));
        assert!(!migrate.contains("[Install]") && !migrate.contains("Restart="));
        assert!(serve.contains("Type=exec\n") && serve.contains("Restart=on-failure\n"));
        assert!(serve.trim_end().ends_with("WantedBy=multi-user.target"));
        assert!(serve.contains("ExecStart=/srv/loja-online/current/loja-online serve\n"));
        assert!(worker.contains("ExecStart=/srv/loja-online/current/loja-online worker\n"));
        for line in [
            "User=loja-online",
            "NoNewPrivileges=yes",
            "ProtectSystem=strict",
            "CapabilityBoundingSet=",
            "SystemCallFilter=@system-service",
            "EnvironmentFile=/etc/loja-online/env",
            "Environment=RORS_ENV=production",
            "StateDirectory=loja-online",
        ] {
            assert!(serve.lines().any(|l| l == line), "falta `{line}`");
        }
    }

    #[test]
    fn systemd_with_proxy_ports_makes_one_serve_instance_per_port() {
        let dir = project(&[]);
        let files = systemd(dir.path(), None, Some(&[3001, 3002])).unwrap().preview();
        let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            [
                "deploy/systemd/loja-online@.service",
                "deploy/systemd/loja-online-worker.service",
                "deploy/systemd/loja-online-migrate.service"
            ]
        );
        let (_, serve) = &files[0];
        assert!(serve.contains("ExecStart=/srv/loja-online/slots/%i/loja-online serve\n"), "{serve}");
        assert!(serve.contains("WorkingDirectory=/srv/loja-online/slots/%i\n"));
        assert!(serve.contains("Environment=RORS__SERVER__PORT=%i\nEnvironment=RORS__SERVER__HOST=127.0.0.1\n"));
        let sudoers = serve.lines().find(|l| l.starts_with("#   deploy ALL=")).unwrap();
        for cmd in [
            "/usr/bin/systemctl restart loja-online@3001.service",
            "/usr/bin/systemctl disable --now loja-online@3002.service",
            "/usr/bin/systemctl enable loja-online@3002.service",
        ] {
            assert!(sudoers.contains(cmd), "{cmd}: {sudoers}");
        }
        assert!(!sudoers.contains('*'), "sem curingas: {sudoers}");
        let (_, worker) = &files[1];
        assert!(worker.contains("ExecStart=/srv/loja-online/current/loja-online worker\n"));
        assert!(!worker.contains("RORS__SERVER__PORT"));
        for (_, unit) in &files {
            for marker in ["__ENABLE__", "__SUDOERS__", "__LAYOUT__", "__SLOT_ENV__", "__LINK__"] {
                assert!(!unit.contains(marker), "{marker}");
            }
        }
        for bad in [&[3001_u16][..], &[3001, 3001], &[0, 3002], &[1, 2, 3]] {
            assert!(systemd(dir.path(), None, Some(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn systemd_install_path_is_validated() {
        let dir = project(&[]);
        assert!(
            units(dir.path(), Some("/opt/apps/loja/"))[0]
                .1
                .contains("ExecStart=/opt/apps/loja/current/loja-online serve")
        );
        for bad in ["opt/loja", "/", "/srv/../etc", "/srv/lo ja", "/srv/$(id)", "/srv/a\nExecStartPre=/bin/sh"] {
            let err = systemd(dir.path(), Some(bad), None).unwrap_err().to_string();
            assert!(err.contains("inválido"), "{bad}: {err}");
        }
    }

    #[test]
    fn systemd_never_overwrites_a_unit() {
        let dir = project(&[("deploy/systemd/loja-online-worker.service", "[Unit]\n")]);
        let err = systemd(dir.path(), None, None).unwrap_err().to_string();
        assert!(err.contains("já existe"), "{err}");
        assert!(!dir.path().join("deploy/systemd/loja-online.service").exists());
    }

    #[test]
    fn outside_a_rors_project_it_says_where_to_run() {
        let dir = project(&[]);
        fs::remove_file(dir.path().join("rors.toml")).unwrap();
        let err = dockerfile(dir.path()).unwrap_err().to_string();
        assert!(err.contains("projeto RoRs"), "{err}");
    }
}
