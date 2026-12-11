//! `rors build`: verify, frontend, binário de release e o pacote para deploy (ADR 0031).

use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Prazo de cada etapa externa (`npm run build`, `cargo build`, `docker build`).
const STEP_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Nome do manifest dentro do pacote.
pub const MANIFEST: &str = "build-manifest.json";

/// Opções do `rors build`.
#[derive(Debug, Clone)]
pub struct BuildOpts {
    pub skip_verify: bool,
    pub docker: bool,
    pub json: bool,
    /// Grava o SBOM (`sbom.cdx.json`, ADR 0234) e o CBOM (`cbom.cdx.json`, ADR 0235) no pacote;
    /// `--no-sbom` desliga os dois.
    pub sbom: bool,
    /// A plataforma do binário (`--target x86_64-unknown-linux-musl`, ADR 0238); sem ela, a do
    /// `rustc`.
    pub target: Option<String>,
}

/// Uma plataforma do Rust (`arquitetura-fornecedor-sistema[-abi]`): só letras minúsculas,
/// dígitos, `_`, `.` e `-`, com ao menos um `-`, até 80 caracteres. O nome vai para o `cargo` e
/// vira pasta em `target/`.
pub(crate) fn validate_target(target: &str) -> Result<()> {
    let ok = (3..=80).contains(&target.len())
        && target.contains('-')
        && !target.starts_with(['-', '.'])
        && target.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'));
    if !ok {
        bail!(
            "--target `{target}` inválido: use uma plataforma do Rust, como x86_64-unknown-linux-musl (veja `rustc --print target-list`)"
        );
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct Step {
    name: &'static str,
    status: &'static str,
    seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
}

#[derive(Debug, Serialize)]
struct Report {
    tool: &'static str,
    status: &'static str,
    steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verify: Option<crate::verify::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle: Option<String>,
    /// Caminho absoluto do pacote, para o `rors deploy`.
    #[serde(skip)]
    bundle_dir: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<Manifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    /// Proteções de segurança desligadas fora de `development`/`test` (`[security.allow_insecure]`,
    /// docs/17 §17.6): o build avisa sempre.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    insecure: Vec<String>,
}

/// Arquivos de configuração que não valem fora de `development` e `test`.
const DEV_ONLY_CONFIG: [&str; 2] = ["config/development.toml", "config/test.toml"];

/// As isenções de `[security.allow_insecure]` que podem valer em produção: as do `rors.toml` e
/// as de `config/*.toml`, menos `development.toml` e `test.toml`. Cada item diz o arquivo, a
/// proteção e o motivo escrito no arquivo.
fn insecure_exemptions(root: &Path) -> Vec<String> {
    let mut files = vec!["rors.toml".to_owned()];
    let mut configs: Vec<String> = fs::read_dir(root.join("config"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        // Credenciais nunca são lidas aqui.
        .filter(|n| n.ends_with(".toml") && !n.starts_with("credentials"))
        .map(|n| format!("config/{n}"))
        .filter(|rel| !DEV_ONLY_CONFIG.contains(&rel.as_str()))
        .collect();
    configs.sort();
    files.extend(configs);
    let mut out = Vec::new();
    for rel in files {
        let Some(table) = fs::read_to_string(root.join(&rel)).ok().and_then(|t| t.parse::<toml::Table>().ok()) else {
            continue; // ausente ou inválido: a etapa `config` do verify aponta o erro
        };
        let Some(allow) = table.get("security").and_then(|s| s.get("allow_insecure")).and_then(toml::Value::as_table)
        else {
            continue;
        };
        for (protection, reason) in allow {
            let reason = reason.as_str().map_or_else(|| reason.to_string(), str::to_owned);
            out.push(format!("{rel}: `{protection}` desligada (motivo: {reason})"));
        }
    }
    out
}

/// Conteúdo de `build-manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub app: String,
    pub version: String,
    pub rors: String,
    /// Commit do git, se o projeto é um repositório.
    pub commit: Option<String>,
    /// Havia mudanças não commitadas no momento do build.
    pub dirty: bool,
    pub built_at: String,
    /// A plataforma do binário, quando o build foi com `--target` (ADR 0238).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub files: Vec<FileEntry>,
}

/// Um arquivo do pacote, com o tamanho e o SHA-256.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Dados do pacote vindos do `cargo metadata`.
#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub target_dir: PathBuf,
}

pub fn run(root: &Path, opts: BuildOpts) -> Result<ExitCode> {
    let mut report = Report {
        tool: "build",
        status: "failed",
        steps: Vec::new(),
        verify: None,
        bundle: None,
        bundle_dir: None,
        manifest: None,
        image: None,
        insecure: Vec::new(),
    };
    let result = pipeline(root, &opts, &mut report);
    let ok = result.is_ok();
    if ok {
        report.status = "passed";
    }
    if opts.json {
        if let Err(e) = &result {
            report.steps.push(Step {
                name: "error",
                status: "failed",
                seconds: 0.0,
                reason: Some(e.to_string()),
                output: None,
            });
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE });
    }
    result?;
    if let Some(bundle) = &report.bundle {
        let app = report.manifest.as_ref().map_or("app", |m| m.app.as_str());
        println!("\n  ✔ build pronto: {bundle}");
        println!("    Rodar: cd {bundle} && RORS_ENV=production RORS__DATABASE__URL=… ./{app}");
    }
    if let Some(image) = &report.image {
        println!("    Imagem: {image}");
    }
    Ok(ExitCode::SUCCESS)
}

/// Build completo (com `verify`, sem Docker) para o `rors deploy`: devolve a pasta do pacote e o
/// manifest.
pub fn build_for_deploy(root: &Path, skip_verify: bool, target: Option<&str>) -> Result<(PathBuf, Manifest)> {
    let mut report = Report {
        tool: "build",
        status: "failed",
        steps: Vec::new(),
        verify: None,
        bundle: None,
        bundle_dir: None,
        manifest: None,
        image: None,
        insecure: Vec::new(),
    };
    let opts = BuildOpts { skip_verify, docker: false, json: false, sbom: true, target: target.map(str::to_owned) };
    pipeline(root, &opts, &mut report)?;
    let dir = report.bundle_dir.context("o build não gerou o pacote")?;
    let manifest = report.manifest.context("o build não gerou o manifest")?;
    Ok((dir, manifest))
}

/// Pacote de um `rors build` anterior (`rors deploy --skip-build`).
pub fn existing_bundle(root: &Path) -> Result<(PathBuf, Manifest)> {
    let pkg = package(root)?;
    let dir = pkg.target_dir.join("rors").join(&pkg.name);
    let text = fs::read_to_string(dir.join(MANIFEST)).with_context(|| {
        format!("nenhum pacote em {}: rode `rors build` antes ou tire o --skip-build", dir.display())
    })?;
    let manifest: Manifest = serde_json::from_str(&text).context("build-manifest.json inválido")?;
    if manifest.app != pkg.name {
        bail!("o pacote em {} é de `{}`, não de `{}`: rode `rors build`", dir.display(), manifest.app, pkg.name);
    }
    Ok((dir, manifest))
}

/// Nome do app (o binário) pelo `cargo metadata`.
pub fn app_name(root: &Path) -> Result<String> {
    Ok(package(root)?.name)
}

fn pipeline(root: &Path, opts: &BuildOpts, report: &mut Report) -> Result<()> {
    let progress = !opts.json;
    if let Some(target) = &opts.target {
        validate_target(target)?;
        if opts.docker {
            bail!(
                "--target e --docker juntos: o Dockerfile compila o binário dentro da imagem, para a plataforma dela; \
                 rode um ou outro"
            );
        }
    }
    if opts.docker && !root.join("Dockerfile").is_file() {
        bail!("--docker precisa de um Dockerfile na raiz do projeto: crie com `rors generate dockerfile`");
    }
    report.insecure = insecure_exemptions(root);
    if progress {
        for item in &report.insecure {
            println!("  ⚠ proteção de segurança desligada fora de development/test: {item}");
        }
    }
    if !opts.skip_verify {
        let verify = crate::verify::collect(root, progress, None)?;
        let failed = verify.failed();
        report.verify = Some(verify);
        if failed {
            bail!("o `rors verify` falhou: corrija antes do build (ou use --skip-verify, por sua conta)");
        }
    }
    let pkg = package(root)?;

    if root.join("web/package.json").is_file() {
        let web = root.join("web");
        if !web.join("node_modules").is_dir() {
            bail!("dependências do frontend não instaladas: rode `npm ci` (ou `npm install`) em web/");
        }
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        let mut cmd = Command::new(npm);
        cmd.current_dir(&web).args(["run", "build"]);
        step(report, progress, "frontend", cmd, "o build do frontend falhou (`npm run build` em web/)")?;
        budget_step(root, report, progress)?;
    }

    let (commit, dirty) = git_state(root);
    let cmd = cargo_build(root, &pkg.name, opts.target.as_deref(), commit.as_deref(), dirty);
    let failure = match &opts.target {
        Some(target) => format!(
            "o `cargo build --release --target {target}` falhou (a plataforma está instalada? `rustup target add {target}`; \
             o linker dela também precisa estar no PATH)"
        ),
        None => "o `cargo build --release` falhou".to_owned(),
    };
    step(report, progress, "cargo", cmd, &failure)?;

    let start = Instant::now();
    let binary = release_binary(&pkg, opts.target.as_deref());
    let dest = pkg.target_dir.join("rors").join(&pkg.name);
    let built_at =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default();
    let sbom = if opts.sbom { Some(crate::sbom::collect(root, &built_at, opts.target.as_deref())?) } else { None };
    let meta = BundleMeta {
        app: &pkg.name,
        version: &pkg.version,
        commit,
        dirty,
        built_at,
        sbom,
        target: opts.target.clone(),
    };
    let manifest = bundle(root, &binary, &dest, &meta)?;
    let seconds = rounded(start);
    let shown = display(root, &dest);
    if progress {
        println!("  ▸ {:<10}✔ {seconds}s {} arquivo(s) em {shown}", "bundle", manifest.files.len());
    }
    report.steps.push(Step { name: "bundle", status: "passed", seconds, reason: None, output: None });
    report.bundle = Some(shown);
    report.bundle_dir = Some(dest);
    report.manifest = Some(manifest);

    if opts.docker {
        let image = format!("{}:{}", pkg.name.to_ascii_lowercase(), pkg.version);
        let cmd = docker_build(root, &image, &meta);
        step(report, progress, "docker", cmd, "o `docker build` falhou")?;
        report.image = Some(image);
    }
    Ok(())
}

/// Onde o `cargo build --release` grava o binário: `target/release/` ou, com `--target`,
/// `target/<plataforma>/release/`. O `.exe` só quando o binário é para Windows.
fn release_binary(pkg: &Package, target: Option<&str>) -> PathBuf {
    match target {
        None => pkg.target_dir.join("release").join(format!("{}{}", pkg.name, std::env::consts::EXE_SUFFIX)),
        Some(target) => {
            let suffix = if target.contains("-windows") { ".exe" } else { "" };
            pkg.target_dir.join(target).join("release").join(format!("{}{suffix}", pkg.name))
        }
    }
}

/// Roda uma etapa externa com prazo; a saída só aparece se falhar.
fn step(report: &mut Report, progress: bool, name: &'static str, cmd: Command, failure: &str) -> Result<()> {
    if progress {
        print!("  ▸ {name:<10}");
        use std::io::Write as _;
        // Só o progresso na tela: falhar ao esvaziar o buffer não muda o resultado.
        let _ = std::io::stdout().flush();
    }
    let start = Instant::now();
    let program = cmd.get_program().to_string_lossy().into_owned();
    let out = crate::process::output_with_timeout(cmd, STEP_TIMEOUT)
        .with_context(|| format!("não foi possível executar `{program}` (está no PATH?)"))?;
    let seconds = rounded(start);
    let Some(out) = out else {
        let reason = format!("passou de {} min e foi interrompida", STEP_TIMEOUT.as_secs() / 60);
        if progress {
            println!("✗ {reason}");
        }
        report.steps.push(Step { name, status: "failed", seconds, reason: Some(reason.clone()), output: None });
        bail!("{failure}: {reason}");
    };
    if out.status.success() {
        if progress {
            println!("✔ {seconds}s");
        }
        report.steps.push(Step { name, status: "passed", seconds, reason: None, output: None });
        return Ok(());
    }
    let combined = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let output = tail(&combined, 60);
    if progress {
        println!("✗ {seconds}s\n{}\n", tail(&combined, 40));
    }
    report.steps.push(Step { name, status: "failed", seconds, reason: Some(failure.to_owned()), output: Some(output) });
    bail!("{failure}")
}

/// Etapa `budget`: o JavaScript e o CSS de cada página contra `[frontend.budget]` (ADRs 0354
/// e 0355).
/// Sem orçamento, não aparece no relatório.
fn budget_step(root: &Path, report: &mut Report, progress: bool) -> Result<()> {
    let start = Instant::now();
    let outcome = crate::frontend_budget::configured(root).and_then(|configured| match configured {
        None => Ok(None),
        Some((frontend, limits)) => crate::frontend_budget::check(root, &frontend, limits)
            .map(|over| (!over.is_empty()).then(|| crate::frontend_budget::message(&over, limits)))
            .map(Some),
    });
    let failure = match outcome {
        Ok(None) => return Ok(()),
        Ok(Some(None)) => None,
        Ok(Some(Some(message))) | Err(message) => Some(message),
    };
    let seconds = rounded(start);
    if progress {
        print!("  ▸ {:<10}", "budget");
    }
    let Some(message) = failure else {
        if progress {
            println!("✔ {seconds}s");
        }
        report.steps.push(Step { name: "budget", status: "passed", seconds, reason: None, output: None });
        return Ok(());
    };
    if progress {
        println!("✗ {seconds}s\n{message}\n");
    }
    report.steps.push(Step { name: "budget", status: "failed", seconds, reason: Some(message.clone()), output: None });
    bail!("{message}")
}

fn tail(text: &str, lines: usize) -> String {
    let total = text.lines().count();
    text.lines().skip(total.saturating_sub(lines)).collect::<Vec<_>>().join("\n")
}

fn rounded(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 10.0).round() / 10.0
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string().replace('\\', "/")
}

/// Nome, versão e pasta `target` do pacote, pelo `cargo metadata`: respeita `CARGO_TARGET_DIR`,
/// `build.target-dir` e versões herdadas do workspace.
fn package(root: &Path) -> Result<Package> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["metadata", "--format-version", "1", "--no-deps"]);
    let out = crate::process::output_with_timeout(cmd, Duration::from_secs(120))
        .context("não foi possível executar `cargo metadata` (o cargo está no PATH?)")?
        .context("`cargo metadata` passou de 2 min")?;
    if !out.status.success() {
        bail!("`cargo metadata` falhou:\n{}", tail(&String::from_utf8_lossy(&out.stderr), 20));
    }
    parse_metadata(root, &out.stdout)
}

fn parse_metadata(root: &Path, json: &[u8]) -> Result<Package> {
    let meta: serde_json::Value = serde_json::from_slice(json).context("saída do `cargo metadata` não é JSON")?;
    let target_dir =
        meta.get("target_directory").and_then(|v| v.as_str()).context("`cargo metadata` sem target_directory")?;
    let manifest = fs::canonicalize(root.join("Cargo.toml")).context("lendo Cargo.toml")?;
    let packages = meta.get("packages").and_then(|v| v.as_array()).context("`cargo metadata` sem packages")?;
    let pkg = packages
        .iter()
        .find(|p| {
            p.get("manifest_path")
                .and_then(|m| m.as_str())
                .and_then(|m| fs::canonicalize(m).ok())
                .is_some_and(|m| m == manifest)
        })
        .context("o Cargo.toml da raiz não tem [package]")?;
    let field = |name: &str| pkg.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    let name = field("name").context("pacote sem nome")?;
    crate::deploy::validate_package_name(&name)?;
    Ok(Package { name, version: field("version").unwrap_or_else(|| "0.0.0".into()), target_dir: target_dir.into() })
}

/// Variável com o commit do build, lida pelo `rors-web` na compilação (`option_env!`) e
/// publicada no `rors_build_info` do `/metrics` (ADR 0247).
const COMMIT_ENV: &str = "RORS_BUILD_COMMIT";

/// Variável que marca um build com mudanças não commitadas (`1`), publicada como `dirty` no
/// `rors_build_info` (ADR 0299).
const DIRTY_ENV: &str = "RORS_BUILD_DIRTY";

/// O `cargo build --release` do pacote, com o commit em [`COMMIT_ENV`] e, com mudanças não
/// commitadas, a marca em [`DIRTY_ENV`]. Fora de um repositório git, as duas são removidas: um
/// valor herdado do shell não vira o commit do binário nem a marca.
fn cargo_build(root: &Path, bin: &str, target: Option<&str>, commit: Option<&str>, dirty: bool) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["build", "--release", "--bin", bin]);
    if let Some(target) = target {
        cmd.args(["--target", target]);
    }
    if root.join("Cargo.lock").is_file() {
        cmd.arg("--locked");
    }
    match commit {
        Some(commit) => cmd.env(COMMIT_ENV, commit),
        None => cmd.env_remove(COMMIT_ENV),
    };
    if commit.is_some() && dirty {
        cmd.env(DIRTY_ENV, "1");
    } else {
        cmd.env_remove(DIRTY_ENV);
    }
    cmd
}

/// Prefixo das anotações de imagem da OCI (`org.opencontainers.image.*`).
const OCI_LABEL: &str = "org.opencontainers.image";

/// O `docker build` da imagem, com o commit no `--build-arg` [`COMMIT_ENV`] que o `Dockerfile`
/// gerado declara como `ARG` do estágio de build (ADR 0248). Fora de um repositório git, o
/// argumento não é passado e o binário da imagem sai sem o rótulo `commit`.
///
/// Com mudanças não commitadas, passa também `--build-arg` [`DIRTY_ENV`]`=1` (ADR 0308): o
/// contexto do `docker build` é a árvore como está, e a imagem não veio exatamente do commit.
///
/// A imagem recebe os rótulos OCI `title`, `version` e, num repositório git, `revision`
/// (ADR 0249), postos pelo próprio `docker build`: valem também para um `Dockerfile` antigo.
fn docker_build(root: &Path, image: &str, meta: &BundleMeta<'_>) -> Command {
    let mut cmd = Command::new("docker");
    cmd.current_dir(root).args(["build", "-t", image]);
    cmd.arg("--label").arg(format!("{OCI_LABEL}.title={}", meta.app));
    cmd.arg("--label").arg(format!("{OCI_LABEL}.version={}", meta.version));
    if let Some(commit) = &meta.commit {
        cmd.arg("--label").arg(format!("{OCI_LABEL}.revision={commit}"));
        cmd.arg("--build-arg").arg(format!("{COMMIT_ENV}={commit}"));
        if meta.dirty {
            cmd.arg("--build-arg").arg(format!("{DIRTY_ENV}=1"));
        }
    }
    cmd.arg(".");
    cmd
}

/// Commit atual e se há mudanças não commitadas; `(None, false)` fora de um repositório git.
pub(crate) fn git_state(root: &Path) -> (Option<String>, bool) {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").current_dir(root).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    match git(&["rev-parse", "HEAD"]) {
        Some(commit) if !commit.is_empty() => {
            let dirty = git(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty());
            (Some(commit), dirty)
        }
        _ => (None, false),
    }
}

/// Metadados do pacote que não vêm dos arquivos.
#[derive(Debug, Clone)]
pub struct BundleMeta<'a> {
    pub app: &'a str,
    pub version: &'a str,
    pub commit: Option<String>,
    pub dirty: bool,
    pub built_at: String,
    /// O SBOM e o CBOM CycloneDX, gravados como `sbom.cdx.json` e `cbom.cdx.json` e listados no
    /// manifest (ADRs 0234 e 0235).
    pub sbom: Option<crate::sbom::Boms>,
    /// A plataforma do `--target`, gravada no manifest.
    pub target: Option<String>,
}

/// Monta o pacote em `dest`: o binário, `rors.toml`, os `config/*.toml`, `public/build` e o
/// SBOM, mais o `build-manifest.json`. Monta numa pasta temporária ao lado e troca no fim: um build que
/// falha no meio não deixa um pacote pela metade.
pub fn bundle(root: &Path, binary: &Path, dest: &Path, meta: &BundleMeta<'_>) -> Result<Manifest> {
    if !binary.is_file() {
        bail!("binário não encontrado em {}", binary.display());
    }
    let parent = dest.parent().context("pasta de destino sem pai")?;
    fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
    let name = dest.file_name().context("pasta de destino sem nome")?.to_string_lossy().into_owned();
    let staging = parent.join(format!(".{name}.tmp"));
    remove_dir(&staging)?;
    fs::create_dir_all(&staging).with_context(|| format!("criando {}", staging.display()))?;

    let mut files = Vec::new();
    let bin_name = binary.file_name().context("binário sem nome")?.to_string_lossy().into_owned();
    copy_file(binary, &staging, &bin_name, &mut files)?;
    copy_file(&root.join("rors.toml"), &staging, "rors.toml", &mut files)?;
    // Só os `config/*.toml`, que o boot lê: chaves e outros arquivos de config/ ficam de fora.
    if let Ok(entries) = fs::read_dir(root.join("config")) {
        let mut tomls: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".toml") && n != "deploy.toml")
            .collect();
        tomls.sort();
        for n in tomls {
            copy_file(&root.join("config").join(&n), &staging, &format!("config/{n}"), &mut files)?;
        }
    }
    let assets = root.join("public/build");
    if fs::symlink_metadata(&assets).is_ok_and(|m| m.is_dir()) {
        copy_tree(&assets, &staging, "public/build", &mut files)?;
    }
    if let Some(boms) = &meta.sbom {
        for (name, text) in [(crate::sbom::FILE, &boms.sbom), (crate::sbom::CBOM_FILE, &boms.cbom)] {
            let to = staging.join(name);
            fs::write(&to, text).with_context(|| format!("gravando {name}"))?;
            let bytes = fs::metadata(&to).with_context(|| format!("lendo {name}"))?.len();
            files.push(FileEntry { path: name.to_owned(), bytes, sha256: sha256_file(&to)? });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let manifest = Manifest {
        app: meta.app.to_owned(),
        version: meta.version.to_owned(),
        rors: env!("CARGO_PKG_VERSION").to_owned(),
        commit: meta.commit.clone(),
        dirty: meta.dirty,
        built_at: meta.built_at.clone(),
        target: meta.target.clone(),
        files,
    };
    let json = serde_json::to_string_pretty(&manifest)? + "\n";
    fs::write(staging.join(MANIFEST), json).context("gravando build-manifest.json")?;

    remove_dir(dest)?;
    fs::rename(&staging, dest).with_context(|| format!("movendo o pacote para {}", dest.display()))?;
    Ok(manifest)
}

/// Apaga uma pasta do próprio build; recusa link simbólico (que levaria para fora de `target`).
fn remove_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(_) => Ok(()),
        Ok(m) if m.file_type().is_symlink() => {
            bail!("{} é um link simbólico; apague-o à mão antes do build", path.display())
        }
        Ok(m) if m.is_dir() => fs::remove_dir_all(path).with_context(|| format!("apagando {}", path.display())),
        Ok(_) => fs::remove_file(path).with_context(|| format!("apagando {}", path.display())),
    }
}

fn copy_file(src: &Path, staging: &Path, rel: &str, files: &mut Vec<FileEntry>) -> Result<()> {
    let meta = fs::symlink_metadata(src).with_context(|| format!("lendo {}", src.display()))?;
    if !meta.is_file() {
        bail!("{} não é um arquivo comum (links simbólicos não entram no pacote)", src.display());
    }
    let to = staging.join(rel);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
    }
    let bytes = fs::copy(src, &to).with_context(|| format!("copiando {}", src.display()))?;
    files.push(FileEntry { path: rel.to_owned(), bytes, sha256: sha256_file(&to)? });
    Ok(())
}

/// Copia uma árvore sem seguir links simbólicos (eles ficam de fora).
fn copy_tree(dir: &Path, staging: &Path, rel: &str, files: &mut Vec<FileEntry>) -> Result<()> {
    let mut entries: Vec<_> =
        fs::read_dir(dir).with_context(|| format!("lendo {}", dir.display()))?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{rel}/{name}");
        if kind.is_dir() {
            copy_tree(&entry.path(), staging, &child, files)?;
        } else if kind.is_file() {
            copy_file(&entry.path(), staging, &child, files)?;
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("lendo {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(buf.get(..n).unwrap_or_default());
    }
    let mut hex = String::with_capacity(64);
    for byte in hasher.finalize() {
        // Escrever numa String não falha.
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_release_build_carries_the_commit_or_drops_an_inherited_one() {
        let dir = tempfile::tempdir().unwrap();
        let var = |cmd: &std::process::Command, name: &str| {
            cmd.get_envs()
                .find(|(k, _)| *k == std::ffi::OsStr::new(name))
                .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };
        let env = |cmd: &std::process::Command| var(cmd, super::COMMIT_ENV);
        let dirty = |cmd: &std::process::Command| var(cmd, super::DIRTY_ENV);
        let with = super::cargo_build(dir.path(), "loja", None, Some("0123abcd"), false);
        assert_eq!(env(&with), Some(Some("0123abcd".to_owned())));
        assert_eq!(dirty(&with), Some(None), "sem mudanças, a marca herdada é removida");
        let args: Vec<_> = with.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["build", "--release", "--bin", "loja"]);
        let without = super::cargo_build(dir.path(), "loja", Some("aarch64-unknown-linux-gnu"), None, true);
        assert_eq!(env(&without), Some(None), "fora do git, a variável herdada é removida");
        assert_eq!(dirty(&without), Some(None), "fora do git, sem marca");
        assert!(without.get_args().any(|a| a == "aarch64-unknown-linux-gnu"));
        // Com mudanças não commitadas (ADR 0299).
        let changed = super::cargo_build(dir.path(), "loja", None, Some("0123abcd"), true);
        assert_eq!(dirty(&changed), Some(Some("1".to_owned())));
    }

    #[test]
    fn the_docker_build_passes_the_commit_as_a_build_arg_only_inside_git() {
        let dir = tempfile::tempdir().unwrap();
        let args = |cmd: &std::process::Command| -> Vec<String> {
            cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let meta = |commit: Option<&str>| super::BundleMeta {
            app: "loja",
            version: "0.1.0",
            commit: commit.map(str::to_owned),
            dirty: commit == Some("feedc0de"),
            built_at: String::new(),
            sbom: None,
            target: None,
        };
        let with = super::docker_build(dir.path(), "loja:0.1.0", &meta(Some("0123abcd")));
        assert_eq!(
            args(&with),
            [
                "build",
                "-t",
                "loja:0.1.0",
                "--label",
                "org.opencontainers.image.title=loja",
                "--label",
                "org.opencontainers.image.version=0.1.0",
                "--label",
                "org.opencontainers.image.revision=0123abcd",
                "--build-arg",
                "RORS_BUILD_COMMIT=0123abcd",
                "."
            ]
        );
        let without = super::docker_build(dir.path(), "loja:0.1.0", &meta(None));
        assert_eq!(
            args(&without),
            [
                "build",
                "-t",
                "loja:0.1.0",
                "--label",
                "org.opencontainers.image.title=loja",
                "--label",
                "org.opencontainers.image.version=0.1.0",
                "."
            ],
            "fora do git, sem revision nem build-arg"
        );
        // Com mudanças não commitadas (ADR 0308), a marca vai junto do commit.
        let dirty = args(&super::docker_build(dir.path(), "loja:0.1.0", &meta(Some("feedc0de"))));
        let tail = &dirty[dirty.len() - 5..];
        assert_eq!(tail, ["--build-arg", "RORS_BUILD_COMMIT=feedc0de", "--build-arg", "RORS_BUILD_DIRTY=1", "."]);
        let mut orphan = meta(None);
        orphan.dirty = true;
        let orphan = args(&super::docker_build(dir.path(), "loja:0.1.0", &orphan));
        assert!(!orphan.iter().any(|a| a.contains("RORS_BUILD")), "sem commit, sem marca: {orphan:?}");
    }

    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("rors.toml"), "[app]\nname = \"loja\"\n").unwrap();
        fs::create_dir_all(root.join("config/credentials")).unwrap();
        fs::create_dir_all(root.join("config/locales/en")).unwrap();
        fs::write(root.join("config/production.toml"), "[log]\nformat = \"json\"\n").unwrap();
        fs::write(root.join("config/default.toml"), "").unwrap();
        fs::write(root.join("config/credentials/production.key"), "segredo-ficticio").unwrap();
        fs::write(root.join("config/locales/en/app.ftl"), "home = Home\n").unwrap();
        fs::write(root.join("config/notas.txt"), "x").unwrap();
        fs::write(root.join("config/deploy.toml"), "[onprem]\nhosts = [\"deploy@exemplo.invalid\"]\n").unwrap();
        fs::create_dir_all(root.join("public/build/assets")).unwrap();
        fs::create_dir_all(root.join("public/build/.vite")).unwrap();
        fs::write(root.join("public/build/assets/main.js"), "console.log(1)").unwrap();
        fs::write(root.join("public/build/.vite/manifest.json"), "{}").unwrap();
        fs::create_dir_all(root.join("target/release")).unwrap();
        fs::write(root.join("target/release/loja"), b"\x7fELF binario").unwrap();
        dir
    }

    fn meta() -> BundleMeta<'static> {
        BundleMeta {
            app: "loja",
            version: "0.1.0",
            commit: Some("abc123".into()),
            dirty: false,
            built_at: "2026-12-07T00:00:00Z".into(),
            sbom: None,
            target: None,
        }
    }

    #[test]
    fn bundle_has_the_binary_config_assets_and_a_manifest_with_hashes() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        let manifest = bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "config/default.toml",
                "config/production.toml",
                "loja",
                "public/build/.vite/manifest.json",
                "public/build/assets/main.js",
                "rors.toml"
            ]
        );
        let bin = manifest.files.iter().find(|f| f.path == "loja").unwrap();
        assert_eq!(bin.bytes, 12);
        assert_eq!(bin.sha256.len(), 64);
        assert_eq!(bin.sha256, sha256_file(&root.join("target/release/loja")).unwrap());
        assert!(dest.join("public/build/assets/main.js").is_file());
        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dest.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(written["app"], "loja");
        assert_eq!(written["commit"], "abc123");
        assert_eq!(written["rors"], env!("CARGO_PKG_VERSION"));
        assert_eq!(written["files"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn the_sbom_goes_into_the_bundle_and_the_manifest() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        let sbom = "{\"bomFormat\": \"CycloneDX\"}\n".to_owned();
        let cbom = "{\"components\": []}\n".to_owned();
        let boms = crate::sbom::Boms { sbom: sbom.clone(), cbom: cbom.clone() };
        let with_sbom = BundleMeta { sbom: Some(boms), ..meta() };
        let manifest = bundle(root, &root.join("target/release/loja"), &dest, &with_sbom).unwrap();
        for (file, text) in [("sbom.cdx.json", &sbom), ("cbom.cdx.json", &cbom)] {
            assert_eq!(&fs::read_to_string(dest.join(file)).unwrap(), text);
            let entry = manifest.files.iter().find(|f| f.path == file).expect("o documento está no manifest");
            assert_eq!(entry.bytes, text.len() as u64);
            assert_eq!(entry.sha256, sha256_file(&dest.join(file)).unwrap());
        }
        let without = bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        assert!(without.files.iter().all(|f| !f.path.ends_with(".cdx.json")));
        assert!(!dest.join("sbom.cdx.json").exists() && !dest.join("cbom.cdx.json").exists());
    }

    #[test]
    fn the_target_is_validated_and_moves_the_binary_path() {
        for good in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-gnu", "thumbv7em-none-eabihf", "wasm32-wasip1"]
        {
            assert!(validate_target(good).is_ok(), "{good}");
        }
        for bad in
            ["", "musl", "X86_64-unknown-linux-gnu", "../x-y", ".x-y", "-x-y", "x86_64 linux", "a-b;rm", "x-y/../z"]
        {
            let err = validate_target(bad).unwrap_err().to_string();
            assert!(err.contains("--target"), "{bad}: {err}");
        }
        let pkg = Package { name: "loja".into(), version: "0.1.0".into(), target_dir: PathBuf::from("/t") };
        assert_eq!(
            release_binary(&pkg, Some("x86_64-unknown-linux-musl")),
            PathBuf::from("/t/x86_64-unknown-linux-musl/release/loja")
        );
        assert_eq!(
            release_binary(&pkg, Some("x86_64-pc-windows-gnu")),
            PathBuf::from("/t/x86_64-pc-windows-gnu/release/loja.exe")
        );
        assert_eq!(
            release_binary(&pkg, None),
            PathBuf::from(format!("/t/release/loja{}", std::env::consts::EXE_SUFFIX))
        );
    }

    #[test]
    fn the_budget_step_fails_the_build_only_when_a_page_passes_the_limit() {
        let report = || Report {
            tool: "build",
            status: "failed",
            steps: Vec::new(),
            verify: None,
            bundle: None,
            bundle_dir: None,
            manifest: None,
            image: None,
            insecure: Vec::new(),
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("public/build/.vite")).unwrap();
        fs::create_dir_all(root.join("public/build/assets")).unwrap();
        fs::write(
            root.join("public/build/.vite/manifest.json"),
            r#"{ "src/main.tsx": { "file": "assets/main.js", "isEntry": true } }"#,
        )
        .unwrap();
        fs::write(root.join("public/build/assets/main.js"), "x".repeat(2_000)).unwrap();
        let toml = |budget: &str| {
            fs::write(root.join("rors.toml"), format!("[frontend]\nkind = \"react\"\n{budget}")).unwrap();
        };

        toml("");
        let mut off = report();
        budget_step(root, &mut off, false).unwrap();
        assert!(off.steps.is_empty(), "sem orçamento, a etapa não aparece");

        toml("[frontend.budget]\npage_js = \"2KB\"\n");
        let mut fits = report();
        budget_step(root, &mut fits, false).unwrap();
        assert_eq!(fits.steps.iter().map(|s| (s.name, s.status)).collect::<Vec<_>>(), [("budget", "passed")]);

        toml("[frontend.budget]\npage_js = \"1999\"\n");
        let mut over = report();
        let err = budget_step(root, &mut over, false).unwrap_err().to_string();
        assert!(err.starts_with("[RORS-VIEW-006]") && err.contains("src/main.tsx: 2.0 KB"), "{err}");
        assert_eq!(over.steps.iter().map(|s| (s.name, s.status)).collect::<Vec<_>>(), [("budget", "failed")]);

        toml("[frontend.budget]\npage_js = \"muito\"\n");
        let err = budget_step(root, &mut report(), false).unwrap_err().to_string();
        assert!(err.contains("frontend.budget.page_js"), "um orçamento ilegível falha, não desliga: {err}");
    }

    #[test]
    fn a_bad_target_or_target_with_docker_stops_before_any_step() {
        let dir = project();
        let mut report = Report {
            tool: "build",
            status: "failed",
            steps: Vec::new(),
            verify: None,
            bundle: None,
            bundle_dir: None,
            manifest: None,
            image: None,
            insecure: Vec::new(),
        };
        let opts = |target: &str, docker: bool| BuildOpts {
            skip_verify: false,
            docker,
            json: true,
            sbom: true,
            target: Some(target.to_owned()),
        };
        let err = pipeline(dir.path(), &opts("musl;id", false), &mut report).unwrap_err().to_string();
        assert!(err.contains("--target"), "{err}");
        let err = pipeline(dir.path(), &opts("x86_64-unknown-linux-musl", true), &mut report).unwrap_err().to_string();
        assert!(err.contains("--target e --docker juntos"), "{err}");
        assert!(report.steps.is_empty() && report.verify.is_none(), "nenhuma etapa rodou");
    }

    #[test]
    fn the_manifest_records_the_target_only_when_there_is_one() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        let plain = bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        assert!(!serde_json::to_string(&plain).unwrap().contains("\"target\""));
        let musl = BundleMeta { target: Some("x86_64-unknown-linux-musl".into()), ..meta() };
        bundle(root, &root.join("target/release/loja"), &dest, &musl).unwrap();
        let written: Manifest = serde_json::from_str(&fs::read_to_string(dest.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(written.target.as_deref(), Some("x86_64-unknown-linux-musl"));
        let old: Manifest = serde_json::from_str(
            r#"{"app":"loja","version":"0.1.0","rors":"0.4.0","commit":null,"dirty":false,"built_at":"","files":[]}"#,
        )
        .unwrap();
        assert_eq!(old.target, None, "manifests antigos continuam válidos");
    }

    #[test]
    fn bundle_leaves_out_keys_locales_and_other_config_files() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        assert!(!dest.join("config/credentials").exists());
        assert!(!dest.join("config/locales").exists(), "locales vão embutidos no binário");
        assert!(!dest.join("config/notas.txt").exists());
        assert!(!dest.join("config/deploy.toml").exists(), "deploy.toml é da máquina de deploy, não do servidor");
    }

    #[test]
    fn rebuilding_replaces_the_previous_bundle_without_leftovers() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        fs::write(dest.join("sobra.txt"), "x").unwrap();
        fs::remove_dir_all(root.join("public")).unwrap();
        let manifest = bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        assert!(!dest.join("sobra.txt").exists());
        assert!(!dest.join("public").exists());
        assert!(manifest.files.iter().all(|f| !f.path.starts_with("public/")));
        assert!(!root.join("target/rors/.loja.tmp").exists());
    }

    #[test]
    fn build_lists_security_protections_turned_off_outside_dev_and_test() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(insecure_exemptions(root).is_empty());
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("rors.toml"), "[app]\nname = \"x\"\n").unwrap();
        fs::write(root.join("config/development.toml"), "[security.allow_insecure]\ncsrf = \"dev\"\n").unwrap();
        fs::write(
            root.join("config/production.toml"),
            "[security.allow_insecure]\ncsp = \"widget legado fictício\"\nrate_limit = \"atrás do proxy\"\n",
        )
        .unwrap();
        let found = insecure_exemptions(root);
        assert_eq!(
            found,
            [
                "config/production.toml: `csp` desligada (motivo: widget legado fictício)",
                "config/production.toml: `rate_limit` desligada (motivo: atrás do proxy)",
            ],
            "development.toml fica de fora"
        );
    }

    #[test]
    fn a_missing_binary_is_an_error_and_keeps_the_old_bundle() {
        let dir = project();
        let root = dir.path();
        let dest = root.join("target/rors/loja");
        bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        let err = bundle(root, &root.join("target/release/outro"), &dest, &meta()).unwrap_err().to_string();
        assert!(err.contains("binário não encontrado"), "{err}");
        assert!(dest.join("loja").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_in_the_assets_are_not_followed() {
        let dir = project();
        let root = dir.path();
        std::os::unix::fs::symlink(root.join("config/credentials/production.key"), root.join("public/build/assets/k"))
            .unwrap();
        let dest = root.join("target/rors/loja");
        let manifest = bundle(root, &root.join("target/release/loja"), &dest, &meta()).unwrap();
        assert!(!dest.join("public/build/assets/k").exists());
        assert!(manifest.files.iter().all(|f| !f.path.ends_with("/k")));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_bundle_destination_is_refused() {
        let dir = project();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.join("target/rors")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root.join("target/rors/loja")).unwrap();
        let err = bundle(root, &root.join("target/release/loja"), &root.join("target/rors/loja"), &meta())
            .unwrap_err()
            .to_string();
        assert!(err.contains("link simbólico"), "{err}");
        assert!(elsewhere.path().exists());
    }

    #[test]
    fn metadata_picks_the_root_package_and_its_target_dir() {
        let dir = project();
        let root = dir.path();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\n").unwrap();
        let manifest = fs::canonicalize(root.join("Cargo.toml")).unwrap();
        let json = serde_json::json!({
            "target_directory": "/tmp/alvo",
            "packages": [
                { "name": "interna", "version": "1.0.0", "manifest_path": "/outro/Cargo.toml" },
                { "name": "loja", "version": "0.2.0", "manifest_path": manifest }
            ]
        });
        let pkg = parse_metadata(root, json.to_string().as_bytes()).unwrap();
        assert_eq!((pkg.name.as_str(), pkg.version.as_str()), ("loja", "0.2.0"));
        assert_eq!(pkg.target_dir, PathBuf::from("/tmp/alvo"));
    }
}
