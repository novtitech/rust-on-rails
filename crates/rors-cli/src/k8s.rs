//! `rors deploy k8s --eject kustomize` (ADR 0224): os manifestos do Kubernetes em `deploy/k8s/`,
//! para o `kubectl apply -k` (docs/11 §Kubernetes). Nada é sobrescrito nem aplicado.
//!
//! - `Deployment` por papel: `web` (`serve`) e, com `.jobs()` no app, `worker` (com o agendador,
//!   se `jobs.scheduler_in_worker`), com `securityContext` compatível com o Pod Security
//!   `restricted` e o sistema de arquivos só de leitura;
//! - `Service` com a porta `http` e o rótulo `app.kubernetes.io/name`, que o `ServiceMonitor`
//!   do `rors g monitoring --prometheus` seleciona;
//! - `HorizontalPodAutoscaler` (CPU), `PodDisruptionBudget` e `NetworkPolicy` (só o web
//!   recebe tráfego, e só na porta `http`);
//! - `Ingress` com TLS, só com `--host`; com `--gateway` (ADR 0228), um `HTTPRoute` do Gateway API
//!   no lugar dele;
//! - a migração num `Job` à parte, em `deploy/k8s/migrate/`, aplicado e esperado antes do resto;
//! - com `--keda` (ADR 0225), o `ScaledObject` do KEDA que escala o worker pela fila `rors_jobs`.
//!
//! Com `--external-secrets` (ADR 0229), um `ExternalSecret` cria esses Secrets a partir do
//! gerenciador de segredos. Os segredos nunca entram nos arquivos: o app lê `RORS__*` do Secret `<app>-env`, e o token
//! do `/metrics` do Secret `<app>-metrics`, que a pessoa cria com o `kubectl`.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::data::Plan;
use crate::workers::{Worker, workers};

const DIR: &str = "deploy/k8s";

/// O que gerar.
#[derive(Debug)]
pub(crate) struct Options<'a> {
    /// Imagem (`registro/app:tag`); sem ela, `<app>:<versão do Cargo.toml>`.
    pub(crate) image: Option<&'a str>,
    /// Domínio do `Ingress`; sem ele, nada de `Ingress`.
    pub(crate) host: Option<&'a str>,
    /// Escalar o worker pela fila com o KEDA (ADR 0225).
    pub(crate) keda: bool,
    /// O Gateway (`[namespace/]nome`) do `HTTPRoute`, no lugar do `Ingress` (ADR 0228).
    pub(crate) gateway: Option<&'a str>,
    /// O `ClusterSecretStore` de onde o `ExternalSecret` lê os segredos (ADR 0229).
    pub(crate) external_secrets: Option<&'a str>,
    /// Grupos de workers, `nome=fila1,fila2` (ADR 0232); vazio: um worker com `jobs.queues`.
    pub(crate) workers: &'a [String],
    /// Escala do web por requisições por segundo, com o KEDA (ADR 0236): o alvo por réplica e o
    /// endereço do Prometheus que tem as métricas do app.
    pub(crate) rps: Option<Rps<'a>>,
    /// Canary do web com o Argo Rollouts e a análise pelos SLOs (ADR 0237): o endereço do
    /// Prometheus que tem as regras do `rors g monitoring --slo`.
    pub(crate) rollouts: Option<&'a str>,
    /// Os limites de réplicas do web, `<min>-<max>` (ADR 0300); sem eles, de 2 a 10.
    pub(crate) web_replicas: Option<&'a str>,
    /// Os limites de réplicas de cada worker no `--keda`, `<min>-<max>` (ADR 0301); sem eles,
    /// de 1 a 10.
    /// Repetível: sem prefixo vale para todo worker; `<grupo>:…` só para um grupo do `--worker`
    /// (ADR 0315).
    pub(crate) worker_replicas: &'a [String],
    /// Os recursos do contêiner do web, `cpu=…,memory=…,memory-limit=…` (ADR 0302).
    pub(crate) web_resources: Option<&'a str>,
    /// Os recursos do contêiner de cada worker, no mesmo formato (ADR 0302).
    /// Repetível: sem prefixo vale para todo worker; `<grupo>:…` só para um grupo do `--worker`
    /// (ADR 0314).
    pub(crate) worker_resources: &'a [String],
    /// Os recursos do contêiner do `Job` da migração, no mesmo formato (ADR 0311); sem eles, os do
    /// web (ADR 0304).
    pub(crate) migrate_resources: Option<&'a str>,
    /// Os passos do canary do `--rollouts`, `<peso>:<pausa>,…` (ADR 0306); sem eles, `20:5m,50:5m`.
    pub(crate) canary_steps: Option<&'a str>,
    /// O prazo do `Job` da migração, `<n>s`, `<n>m` ou `<n>h` (ADR 0338); sem ele, `10m`.
    pub(crate) migrate_timeout: Option<&'a str>,
}

/// A escala do web por requisições por segundo (ADR 0236).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rps<'a> {
    /// Requisições por segundo por réplica.
    pub(crate) target: u32,
    /// O endereço do Prometheus (`http://prometheus.monitoring:9090`).
    pub(crate) prometheus: &'a str,
}

/// Limite do alvo de requisições por segundo por réplica.
const MAX_RPS: u32 = 100_000;

/// As réplicas do web sem `--web-replicas`.
const WEB_REPLICAS: (u32, u32) = (2, 10);

/// As réplicas de cada worker no `--keda` sem `--worker-replicas`.
const WORKER_REPLICAS: (u32, u32) = (1, 10);

/// Mais réplicas aceitas em `--web-replicas` e `--worker-replicas`.
const MAX_REPLICAS: u32 = 1000;

/// Os passos do canary sem `--canary-steps`: 20% e 50% das réplicas, 5 minutos em cada.
const CANARY_STEPS: &str = "20:5m,50:5m";

/// Mais passos aceitos em `--canary-steps`.
const MAX_CANARY_STEPS: usize = 10;

/// Mais CPU aceita em `--web-resources` e `--worker-resources`, em milicores (256 núcleos).
const MAX_CPU_MILLI: u64 = 256_000;

/// Menos memória aceita em `--web-resources` e `--worker-resources`, em bytes (1 MiB).
const MIN_MEMORY_BYTES: u64 = 1 << 20;

/// Mais memória aceita em `--web-resources` e `--worker-resources`, em bytes (1 TiB).
const MAX_MEMORY_BYTES: u64 = 1 << 40;

/// Os sufixos de memória aceitos e quantos bytes cada um vale (ADR 0321): os binários do
/// Kubernetes (`Ki` a `Ti`) e os decimais (`k` a `T`). O número sem sufixo, em bytes, fica de
/// fora: `memory=128` é quase sempre um `128Mi` esquecido.
const MEMORY_UNITS: [(&str, u64); 8] = [
    ("Ki", 1 << 10),
    ("Mi", 1 << 20),
    ("Gi", 1 << 30),
    ("Ti", 1 << 40),
    ("k", 1_000),
    ("M", 1_000_000),
    ("G", 1_000_000_000),
    ("T", 1_000_000_000_000),
];

/// Os recursos de um contêiner (ADR 0302): o pedido de CPU, o pedido e o limite de memória. Sem
/// limite de CPU, de propósito: ele estrangula o processo mesmo com o nó ocioso.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resources {
    cpu: String,
    memory: String,
    memory_limit: String,
}

impl Default for Resources {
    fn default() -> Self {
        Self { cpu: "100m".into(), memory: "128Mi".into(), memory_limit: "512Mi".into() }
    }
}

impl Resources {
    /// O bloco `resources:` do contêiner, com a indentação dos Deployments.
    fn yaml(&self) -> String {
        format!(
            "          resources:\n            requests:\n              cpu: {}\n              memory: {}\n            \
             limits:\n              memory: {}\n",
            self.cpu, self.memory, self.memory_limit
        )
    }
}

/// Os fatos do projeto que os manifestos usam.
#[derive(Debug)]
struct Project {
    /// Nome do Kubernetes (RFC 1123), igual ao `job` das regras do Prometheus.
    app: String,
    /// Nome do binário, para o `command`.
    bin: String,
    image_name: String,
    image_pin: Pin,
    port: u16,
    health: String,
    jobs: bool,
    /// O app usa o PostgreSQL (feature `postgres` da `rors`).
    postgres: bool,
    /// `jobs.concurrency`: os jobs ao mesmo tempo em cada worker.
    concurrency: u32,
    /// `jobs.queues`: as filas que o worker atende (só com `--keda`).
    queues: Vec<String>,
    /// Os Deployments de worker (com `.jobs()`).
    workers: Vec<Worker>,
    keda: bool,
    /// Os Secrets vêm de um `ExternalSecret` (ADR 0229).
    external_secrets: bool,
    /// O alvo por réplica e o Prometheus da escala por RPS (ADR 0236).
    rps: Option<(u32, String)>,
    /// O Prometheus e os SLOs (nome e limite) da análise do canary (ADR 0237).
    rollouts: Option<(String, Vec<(String, String)>)>,
    /// O mínimo e o máximo de réplicas do web (ADR 0300).
    web_replicas: (u32, u32),
    /// O mínimo e o máximo de réplicas de cada worker no `--keda` (ADR 0301).
    worker_replicas: (u32, u32),
    /// Os limites de réplicas de um grupo de worker (ADR 0315), no lugar dos de todo worker.
    group_replicas: std::collections::BTreeMap<String, (u32, u32)>,
    /// Os recursos do contêiner do web (ADR 0302).
    web_resources: Resources,
    /// Os recursos do contêiner de cada worker (ADR 0302).
    worker_resources: Resources,
    /// Os recursos de um grupo de worker (ADR 0314), no lugar dos de todo worker.
    group_resources: std::collections::BTreeMap<String, Resources>,
    /// Os recursos do contêiner do `Job` da migração (ADR 0311).
    migrate_resources: Resources,
    /// O prazo do `Job` da migração (ADR 0338): como foi escrito, para o `kubectl wait`, e em
    /// segundos, para o `activeDeadlineSeconds`.
    migrate_timeout: (String, u32),
    /// Os passos do canary (ADR 0306): o peso da versão nova e a pausa depois dele.
    /// Sem pausa (`None`), o passo espera a promoção manual (ADR 0312).
    canary_steps: Vec<(u32, Option<String>)>,
}

impl Project {
    /// O `apiVersion` e o `kind` do web: `Rollout` com o Argo Rollouts, senão `Deployment`.
    fn web_kind(&self) -> (&'static str, &'static str) {
        if self.rollouts.is_some() { ("argoproj.io/v1alpha1", "Rollout") } else { ("apps/v1", "Deployment") }
    }
}

/// `rors deploy k8s --eject kustomize`.
///
/// # Errors
///
/// Fora de um projeto, nome que não vira nome do Kubernetes, imagem ou domínio inválidos, ou
/// arquivo que já existe.
pub(crate) fn kustomize(root: &Path, opts: &Options<'_>) -> Result<Plan> {
    let p = project(root, opts)?;
    let mut plan = Plan::default();
    // Com --rps, o KEDA cria o HPA do web a partir do ScaledObject: os dois juntos brigariam.
    let web_scaler = if p.rps.is_some() { "keda-web.yaml" } else { "hpa.yaml" };
    let mut resources: Vec<String> =
        ["deployment-web.yaml", "service.yaml", web_scaler, "pdb.yaml", "networkpolicy.yaml"].map(String::from).into();
    plan.create(root, &format!("{DIR}/deployment-web.yaml"), web(&p))?;
    if p.keda {
        if !p.jobs {
            bail!("--keda escala o worker, e o app não chama `.jobs()`: sem fila, não há o que escalar");
        }
        if !p.postgres {
            bail!(
                "--keda lê a fila `rors_jobs` pelo scaler PostgreSQL do KEDA, e o app não usa a feature `postgres` \
                 da `rors`: no SQLite, rode um worker só (sem --keda)"
            );
        }
        resources.push("keda.yaml".into());
        plan.create(root, &format!("{DIR}/keda.yaml"), keda(&p))?;
    }
    if !opts.workers.is_empty() && !p.jobs {
        bail!("--worker separa as filas do worker, e o app não chama `.jobs()`: sem fila, não há worker");
    }
    if p.jobs {
        for (i, w) in p.workers.iter().enumerate() {
            let file = format!("deployment-{}.yaml", w.component());
            plan.create(root, &format!("{DIR}/{file}"), worker(&p, w))?;

            resources.insert(1 + i, file);
        }
    }
    plan.create(root, &format!("{DIR}/service.yaml"), service(&p))?;
    match &p.rps {
        Some((target, prometheus)) => {
            plan.create(root, &format!("{DIR}/keda-web.yaml"), keda_web(&p, *target, prometheus))?;
        }
        None => plan.create(root, &format!("{DIR}/hpa.yaml"), hpa(&p))?,
    }
    plan.create(root, &format!("{DIR}/pdb.yaml"), pdb(&p))?;
    plan.create(root, &format!("{DIR}/networkpolicy.yaml"), network_policy(&p))?;
    match (opts.host, opts.gateway) {
        (Some(host), Some(gateway)) => {
            let gateway = gateway_ref(gateway)?;
            resources.push("httproute.yaml".into());
            plan.create(root, &format!("{DIR}/httproute.yaml"), http_route(&p, host, &gateway))?;
        }
        (Some(host), None) => {
            resources.push("ingress.yaml".into());
            plan.create(root, &format!("{DIR}/ingress.yaml"), ingress(&p, host))?;
        }
        (None, Some(_)) => bail!("--gateway liga o domínio do --host ao Gateway: informe também o --host"),
        (None, None) => {}
    }
    if let Some(store) = opts.external_secrets {
        // Numa kustomization à parte, aplicada antes da migração, que já lê o Secret <app>-env.
        plan.create(root, &format!("{DIR}/secrets/externalsecret.yaml"), external_secrets(&p, store))?;
        plan.create(root, &format!("{DIR}/secrets/kustomization.yaml"), SECRETS_KUSTOMIZATION.to_owned())?;
    }
    if let Some((prometheus, limits)) = &p.rollouts {
        resources.push("analysis.yaml".into());
        plan.create(root, &format!("{DIR}/analysis.yaml"), analysis(&p, prometheus, limits))?;
        plan.create(root, &format!("{DIR}/rollout-transform.yaml"), ROLLOUT_TRANSFORM.to_owned())?;
    }
    let resources: Vec<&str> = resources.iter().map(String::as_str).collect();
    plan.create(root, &format!("{DIR}/kustomization.yaml"), kustomization(&p, &resources, p.rollouts.is_some()))?;
    plan.create(root, &format!("{DIR}/migrate/job.yaml"), migrate_job(&p))?;
    plan.create(root, &format!("{DIR}/migrate/kustomization.yaml"), kustomization(&p, &["job.yaml"], false))?;
    Ok(plan)
}

/// O próximo passo mostrado depois de gerar.
/// O próximo passo com `--external-secrets`.
pub(crate) const NEXT_EXTERNAL: &str = "grave <app>/env no gerenciador de segredos, kubectl apply -k deploy/k8s/secrets, rode a \
                                        migração de deploy/k8s/migrate e então kubectl apply -k deploy/k8s";

const SECRETS_KUSTOMIZATION: &str = "# Aplique antes da migração: kubectl apply -k deploy/k8s/secrets (ADR 0229).\n\
                                     apiVersion: kustomize.config.k8s.io/v1beta1\nkind: Kustomization\nresources:\n  \
                                     - externalsecret.yaml\n";

pub(crate) const NEXT: &str = "crie o Secret <app>-env com os RORS__* (veja deploy/k8s/kustomization.yaml), rode a migração de \
                               deploy/k8s/migrate e então kubectl apply -k deploy/k8s";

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
    let app = k8s_name(&bin)?;
    let version = package.get("version").and_then(toml::Value::as_str).unwrap_or("latest");
    let (image_name, image_pin) = match opts.image {
        Some(image) => split_image(image)?,
        None => (app.clone(), Pin::Tag(version.to_owned())),
    };
    if let Some(host) = opts.host {
        check_host(host)?;
    }
    if let Some(store) = opts.external_secrets {
        check_store(store)?;
    }
    if let Some(gateway) = opts.gateway {
        gateway_ref(gateway)?;
    }
    let rps = opts.rps.map(check_rps).transpose()?;
    let web_replicas = opts.web_replicas.map(check_web_replicas).transpose()?.unwrap_or(WEB_REPLICAS);
    let web_resources =
        opts.web_resources.map(|v| check_resources("--web-resources", v)).transpose()?.unwrap_or_default();
    let workers = workers(opts.workers)?;
    let (worker_resources, group_resources) =
        by_group("--worker-resources", opts.worker_resources, &workers, check_resources)?;
    let worker_resources = worker_resources.unwrap_or_default();
    if !opts.worker_replicas.is_empty() && !opts.keda {
        bail!("--worker-replicas são os limites do KEDA no worker: use junto do --keda");
    }
    let (worker_replicas, group_replicas) =
        by_group("--worker-replicas", opts.worker_replicas, &workers, check_worker_replicas)?;
    let worker_replicas = worker_replicas.unwrap_or(WORKER_REPLICAS);
    let migrate_resources = match opts.migrate_resources {
        Some(value) => check_resources("--migrate-resources", value)?,
        None => web_resources.clone(),
    };
    let migrate_timeout = check_migrate_timeout(opts.migrate_timeout.unwrap_or(MIGRATE_TIMEOUT))?;
    if opts.canary_steps.is_some() && opts.rollouts.is_none() {
        bail!("--canary-steps são os passos do canary do Argo Rollouts: use junto do --rollouts");
    }
    let canary_steps = check_canary_steps(opts.canary_steps.unwrap_or(CANARY_STEPS))?;
    let rollouts = match opts.rollouts {
        Some(prometheus) => {
            let limits = crate::monitoring::canary_limits(root).context(
                "--rollouts analisa o canary pelos SLOs de config/slo.toml, com as regras do `rors g monitoring --slo`",
            )?;
            if limits.is_empty() {
                bail!("--rollouts analisa o canary pelos SLOs, e config/slo.toml não declara nenhum");
            }
            Some((check_prometheus(prometheus)?, limits))
        }
        None => None,
    };
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap_or_default();
    Ok(Project {
        port: crate::deploy::server_port(root),
        health: health_path(root),
        jobs: lib.contains(".jobs()"),
        postgres: uses_postgres(&manifest),
        concurrency: jobs_concurrency(root),
        queues: if opts.keda && opts.workers.is_empty() { jobs_queues(root)? } else { Vec::new() },
        workers,
        keda: opts.keda,
        external_secrets: opts.external_secrets.is_some(),
        rps,
        rollouts,
        web_replicas,
        worker_replicas,
        group_replicas,
        web_resources,
        worker_resources,
        group_resources,
        migrate_resources,
        migrate_timeout,
        canary_steps,
        app,
        bin,
        image_name,
        image_pin,
    })
}

/// O nome da crate como nome do Kubernetes (RFC 1123), com folga para os sufixos (`-worker`).
pub(crate) fn k8s_name(krate: &str) -> Result<String> {
    let name = krate.replace('_', "-");
    let ok = !name.is_empty()
        && name.len() <= 50
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !ok {
        bail!("o nome da crate `{krate}` não vira um nome do Kubernetes (minúsculas, dígitos e `-`, até 50)");
    }
    Ok(name)
}

/// Como a imagem fica presa a uma versão (ADR 0227).
#[derive(Debug, PartialEq, Eq)]
enum Pin {
    /// Uma tag fixa, como `1.4.2`.
    Tag(String),
    /// Um digest `sha256:<64 hex>`: o conteúdo exato, que nenhum push troca.
    Digest(String),
}

/// `registro/app:tag` ou `registro/app[:tag]@sha256:<digest>` em nome e fixação; recusa `latest`
/// sem digest, digest malformado, espaço e o que quebraria o YAML.
fn split_image(image: &str) -> Result<(String, Pin)> {
    let invalid = || {
        anyhow::anyhow!(
            "imagem inválida `{image}`: use `registro/app:tag` com uma tag fixa (não `latest`), como \
             `ghcr.io/minha-org/loja:1.4.2`, ou o digest, como `ghcr.io/minha-org/loja@sha256:<64 hex>`"
        )
    };
    let (reference, digest) = match image.split_once('@') {
        Some((reference, digest)) => (reference, Some(digest)),
        None => (image, None),
    };
    let safe = !reference.is_empty()
        && image.len() <= 255
        && reference.bytes().all(|b| b.is_ascii_alphanumeric() || b"./:-_".contains(&b));
    let (name, tag) = reference.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).unwrap_or((reference, ""));
    if !safe || name.is_empty() {
        return Err(invalid());
    }
    match digest {
        Some(digest) => {
            let hex = digest.strip_prefix("sha256:").ok_or_else(invalid)?;
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return Err(invalid());
            }
            // Com o digest, a tag não decide nada: o kubelet baixa o conteúdo do digest.
            Ok((name.to_owned(), Pin::Digest(digest.to_owned())))
        }
        None if tag.is_empty() || tag == "latest" => Err(invalid()),
        None => Ok((name.to_owned(), Pin::Tag(tag.to_owned()))),
    }
}

/// Confere uma imagem do `--image` (tag fixa ou digest), como no `deploy k8s`.
pub(crate) fn check_image(image: &str) -> Result<()> {
    split_image(image).map(|_| ())
}

fn check_host(host: &str) -> Result<()> {
    let ok = host.len() <= 253
        && host.split('.').count() >= 2
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    if !ok {
        bail!("domínio inválido `{host}`: use um nome como `loja.exemplo.com.br`, em minúsculas");
    }
    Ok(())
}

/// `web.health_path` de `config/production.toml`, senão do `rors.toml`, senão `/up`.
fn health_path(root: &Path) -> String {
    let from = |rel: &str| -> Option<String> {
        let doc: toml::Table = std::fs::read_to_string(root.join(rel)).ok()?.parse().ok()?;
        let path = doc.get("web")?.get("health_path")?.as_str()?;
        let fixed = path.starts_with('/') && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
        fixed.then(|| path.to_owned())
    };
    from("config/production.toml").or_else(|| from("rors.toml")).unwrap_or_else(|| "/up".into())
}

/// A dependência `rors` tem a feature `postgres`.
pub(crate) fn uses_postgres(manifest: &toml::Table) -> bool {
    let features = manifest.get("dependencies").and_then(|d| d.get("rors")).and_then(|r| r.get("features"));
    features.and_then(toml::Value::as_array).is_some_and(|list| list.iter().any(|f| f.as_str() == Some("postgres")))
}

/// `jobs.concurrency` de `config/production.toml`, senão do `rors.toml`, senão 5 (o padrão).
fn jobs_concurrency(root: &Path) -> u32 {
    let from = |rel: &str| -> Option<u32> {
        let doc: toml::Table = std::fs::read_to_string(root.join(rel)).ok()?.parse().ok()?;
        let value = doc.get("jobs")?.get("concurrency")?.as_integer()?;
        u32::try_from(value).ok().filter(|n| (1..=1000).contains(n))
    };
    from("config/production.toml").or_else(|| from("rors.toml")).unwrap_or(5)
}

/// `jobs.queues` de `config/production.toml`, senão do `rors.toml`, senão `default` e `mailers` (o
/// padrão). Os nomes seguem a regra do `rors-jobs` (o app nem sobe com outro), e um valor
/// inválido é recusado: a consulta do KEDA contaria filas que o worker não atende.
fn jobs_queues(root: &Path) -> Result<Vec<String>> {
    for rel in ["config/production.toml", "rors.toml"] {
        let Ok(text) = std::fs::read_to_string(root.join(rel)) else { continue };
        let doc: toml::Table = text.parse().with_context(|| format!("{rel} inválido"))?;
        let Some(value) = doc.get("jobs").and_then(|j| j.get("queues")) else { continue };
        let invalid = || {
            anyhow::anyhow!(
                "`jobs.queues` em {rel}: use de 1 a 64 filas com 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`, \
                 como [\"default\", \"mailers\"]"
            )
        };
        let list = value.as_array().filter(|l| (1..=64).contains(&l.len())).ok_or_else(invalid)?;
        return list
            .iter()
            .map(|q| {
                q.as_str()
                    .filter(|q| {
                        (1..=64).contains(&q.len())
                            && q.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
                    })
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            })
            .collect();
    }
    Ok(vec!["default".into(), "mailers".into()])
}

fn labels(p: &Project, component: &str, indent: usize) -> String {
    let pad = " ".repeat(indent);
    format!("{pad}app.kubernetes.io/name: {}\n{pad}app.kubernetes.io/component: {component}\n", p.app)
}

/// O contêiner com o `securityContext` do Pod Security `restricted`.
fn container(p: &Project, role: &str, extra: &str) -> String {
    format!(
        r#"      containers:
        - name: {role}
          image: {app}
          command: ["/app/{bin}"]
          args: ["{role}"]
          env:
            - name: RORS_ENV
              value: production
            - name: RORS__METRICS__TOKEN
              valueFrom:
                secretKeyRef:
                  name: {app}-metrics
                  key: token
                  optional: true
          envFrom:
            - secretRef:
                name: {app}-env
{extra}          securityContext:
            allowPrivilegeEscalation: false
            readOnlyRootFilesystem: true
            capabilities:
              drop: ["ALL"]
          volumeMounts:
            - name: tmp
              mountPath: /tmp
      volumes:
        - name: tmp
          emptyDir: {{}}
"#,
        app = p.app,
        bin = p.bin,
    )
}

fn pod_security() -> &'static str {
    "      securityContext:\n        runAsNonRoot: true\n        runAsUser: 65532\n        runAsGroup: 65532\n        \
     fsGroup: 65532\n        seccompProfile:\n          type: RuntimeDefault\n"
}

fn web(p: &Project) -> String {
    let probes = format!(
        r#"          ports:
            - name: http
              containerPort: {port}
          startupProbe:
            httpGet:
              path: {health}
              port: http
            periodSeconds: 2
            failureThreshold: 30
          livenessProbe:
            httpGet:
              path: {health}
              port: http
            periodSeconds: 10
          readinessProbe:
            httpGet:
              path: /ready
              port: http
            periodSeconds: 5
{resources}"#,
        port = p.port,
        health = p.health,
        resources = p.web_resources.yaml(),
    );
    format!(
        "# O papel web (`{bin} serve`), gerado por `rors deploy k8s --eject kustomize` (ADR 0224).\n\
         # Atrás do Ingress, o IP do cliente vem no X-Forwarded-For: liste a rede do controlador em\n\
         # security.rate_limit.trusted_proxies para o limite de requisições usá-lo.\n\
         # Sem `replicas`: quem decide é o HPA (hpa.yaml), e o `kubectl apply` não desfaz a escala.\n\
         {rollout_note}apiVersion: {api}\nkind: {kind}\nmetadata:\n  name: {app}-web\n  labels:\n{labels4}spec:\n  \
         selector:\n    matchLabels:\n{labels6}  template:\n    metadata:\n      labels:\n{labels8}    spec:\n      \
         terminationGracePeriodSeconds: 30\n{security}      topologySpreadConstraints:\n        - maxSkew: 1\n          \
         topologyKey: kubernetes.io/hostname\n          whenUnsatisfiable: ScheduleAnyway\n          labelSelector:\n            \
         matchLabels:\n{labels14}{container}{strategy}",
        bin = p.bin,
        app = p.app,
        api = p.web_kind().0,
        kind = p.web_kind().1,
        rollout_note = if p.rollouts.is_some() {
            format!(
                "# Com --rollouts (ADR 0237), um Rollout do Argo Rollouts: a versão nova recebe {weights}\n\
                 # das réplicas, com a análise dos SLOs (analysis.yaml) rodando ao fundo; um SLO estourado\n\
                 # aborta e volta tudo para a versão estável.\n{manual}",
                weights = canary_weights(&p.canary_steps),
                manual = if p.canary_steps.iter().any(|(_, pause)| pause.is_none()) {
                    "# Um passo `manual` (ADR 0312) espera, sem prazo, o `kubectl argo rollouts promote`.\n"
                } else {
                    ""
                },
            )
        } else {
            String::new()
        },
        strategy = if p.rollouts.is_some() { canary(p) } else { String::new() },
        labels4 = labels(p, "web", 4),
        labels6 = labels(p, "web", 6),
        labels8 = labels(p, "web", 8),
        labels14 = labels(p, "web", 14),
        security = pod_security(),
        container = container(p, "serve", &probes),
    )
}

fn worker(p: &Project, w: &Worker) -> String {
    let resources = &w.group.as_ref().and_then(|g| p.group_resources.get(g)).unwrap_or(&p.worker_resources).yaml();
    let component = w.component();
    let (command, container) = match &w.queues {
        None => (format!("`{} worker`", p.bin), container(p, "worker", resources)),
        Some(queues) => {
            let list = queues.join(",");
            let args = format!("args: [\"worker\", \"--queues\", \"{list}\"]");
            // As filas do grupo só neste processo (ADR 0231); o resto da configuração é a mesma.
            let container = container(p, "worker", resources).replacen("args: [\"worker\"]", &args, 1);
            (format!("`{} worker --queues {list}`, ADR 0232", p.bin), container)
        }
    };
    format!(
        "# O papel worker ({command}), gerado por `rors deploy k8s --eject kustomize` (ADR 0224).\n\
         # Com jobs.scheduler_in_worker (padrão), o agendador dos jobs com cron roda em cada réplica, e\n\
         # cada horário entra na fila uma vez só (ADR 0046).\n\
         {replicas_note}\
         apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: {app}-{component}\n  labels:\n{labels4}spec:\n{replicas}  \
         selector:\n    matchLabels:\n{labels6}  template:\n    metadata:\n      labels:\n{labels8}    spec:\n      \
         terminationGracePeriodSeconds: 30\n{security}{container}",
        app = p.app,
        labels4 = labels(p, &component, 4),
        labels6 = labels(p, &component, 6),
        labels8 = labels(p, &component, 8),
        security = pod_security(),
        replicas_note = if p.keda {
            "# Sem `replicas`: quem decide é o KEDA (keda.yaml), pela fila.\n"
        } else {
            "# Uma réplica; `rors deploy k8s --keda` escala pela fila.\n"
        },
        replicas = if p.keda { "" } else { "  replicas: 1\n" },
    )
}

/// O `Job` da migração, com os recursos do web (ADR 0304): é o mesmo binário, com a mesma
/// configuração, e um namespace com `ResourceQuota` de CPU ou memória recusa o pod sem pedidos.
/// O `--migrate-resources` troca esses recursos, para uma migração que move mais dados (ADR 0311).
fn migrate_job(p: &Project) -> String {
    let container = container(p, "migrate", &p.migrate_resources.yaml()).replacen(
        "args: [\"migrate\"]",
        "args: [\"db\", \"migrate\"]",
        1,
    );
    format!(
        "# A migração do banco (`{bin} db migrate`), antes de cada versão nova (ADR 0224). Um Job não muda\n\
         # depois de criado: apague o anterior, aplique e espere antes do `kubectl apply -k deploy/k8s`:\n\
         #   kubectl delete job {app}-migrate --ignore-not-found\n\
         #   kubectl apply -k deploy/k8s/migrate\n\
         #   kubectl wait --for=condition=complete job/{app}-migrate --timeout={timeout}\n\
         # Passado o prazo (--migrate-timeout, ADR 0338), o Kubernetes encerra o pod e marca o Job\n\
         # como falho: uma migração travada num lock não segura o deploy para sempre.\n\
         apiVersion: batch/v1\nkind: Job\nmetadata:\n  name: {app}-migrate\n  labels:\n{labels4}spec:\n  backoffLimit: 0\n  \
         activeDeadlineSeconds: {deadline}\n  ttlSecondsAfterFinished: 86400\n  template:\n    metadata:\n      labels:\n{labels8}    spec:\n      \
         restartPolicy: Never\n{security}{container}",
        bin = p.bin,
        app = p.app,
        labels4 = labels(p, "migrate", 4),
        labels8 = labels(p, "migrate", 8),
        security = pod_security(),
        timeout = p.migrate_timeout.0,
        deadline = p.migrate_timeout.1,
    )
}

/// O prazo padrão da migração: o mesmo do `kubectl wait` que o `Job` sempre sugeriu.
const MIGRATE_TIMEOUT: &str = "10m";

/// `--migrate-timeout` (ADR 0338): `<n>s`, `<n>m` ou `<n>h`, de 1 minuto a 24 horas.
fn check_migrate_timeout(value: &str) -> Result<(String, u32)> {
    match pause_seconds(value).filter(|s| (60..=86_400).contains(s)) {
        Some(seconds) => Ok((value.to_owned(), seconds)),
        None => bail!("--migrate-timeout `{value}` inválido: use de 1m a 24h, em s, m ou h, como 30m ou 2h"),
    }
}

fn service(p: &Project) -> String {
    format!(
        "# O Service do web; o ServiceMonitor do `rors g monitoring --prometheus` o seleciona pelo\n\
         # app.kubernetes.io/name e coleta o /metrics na porta `http`.\n\
         apiVersion: v1\nkind: Service\nmetadata:\n  name: {app}\n  labels:\n    app.kubernetes.io/name: {app}\nspec:\n  \
         selector:\n{labels4}  ports:\n    - name: http\n      port: 80\n      targetPort: http\n",
        app = p.app,
        labels4 = labels(p, "web", 4),
    )
}

/// O `ScaledObject` do worker e a autenticação do KEDA no banco (ADR 0225).
fn keda(p: &Project) -> String {
    format!(
        "# Escala o worker pela fila de jobs (ADR 0225), com o KEDA (keda.sh) instalado no cluster.\n\
         # Conta em rors_jobs os jobs prontos e os em execução, sem os falhos, das filas que o worker\n\
         # atende (jobs.queues): uma réplica a cada {n} jobs\n\
         # (jobs.concurrency), de {min} a {max}. Nunca zero: o agendador dos jobs com cron roda no worker.\n\
         {own}\
         # O KEDA lê o banco com a conexão do Secret {app}-keda, criado fora do repositório, de\n\
         # preferência com um usuário que só lê essa tabela:\n\
         #   CREATE ROLE keda_reader LOGIN PASSWORD '…'; GRANT SELECT ON rors_jobs TO keda_reader;\n\
         #   kubectl create secret generic {app}-keda --from-literal=connection='postgres://keda_reader:…@…/…'\n\
         apiVersion: keda.sh/v1alpha1\nkind: TriggerAuthentication\nmetadata:\n  name: {app}-keda\nspec:\n  \
         secretTargetRef:\n    - parameter: connection\n      name: {app}-keda\n      key: connection\n{scaled}",
        app = p.app,
        n = p.concurrency,
        min = p.worker_replicas.0,
        max = p.worker_replicas.1,
        scaled = p.workers.iter().map(|w| scaled_object(p, w)).collect::<String>(),
        own = if p.group_replicas.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = p.group_replicas.keys().map(String::as_str).collect();
            format!("# Com limites próprios (--worker-replicas <grupo>:…, ADR 0315): {}.\n", names.join(", "))
        },
    )
}

/// O `ScaledObject` de um worker, que conta só as filas dele.
fn scaled_object(p: &Project, w: &Worker) -> String {
    let replicas = w.group.as_ref().and_then(|g| p.group_replicas.get(g)).unwrap_or(&p.worker_replicas);
    format!(
        "---\napiVersion: keda.sh/v1alpha1\nkind: ScaledObject\nmetadata:\n  name: {app}-{component}\nspec:\n  \
         scaleTargetRef:\n    name: {app}-{component}\n  minReplicaCount: {min}\n  maxReplicaCount: {max}\n  pollingInterval: 15\n  \
         triggers:\n    - type: postgresql\n      metadata:\n        query: \"{query}\"\n        \
         targetQueryValue: \"{n}\"\n      authenticationRef:\n        name: {app}-keda\n",
        app = p.app,
        component = w.component(),
        n = p.concurrency,
        min = replicas.0,
        max = replicas.1,
        query = queue_depth(w.queues.as_deref().unwrap_or(&p.queues)),
    )
}

/// Os jobs prontos ou em execução (`run_at` em milissegundos), com o mesmo critério do worker.
const QUEUE_DEPTH: &str =
    "SELECT COUNT(*) FROM rors_jobs WHERE failed_at IS NULL AND run_at <= (EXTRACT(EPOCH FROM now()) * 1000)::bigint";

/// A consulta só nas filas do worker: um job numa fila que ninguém atende não pede réplicas que
/// nunca o pegariam. Os nomes já foram conferidos (letras minúsculas, dígitos, `_` e `-`).
fn queue_depth(queues: &[String]) -> String {
    let list: Vec<String> = queues.iter().map(|q| format!("'{q}'")).collect();
    format!("{QUEUE_DEPTH} AND queue IN ({})", list.join(", "))
}

/// `<min>-<max>` com o mínimo a partir de `floor`, o máximo até [`MAX_REPLICAS`] e nunca menor
/// que o mínimo; `None` fora disso.
fn replicas_range(value: &str, floor: u32) -> Option<(u32, u32)> {
    let (min, max) = value.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(min) && digits(max)) {
        return None;
    }
    let (min, max) = (min.parse::<u32>().ok()?, max.parse::<u32>().ok()?);
    (min >= floor && min <= max && max <= MAX_REPLICAS).then_some((min, max))
}

/// `<min>-<max>` das réplicas do web: o mínimo a partir de 2, porque o `PodDisruptionBudget`
/// gerado mantém uma réplica no ar (`minAvailable: 1`) e, com uma só, travaria a drenagem do nó.
fn check_web_replicas(value: &str) -> Result<(u32, u32)> {
    replicas_range(value, 2).with_context(|| {
        format!(
            "--web-replicas `{value}` inválido: use <min>-<max>, como 3-20, com o mínimo a partir de 2 (o \
             PodDisruptionBudget mantém uma réplica no ar durante a drenagem de um nó) e o máximo até {MAX_REPLICAS}"
        )
    })
}

/// `<min>-<max>` das réplicas de cada worker no `--keda` (ADR 0301): o mínimo a partir de 1, porque
/// o agendador dos jobs com cron roda no worker e nunca pode parar.
fn check_worker_replicas(flag: &str, value: &str) -> Result<(u32, u32)> {
    replicas_range(value, 1).with_context(|| {
        format!(
            "{flag} `{value}` inválido: use <min>-<max>, como 2-30, com o mínimo a partir de 1 (o \
             agendador dos jobs com cron roda no worker: nunca zero) e o máximo até {MAX_REPLICAS}"
        )
    })
}

/// Os valores repetíveis com `<grupo>:` (ADRs 0314 e 0315): no máximo um sem prefixo, para todo
/// worker, e um por grupo que o `--worker` declara. `parse` recebe a opção, com o grupo, e o valor.
fn by_group<T>(
    flag: &str,
    values: &[String],
    workers: &[Worker],
    parse: impl Fn(&str, &str) -> Result<T>,
) -> Result<(Option<T>, std::collections::BTreeMap<String, T>)> {
    let mut all: Option<T> = None;
    let mut groups = std::collections::BTreeMap::new();
    for value in values {
        match value.split_once(':') {
            None => {
                if all.replace(parse(flag, value)?).is_some() {
                    bail!(
                        "{flag} sem grupo apareceu duas vezes: use um para todo worker e <grupo>:… para cada \
                         grupo do --worker"
                    );
                }
            }
            Some((group, rest)) => {
                if !workers.iter().any(|w| w.group.as_deref() == Some(group)) {
                    bail!(
                        "{flag} `{value}`: o grupo `{group}` não está no --worker; declare-o com \
                         --worker {group}=<filas> ou tire o prefixo para valer para todo worker"
                    );
                }
                if groups.insert(group.to_owned(), parse(&format!("{flag} {group}:"), rest)?).is_some() {
                    bail!("{flag} do grupo `{group}` apareceu duas vezes: informe um só");
                }
            }
        }
    }
    Ok((all, groups))
}

/// `cpu=…,memory=…,memory-limit=…` (ADR 0302), cada chave uma vez e opcional (a ausente fica com o
/// padrão). A CPU em milicores (`250m`) ou núcleos inteiros (`2`); a memória com um sufixo do
/// Kubernetes, binário (`Mi`, `Gi`) ou decimal (`M`, `G`), ADR 0321. O limite de memória nunca
/// fica abaixo do pedido, que o Kubernetes recusaria no `apply`.
fn check_resources(flag: &str, value: &str) -> Result<Resources> {
    let usage = || {
        format!(
            "{flag} `{value}` inválido: use cpu=<n>m|<n>,memory=<n><unidade>,memory-limit=<n><unidade>, \
             como cpu=250m,memory=256Mi,memory-limit=1Gi, cada chave uma vez (a ausente fica com o \
             padrão 100m, 128Mi e 512Mi), a CPU até 256 núcleos e a memória de 1Mi a 1024Gi, com a \
             unidade Ki, Mi, Gi, Ti, k, M, G ou T"
        )
    };
    let mut out = Resources::default();
    let mut seen = [false; 3];
    for pair in value.split(',') {
        let (key, quantity) = pair.split_once('=').with_context(usage)?;
        let (slot, field) = match key {
            "cpu" => (0, &mut out.cpu),
            "memory" => (1, &mut out.memory),
            "memory-limit" => (2, &mut out.memory_limit),
            _ => bail!(usage()),
        };
        let ok = if slot == 0 { cpu_milli(quantity).is_some() } else { memory_bytes(quantity).is_some() };
        let first = seen.get_mut(slot).is_some_and(|s| !std::mem::replace(s, true));
        if !(ok && first) {
            bail!(usage());
        }
        *field = quantity.to_owned();
    }
    let (request, limit) = (memory_bytes(&out.memory), memory_bytes(&out.memory_limit));
    if request > limit {
        bail!(
            "{flag} `{value}`: o pedido de memória ({}) passa do limite ({}); suba também o memory-limit",
            out.memory,
            out.memory_limit
        );
    }
    Ok(out)
}

/// Um número decimal sem sinal, de 1 a 6 dígitos e diferente de zero.
fn quantity_number(digits: &str) -> Option<u64> {
    let ok = !digits.is_empty() && digits.len() <= 6 && digits.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| digits.parse::<u64>().ok()).flatten().filter(|n| *n > 0)
}

/// CPU em milicores (`250m`) ou núcleos inteiros (`2`), até [`MAX_CPU_MILLI`].
fn cpu_milli(value: &str) -> Option<u64> {
    let milli = match value.strip_suffix('m') {
        Some(n) => quantity_number(n)?,
        None => quantity_number(value)?.checked_mul(1000)?,
    };
    (milli <= MAX_CPU_MILLI).then_some(milli)
}

/// Memória em bytes, com um dos [`MEMORY_UNITS`], de [`MIN_MEMORY_BYTES`] a [`MAX_MEMORY_BYTES`].
fn memory_bytes(value: &str) -> Option<u64> {
    let (number, unit) = MEMORY_UNITS.iter().find_map(|(suffix, unit)| Some((value.strip_suffix(suffix)?, *unit)))?;
    let bytes = quantity_number(number)?.checked_mul(unit)?;
    (MIN_MEMORY_BYTES..=MAX_MEMORY_BYTES).contains(&bytes).then_some(bytes)
}

/// O alvo entre 1 e [`MAX_RPS`] e o endereço do Prometheus: `http(s)://host[:porta][/caminho]`,
/// sem usuário nem senha (o endereço fica no repositório) e só com caracteres que dispensam
/// escape no YAML.
fn check_rps(rps: Rps<'_>) -> Result<(u32, String)> {
    if !(1..=MAX_RPS).contains(&rps.target) {
        bail!("--rps {} fora do intervalo: use de 1 a {MAX_RPS} requisições por segundo por réplica", rps.target);
    }
    Ok((rps.target, check_prometheus(rps.prometheus)?))
}

/// O endereço do Prometheus: `http(s)://host[:porta][/caminho]`, sem usuário nem senha e só com
/// caracteres que dispensam escape no YAML; a barra final sai.
fn check_prometheus(prometheus: &str) -> Result<String> {
    let url = prometheus.trim_end_matches('/');
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"));
    let ok = url.len() <= 200
        && rest.is_some_and(|rest| {
            let host = rest.split(['/', ':']).next().unwrap_or_default();
            !host.is_empty()
                && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                && rest.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'/'))
        });
    if !ok {
        bail!(
            "--prometheus `{}` inválido: use o endereço do Prometheus no cluster, como \
             http://prometheus.monitoring:9090, sem usuário nem senha",
            prometheus
        );
    }
    Ok(url.to_owned())
}

/// As requisições por segundo do app, somadas entre as réplicas, pela métrica do `/metrics` e o
/// `job` que o `ServiceMonitor` gerado põe (o nome do app).
fn rps_query(app: &str) -> String {
    format!("sum(rate(http_server_request_duration_seconds_count{{job=\\\"{app}\\\"}}[2m]))")
}

/// O `ScaledObject` do web (ADR 0236): CPU, como o HPA, e requisições por segundo pelo Prometheus.
fn keda_web(p: &Project, target: u32, prometheus: &str) -> String {
    format!(
        "# Escala o web pela CPU e pelas requisições por segundo (ADR 0236), com o KEDA (keda.sh)\n\
         # instalado no cluster: uma réplica a cada {target} req/s, de {min} a {max}. O KEDA cria o HPA\n\
         # do web a partir deste ScaledObject. As requisições vêm do Prometheus que raspa o /metrics\n\
         # pelo ServiceMonitor do `rors g monitoring --prometheus` (job = {app}).\n\
         apiVersion: keda.sh/v1alpha1\nkind: ScaledObject\nmetadata:\n  name: {app}-web\nspec:\n  \
         scaleTargetRef:\n    apiVersion: {api}\n    kind: {kind}\n    name: {app}-web\n  minReplicaCount: {min}\n  \
         maxReplicaCount: {max}\n  pollingInterval: 15\n  triggers:\n    - type: cpu\n      metricType: Utilization\n      metadata:\n        value: \"70\"\n    \
         - type: prometheus\n      metadata:\n        serverAddress: {prometheus}\n        \
         query: \"{query}\"\n        threshold: \"{target}\"\n",
        app = p.app,
        query = rps_query(&p.app),
        api = p.web_kind().0,
        kind = p.web_kind().1,
        min = p.web_replicas.0,
        max = p.web_replicas.1,
    )
}

/// A estratégia do `Rollout` (ADR 0237): 20%, pausa, 50%, pausa e 100%, com a análise dos SLOs
/// ao fundo desde o primeiro passo.
fn canary(p: &Project) -> String {
    let steps: String = p
        .canary_steps
        .iter()
        .map(|(weight, pause)| match pause {
            Some(pause) => format!("        - setWeight: {weight}\n        - pause: {{duration: {pause}}}\n"),
            None => format!("        - setWeight: {weight}\n        - pause: {{}}\n"),
        })
        .collect();
    format!(
        "  strategy:\n    canary:\n      analysis:\n        templates:\n          - templateName: {app}-slo\n        \
         startingStep: 1\n      steps:\n{steps}",
        app = p.app,
    )
}

/// Os pesos do canary por extenso: `20% e depois 50%`, `10%, 25% e depois 50%`.
fn canary_weights(steps: &[(u32, Option<String>)]) -> String {
    let weights: Vec<String> = steps.iter().map(|(w, _)| format!("{w}%")).collect();
    match weights.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} e depois {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// `<peso>:<pausa>,…` (ADR 0306): de 1 a [`MAX_CANARY_STEPS`] passos, pesos de 1 a 99 sempre
/// crescentes (o 100% é o fim do Rollout) e pausas de 1 minuto, o intervalo da análise, a 24
/// horas, em `s`, `m` ou `h`; a pausa `manual` espera a promoção, sem prazo (ADR 0312).
fn check_canary_steps(value: &str) -> Result<Vec<(u32, Option<String>)>> {
    let usage = || {
        format!(
            "--canary-steps `{value}` inválido: use <peso>:<pausa>,…, como 10:5m,25:10m,50:10m, com até \
             {MAX_CANARY_STEPS} passos, pesos de 1 a 99 sempre crescentes (o 100% é o fim do Rollout) e pausas \
             de 1m (o intervalo da análise) a 24h, em s, m ou h, ou manual, que espera o promote"
        )
    };
    let mut steps: Vec<(u32, Option<String>)> = Vec::new();
    for step in value.split(',') {
        let (weight, pause) = step.split_once(':').with_context(usage)?;
        let weight = small_number(weight).filter(|w| (1..=99).contains(w)).with_context(usage)?;
        let pause = match pause {
            "manual" => None,
            timed => {
                let seconds = pause_seconds(timed).with_context(usage)?;
                if !(60..=86_400).contains(&seconds) {
                    bail!(usage());
                }
                Some(timed.to_owned())
            }
        };
        let growing = steps.last().is_none_or(|(previous, _)| weight > *previous);
        if !(growing && steps.len() < MAX_CANARY_STEPS) {
            bail!(usage());
        }
        steps.push((weight, pause));
    }
    Ok(steps)
}

/// Um número decimal sem sinal de 1 a 5 dígitos.
fn small_number(digits: &str) -> Option<u32> {
    let ok = !digits.is_empty() && digits.len() <= 5 && digits.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| digits.parse().ok()).flatten()
}

/// Uma pausa do Argo Rollouts em segundos: `<n>s`, `<n>m` ou `<n>h`.
fn pause_seconds(pause: &str) -> Option<u32> {
    let (number, unit) = pause.split_at_checked(pause.len().checked_sub(1)?)?;
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        _ => return None,
    };
    small_number(number)?.checked_mul(factor)
}

/// O `AnalysisTemplate` do canary (ADR 0237): uma métrica por SLO de `config/slo.toml`, pela
/// regra `slo:sli_error:ratio_rate5m` do `rors g monitoring --slo`, com o limite do alerta de
/// burn rate rápido. Sem tráfego (`NaN`), passa; sem a série (as regras não estão no
/// Prometheus), a medição dá erro e, depois de 4 seguidas, o canary é abortado.
fn analysis(p: &Project, prometheus: &str, limits: &[(String, String)]) -> String {
    let metrics: String = limits
        .iter()
        .map(|(name, limit)| {
            format!(
                "    - name: slo-{name}\n      interval: 1m\n      failureLimit: 1\n      \
                 successCondition: \"isNaN(result[0]) || result[0] <= {limit}\"\n      provider:\n        \
                 prometheus:\n          address: {prometheus}\n          \
                 query: \"slo:sli_error:ratio_rate5m{{job=\\\"{app}\\\",slo=\\\"{name}\\\"}}\"\n",
                app = p.app,
            )
        })
        .collect();
    format!(
        "# A análise do canary do web (ADR 0237), com o Argo Rollouts (argoproj.github.io/rollouts)\n\
         # instalado no cluster. Uma métrica por SLO de config/slo.toml: a fração de erros em 5 minutos\n\
         # (slo:sli_error:ratio_rate5m, das regras do `rors g monitoring --slo`, que precisam estar no\n\
         # Prometheus) acima do limite do alerta de burn rate rápido aborta o Rollout. A fração soma a\n\
         # versão estável e a nova: a análise vê o efeito do canary no app inteiro.\n\
         apiVersion: argoproj.io/v1alpha1\nkind: AnalysisTemplate\nmetadata:\n  name: {app}-slo\nspec:\n  \
         metrics:\n{metrics}",
        app = p.app,
    )
}

/// O kustomize só troca a imagem nos tipos que conhece: esta configuração ensina o `Rollout`.
const ROLLOUT_TRANSFORM: &str = "# O kustomize só troca a imagem (images:) nos tipos que conhece; o Rollout entra aqui (ADR 0237).\n\
                                 images:\n  - path: spec/template/spec/containers[]/image\n    kind: Rollout\n  \
                                 - path: spec/template/spec/initContainers[]/image\n    kind: Rollout\n";

fn hpa(p: &Project) -> String {
    format!(
        "# Escala o web pela CPU; com --rps, o ScaledObject do KEDA em keda-web.yaml no lugar (ADR 0236).\n\
         apiVersion: autoscaling/v2\nkind: HorizontalPodAutoscaler\nmetadata:\n  name: {app}-web\nspec:\n  scaleTargetRef:\n    \
         apiVersion: {api}\n    kind: {kind}\n    name: {app}-web\n  minReplicas: {min}\n  maxReplicas: {max}\n  metrics:\n    \
         - type: Resource\n      resource:\n        name: cpu\n        target:\n          type: Utilization\n          \
         averageUtilization: 70\n",
        app = p.app,
        api = p.web_kind().0,
        kind = p.web_kind().1,
        min = p.web_replicas.0,
        max = p.web_replicas.1,
    )
}

fn pdb(p: &Project) -> String {
    format!(
        "apiVersion: policy/v1\nkind: PodDisruptionBudget\nmetadata:\n  name: {app}-web\nspec:\n  minAvailable: 1\n  \
         selector:\n    matchLabels:\n{labels6}",
        app = p.app,
        labels6 = labels(p, "web", 6),
    )
}

fn network_policy(p: &Project) -> String {
    format!(
        "# Só o web recebe tráfego, e só na porta `http`; os demais componentes (workers, migração)\n\
         # não recebem nenhum.\n\
         # A saída (banco, SMTP) fica liberada: restrinja-a conforme a rede do cluster.\n\
         apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: {app}-web\nspec:\n  podSelector:\n    \
         matchLabels:\n{labels6}  policyTypes: [\"Ingress\"]\n  ingress:\n    - ports:\n        - port: http\n---\n\
         apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: {app}-no-ingress\nspec:\n  podSelector:\n    \
         matchExpressions:\n      - key: app.kubernetes.io/name\n        operator: In\n        values: [\"{app}\"]\n      \
         - key: app.kubernetes.io/component\n        operator: NotIn\n        values: [\"web\"]\n  \
         policyTypes: [\"Ingress\"]\n",
        app = p.app,
        labels6 = labels(p, "web", 6),
    )
}

fn ingress(p: &Project, host: &str) -> String {
    format!(
        "# O certificado vem do Secret {app}-tls (o cert-manager pode criá-lo). Escolha o controlador\n\
         # com spec.ingressClassName.\n\
         apiVersion: networking.k8s.io/v1\nkind: Ingress\nmetadata:\n  name: {app}\nspec:\n  tls:\n    - hosts: [\"{host}\"]\n      \
         secretName: {app}-tls\n  rules:\n    - host: {host}\n      http:\n        paths:\n          - path: /\n            \
         pathType: Prefix\n            backend:\n              service:\n                name: {app}\n                port:\n                  \
         name: http\n",
        app = p.app,
    )
}

/// O nome de um `ClusterSecretStore`: subdomínio DNS (RFC 1123), até 253.
fn check_store(store: &str) -> Result<()> {
    let ok = store.len() <= 253
        && store.split('.').all(|part| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !part.starts_with('-')
                && !part.ends_with('-')
        });
    if !ok {
        bail!("ClusterSecretStore inválido `{store}`: use o nome do recurso, em minúsculas, como `vault-producao`");
    }
    Ok(())
}

/// Os `ExternalSecret`s que criam os Secrets do app a partir do gerenciador de segredos:
/// `<app>-env` com todas as propriedades de `<app>/env` e, com `--keda`, `<app>-keda`.
fn external_secrets(p: &Project, store: &str) -> String {
    let header = |name: &str| {
        format!(
            "apiVersion: external-secrets.io/v1\nkind: ExternalSecret\nmetadata:\n  name: {name}\nspec:\n  \
             refreshInterval: 1h\n  secretStoreRef:\n    kind: ClusterSecretStore\n    name: {store}\n  target:\n    \
             name: {name}\n    creationPolicy: Owner\n"
        )
    };
    let mut out = format!(
        "# Os Secrets do app vêm do gerenciador de segredos pelo External Secrets Operator (ADR 0229),\n\
         # pelo ClusterSecretStore {store}. Grave lá, fora do repositório:\n\
         #   {app}/env   um objeto com as chaves RORS__* (RORS__DATABASE__URL, …), que viram o Secret {app}-env\n",
        app = p.app,
    );
    if p.keda {
        out.push_str(&format!(
            "#   {app}/keda  a propriedade connection, a conexão só de leitura do KEDA (keda.yaml)\n",
            app = p.app
        ));
    }
    out.push_str(&format!(
        "# O token do /metrics (Secret {app}-metrics, opcional) segue fora daqui.\n{env}  dataFrom:\n    - extract:\n        \
         key: {app}/env\n",
        app = p.app,
        env = header(&format!("{}-env", p.app)),
    ));
    if p.keda {
        out.push_str(&format!(
            "---\n{keda}  data:\n    - secretKey: connection\n      remoteRef:\n        key: {app}/keda\n        \
             property: connection\n",
            app = p.app,
            keda = header(&format!("{}-keda", p.app)),
        ));
    }
    out
}

/// O Gateway de um `HTTPRoute`: o namespace (se outro), o nome e o listener (se um só).
#[derive(Debug, PartialEq, Eq)]
struct GatewayRef {
    namespace: Option<String>,
    name: String,
    /// O `sectionName` do `parentRef` (ADR 0323): só o listener com esse nome recebe a rota.
    section: Option<String>,
}

/// Mais longo nome de listener (`sectionName`) aceito, o de um subdomínio DNS.
const MAX_SECTION_LEN: usize = 253;

/// `[namespace/]nome[:listener]`, o namespace e o nome rótulos DNS (RFC 1123, até 63) e o listener
/// rótulos separados por `.`, até [`MAX_SECTION_LEN`], como o `SectionName` do Gateway API.
fn gateway_ref(text: &str) -> Result<GatewayRef> {
    let label = |part: &str| {
        !part.is_empty()
            && part.len() <= 63
            && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !part.starts_with('-')
            && !part.ends_with('-')
    };
    let (gateway, section) = match text.split_once(':') {
        Some((gateway, section)) => (gateway, Some(section)),
        None => (text, None),
    };
    let (namespace, name) = match gateway.split_once('/') {
        Some((namespace, name)) => (Some(namespace), name),
        None => (None, gateway),
    };
    let section_ok = |section: &str| section.len() <= MAX_SECTION_LEN && section.split('.').all(label);
    if !label(name) || !namespace.is_none_or(label) || !section.is_none_or(section_ok) {
        bail!(
            "Gateway inválido `{text}`: use `nome`, `namespace/nome` ou `namespace/nome:listener`, em minúsculas, \
             como `infra/publico` ou `infra/publico:https`"
        );
    }
    Ok(GatewayRef {
        namespace: namespace.map(str::to_owned),
        name: name.to_owned(),
        section: section.map(str::to_owned),
    })
}

/// O `HTTPRoute` do Gateway API: o domínio no Gateway da plataforma, que cuida do TLS.
fn http_route(p: &Project, host: &str, gateway: &GatewayRef) -> String {
    let namespace = gateway.namespace.as_deref().map(|ns| format!("      namespace: {ns}\n")).unwrap_or_default();
    // Com `:listener` (ADR 0323), só esse listener do Gateway recebe a rota.
    let section = gateway.section.as_deref().map(|s| format!("      sectionName: {s}\n")).unwrap_or_default();
    let listener = gateway.section.as_deref().map(|s| format!("listener {s} do ")).unwrap_or_default();
    format!(
        "# Liga {host} ao {listener}Gateway {gateway} (Gateway API, ADR 0228). O TLS e o redirecionamento do\n\
         # HTTP ficam no listener do Gateway, que precisa aceitar rotas deste namespace (allowedRoutes).\n\
         apiVersion: gateway.networking.k8s.io/v1\nkind: HTTPRoute\nmetadata:\n  name: {app}\nspec:\n  parentRefs:\n    \
         - name: {name}\n{namespace}{section}  hostnames: [\"{host}\"]\n  rules:\n    - matches:\n        - path:\n            \
         type: PathPrefix\n            value: /\n      backendRefs:\n        - name: {app}\n          port: 80\n",
        gateway =
            gateway.namespace.as_deref().map_or_else(|| gateway.name.clone(), |ns| format!("{ns}/{}", gateway.name)),
        app = p.app,
        name = gateway.name,
    )
}

/// `rollout` liga a configuração que ensina o `Rollout` ao kustomize (só onde ele está).
fn kustomization(p: &Project, resources: &[&str], rollout: bool) -> String {
    let list: String = resources.iter().map(|r| format!("  - {r}\n")).collect();
    let (hint, pin) = match &p.image_pin {
        Pin::Tag(tag) => (":<tag>", format!("newTag: \"{tag}\"")),
        Pin::Digest(digest) => ("@sha256:<digest>", format!("digest: {digest}")),
    };
    let secrets = if p.external_secrets {
        format!(
            "# O app lê a configuração sensível (RORS__*) do Secret {app}-env, que o ExternalSecret de\n\
             # deploy/k8s/secrets cria (ADR 0229): aplique-o antes da migração.\n",
            app = p.app
        )
    } else {
        format!(
            "# O app lê a configuração sensível (RORS__*) do Secret {app}-env, que você cria fora do\n\
             # repositório, por exemplo: kubectl create secret generic {app}-env \\\n\
             #   --from-literal=RORS__DATABASE__URL='postgres://…' --from-literal=RORS__MAILER__SMTP__PASSWORD='…'\n",
            app = p.app
        )
    };
    format!(
        "# Gerado por `rors deploy k8s --eject kustomize` (ADR 0224). Troque a imagem com\n\
         #   kustomize edit set image {app}={name}{hint}\n\
         {secrets}apiVersion: kustomize.config.k8s.io/v1beta1\nkind: Kustomization\nresources:\n{list}{configurations}images:\n  \
         - name: {app}\n    newName: {name}\n    {pin}\n",
        configurations = if rollout { "configurations:\n  - rollout-transform.yaml\n" } else { "" },
        app = p.app,
        name = p.image_name,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_dir(lib: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[app]\n").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"minha_loja\"\nversion = \"0.3.1\"\n")
            .unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/production.toml"), "[server]\nhost = \"0.0.0.0\"\nport = 8080\n")
            .unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), lib).unwrap();
        dir
    }

    fn files(dir: &Path, opts: &Options<'_>) -> Vec<(String, String)> {
        kustomize(dir, opts).unwrap().preview()
    }

    fn file<'a>(files: &'a [(String, String)], name: &str) -> &'a str {
        &files.iter().find(|(p, _)| p.ends_with(name)).unwrap_or_else(|| panic!("{name}")).1
    }

    const NONE: Options<'static> = Options {
        image: None,
        host: None,
        keda: false,
        gateway: None,
        external_secrets: None,
        workers: &[],
        rps: None,
        rollouts: None,
        web_replicas: None,
        worker_replicas: &[],
        web_resources: None,
        worker_resources: &[],
        migrate_resources: None,
        canary_steps: None,
        migrate_timeout: None,
    };

    #[test]
    fn the_web_deployment_runs_restricted_with_probes_on_the_project_port() {
        let dir = project_dir("rors::app()\n");
        let all = files(dir.path(), &NONE);
        let web = file(&all, "deployment-web.yaml");
        assert!(web.contains("  name: minha-loja-web\n"), "{web}");
        assert!(web.contains("command: [\"/app/minha_loja\"]\n          args: [\"serve\"]\n"), "{web}");
        assert!(web.contains("containerPort: 8080\n"), "{web}");
        assert!(web.contains("path: /up\n") && web.contains("path: /ready\n"), "{web}");
        for restricted in [
            "runAsNonRoot: true\n",
            "type: RuntimeDefault\n",
            "allowPrivilegeEscalation: false\n",
            "readOnlyRootFilesystem: true\n",
            "drop: [\"ALL\"]\n",
        ] {
            assert!(web.contains(restricted), "{restricted}");
        }
        assert!(web.contains("name: minha-loja-env\n"), "os RORS__* vêm do Secret");
        assert!(
            web.contains("name: minha-loja-metrics\n                  key: token\n                  optional: true\n")
        );
        assert!(!web.contains("RORS__DATABASE__URL"), "nenhum segredo no arquivo");
        assert!(!web.contains("replicas:"), "o HPA decide as réplicas; o apply não as desfaz");
        assert!(file(&all, "hpa.yaml").contains("minReplicas: 2\n"));
        assert!(!all.iter().any(|(p, _)| p.ends_with("deployment-worker.yaml")), "sem .jobs(), sem worker");
        assert!(!all.iter().any(|(p, _)| p.ends_with("ingress.yaml")), "sem --host, sem Ingress");
        assert!(all.iter().all(|(_, text)| !text.lines().any(|l| l.ends_with(' ') || l.contains('\t'))));
    }

    #[test]
    fn the_service_matches_what_the_service_monitor_selects() {
        let dir = project_dir("rors::app()\n");
        let all = files(dir.path(), &NONE);
        let service = file(&all, "service.yaml");
        assert!(service.contains("metadata:\n  name: minha-loja\n  labels:\n    app.kubernetes.io/name: minha-loja\n"));
        assert!(service.contains("    - name: http\n      port: 80\n      targetPort: http\n"), "{service}");
        assert!(service.contains("app.kubernetes.io/component: web\n"), "só os pods do web atrás do Service");
    }

    #[test]
    fn jobs_add_the_worker_and_the_migration_is_a_separate_kustomization() {
        let dir = project_dir("rors::app()\n    .jobs()\n");
        let all = files(dir.path(), &NONE);
        let worker = file(&all, "deployment-worker.yaml");
        assert!(worker.contains("args: [\"worker\"]\n") && worker.contains("  replicas: 1\n"), "{worker}");
        assert!(!worker.contains("containerPort"), "o worker não recebe tráfego");
        let main = file(&all, "deploy/k8s/kustomization.yaml");
        assert!(main.contains("  - deployment-worker.yaml\n") && !main.contains("job.yaml"), "{main}");
        assert!(main.contains("  - name: minha-loja\n    newName: minha-loja\n    newTag: \"0.3.1\"\n"), "{main}");
        let job = file(&all, "migrate/job.yaml");
        assert!(job.contains("args: [\"db\", \"migrate\"]\n") && job.contains("restartPolicy: Never\n"), "{job}");
        assert!(file(&all, "migrate/kustomization.yaml").contains("resources:\n  - job.yaml\n"));
    }

    #[test]
    fn the_migration_job_requests_the_resources_of_the_web() {
        let dir = project_dir("rors::app()\n");
        let block = |cpu: &str, memory: &str, limit: &str| {
            format!(
                "          resources:\n            requests:\n              cpu: {cpu}\n              memory: {memory}\n            \
                 limits:\n              memory: {limit}\n          securityContext:\n"
            )
        };
        let job = file(&files(dir.path(), &NONE), "migrate/job.yaml").to_owned();
        assert!(job.contains(&block("100m", "128Mi", "512Mi")), "o padrão do web: {job}");
        let opts = Options { web_resources: Some("cpu=500m,memory=1Gi,memory-limit=2Gi"), ..NONE };
        let job = file(&files(dir.path(), &opts), "migrate/job.yaml").to_owned();
        assert!(job.contains(&block("500m", "1Gi", "2Gi")), "o --web-resources: {job}");
        assert_eq!(job.matches("resources:").count(), 1, "{job}");
    }

    /// ADR 0338: o `Job` da migração tem prazo (padrão de 10 minutos, o mesmo do `kubectl wait`
    /// sugerido), trocado pelo `--migrate-timeout`, de 1m a 24h.
    #[test]
    fn the_migration_job_has_a_deadline_that_migrate_timeout_changes() {
        let dir = project_dir("rors::app()\n");
        let job = file(&files(dir.path(), &NONE), "migrate/job.yaml").to_owned();
        assert!(job.contains("  backoffLimit: 0\n  activeDeadlineSeconds: 600\n"), "{job}");
        assert!(job.contains("--timeout=10m\n"), "{job}");
        let opts = Options { migrate_timeout: Some("2h"), ..NONE };
        let job = file(&files(dir.path(), &opts), "migrate/job.yaml").to_owned();
        assert!(job.contains("  activeDeadlineSeconds: 7200\n") && job.contains("--timeout=2h\n"), "{job}");
        for bad in ["59s", "25h", "0m", "10", "m", "10d", "-5m", "1e3s", ""] {
            let err = kustomize(dir.path(), &Options { migrate_timeout: Some(bad), ..NONE })
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(err.contains("--migrate-timeout"), "{bad:?}: {err}");
        }
        for ok in ["60s", "1m", "24h"] {
            assert!(kustomize(dir.path(), &Options { migrate_timeout: Some(ok), ..NONE }).is_ok(), "{ok}");
        }
    }

    #[test]
    fn migrate_resources_replace_the_resources_of_the_web_only_in_the_job() {
        let dir = project_dir("rors::app()\n");
        let opts = Options {
            web_resources: Some("cpu=500m,memory=1Gi,memory-limit=2Gi"),
            migrate_resources: Some("cpu=1,memory=2Gi,memory-limit=4Gi"),
            ..NONE
        };
        let all = files(dir.path(), &opts);
        let job = file(&all, "migrate/job.yaml");
        assert!(
            job.contains(
                "              cpu: 1\n              memory: 2Gi\n            limits:\n              memory: 4Gi\n"
            ),
            "{job}"
        );
        assert!(!job.contains("1Gi"), "o Job não leva os recursos do web: {job}");
        let web = file(&all, "deployment-web.yaml");
        assert!(
            web.contains("              cpu: 500m\n              memory: 1Gi\n"),
            "o web continua com os seus: {web}"
        );
        assert!(!web.contains("4Gi"), "{web}");
        let err = kustomize(dir.path(), &Options { migrate_resources: Some("memory=4Gi,memory-limit=1Gi"), ..NONE })
            .unwrap_err()
            .to_string();
        assert!(err.contains("--migrate-resources"), "o erro nomeia a opção: {err}");
        let err = kustomize(dir.path(), &Options { migrate_resources: Some("cpu=0"), ..NONE }).unwrap_err().to_string();
        assert!(err.contains("--migrate-resources"), "{err}");
    }

    #[test]
    fn host_adds_a_tls_ingress_and_image_pins_the_tag() {
        let dir = project_dir("rors::app()\n");
        let opts = Options { image: Some("ghcr.io/minha-org/loja:1.4.2"), host: Some("loja.exemplo.com.br"), ..NONE };
        let all = files(dir.path(), &opts);
        let ingress = file(&all, "ingress.yaml");
        assert!(
            ingress.contains("    - host: loja.exemplo.com.br\n") && ingress.contains("secretName: minha-loja-tls\n")
        );
        let main = file(&all, "deploy/k8s/kustomization.yaml");
        assert!(main.contains("  - ingress.yaml\n"), "{main}");
        assert!(main.contains("newName: ghcr.io/minha-org/loja\n    newTag: \"1.4.2\"\n"), "{main}");
    }

    #[test]
    fn a_digest_pins_the_exact_image() {
        let digest = format!("sha256:{}", "0123456789abcdef".repeat(4));
        let dir = project_dir("rors::app()\n");
        for image in [format!("ghcr.io/minha-org/loja@{digest}"), format!("ghcr.io/minha-org/loja:1.4.2@{digest}")] {
            let opts = Options { image: Some(&image), ..NONE };
            let all = files(dir.path(), &opts);
            let main = file(&all, "deploy/k8s/kustomization.yaml");
            assert!(main.contains(&format!("newName: ghcr.io/minha-org/loja\n    digest: {digest}\n")), "{main}");
            assert!(!main.contains("newTag"), "com o digest, a tag não decide nada: {main}");
            assert!(main.contains("set image minha-loja=ghcr.io/minha-org/loja@sha256:<digest>\n"), "{main}");
        }
        assert_eq!(
            split_image(&format!("localhost:5000/loja:latest@{digest}")).unwrap(),
            ("localhost:5000/loja".into(), Pin::Digest(digest.clone())),
            "latest com digest é aceito: o digest decide"
        );
    }

    #[test]
    fn bad_input_is_refused_and_nothing_is_overwritten() {
        let dir = project_dir("rors::app()\n");
        let short = "ghcr.io/org/loja@sha256:abc";
        let upper = format!("loja@sha256:{}", "A".repeat(64));
        let md5 = format!("loja@md5:{}", "a".repeat(64));
        let long = format!("loja@sha256:{}", "a".repeat(65));
        let twice = format!("loja@sha256:{0}@sha256:{0}", "a".repeat(64));
        let quote = format!("loja\"@sha256:{}", "a".repeat(64));
        let bad = [
            "loja",
            "loja:latest",
            "loja:1.0 ; rm",
            short,
            "loja:1\nx: y",
            "@sha256:",
            &upper,
            &md5,
            &long,
            &twice,
            &quote,
        ];
        for image in bad {
            let opts = Options { image: Some(image), ..NONE };
            assert!(kustomize(dir.path(), &opts).is_err(), "{image}");
        }
        assert_eq!(split_image("localhost:5000/loja:2").unwrap(), ("localhost:5000/loja".into(), Pin::Tag("2".into())));
        assert!(split_image("localhost:5000/loja").is_err(), "a porta do registro não é tag");
        for host in ["Loja.com", "loja", "-a.com", "a..com", "a.com\nx"] {
            let opts = Options { host: Some(host), ..NONE };
            assert!(kustomize(dir.path(), &opts).is_err(), "{host}");
        }
        assert!(k8s_name(&"a".repeat(51)).is_err());
        kustomize(dir.path(), &NONE).unwrap().apply(dir.path(), false).unwrap();
        assert!(kustomize(dir.path(), &NONE).unwrap_err().to_string().contains("já existe"));
    }

    #[test]
    fn the_health_path_follows_the_config() {
        let dir = project_dir("rors::app()\n");
        std::fs::write(dir.path().join("rors.toml"), "[web]\nhealth_path = \"/saude\"\n").unwrap();
        let all = files(dir.path(), &NONE);
        assert!(file(&all, "deployment-web.yaml").contains("path: /saude\n"));
        std::fs::write(dir.path().join("rors.toml"), "[web]\nhealth_path = \"/a b\"\n").unwrap();
        assert_eq!(health_path(dir.path()), "/up", "um valor estranho não entra no YAML");
    }

    fn postgres_project(lib: &str, rors_toml: &str) -> tempfile::TempDir {
        let dir = project_dir(lib);
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"minha_loja\"\nversion = \"0.3.1\"\n\n[dependencies]\n\
             rors = { version = \"0.1\", features = [\"postgres\"] }\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("rors.toml"), rors_toml).unwrap();
        dir
    }

    const KEDA: Options<'static> = Options { keda: true, ..NONE };

    #[test]
    fn keda_scales_the_worker_by_the_queue_and_leaves_its_replicas_alone() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "[jobs]\nconcurrency = 8\n");
        let all = files(dir.path(), &KEDA);
        let keda = file(&all, "keda.yaml");
        assert!(
            keda.contains("kind: ScaledObject\n") && keda.contains("scaleTargetRef:\n    name: minha-loja-worker\n")
        );
        assert!(keda.contains("minReplicaCount: 1\n"), "o agendador vive no worker: nunca zero");
        assert!(keda.contains("- type: postgresql\n"), "{keda}");
        let query = format!("{QUEUE_DEPTH} AND queue IN ('default', 'mailers')");
        assert!(keda.contains(&format!("query: \"{query}\"\n")), "o padrão de jobs.queues: {keda}");
        assert!(keda.contains("targetQueryValue: \"8\"\n"), "uma réplica a cada jobs.concurrency jobs");
        assert!(keda.contains("authenticationRef:\n        name: minha-loja-keda\n"));
        assert!(
            keda.contains(
                "secretTargetRef:\n    - parameter: connection\n      name: minha-loja-keda\n      key: connection\n"
            ),
            "a conexão vem de um Secret, nunca do arquivo"
        );
        assert!(
            keda.lines().filter(|l| !l.starts_with('#')).all(|l| !l.contains("postgres://")),
            "a conexão só aparece como exemplo, em comentário"
        );
        let worker = file(&all, "deployment-worker.yaml");
        assert!(!worker.contains("replicas:"), "o KEDA decide as réplicas; o apply não as desfaz");
        assert!(file(&all, "kustomization.yaml").contains("  - keda.yaml\n"));

        let plain = files(dir.path(), &NONE);
        assert!(file(&plain, "deployment-worker.yaml").contains("spec:\n  replicas: 1\n"));
        assert!(!plain.iter().any(|(p, _)| p.ends_with("keda.yaml")), "sem --keda, sem KEDA");
    }

    #[test]
    fn the_queue_query_counts_ready_and_running_jobs_like_the_worker() {
        // O worker pega `failed_at IS NULL AND run_at <= agora` (store.rs); o KEDA conta o mesmo,
        // com os em execução, para não encolher no meio de um job.
        assert!(QUEUE_DEPTH.contains("FROM rors_jobs WHERE failed_at IS NULL AND run_at <= "));
        assert!(!QUEUE_DEPTH.contains("locked_at"), "os em execução também contam");
        assert!(QUEUE_DEPTH.contains("EXTRACT(EPOCH FROM now()) * 1000"), "run_at está em milissegundos");
        assert!(!QUEUE_DEPTH.contains('"'), "a consulta vai entre aspas duplas no YAML");
    }

    #[test]
    fn keda_needs_jobs_and_postgres_and_a_sane_concurrency() {
        let no_jobs = postgres_project("rors::app()\n", "[app]\n");
        assert!(kustomize(no_jobs.path(), &KEDA).unwrap_err().to_string().contains(".jobs()"));
        let sqlite = project_dir("rors::app()\n    .jobs()\n");
        assert!(kustomize(sqlite.path(), &KEDA).unwrap_err().to_string().contains("postgres"));
        for bad in ["[jobs]\nconcurrency = 0\n", "[jobs]\nconcurrency = -3\n", "[jobs]\nconcurrency = \"8\"\n"] {
            let dir = postgres_project("rors::app()\n    .jobs()\n", bad);
            assert_eq!(jobs_concurrency(dir.path()), 5, "{bad}");
        }
        let dir = postgres_project("rors::app()\n    .jobs()\n", "[jobs]\nconcurrency = 3\n");
        std::fs::write(dir.path().join("config/production.toml"), "[jobs]\nconcurrency = 12\n").unwrap();
        assert_eq!(jobs_concurrency(dir.path()), 12, "production.toml vence o rors.toml");
    }

    #[test]
    fn gateway_routes_the_host_through_an_httproute_instead_of_an_ingress() {
        let dir = project_dir("rors::app()\n");
        let opts = Options { host: Some("loja.exemplo.com.br"), gateway: Some("infra/publico"), ..NONE };
        let all = files(dir.path(), &opts);
        assert!(!all.iter().any(|(p, _)| p.ends_with("ingress.yaml")), "um ou outro, nunca os dois");
        let route = file(&all, "httproute.yaml");
        assert!(route.contains("kind: HTTPRoute\nmetadata:\n  name: minha-loja\n"), "{route}");
        assert!(route.contains("  parentRefs:\n    - name: publico\n      namespace: infra\n  hostnames:"), "{route}");
        assert!(route.contains("hostnames: [\"loja.exemplo.com.br\"]\n"), "{route}");
        // O backendRef usa a porta do Service (80), não a do contêiner.
        assert!(route.contains("backendRefs:\n        - name: minha-loja\n          port: 80\n"), "{route}");
        let main = file(&all, "deploy/k8s/kustomization.yaml");
        assert!(main.contains("  - httproute.yaml\n") && !main.contains("ingress.yaml"), "{main}");

        let local = files(dir.path(), &Options { gateway: Some("publico"), ..opts });
        let route = file(&local, "httproute.yaml");
        assert!(route.contains("    - name: publico\n  hostnames:"), "mesmo namespace, sem namespace: {route}");
    }

    #[test]
    fn a_gateway_listener_becomes_the_section_name_of_the_route() {
        let dir = project_dir("rors::app()\n");
        let opts = Options { host: Some("loja.exemplo.com.br"), gateway: Some("infra/publico:https"), ..NONE };
        let all = files(dir.path(), &opts);
        let route = file(&all, "httproute.yaml");
        assert!(
            route.contains("    - name: publico\n      namespace: infra\n      sectionName: https\n  hostnames:"),
            "{route}"
        );
        assert!(
            route.contains("# Liga loja.exemplo.com.br ao listener https do Gateway infra/publico (Gateway API"),
            "{route}"
        );
        let opts = Options { gateway: Some("publico:web.https-2"), ..opts };
        let all = files(dir.path(), &opts);
        let route = file(&all, "httproute.yaml");
        assert!(route.contains("    - name: publico\n      sectionName: web.https-2\n  hostnames:"), "{route}");
        let longest = ["a".repeat(63), "b".repeat(63), "c".repeat(63), "d".repeat(61)].join(".");
        assert_eq!(longest.len(), MAX_SECTION_LEN);
        assert_eq!(gateway_ref(&format!("publico:{longest}")).unwrap().section, Some(longest));
        let all = files(dir.path(), &Options { gateway: Some("infra/publico"), ..opts });
        let route = file(&all, "httproute.yaml");
        assert!(!route.contains("sectionName") && !route.contains("ao listener"), "sem listener: {route}");
    }

    #[test]
    fn a_gateway_needs_a_host_and_a_valid_reference() {
        let dir = project_dir("rors::app()\n");
        let alone = kustomize(dir.path(), &Options { gateway: Some("publico"), ..NONE }).unwrap_err().to_string();
        assert!(alone.contains("--host"), "{alone}");
        let too_long = format!("infra/publico:{}", vec!["a".repeat(63); 4].join("."));
        for bad in [
            "",
            "/",
            "infra/",
            "/publico",
            "a/b/c",
            "Infra/publico",
            "infra/publico\nx: y",
            "-a/b",
            "infra/publico:",
            "infra/publico:HTTPS",
            "infra/publico:a:b",
            "infra/publico:a..b",
            "infra/publico:.a",
            "infra/publico:a b",
            &too_long,
        ] {
            let opts = Options { host: Some("loja.exemplo.com.br"), gateway: Some(bad), ..NONE };
            assert!(kustomize(dir.path(), &opts).is_err(), "{bad:?}");
        }
        // A referência é conferida antes dos arquivos: o erro diz o que está errado, não "já existe".
        kustomize(dir.path(), &NONE).unwrap().apply(dir.path(), false).unwrap();
        let opts = Options { host: Some("loja.exemplo.com.br"), gateway: Some("Infra/publico"), ..NONE };
        let err = kustomize(dir.path(), &opts).unwrap_err().to_string();
        assert!(err.contains("Gateway inválido"), "{err}");
        assert_eq!(
            gateway_ref("infra/publico").unwrap(),
            GatewayRef { namespace: Some("infra".into()), name: "publico".into(), section: None }
        );
    }

    #[test]
    fn external_secrets_create_the_app_secrets_from_the_store() {
        let dir = project_dir("rors::app()\n");
        let opts = Options { external_secrets: Some("vault-producao"), ..NONE };
        let all = files(dir.path(), &opts);
        let es = file(&all, "externalsecret.yaml");
        assert!(es.contains("kind: ExternalSecret\nmetadata:\n  name: minha-loja-env\n"), "{es}");
        assert!(es.contains("  secretStoreRef:\n    kind: ClusterSecretStore\n    name: vault-producao\n"), "{es}");
        assert!(
            es.contains("  target:\n    name: minha-loja-env\n    creationPolicy: Owner\n"),
            "o nome que o envFrom lê"
        );
        assert!(es.contains("  dataFrom:\n    - extract:\n        key: minha-loja/env\n"), "{es}");
        assert!(!es.contains("minha-loja-keda"), "sem --keda, sem o Secret do KEDA");
        assert!(file(&all, "deployment-web.yaml").contains("name: minha-loja-env\n"), "o Deployment lê o mesmo Secret");
        // À parte, antes da migração, que já lê o Secret: nunca na kustomization principal.
        assert!(all.iter().any(|(p, _)| p == "deploy/k8s/secrets/externalsecret.yaml"));
        assert!(file(&all, "secrets/kustomization.yaml").contains("resources:\n  - externalsecret.yaml\n"));
        let main = file(&all, "deploy/k8s/kustomization.yaml");
        assert!(!main.contains("externalsecret") && main.contains("deploy/k8s/secrets cria"), "{main}");
        assert!(!main.contains("kubectl create secret"), "{main}");
        let plain = files(dir.path(), &NONE);
        assert!(!plain.iter().any(|(p, _)| p.contains("secrets/")));
        assert!(file(&plain, "deploy/k8s/kustomization.yaml").contains("kubectl create secret generic minha-loja-env"));
    }

    #[test]
    fn external_secrets_with_keda_also_feed_the_keda_connection() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "[app]\n");
        let all = files(dir.path(), &Options { external_secrets: Some("vault-producao"), ..KEDA });
        let es = file(&all, "externalsecret.yaml");
        let keda = es.split("---\n").nth(1).expect("um segundo documento");
        assert!(keda.contains("  name: minha-loja-keda\n") && keda.contains("    name: minha-loja-keda\n"), "{keda}");
        assert!(
            keda.contains("    - secretKey: connection\n      remoteRef:\n        key: minha-loja/keda\n        property: connection\n"),
            "a chave que o TriggerAuthentication lê: {keda}"
        );
        assert!(file(&all, "keda.yaml").contains("name: minha-loja-keda\n      key: connection\n"));
    }

    #[test]
    fn a_bad_store_name_is_refused() {
        let dir = project_dir("rors::app()\n");
        for bad in ["", "Vault", "vault/x", "vault..x", "-vault", "vault\nx: y", "vault x"] {
            assert!(kustomize(dir.path(), &Options { external_secrets: Some(bad), ..NONE }).is_err(), "{bad:?}");
        }
        assert!(kustomize(dir.path(), &Options { external_secrets: Some("vault.producao-1"), ..NONE }).is_ok());
        // A entrada é conferida antes dos arquivos: o erro diz o que está errado, não "já existe".
        kustomize(dir.path(), &NONE).unwrap().apply(dir.path(), false).unwrap();
        let err = kustomize(dir.path(), &Options { external_secrets: Some("Vault"), ..NONE }).unwrap_err().to_string();
        assert!(err.contains("ClusterSecretStore inválido"), "{err}");
    }

    #[test]
    fn keda_counts_only_the_queues_the_worker_serves() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "[jobs]\nqueues = [\"critical\", \"default\"]\n");
        let keda = files(dir.path(), &KEDA).into_iter().find(|(p, _)| p.ends_with("keda.yaml")).unwrap().1;
        assert!(keda.contains("AND queue IN ('critical', 'default')\"\n"), "{keda}");
        std::fs::write(dir.path().join("config/production.toml"), "[jobs]\nqueues = [\"relatorios\"]\n").unwrap();
        assert_eq!(jobs_queues(dir.path()).unwrap(), ["relatorios"], "production.toml vence o rors.toml");

        for bad in ["[]", "[\"Default\"]", "[\"a'b\"]", "[\"a b\"]", "[1]", "\"default\"", "[\"\"]"] {
            std::fs::write(dir.path().join("config/production.toml"), format!("[jobs]\nqueues = {bad}\n")).unwrap();
            let err = kustomize(dir.path(), &KEDA).unwrap_err().to_string();
            assert!(err.contains("jobs.queues"), "{bad}: {err}");
        }
        // Sem --keda, as filas não importam.
        assert!(kustomize(dir.path(), &NONE).is_ok());
    }

    fn groups() -> Vec<String> {
        vec!["critico=critical".into(), "geral=default,mailers".into()]
    }

    #[test]
    fn resources_set_the_requests_and_the_memory_limit_of_the_web_and_of_every_worker() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "");
        let groups = ["critico=critical".to_owned(), "geral=default".to_owned()];
        let opts = Options {
            web_resources: Some("cpu=2,memory=1Gi,memory-limit=2Gi"),
            worker_resources: &["memory-limit=768Mi,cpu=250m".to_owned()],
            workers: &groups,
            ..NONE
        };
        let all = files(dir.path(), &opts);
        let web = file(&all, "deployment-web.yaml");
        assert!(
            web.contains("resources:\n            requests:\n              cpu: 2\n              memory: 1Gi\n            limits:\n              memory: 2Gi\n"),
            "{web}"
        );
        let workers: Vec<&str> =
            all.iter().filter(|(name, _)| name.contains("deployment-worker")).map(|(_, body)| body.as_str()).collect();
        assert_eq!(workers.len(), 2, "um Deployment por grupo");
        for worker in workers {
            // A chave ausente (memory) fica com o padrão.
            assert!(
                worker.contains("requests:\n              cpu: 250m\n              memory: 128Mi\n            limits:\n              memory: 768Mi\n"),
                "{worker}"
            );
            assert!(!worker.contains("limits:\n              cpu"), "sem limite de CPU: {worker}");
        }
        // Sem as opções, o de antes.
        let plain = files(dir.path(), &NONE);
        for name in ["deployment-web.yaml", "deployment-worker.yaml"] {
            assert!(
                file(&plain, name).contains(
                    "cpu: 100m\n              memory: 128Mi\n            limits:\n              memory: 512Mi\n"
                ),
                "{name}"
            );
        }
        for bad in [
            "",
            "cpu",
            "cpu=",
            "gpu=1",
            "cpu=0",
            "cpu=0m",
            "cpu=257",
            "cpu=256001m",
            "cpu=1.5",
            "cpu=-1",
            "cpu=100m,cpu=200m",
            "memory=128",
            "memory=1g",
            "memory=1Mb",
            "memory=2Ti",
            "memory=1100G",
            "memory=1023Ki",
            "memory=999k",
            "memory=1025Gi",
            "memory=0Mi",
            "memory=1Gi ",
            " cpu=1",
            "cpu=1,,memory=1Gi",
        ] {
            let err = kustomize(dir.path(), &Options { web_resources: Some(bad), ..NONE }).unwrap_err().to_string();
            assert!(err.contains("--web-resources") && err.contains("cada chave uma vez"), "{bad:?}: {err}");
        }
        let err = kustomize(dir.path(), &Options { worker_resources: &["memory=1Gi".to_owned()], ..NONE })
            .unwrap_err()
            .to_string();
        assert!(err.contains("--worker-resources") && err.contains("passa do limite (512Mi)"), "{err}");
        assert!(
            kustomize(dir.path(), &Options { web_resources: Some("memory=512Mi"), ..NONE }).is_ok(),
            "pedido igual ao limite"
        );
    }

    #[test]
    fn memory_takes_the_binary_and_decimal_units_of_kubernetes() {
        let dir = postgres_project("", "");
        let opts = Options { web_resources: Some("memory=500M,memory-limit=1G"), ..NONE };
        let all = files(dir.path(), &opts);
        let web = file(&all, "deployment-web.yaml");
        assert!(web.contains("              memory: 500M\n            limits:\n              memory: 1G\n"), "{web}");
        for ok in
            ["memory=1024Ki", "memory=2000k", "memory=1G,memory-limit=1Gi", "memory-limit=1Ti", "memory-limit=1099G"]
        {
            let dir = postgres_project("", "");
            assert!(kustomize(dir.path(), &Options { web_resources: Some(ok), ..NONE }).is_ok(), "{ok}");
        }
        let err = kustomize(dir.path(), &Options { web_resources: Some("memory=1Gi,memory-limit=1G"), ..NONE })
            .unwrap_err()
            .to_string();
        assert!(err.contains("o pedido de memória (1Gi) passa do limite (1G)"), "1Gi é mais que 1G: {err}");
    }

    #[test]
    fn worker_resources_can_be_set_for_one_group() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "");
        let groups = ["critico=critical".to_owned(), "geral=default".to_owned(), "lote=batch".to_owned()];
        let block = |cpu: &str, memory: &str, limit: &str| {
            format!(
                "requests:\n              cpu: {cpu}\n              memory: {memory}\n            limits:\n              memory: {limit}\n"
            )
        };
        let resources = ["cpu=250m".to_owned(), "lote:cpu=2,memory=2Gi,memory-limit=4Gi".to_owned()];
        let all = files(dir.path(), &Options { workers: &groups, worker_resources: &resources, ..NONE });
        let worker = |name: &str| file(&all, &format!("deployment-worker-{name}.yaml")).to_owned();
        assert!(worker("lote").contains(&block("2", "2Gi", "4Gi")), "o grupo com os seus: {}", worker("lote"));
        for name in ["critico", "geral"] {
            assert!(worker(name).contains(&block("250m", "128Mi", "512Mi")), "os de todo worker: {}", worker(name));
        }
        // Só o do grupo: a chave ausente fica com o padrão, não com a de todo worker; os outros, o padrão.
        let only = ["lote:memory-limit=1Gi".to_owned()];
        let all = files(dir.path(), &Options { workers: &groups, worker_resources: &only, ..NONE });
        assert!(file(&all, "deployment-worker-lote.yaml").contains(&block("100m", "128Mi", "1Gi")));
        assert!(file(&all, "deployment-worker-geral.yaml").contains(&block("100m", "128Mi", "512Mi")));
        let fail = |values: &[&str]| {
            let values: Vec<String> = values.iter().map(|v| (*v).to_owned()).collect();
            kustomize(dir.path(), &Options { workers: &groups, worker_resources: &values, ..NONE })
                .unwrap_err()
                .to_string()
        };
        let err = fail(&["outro:cpu=1"]);
        assert!(err.contains("o grupo `outro` não está no --worker"), "{err}");
        let err = fail(&["cpu=1", "memory-limit=1Gi"]);
        assert!(err.contains("sem grupo apareceu duas vezes"), "{err}");
        let err = fail(&["lote:cpu=1", "lote:cpu=2"]);
        assert!(err.contains("do grupo `lote` apareceu duas vezes"), "{err}");
        let err = fail(&["lote:memory=1Gi"]);
        assert!(err.contains("--worker-resources lote:") && err.contains("passa do limite (512Mi)"), "{err}");
        let err = fail(&["lote:"]);
        assert!(err.contains("--worker-resources lote:") && err.contains("cada chave uma vez"), "{err}");
        // Sem grupos, o prefixo não tem a quem se referir.
        let err = kustomize(dir.path(), &Options { worker_resources: &["lote:cpu=1".to_owned()], ..NONE })
            .unwrap_err()
            .to_string();
        assert!(err.contains("não está no --worker"), "{err}");
    }

    #[test]
    fn worker_replicas_can_be_set_for_one_group() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "");
        let groups = ["critico=critical".to_owned(), "lote=batch".to_owned()];
        let scaled = |keda: &str, name: &str| -> String {
            let start = keda.find(&format!("  name: minha-loja-worker-{name}\nspec:")).expect("ScaledObject do grupo");
            keda[start..].split("---").next().unwrap_or_default().to_owned()
        };
        let replicas = ["2-30".to_owned(), "lote:1-100".to_owned()];
        let keda =
            file(&files(dir.path(), &Options { workers: &groups, worker_replicas: &replicas, ..KEDA }), "keda.yaml")
                .to_owned();
        assert!(scaled(&keda, "lote").contains("  minReplicaCount: 1\n  maxReplicaCount: 100\n"), "{keda}");
        assert!(scaled(&keda, "critico").contains("  minReplicaCount: 2\n  maxReplicaCount: 30\n"), "{keda}");
        assert!(
            keda.contains("de 2 a 30.")
                && keda.contains("# Com limites próprios (--worker-replicas <grupo>:…, ADR 0315): lote.\n"),
            "{keda}"
        );
        let plain = file(&files(dir.path(), &Options { workers: &groups, ..KEDA }), "keda.yaml").to_owned();
        assert!(!plain.contains("limites próprios"), "sem grupo com limites, sem a nota: {plain}");
        let fail = |values: &[&str]| {
            let values: Vec<String> = values.iter().map(|v| (*v).to_owned()).collect();
            kustomize(dir.path(), &Options { workers: &groups, worker_replicas: &values, ..KEDA })
                .unwrap_err()
                .to_string()
        };
        let err = fail(&["outro:1-5"]);
        assert!(err.contains("--worker-replicas `outro:1-5`: o grupo `outro` não está no --worker"), "{err}");
        let err = fail(&["lote:0-5"]);
        assert!(err.contains("--worker-replicas lote: `0-5` inválido") && err.contains("nunca zero"), "{err}");
        let err = fail(&["lote:1-5", "lote:2-5"]);
        assert!(err.contains("do grupo `lote` apareceu duas vezes"), "{err}");
        let err = fail(&["1-5", "2-5"]);
        assert!(err.contains("--worker-replicas sem grupo apareceu duas vezes"), "{err}");
        let err =
            kustomize(dir.path(), &Options { workers: &groups, worker_replicas: &["lote:1-5".to_owned()], ..NONE })
                .unwrap_err()
                .to_string();
        assert!(err.contains("junto do --keda"), "{err}");
    }

    #[test]
    fn worker_replicas_set_the_limits_of_every_keda_worker() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "");
        let groups = ["critico=critical".to_owned(), "geral=default".to_owned()];
        let opts = Options { worker_replicas: &["2-30".to_owned()], workers: &groups, ..KEDA };
        let keda = file(&files(dir.path(), &opts), "keda.yaml").to_owned();
        assert_eq!(keda.matches("  minReplicaCount: 2\n  maxReplicaCount: 30\n").count(), 2, "cada grupo: {keda}");
        assert!(keda.contains("(jobs.concurrency), de 2 a 30."), "{keda}");
        // Sem a opção, o de antes; o mínimo 1 é aceito.
        let plain = file(&files(dir.path(), &KEDA), "keda.yaml").to_owned();
        assert!(plain.contains("  minReplicaCount: 1\n  maxReplicaCount: 10\n"), "{plain}");
        let one =
            file(&files(dir.path(), &Options { worker_replicas: &["1-1".to_owned()], ..KEDA }), "keda.yaml").to_owned();
        assert!(one.contains("  minReplicaCount: 1\n  maxReplicaCount: 1\n"), "{one}");
        for bad in ["0-10", "5-2", "1-1001", "a-3", "3"] {
            let err =
                kustomize(dir.path(), &Options { worker_replicas: &[bad.to_owned()], ..KEDA }).unwrap_err().to_string();
            assert!(err.contains("--worker-replicas") && err.contains("nunca zero"), "{bad}: {err}");
        }
        let err =
            kustomize(dir.path(), &Options { worker_replicas: &["2-30".to_owned()], ..NONE }).unwrap_err().to_string();
        assert!(err.contains("junto do --keda"), "{err}");
    }

    #[test]
    fn worker_groups_get_one_deployment_each_with_their_queues() {
        let dir = project_dir("rors::app()\n    .jobs()\n");
        let specs = groups();
        let all = files(dir.path(), &Options { workers: &specs, ..NONE });
        assert!(!all.iter().any(|(p, _)| p.ends_with("deployment-worker.yaml")), "os grupos substituem o padrão");
        let critico = file(&all, "deployment-worker-critico.yaml");
        assert!(critico.contains("metadata:\n  name: minha-loja-worker-critico\n"), "{critico}");
        assert!(critico.contains("args: [\"worker\", \"--queues\", \"critical\"]\n"), "{critico}");
        assert_eq!(
            critico.matches("app.kubernetes.io/component: worker-critico\n").count(),
            3,
            "o Deployment, o seletor e o pod: {critico}"
        );
        assert!(critico.contains("spec:\n  replicas: 1\n"), "sem --keda, uma réplica");
        let geral = file(&all, "deployment-worker-geral.yaml");
        assert!(geral.contains("args: [\"worker\", \"--queues\", \"default,mailers\"]\n"), "{geral}");
        let main = file(&all, "deploy/k8s/kustomization.yaml");
        assert!(
            main.contains(
                "  - deployment-web.yaml\n  - deployment-worker-critico.yaml\n  - deployment-worker-geral.yaml\n"
            ),
            "{main}"
        );
    }

    #[test]
    fn keda_scales_each_worker_group_by_its_own_queues() {
        let dir = postgres_project("rors::app()\n    .jobs()\n", "[app]\n");
        let specs = groups();
        let all = files(dir.path(), &Options { workers: &specs, ..KEDA });
        let keda = file(&all, "keda.yaml");
        assert_eq!(keda.matches("kind: TriggerAuthentication\n").count(), 1, "uma autenticação só");
        assert_eq!(keda.matches("kind: ScaledObject\n").count(), 2, "{keda}");
        let critico = keda.split("---\n").find(|d| d.contains("name: minha-loja-worker-critico\n")).unwrap();
        assert!(critico.contains("scaleTargetRef:\n    name: minha-loja-worker-critico\n"), "{critico}");
        assert!(critico.contains("AND queue IN ('critical')\""), "só as filas do grupo: {critico}");
        let geral = keda.split("---\n").find(|d| d.contains("name: minha-loja-worker-geral\n")).unwrap();
        assert!(geral.contains("AND queue IN ('default', 'mailers')\""), "{geral}");
        assert!(!file(&all, "deployment-worker-geral.yaml").contains("replicas:"), "o KEDA decide");
        // Com grupos, `jobs.queues` não entra: um valor inválido lá não impede gerar.
        std::fs::write(dir.path().join("config/production.toml"), "[jobs]\nqueues = []\n").unwrap();
        assert!(kustomize(dir.path(), &Options { workers: &specs, ..KEDA }).is_ok());
    }

    #[test]
    fn bad_worker_groups_are_refused() {
        let dir = project_dir("rors::app()\n    .jobs()\n");
        let cases: &[(&[&str], &str)] = &[
            (&["critico"], "nome=fila1,fila2"),
            (&["Critico=critical"], "nome=fila1,fila2"),
            (&["critico=Critical"], "nome=fila1,fila2"),
            (&["critico=critical,,default"], "nome=fila1,fila2"),
            (&["um-nome-longo-demais-x=a"], "nome=fila1,fila2"),
            (&["a=x", "a=y"], "duas vezes"),
            (&["a=x", "b=x,y"], "dois grupos"),
            (&["a=1", "b=2", "c=3", "d=4", "e=5", "f=6", "g=7", "h=8", "i=9", "j=10", "k=11"], "limite"),
        ];
        for (specs, expected) in cases {
            let specs: Vec<String> = specs.iter().map(|s| (*s).to_owned()).collect();
            let err = kustomize(dir.path(), &Options { workers: &specs, ..NONE }).unwrap_err().to_string();
            assert!(err.contains(expected), "{specs:?}: {err}");
        }
        let no_jobs = project_dir("rors::app()\n");
        let specs = groups();
        let err = kustomize(no_jobs.path(), &Options { workers: &specs, ..NONE }).unwrap_err().to_string();
        assert!(err.contains(".jobs()"), "{err}");
    }

    const RPS: Options<'static> =
        Options { rps: Some(Rps { target: 50, prometheus: "http://prometheus.monitoring:9090/" }), ..NONE };

    #[test]
    fn web_replicas_set_the_limits_of_the_hpa_and_of_the_keda_scaler() {
        let dir = project_dir("rors::app()\n");
        let all = files(dir.path(), &Options { web_replicas: Some("3-20"), ..NONE });
        let hpa = file(&all, "hpa.yaml");
        assert!(hpa.contains("  minReplicas: 3\n  maxReplicas: 20\n"), "{hpa}");
        let scaled = files(dir.path(), &Options { web_replicas: Some("4-40"), ..RPS });
        let keda = file(&scaled, "keda-web.yaml");
        assert!(keda.contains("  minReplicaCount: 4\n  maxReplicaCount: 40\n"), "{keda}");
        assert!(keda.contains("uma réplica a cada 50 req/s, de 4 a 40."), "{keda}");
        // Sem a opção, o de antes.
        assert!(file(&files(dir.path(), &NONE), "hpa.yaml").contains("  minReplicas: 2\n  maxReplicas: 10\n"));
        assert!(
            files(dir.path(), &Options { web_replicas: Some("2-2"), ..NONE })
                .iter()
                .any(|(name, body)| name.ends_with("hpa.yaml") && body.contains("minReplicas: 2\n  maxReplicas: 2\n")),
            "mínimo igual ao máximo: réplicas fixas"
        );
        for bad in ["1-10", "0-5", "10-3", "2-1001", "3", "3-", "-3", "a-b", "3-20-30", " 3-20", "+3-20", "99999-99999"]
        {
            let err = kustomize(dir.path(), &Options { web_replicas: Some(bad), ..NONE }).unwrap_err().to_string();
            assert!(err.contains("--web-replicas") && err.contains("mínimo a partir de 2"), "{bad}: {err}");
        }
    }

    #[test]
    fn rps_scales_the_web_with_keda_instead_of_the_hpa() {
        let dir = project_dir("rors::app()\n");
        let all = files(dir.path(), &RPS);
        assert!(all.iter().all(|(name, _)| !name.ends_with("/hpa.yaml")), "o KEDA cria o HPA: dois brigariam");
        let keda = file(&all, "keda-web.yaml");
        assert!(
            keda.contains("kind: ScaledObject\n")
                && keda.contains(
                    "scaleTargetRef:\n    apiVersion: apps/v1\n    kind: Deployment\n    name: minha-loja-web\n"
                )
        );
        assert!(keda.contains("minReplicaCount: 2\n  maxReplicaCount: 10\n"), "{keda}");
        assert!(keda.contains("- type: cpu\n      metricType: Utilization\n      metadata:\n        value: \"70\"\n"));
        assert!(keda.contains("serverAddress: http://prometheus.monitoring:9090\n"), "sem a barra final: {keda}");
        assert!(
            keda.contains(
                "query: \"sum(rate(http_server_request_duration_seconds_count{job=\\\"minha-loja\\\"}[2m]))\"\n"
            ),
            "{keda}"
        );
        assert!(keda.contains("threshold: \"50\"\n"), "{keda}");
        let kustomization = file(&all, "kustomization.yaml");
        assert!(kustomization.contains("- keda-web.yaml\n") && !kustomization.contains("hpa.yaml"), "{kustomization}");
        let web = file(&all, "deployment-web.yaml");
        assert!(!web.contains("replicas:"), "quem decide as réplicas é o KEDA");

        let plain = project_dir("rors::app()\n");
        let all = files(plain.path(), &NONE);
        assert!(file(&all, "hpa.yaml").contains("kind: HorizontalPodAutoscaler\n"));
        assert!(all.iter().all(|(name, _)| !name.ends_with("keda-web.yaml")));
    }

    #[test]
    fn bad_rps_input_is_refused_before_any_file() {
        let dir = project_dir("rors::app()\n");
        for (target, prometheus, expected) in [
            (0, "http://prometheus:9090", "fora do intervalo"),
            (100_001, "http://prometheus:9090", "fora do intervalo"),
            (10, "prometheus:9090", "inválido"),
            (10, "ftp://prometheus", "inválido"),
            (10, "http://user:senha@prometheus:9090", "inválido"),
            (10, "http://prometheus:9090\"\n  x: y", "inválido"),
            (10, "http://", "inválido"),
            (10, "http://:9090", "inválido"),
        ] {
            let opts = Options { rps: Some(Rps { target, prometheus }), ..NONE };
            let err = kustomize(dir.path(), &opts).unwrap_err().to_string();
            assert!(err.contains(expected), "{prometheus}: {err}");
        }
        assert!(!dir.path().join("deploy").exists(), "nada é gravado");
    }

    const ROLLOUTS: Options<'static> = Options { rollouts: Some("http://prometheus.monitoring:9090"), ..NONE };

    fn slo_project() -> tempfile::TempDir {
        let dir = project_dir("rors::app()\n");
        std::fs::write(
            dir.path().join("config/slo.toml"),
            "[[slo]]\nname = \"api-disponibilidade\"\nobjective = 99.9\nwindow = \"30d\"\n\n\
             [[slo]]\nname = \"catalogo-latencia\"\nmatch = { routes = [\"/products\"] }\nlatency = { threshold = \"250ms\", objective = 99.0 }\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn canary_steps_set_the_weights_and_the_pauses_of_the_rollout() {
        let dir = slo_project();
        let opts = Options { canary_steps: Some("10:2m,25:10m,50:1h"), ..ROLLOUTS };
        let web = file(&files(dir.path(), &opts), "deployment-web.yaml").to_owned();
        assert!(
            web.ends_with(
                "      steps:\n        - setWeight: 10\n        - pause: {duration: 2m}\n        - setWeight: 25\n        \
                 - pause: {duration: 10m}\n        - setWeight: 50\n        - pause: {duration: 1h}\n"
            ),
            "{web}"
        );
        assert!(web.contains("a versão nova recebe 10%, 25% e depois 50%\n# das réplicas"), "{web}");
        // Um passo só, nos limites.
        let one =
            file(&files(dir.path(), &Options { canary_steps: Some("99:86400s"), ..ROLLOUTS }), "deployment-web.yaml")
                .to_owned();
        assert!(one.ends_with("      steps:\n        - setWeight: 99\n        - pause: {duration: 86400s}\n"), "{one}");
        assert!(one.contains("a versão nova recebe 99%\n"), "{one}");
        // Sem a opção, o de antes.
        let plain = file(&files(dir.path(), &ROLLOUTS), "deployment-web.yaml").to_owned();
        assert!(plain.contains("a versão nova recebe 20% e depois 50%\n# das réplicas"), "{plain}");
        let ten = (1..=10).map(|w| format!("{w}:1m")).collect::<Vec<_>>().join(",");
        assert!(kustomize(dir.path(), &Options { canary_steps: Some(&ten), ..ROLLOUTS }).is_ok(), "dez passos");
        let eleven = format!("{ten},11:1m");
        for bad in [
            "",
            "20",
            "20:",
            ":5m",
            "0:5m",
            "100:5m",
            "20:5m,20:5m",
            "50:5m,20:5m",
            "20:59s",
            "20:25h",
            "20:5",
            "20:5d",
            "20:m",
            "20:-5m",
            "20:5m,",
            " 20:5m",
            "20:5M",
            "20:1.5m",
            eleven.as_str(),
        ] {
            let err = kustomize(dir.path(), &Options { canary_steps: Some(bad), ..ROLLOUTS }).unwrap_err().to_string();
            assert!(err.contains("--canary-steps") && err.contains("sempre crescentes"), "{bad:?}: {err}");
        }
        let err = kustomize(dir.path(), &Options { canary_steps: Some("20:5m"), ..NONE }).unwrap_err().to_string();
        assert!(err.contains("use junto do --rollouts"), "{err}");
    }

    #[test]
    fn a_manual_pause_waits_for_the_promotion_without_a_deadline() {
        let dir = slo_project();
        let opts = Options { canary_steps: Some("10:5m,50:manual"), ..ROLLOUTS };
        let web = file(&files(dir.path(), &opts), "deployment-web.yaml").to_owned();
        assert!(
            web.ends_with(
                "      steps:\n        - setWeight: 10\n        - pause: {duration: 5m}\n        - setWeight: 50\n        \
                 - pause: {}\n"
            ),
            "{web}"
        );
        assert!(web.contains("a versão nova recebe 10% e depois 50%\n"), "{web}");
        assert!(
            web.contains("# Um passo `manual` (ADR 0312) espera, sem prazo, o `kubectl argo rollouts promote`.\n"),
            "{web}"
        );
        let timed = file(&files(dir.path(), &ROLLOUTS), "deployment-web.yaml").to_owned();
        assert!(!timed.contains("manual") && !timed.contains("pause: {}"), "sem passo manual, sem a nota: {timed}");
        for bad in ["20:Manual", "20:manual5m", "20:manual,10:5m", "manual:5m"] {
            let err = kustomize(dir.path(), &Options { canary_steps: Some(bad), ..ROLLOUTS }).unwrap_err().to_string();
            assert!(err.contains("ou manual"), "{bad:?}: {err}");
        }
    }

    #[test]
    fn rollouts_run_the_web_as_a_canary_analysed_by_the_slos() {
        let dir = slo_project();
        let all = files(dir.path(), &ROLLOUTS);
        let web = file(&all, "deployment-web.yaml");
        assert!(web.contains("apiVersion: argoproj.io/v1alpha1\nkind: Rollout\n"), "{web}");
        assert!(web.ends_with(
            "  strategy:\n    canary:\n      analysis:\n        templates:\n          - templateName: minha-loja-slo\n        \
             startingStep: 1\n      steps:\n        - setWeight: 20\n        - pause: {duration: 5m}\n        \
             - setWeight: 50\n        - pause: {duration: 5m}\n"
        ), "{web}");
        let hpa = file(&all, "hpa.yaml");
        assert!(
            hpa.contains("apiVersion: argoproj.io/v1alpha1\n    kind: Rollout\n    name: minha-loja-web\n"),
            "{hpa}"
        );

        let analysis = file(&all, "analysis.yaml");
        assert!(analysis.contains("kind: AnalysisTemplate\nmetadata:\n  name: minha-loja-slo\n"), "{analysis}");
        assert!(analysis.contains("- name: slo-api-disponibilidade\n"), "{analysis}");
        assert!(analysis.contains("successCondition: \"isNaN(result[0]) || result[0] <= 0.0144\"\n"), "{analysis}");
        assert!(analysis.contains("successCondition: \"isNaN(result[0]) || result[0] <= 0.144\"\n"), "{analysis}");
        assert!(analysis.contains("address: http://prometheus.monitoring:9090\n"), "{analysis}");
        assert!(
            analysis.contains(
                "query: \"slo:sli_error:ratio_rate5m{job=\\\"minha-loja\\\",slo=\\\"catalogo-latencia\\\"}\"\n"
            ),
            "{analysis}"
        );
        assert_eq!(analysis.matches("failureLimit: 1\n").count(), 2);

        let kustomization = file(&all, "kustomization.yaml");
        assert!(kustomization.contains("- analysis.yaml\n"), "{kustomization}");
        assert!(kustomization.contains("configurations:\n  - rollout-transform.yaml\n"), "{kustomization}");
        assert!(file(&all, "rollout-transform.yaml").contains("kind: Rollout\n"));
        assert!(!file(&all, "migrate/kustomization.yaml").contains("configurations:"), "o Job não é um Rollout");

        let with_rps = Options { rps: Some(Rps { target: 50, prometheus: "http://prometheus:9090" }), ..ROLLOUTS };
        let all = files(slo_project().path(), &with_rps);
        let keda = file(&all, "keda-web.yaml");
        assert!(keda.contains("scaleTargetRef:\n    apiVersion: argoproj.io/v1alpha1\n    kind: Rollout\n"), "{keda}");

        let plain = files(slo_project().path(), &NONE);
        assert!(file(&plain, "deployment-web.yaml").contains("apiVersion: apps/v1\nkind: Deployment\n"));
        assert!(!file(&plain, "deployment-web.yaml").contains("strategy:"));
        assert!(
            plain.iter().all(|(name, _)| !name.ends_with("analysis.yaml") && !name.ends_with("rollout-transform.yaml"))
        );
        assert!(file(&plain, "hpa.yaml").contains("apiVersion: apps/v1\n    kind: Deployment\n"));
    }

    #[test]
    fn rollouts_need_the_slos_and_a_valid_prometheus() {
        let dir = project_dir("rors::app()\n");
        let err = format!("{:#}", kustomize(dir.path(), &ROLLOUTS).unwrap_err());
        assert!(err.contains("config/slo.toml"), "{err}");
        let dir = slo_project();
        let bad = Options { rollouts: Some("http://admin:senha@prometheus:9090"), ..NONE };
        let err = kustomize(dir.path(), &bad).unwrap_err().to_string();
        assert!(err.contains("inválido"), "{err}");
    }

    #[test]
    fn only_the_web_receives_traffic_whatever_the_components() {
        let dir = project_dir("rors::app()\n    .jobs()\n");
        let specs = groups();
        let all = files(dir.path(), &Options { workers: &specs, ..NONE });
        let policy = file(&all, "networkpolicy.yaml");
        let (web, rest) = policy.split_once("---\n").unwrap();
        assert!(web.contains("app.kubernetes.io/component: web\n") && web.contains("        - port: http\n"), "{web}");
        // Todo componente que não é o web, inclusive os grupos de worker e a migração, sem entrada.
        assert!(
            rest.contains("- key: app.kubernetes.io/component\n        operator: NotIn\n        values: [\"web\"]\n"),
            "{rest}"
        );
        assert!(rest.contains("policyTypes: [\"Ingress\"]\n") && !rest.contains("ingress:"), "{rest}");
    }
}
