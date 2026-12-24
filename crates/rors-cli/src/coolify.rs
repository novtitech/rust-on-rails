//! `rors deploy coolify --eject compose` (ADR 0467): o Docker Compose do app para o Coolify, em
//! `deploy/coolify/docker-compose.yml`. Nada é sobrescrito nem enviado ao Coolify.
//!
//! - `migrate` roda `db migrate` e termina, com `restart: "no"`, que o Coolify deixa fora do
//!   estado do recurso; `web` e `worker` só sobem depois dele;
//! - `web` recebe o domínio do Coolify (`SERVICE_URL_WEB_<porta>`) e tem o `healthcheck` pelo
//!   próprio binário (`<app> health`, ADR 0466): o Coolify só troca o tráfego quando ele responde;
//! - `worker`, com `.jobs()` no app;
//! - com `--with-postgres`, um PostgreSQL no mesmo recurso, com o usuário e a senha gerados pelo
//!   Coolify (`SERVICE_USER_POSTGRES`, `SERVICE_PASSWORD_POSTGRES`);
//! - com `.mailer()` no app, o SMTP que `production` exige (ADR 0470): o remetente e o servidor
//!   ficam obrigatórios no Coolify, a menos que a configuração versionada já os tenha; com
//!   `--with-mailpit`, um Mailpit no mesmo recurso captura os e-mails, com a interface protegida
//!   por usuário e senha gerados pelo Coolify;
//! - com `--with-seaweedfs`, um SeaweedFS no mesmo recurso guarda os arquivos do `.storage()`
//!   (ADR 0474): o app fala S3 com ele pela rede interna, e as URLs assinadas usam o domínio do
//!   serviço; só a chave gerada pelo Coolify tem acesso, e um serviço que termina cria o bucket.
//!
//! Os segredos nunca entram no arquivo: cada um é `${RORS__…:?}`, que o Coolify pede na aba
//! "Environment Variables" e recusa o deploy enquanto faltar.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::data::Plan;

/// Pasta do compose: o Coolify usa a pasta como `Base Directory`, e o build sobe dois níveis.
const DIR: &str = "deploy/coolify";

/// As redes em que o `web` confia no `X-Forwarded-For` (ADR 0471): as privadas, onde o Docker põe
/// o proxy do Coolify. O compose não publica a porta do app, então só os contêineres das redes
/// do recurso e o proxy chegam até ele.
const TRUSTED_PROXIES: &str = r#"["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"]"#;

/// Imagem do `--with-postgres`.
const POSTGRES_IMAGE: &str = "postgres:17-alpine";

/// Imagem do `--with-seaweedfs` (ADR 0474), com tag fixa.
const SEAWEEDFS_IMAGE: &str = "chrislusf/seaweedfs:4.59";

/// O que gerar.
#[derive(Debug, Default)]
pub(crate) struct Options<'a> {
    /// Imagem pronta (`registro/app:tag`); sem ela, o Coolify constrói pelo `Dockerfile`.
    pub(crate) image: Option<&'a str>,
    /// Um PostgreSQL no mesmo recurso do Coolify.
    pub(crate) with_postgres: bool,
    /// Um Mailpit no mesmo recurso, que recebe os e-mails do app sem entregá-los (ADR 0470).
    pub(crate) with_mailpit: bool,
    /// Um SeaweedFS no mesmo recurso, com os arquivos do `.storage()` (ADR 0474).
    pub(crate) with_seaweedfs: bool,
}

/// O próximo passo mostrado depois de gerar.
pub(crate) const NEXT: &str = "versione o arquivo; no Coolify, crie um recurso Docker Compose do repositório com Base Directory \
                               /deploy/coolify e Docker Compose Location /docker-compose.yml, preencha as variáveis \
                               obrigatórias e faça o deploy";

#[derive(Debug)]
struct Project {
    bin: String,
    /// `build:` com a imagem local `<app>:<versão>`, ou a imagem do `--image`.
    source: Source,
    port: u16,
    jobs: bool,
    postgres: bool,
    with_postgres: bool,
    mail: Mail,
    /// A configuração versionada já lista os proxies: o compose não os sobrescreve.
    proxies_configured: bool,
    /// O bucket do `--with-seaweedfs`, com o nome do app.
    bucket: Option<String>,
}

/// O SMTP do app no compose (ADR 0470).
#[derive(Debug)]
enum Mail {
    /// O app não chama `.mailer()`.
    None,
    /// Um servidor de fora: as linhas das chaves que a configuração versionada não tem, de
    /// [`SMTP_KEYS`].
    Smtp { missing: Vec<String> },
    /// O Mailpit do mesmo recurso, pela rede interna e sem TLS (ADR 0469).
    Mailpit,
}

#[derive(Debug)]
enum Source {
    Build { tag: String },
    Image(String),
}

/// `rors deploy coolify --eject compose`.
///
/// # Errors
///
/// Fora de um projeto, sem o `Dockerfile` (e sem `--image`), `--with-postgres` num app sem a
/// feature `postgres`, imagem inválida, ou o arquivo já existe.
pub(crate) fn compose(root: &Path, opts: &Options<'_>) -> Result<Plan> {
    let p = project(root, opts)?;
    let mut plan = Plan::default();
    plan.create(root, &format!("{DIR}/docker-compose.yml"), render(&p))?;
    Ok(plan)
}

fn project(root: &Path, opts: &Options<'_>) -> Result<Project> {
    if !root.join("rors.toml").is_file() {
        bail!("rors.toml não encontrado: execute dentro de um projeto RoRs");
    }
    let manifest: toml::Table = std::fs::read_to_string(root.join("Cargo.toml"))
        .context("lendo Cargo.toml")?
        .parse()
        .context("Cargo.toml inválido")?;
    let package = manifest.get("package").context("Cargo.toml sem [package]")?;
    let bin = package.get("name").and_then(toml::Value::as_str).context("Cargo.toml sem package.name")?.to_owned();
    let app = crate::k8s::k8s_name(&bin)?;
    let version = package.get("version").and_then(toml::Value::as_str).unwrap_or("0.1.0");
    let source = match opts.image {
        Some(image) => {
            crate::k8s::check_image(image)?;
            Source::Image(image.to_owned())
        }
        None => {
            if !root.join("Dockerfile").is_file() {
                bail!(
                    "o Coolify constrói a imagem pelo Dockerfile, e o projeto não tem um: rode `rors generate dockerfile` \
                     ou passe uma imagem pronta com --image"
                );
            }
            Source::Build { tag: format!("{app}:{version}") }
        }
    };
    let postgres = crate::k8s::uses_postgres(&manifest);
    if opts.with_postgres && !postgres {
        bail!(
            "--with-postgres sobe um PostgreSQL para o app, e ele não usa a feature `postgres` da `rors`: no SQLite, o \
             banco fica no volume /data"
        );
    }
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap_or_default();
    let mailer = lib.contains(".mailer()");
    let mail = match (mailer, opts.with_mailpit) {
        (false, true) => bail!(
            "--with-mailpit sobe um Mailpit para os e-mails do app, e ele não chama `.mailer()` em `App::builder()`"
        ),
        (false, false) => Mail::None,
        (true, true) => Mail::Mailpit,
        (true, false) => Mail::Smtp {
            missing: SMTP_KEYS.iter().filter(|(path, _)| !configured(root, path)).map(|(_, line)| line()).collect(),
        },
    };
    let bucket = if opts.with_seaweedfs {
        if !lib.contains(".storage()") {
            bail!(
                "--with-seaweedfs sobe um S3 para os arquivos do app, e ele não chama `.storage()` em `App::builder()`"
            );
        }
        // Um bucket do S3 tem de 3 a 63 caracteres; o nome do app tem até 63.
        Some(if app.len() < 3 { format!("{app}-arquivos") } else { app.clone() })
    } else {
        None
    };
    Ok(Project {
        bin,
        source,
        port: crate::deploy::server_port(root),
        jobs: lib.contains(".jobs()"),
        postgres,
        with_postgres: opts.with_postgres,
        mail,
        proxies_configured: configured(root, &["security", "rate_limit", "trusted_proxies"]),
        bucket,
    })
}

/// Se a configuração versionada de `production` (`config/production.toml`, `config/default.toml`
/// ou `rors.toml`) define `path` com um valor não vazio (texto ou lista). Uma variável no compose
/// sobrescreveria esse valor, então a chave configurada fica fora do `environment`.
fn configured(root: &Path, path: &[&str]) -> bool {
    ["config/production.toml", "config/default.toml", "rors.toml"].iter().any(|rel| {
        let Some(doc) = std::fs::read_to_string(root.join(rel)).ok().and_then(|s| s.parse::<toml::Table>().ok()) else {
            return false;
        };
        let mut value: Option<&toml::Value> = None;
        for (i, key) in path.iter().enumerate() {
            value = if i == 0 { doc.get(*key) } else { value.and_then(|v| v.get(*key)) };
        }
        match value {
            Some(toml::Value::String(s)) => !s.trim().is_empty(),
            Some(toml::Value::Array(items)) => !items.is_empty(),
            // A porta do SMTP (ADR 0482).
            Some(toml::Value::Integer(_)) => true,
            _ => false,
        }
    })
}

/// O `build:` ou o `image:` de um serviço do app.
fn source(p: &Project) -> String {
    match &p.source {
        Source::Build { tag } => {
            format!("    build:\n      context: ../..\n      dockerfile: Dockerfile\n    image: {tag}\n")
        }
        Source::Image(image) => format!("    image: {image}\n"),
    }
}

/// O `environment` comum aos serviços do app.
fn environment(p: &Project) -> String {
    // O banco do `--with-postgres` fica na rede interna do recurso e não tem TLS. Fora do
    // loopback, `production` exige `sslmode=verify-full` (RORS-DB-011): sem a exceção
    // explícita, o boot recusaria a URL.
    let database = if p.with_postgres {
        format!(
            "RORS__DATABASE__URL=postgres://${{SERVICE_USER_POSTGRES}}:${{SERVICE_PASSWORD_POSTGRES}}@postgres:5432/${{POSTGRES_DB:-{}}}\n      \
             - RORS__DATABASE__ALLOW_INSECURE_TLS=true",
            p.bin
        )
    } else if p.postgres {
        "RORS__DATABASE__URL=${RORS__DATABASE__URL:?}".to_owned()
    } else {
        format!("RORS__DATABASE__URL=${{RORS__DATABASE__URL:-sqlite:///data/{}.sqlite3?mode=rwc}}", p.bin)
    };
    format!(
        "      - RORS_ENV=production\n      - RORS__SERVER__HOST=0.0.0.0\n      - RORS__SERVER__PORT={port}\n      \
         - RORS__APP__URL=${{SERVICE_URL_WEB}}\n      - {database}\n{mail}{storage}",
        port = p.port,
        mail = mail_environment(&p.mail),
        storage = p.bucket.as_deref().map(storage_environment).unwrap_or_default(),
    )
}

/// As linhas do S3 do `--with-seaweedfs` no `environment` (ADR 0474). O app fala HTTP com o
/// SeaweedFS pela rede interna (ADR 0468), e o navegador usa o domínio do serviço (ADR 0472).
fn storage_environment(bucket: &str) -> String {
    [
        "RORS__STORAGE__SERVICE=s3".to_owned(),
        format!("RORS__STORAGE__S3__BUCKET={bucket}"),
        "RORS__STORAGE__S3__ENDPOINT=http://seaweedfs:8333".to_owned(),
        "RORS__STORAGE__S3__ALLOW_INSECURE_HTTP=true".to_owned(),
        "RORS__STORAGE__S3__PATH_STYLE=true".to_owned(),
        "RORS__STORAGE__S3__PUBLIC_ENDPOINT=${SERVICE_URL_SEAWEEDFS}".to_owned(),
        "RORS__STORAGE__S3__ACCESS_KEY_ID=${SERVICE_USER_SEAWEEDFS}".to_owned(),
        "RORS__STORAGE__S3__SECRET_ACCESS_KEY=${SERVICE_PASSWORD_SEAWEEDFS}".to_owned(),
    ]
    .iter()
    .map(|text| format!("      - {text}\n"))
    .collect()
}

/// As linhas do SMTP no `environment`: `production` só aceita `mailer.delivery = "smtp"`.
fn mail_environment(mail: &Mail) -> String {
    let line = |text: &str| format!("      - {text}\n");
    match mail {
        Mail::None => String::new(),
        Mail::Smtp { missing } => {
            let mut out = line("RORS__MAILER__DELIVERY=smtp");
            for text in missing {
                out.push_str(&line(text));
            }
            out
        }
        Mail::Mailpit => [
            "RORS__MAILER__FROM=${RORS__MAILER__FROM:-App <nao-responda@example.com>}",
            "RORS__MAILER__DELIVERY=smtp",
            "RORS__MAILER__SMTP__HOST=mailpit",
            "RORS__MAILER__SMTP__PORT=1025",
            "RORS__MAILER__SMTP__TLS=none",
            "RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT=true",
        ]
        .iter()
        .map(|text| line(text))
        .collect(),
    }
}

/// As chaves do SMTP que viram variáveis do Coolify quando a configuração versionada não as tem
/// (ADRs 0470 e 0482). O remetente e o servidor são obrigatórios (`:?`). A porta vem com o padrão
/// do framework, e o usuário e a senha vêm vazios (um SMTP sem autenticação): o Coolify os
/// mostra para preencher, e a senha nunca é escrita no arquivo.
type SmtpLine = fn() -> String;
const SMTP_KEYS: [(&[&str], SmtpLine); 5] = [
    (&["mailer", "from"], || "RORS__MAILER__FROM=${RORS__MAILER__FROM:?}".to_owned()),
    (&["mailer", "smtp", "host"], || "RORS__MAILER__SMTP__HOST=${RORS__MAILER__SMTP__HOST:?}".to_owned()),
    (&["mailer", "smtp", "port"], || {
        format!(
            "RORS__MAILER__SMTP__PORT=${{RORS__MAILER__SMTP__PORT:-{}}}",
            rors_core::config::SmtpSection::default().port
        )
    }),
    (&["mailer", "smtp", "username"], || "RORS__MAILER__SMTP__USERNAME=${RORS__MAILER__SMTP__USERNAME:-}".to_owned()),
    (&["mailer", "smtp", "password"], || "RORS__MAILER__SMTP__PASSWORD=${RORS__MAILER__SMTP__PASSWORD:-}".to_owned()),
];

/// O que um serviço do app espera antes de subir, e o volume do SQLite.
fn wiring(p: &Project, after_migrate: bool) -> String {
    let mut out = String::new();
    if after_migrate || p.with_postgres {
        out.push_str("    depends_on:\n");
        if after_migrate {
            out.push_str("      migrate:\n        condition: service_completed_successfully\n");
            if p.bucket.is_some() {
                out.push_str("      seaweedfs-init:\n        condition: service_completed_successfully\n");
            }
        }
        if p.with_postgres {
            out.push_str("      postgres:\n        condition: service_healthy\n");
        }
    }
    if !p.postgres {
        out.push_str("    volumes:\n      - app-data:/data\n");
    }
    out
}

fn render(p: &Project) -> String {
    let src = source(p);
    let env = environment(p);
    let mut out = format!(
        "# Gerado por `rors deploy coolify --eject compose` (ADR 0467). O arquivo é do projeto: edite à vontade.\n\
         #\n\
         # No Coolify: + New → Resource → o repositório → Build Pack \"Docker Compose\", com\n\
         #   Base Directory: /deploy/coolify   e   Docker Compose Location: /docker-compose.yml\n\
         # Na aba \"Environment Variables\", preencha as que o Coolify marcar como obrigatórias.\n\
         # O domínio do web precisa começar com https:// (Configuration → General → Domains): ele vira\n\
         # o app.url, e production recusa http (RORS-CFG-002). Sem um Wildcard Domain https no servidor,\n\
         # o Coolify gera http://<serviço>.<ip>.sslip.io.\n\
         # O serviço web recebe o domínio (SERVICE_URL_WEB_{port}); o proxy do Coolify termina o TLS e\n\
         # fala HTTP com o app. O web confia no X-Forwarded-For das redes privadas, onde fica o proxy,\n\
         # para o limite de requisições usar o IP do cliente (ADR 0471): não publique a porta do app.\n\
         #\n\
         # A cada versão, o `migrate` roda `db migrate` e termina; o web e o worker só sobem depois\n\
         # dele, e o Coolify só troca o tráfego quando o `health` do web responde 200 (ADR 0466).\n\
         # Outros segredos (chaves do S3…): acrescente `- RORS__SECAO__CHAVE=${{RORS__SECAO__CHAVE:?}}` ao\n\
         # environment dos serviços que os usam. Nunca escreva o valor aqui.\n\
         services:\n  migrate:\n{src}    command: [\"db\", \"migrate\"]\n    restart: \"no\"\n    \
         environment:\n{env}{migrate_wiring}\
         \n  web:\n{src}    command: [\"serve\"]\n    restart: unless-stopped\n    environment:\n      - SERVICE_URL_WEB_{port}\n{proxies}{env}\
         {web_wiring}    expose:\n      - \"{port}\"\n    healthcheck:\n      test: [\"CMD\", \"/app/{bin}\", \"health\"]\n      interval: 5s\n      \
         timeout: 5s\n      retries: 12\n      start_period: 10s\n",
        port = p.port,
        bin = p.bin,
        migrate_wiring = wiring(p, false),
        proxies = if p.proxies_configured {
            String::new()
        } else {
            format!("      - 'RORS__SECURITY__RATE_LIMIT__TRUSTED_PROXIES={TRUSTED_PROXIES}'\n")
        },
        web_wiring = wiring(p, true),
    );
    if p.jobs {
        out.push_str(&format!(
            "\n  # Com jobs.scheduler_in_worker (padrão), o agendador dos jobs com cron roda aqui (ADR 0046).\n  \
             worker:\n{src}    command: [\"worker\"]\n    restart: unless-stopped\n    environment:\n{env}{wiring}",
            wiring = wiring(p, true),
        ));
    }
    if p.with_postgres {
        out.push_str(&format!(
            "\n  postgres:\n    image: {POSTGRES_IMAGE}\n    restart: unless-stopped\n    volumes:\n      \
             - postgres-data:/var/lib/postgresql/data\n    environment:\n      - POSTGRES_USER=${{SERVICE_USER_POSTGRES}}\n      \
             - POSTGRES_PASSWORD=${{SERVICE_PASSWORD_POSTGRES}}\n      - POSTGRES_DB=${{POSTGRES_DB:-{bin}}}\n    \
             healthcheck:\n      test: [\"CMD-SHELL\", \"pg_isready -U $${{POSTGRES_USER}} -d $${{POSTGRES_DB}}\"]\n      \
             interval: 5s\n      timeout: 5s\n      retries: 10\n",
            bin = p.bin,
        ));
    }
    if matches!(p.mail, Mail::Mailpit) {
        out.push_str(&format!(
            "\n  # Recebe os e-mails do app sem entregá-los (ADR 0470). Os e-mails levam links com token: a\n  \
             # interface no domínio do serviço pede o usuário e a senha que o Coolify gera.\n  \
             mailpit:\n    image: {image}\n    restart: unless-stopped\n    environment:\n      \
             - SERVICE_URL_MAILPIT_8025\n      \
             - MP_UI_AUTH=${{SERVICE_USER_MAILPIT}}:${{SERVICE_PASSWORD_MAILPIT}}\n",
            image = crate::deploy::COMPOSE_MAILPIT_IMAGE,
        ));
    }
    if let Some(bucket) = &p.bucket {
        out.push_str(&seaweedfs(bucket));
    }
    let volumes: Vec<&str> = [
        (!p.postgres).then_some("app-data"),
        p.with_postgres.then_some("postgres-data"),
        p.bucket.is_some().then_some("seaweedfs-data"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !volumes.is_empty() {
        out.push_str("\nvolumes:\n");
        for volume in volumes {
            out.push_str(&format!("  {volume}:\n"));
        }
    }
    out
}

/// O SeaweedFS do `--with-seaweedfs` e o serviço que cria o bucket (ADR 0474). A configuração do
/// S3 tem uma identidade só, com a chave gerada pelo Coolify: sem ela, nada é lido nem gravado.
fn seaweedfs(bucket: &str) -> String {
    let identities = r#"{"identities":[{"name":"app","credentials":[{"accessKey":"%s","secretKey":"%s"}],"actions":["Admin","Read","List","Tagging","Write"]}]}"#;
    [
        "",
        "  # Os arquivos do app (ADR 0474). O app fala S3 com ele pela rede interna; o navegador baixa e",
        "  # envia pelas URLs assinadas para o domínio do serviço (SERVICE_URL_SEAWEEDFS_8333). Só a chave",
        "  # que o Coolify gera tem acesso: não há leitura anônima.",
        "  seaweedfs:",
        &format!("    image: {SEAWEEDFS_IMAGE}"),
        "    restart: unless-stopped",
        r#"    entrypoint: ["/bin/sh", "-c"]"#,
        "    command:",
        "      - >-",
        &format!("        printf '{identities}'"),
        r#"        "$$S3_ACCESS_KEY" "$$S3_SECRET_KEY" > /tmp/s3.json &&"#,
        "        exec weed server -dir=/data -s3 -s3.port=8333 -s3.config=/tmp/s3.json -master.volumeSizeLimitMB=512",
        "    environment:",
        "      - SERVICE_URL_SEAWEEDFS_8333",
        "      - S3_ACCESS_KEY=${SERVICE_USER_SEAWEEDFS}",
        "      - S3_SECRET_KEY=${SERVICE_PASSWORD_SEAWEEDFS}",
        "    volumes:",
        "      - seaweedfs-data:/data",
        "    healthcheck:",
        r#"      test: ["CMD", "wget", "-q", "-O", "/dev/null", "http://127.0.0.1:8333/healthz"]"#,
        "      interval: 5s",
        "      timeout: 5s",
        "      retries: 12",
        "      start_period: 10s",
        "",
        "  # Cria o bucket do app e termina; nas versões seguintes, ele já existe e nada muda.",
        "  seaweedfs-init:",
        &format!("    image: {SEAWEEDFS_IMAGE}"),
        r#"    restart: "no""#,
        r#"    entrypoint: ["/bin/sh", "-c"]"#,
        "    command:",
        "      - >-",
        "        for i in $$(seq 30); do",
        &format!("        echo 's3.bucket.create -name {bucket}' | weed shell -master=seaweedfs:9333 2>&1"),
        "        | grep -E 'created bucket|already exists' && exit 0;",
        "        sleep 2; done; exit 1",
        "    depends_on:",
        "      seaweedfs:",
        "        condition: service_healthy",
        "",
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_dir(features: &str, lib: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[app]\n").unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            format!(
                "[package]\nname = \"minha_loja\"\nversion = \"0.3.1\"\n\n[dependencies]\nrors = {{ version = \"0.6\", features = [{features}] }}\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.path().join("Dockerfile"), "FROM scratch\n").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/production.toml"), "[server]\nport = 8080\n").unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), lib).unwrap();
        dir
    }

    fn generated(dir: &tempfile::TempDir, opts: &Options<'_>) -> String {
        let files = compose(dir.path(), opts).unwrap().preview();
        let [(path, yaml)] = files.as_slice() else { panic!("um arquivo só: {files:?}") };
        assert_eq!(path, "deploy/coolify/docker-compose.yml");
        yaml.clone()
    }

    #[test]
    fn the_web_trusts_the_forwarded_client_ip_only_from_private_networks() {
        let dir = project_dir("\"postgres\"", "App::builder().database().jobs()");
        let yaml = generated(&dir, &Options::default());
        let prefix = "      - 'RORS__SECURITY__RATE_LIMIT__TRUSTED_PROXIES=";
        assert_eq!(yaml.matches(prefix).count(), 1, "só o web atende requisições: {yaml}");
        let web = yaml.split("\n  web:\n").nth(1).unwrap().split("\n  worker:\n").next().unwrap();
        let line = web.lines().find(|l| l.starts_with(prefix)).expect("no web");
        let raw = line.strip_prefix(prefix).and_then(|l| l.strip_suffix('\'')).unwrap();
        let value: toml::Table = format!("v = {raw}").parse().expect("a variável é uma lista TOML, como o rors lê");
        let nets: Vec<&str> = value["v"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(nets, ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"]);
        assert!(!yaml.contains("    ports:"), "a porta do app não é publicada: só o proxy e o recurso chegam nele");
        // A porta interna do web, que o Coolify 4.7 pede para rotear o domínio editado na interface; o
        // `expose` só abre a porta na rede do recurso, sem publicá-la no host.
        assert!(
            web.contains("      - SERVICE_URL_WEB_8080\n") && web.contains("    expose:\n      - \"8080\"\n"),
            "{web}"
        );
        assert_eq!(yaml.matches("    expose:\n").count(), 1, "só o web recebe o domínio do app: {yaml}");
        // O domínio http do sslip.io que o Coolify gera derruba o boot: o cabeçalho diz como evitar.
        assert!(yaml.contains("# O domínio do web precisa começar com https://"), "{yaml}");
        assert!(yaml.contains("RORS-CFG-002") && yaml.contains("sslip.io"), "{yaml}");

        std::fs::write(
            dir.path().join("config/production.toml"),
            "[security.rate_limit]\ntrusted_proxies = [\"10.0.1.0/24\"]\n",
        )
        .unwrap();
        assert!(!generated(&dir, &Options::default()).contains("TRUSTED_PROXIES"), "a lista do projeto vale");
    }

    #[test]
    fn a_mailer_app_asks_coolify_for_what_production_requires() {
        let dir = project_dir("\"postgres\"", "App::builder().database().jobs().mailer()");
        let yaml = generated(&dir, &Options::default());
        for line in [
            "      - RORS__MAILER__FROM=${RORS__MAILER__FROM:?}\n",
            "      - RORS__MAILER__DELIVERY=smtp\n",
            "      - RORS__MAILER__SMTP__HOST=${RORS__MAILER__SMTP__HOST:?}\n",
        ] {
            assert_eq!(yaml.matches(line).count(), 3, "migrate, web e worker: {line}");
        }
        assert!(!yaml.contains("  mailpit:\n") && !yaml.contains("ALLOW_INSECURE_PLAINTEXT"), "{yaml}");
        // ADR 0482: a porta, o usuário e a senha aparecem no Coolify, opcionais; a senha, só a variável.
        for line in [
            "      - RORS__MAILER__SMTP__PORT=${RORS__MAILER__SMTP__PORT:-587}\n",
            "      - RORS__MAILER__SMTP__USERNAME=${RORS__MAILER__SMTP__USERNAME:-}\n",
            "      - RORS__MAILER__SMTP__PASSWORD=${RORS__MAILER__SMTP__PASSWORD:-}\n",
        ] {
            assert_eq!(yaml.matches(line).count(), 3, "migrate, web e worker: {line}");
        }

        // O que a configuração versionada já define não vira variável: uma vazia o apagaria.
        std::fs::write(
            dir.path().join("config/production.toml"),
            "[mailer]\nfrom = \"Loja <loja@exemplo.com>\"\n[mailer.smtp]\nhost = \"smtp.exemplo.com\"\nport = 465\n\
             username = \"loja\"\n",
        )
        .unwrap();
        let yaml = generated(&dir, &Options::default());
        for key in [
            "RORS__MAILER__FROM",
            "RORS__MAILER__SMTP__HOST",
            "RORS__MAILER__SMTP__PORT",
            "RORS__MAILER__SMTP__USERNAME",
        ] {
            assert!(!yaml.contains(key), "{key} vem do arquivo: {yaml}");
        }
        assert_eq!(yaml.matches("RORS__MAILER__SMTP__PASSWORD=${RORS__MAILER__SMTP__PASSWORD:-}").count(), 3);
        assert_eq!(yaml.matches("      - RORS__MAILER__DELIVERY=smtp\n").count(), 3);

        // Um valor vazio no arquivo não conta: o boot o recusaria, e o Coolify precisa pedi-lo.
        std::fs::write(dir.path().join("config/production.toml"), "[mailer]\nfrom = \" \"\n").unwrap();
        let yaml = generated(&dir, &Options::default());
        assert_eq!(yaml.matches("      - RORS__MAILER__FROM=${RORS__MAILER__FROM:?}\n").count(), 3, "{yaml}");

        let plain = project_dir("\"postgres\"", "App::builder().database()");
        assert!(!generated(&plain, &Options::default()).contains("RORS__MAILER"), "sem .mailer(), sem SMTP");
    }

    #[test]
    fn with_mailpit_captures_the_mail_behind_a_password() {
        let dir = project_dir("\"postgres\"", "App::builder().database().mailer()");
        let yaml = generated(&dir, &Options { with_mailpit: true, ..Options::default() });
        assert!(yaml.contains("  mailpit:\n    image: axllent/mailpit:v1.34\n"), "{yaml}");
        assert!(yaml.contains("      - SERVICE_URL_MAILPIT_8025\n"));
        assert!(
            yaml.contains("      - MP_UI_AUTH=${SERVICE_USER_MAILPIT}:${SERVICE_PASSWORD_MAILPIT}\n"),
            "a interface mostra links com token: só com senha"
        );
        for line in [
            "      - RORS__MAILER__SMTP__HOST=mailpit\n",
            "      - RORS__MAILER__SMTP__PORT=1025\n",
            "      - RORS__MAILER__SMTP__TLS=none\n",
            "      - RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT=true\n",
        ] {
            assert_eq!(yaml.matches(line).count(), 2, "migrate e web: {line}");
        }
        assert!(!yaml.contains("RORS__MAILER__SMTP__HOST:?"), "o servidor é o do recurso");

        let plain = project_dir("\"postgres\"", "App::builder().database()");
        let err = compose(plain.path(), &Options { with_mailpit: true, ..Options::default() }).unwrap_err();
        assert!(err.to_string().contains(".mailer()"), "{err}");
    }

    #[test]
    fn with_seaweedfs_keeps_the_files_in_a_private_bucket_of_the_same_resource() {
        let dir = project_dir("\"postgres\"", "App::builder().database().jobs().storage()");
        let yaml = generated(&dir, &Options { with_postgres: true, with_seaweedfs: true, ..Options::default() });
        assert!(yaml.contains("  seaweedfs:\n    image: chrislusf/seaweedfs:4.59\n"), "{yaml}");
        assert!(yaml.contains("  seaweedfs-init:\n    image: chrislusf/seaweedfs:4.59\n    restart: \"no\"\n"));
        assert!(yaml.contains("      - SERVICE_URL_SEAWEEDFS_8333\n"), "o domínio das URLs assinadas");
        assert!(yaml.contains("echo 's3.bucket.create -name minha-loja' | weed shell -master=seaweedfs:9333"));
        assert!(yaml.contains("| grep -E 'created bucket|already exists' && exit 0;"), "repetir não falha");
        assert!(yaml.contains(r#""actions":["Admin","Read","List","Tagging","Write"]"#), "{yaml}");
        assert!(!yaml.contains("anonymous"), "sem identidade anônima: nada é lido sem a chave");
        for line in [
            "      - RORS__STORAGE__SERVICE=s3\n",
            "      - RORS__STORAGE__S3__BUCKET=minha-loja\n",
            "      - RORS__STORAGE__S3__ENDPOINT=http://seaweedfs:8333\n",
            "      - RORS__STORAGE__S3__ALLOW_INSECURE_HTTP=true\n",
            "      - RORS__STORAGE__S3__PATH_STYLE=true\n",
            "      - RORS__STORAGE__S3__PUBLIC_ENDPOINT=${SERVICE_URL_SEAWEEDFS}\n",
            "      - RORS__STORAGE__S3__ACCESS_KEY_ID=${SERVICE_USER_SEAWEEDFS}\n",
            "      - RORS__STORAGE__S3__SECRET_ACCESS_KEY=${SERVICE_PASSWORD_SEAWEEDFS}\n",
        ] {
            assert_eq!(yaml.matches(line).count(), 3, "migrate, web e worker: {line}");
        }
        let init = "      seaweedfs-init:\n        condition: service_completed_successfully\n";
        assert_eq!(yaml.matches(init).count(), 2, "web e worker esperam o bucket: {yaml}");
        assert!(yaml.contains("  seaweedfs-data:\n"), "os arquivos ficam num volume");

        let short = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                std::fs::copy(entry.path(), short.path().join(entry.file_name())).unwrap();
            }
        }
        let cargo = std::fs::read_to_string(short.path().join("Cargo.toml")).unwrap().replace("minha_loja", "ab");
        std::fs::write(short.path().join("Cargo.toml"), cargo).unwrap();
        std::fs::create_dir_all(short.path().join("src")).unwrap();
        std::fs::write(short.path().join("src/lib.rs"), "App::builder().storage()").unwrap();
        let yaml = generated(&short, &Options { with_seaweedfs: true, ..Options::default() });
        assert!(yaml.contains("RORS__STORAGE__S3__BUCKET=ab-arquivos\n"), "o bucket tem ao menos 3 caracteres");

        let plain = project_dir("\"postgres\"", "App::builder().database()");
        let err = compose(plain.path(), &Options { with_seaweedfs: true, ..Options::default() }).unwrap_err();
        assert!(err.to_string().contains(".storage()"), "{err}");
        assert!(!generated(&plain, &Options::default()).contains("seaweedfs"), "sem a opção, sem S3");
    }

    #[test]
    fn a_postgres_app_with_jobs_gets_migrate_web_and_worker() {
        let dir = project_dir("\"postgres\"", "App::builder().database().jobs()");
        let yaml = generated(&dir, &Options::default());
        for service in ["  migrate:\n", "  web:\n", "  worker:\n"] {
            assert!(yaml.contains(service), "{service}: {yaml}");
        }
        assert!(!yaml.contains("  postgres:\n"), "sem --with-postgres, o banco vem de fora");
        assert!(
            yaml.contains(
                "    build:\n      context: ../..\n      dockerfile: Dockerfile\n    image: minha-loja:0.3.1\n"
            )
        );
        assert!(yaml.contains("    command: [\"db\", \"migrate\"]\n    restart: \"no\"\n    environment:\n"));
        assert!(!yaml.contains("exclude_from_hc"), "só chaves do Compose: o `docker compose config` valida o arquivo");
        assert!(yaml.contains("      - SERVICE_URL_WEB_8080\n"), "o domínio do Coolify na porta do app");
        assert!(
            yaml.contains("      - RORS__SERVER__PORT=8080\n") && yaml.contains("      - RORS__SERVER__HOST=0.0.0.0\n")
        );
        assert!(yaml.contains("      - RORS__APP__URL=${SERVICE_URL_WEB}\n"));
        assert_eq!(
            yaml.matches("      - RORS__DATABASE__URL=${RORS__DATABASE__URL:?}\n").count(),
            3,
            "obrigatória em todos"
        );
        assert!(!yaml.contains("ALLOW_INSECURE_TLS"), "a URL de fora escolhe o próprio `sslmode`");
        assert!(
            yaml.contains("      test: [\"CMD\", \"/app/minha_loja\", \"health\"]\n"),
            "o healthcheck pelo binário"
        );
        assert_eq!(
            yaml.matches("        condition: service_completed_successfully\n").count(),
            2,
            "web e worker esperam"
        );
        assert!(!yaml.contains("volumes:"), "no PostgreSQL, nada de volume do app: {yaml}");
        assert!(!yaml.contains('\t'), "YAML sem tabulação");
    }

    #[test]
    fn with_postgres_adds_the_database_with_credentials_from_coolify() {
        let dir = project_dir("\"postgres\"", "App::builder().database()");
        let yaml = generated(&dir, &Options { with_postgres: true, ..Options::default() });
        assert!(yaml.contains("  postgres:\n    image: postgres:17-alpine\n"));
        assert!(yaml.contains(
            "      - RORS__DATABASE__URL=postgres://${SERVICE_USER_POSTGRES}:${SERVICE_PASSWORD_POSTGRES}@postgres:5432/${POSTGRES_DB:-minha_loja}\n"
        ));
        assert!(!yaml.contains("RORS__DATABASE__URL:?"), "a URL sai das credenciais geradas");
        assert_eq!(
            yaml.matches(
                "@postgres:5432/${POSTGRES_DB:-minha_loja}\n      - RORS__DATABASE__ALLOW_INSECURE_TLS=true\n"
            )
            .count(),
            2,
            "o banco interno não tem TLS, e `production` exigiria `sslmode=verify-full` (RORS-DB-011)"
        );
        assert_eq!(yaml.matches("        condition: service_healthy\n").count(), 2, "migrate e web esperam o banco");
        assert!(yaml.contains("pg_isready -U $${POSTGRES_USER} -d $${POSTGRES_DB}"), "o `$$` escapa do compose");
        assert!(yaml.ends_with("volumes:\n  postgres-data:\n"), "{yaml}");
        assert!(!yaml.contains("  worker:\n"), "sem .jobs(), sem worker");
    }

    #[test]
    fn a_sqlite_app_keeps_the_database_in_a_shared_volume() {
        let dir = project_dir("\"sqlite\"", "App::builder().database().jobs()");
        let yaml = generated(&dir, &Options::default());
        assert_eq!(
            yaml.matches(
                "      - RORS__DATABASE__URL=${RORS__DATABASE__URL:-sqlite:///data/minha_loja.sqlite3?mode=rwc}\n"
            )
            .count(),
            3
        );
        assert_eq!(yaml.matches("    volumes:\n      - app-data:/data\n").count(), 3, "migrate, web e worker");
        assert!(yaml.ends_with("volumes:\n  app-data:\n"), "{yaml}");
    }

    #[test]
    fn an_image_replaces_the_build_and_bad_inputs_are_refused() {
        let dir = project_dir("\"postgres\"", "");
        let yaml = generated(&dir, &Options { image: Some("ghcr.io/org/loja:1.4.2"), ..Options::default() });
        assert!(!yaml.contains("build:"));
        assert_eq!(yaml.matches("    image: ghcr.io/org/loja:1.4.2\n").count(), 2, "migrate e web");

        let err = compose(dir.path(), &Options { image: Some("loja:latest"), ..Options::default() }).unwrap_err();
        assert!(err.to_string().contains("imagem inválida"), "{err}");

        let sqlite = project_dir("\"sqlite\"", "");
        let err = compose(sqlite.path(), &Options { with_postgres: true, ..Options::default() }).unwrap_err();
        assert!(err.to_string().contains("--with-postgres"), "{err}");

        std::fs::remove_file(dir.path().join("Dockerfile")).unwrap();
        let err = compose(dir.path(), &Options::default()).unwrap_err();
        assert!(err.to_string().contains("rors generate dockerfile"), "{err}");
        assert!(compose(dir.path(), &Options { image: Some("loja@sha256:"), ..Options::default() }).is_err());

        let existing = project_dir("\"postgres\"", "");
        std::fs::create_dir_all(existing.path().join("deploy/coolify")).unwrap();
        std::fs::write(existing.path().join("deploy/coolify/docker-compose.yml"), "meu\n").unwrap();
        let err = compose(existing.path(), &Options::default()).unwrap_err();
        assert!(err.to_string().contains("já existe"), "{err}");
    }
}
