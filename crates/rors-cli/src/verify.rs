//! `rors verify`: a definição de pronto usada por humanos, agentes e CI.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(crate) struct Step {
    pub(crate) name: &'static str,
    pub(crate) status: &'static str,
    pub(crate) seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    tool: &'static str,
    status: &'static str,
    steps: Vec<Step>,
    /// Avisos da configuração do próprio verify (`[verify] skip`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// Etapas que `[verify] skip` pode desligar. A `protected` fica de fora: é ela que exige a
/// aprovação humana, e pulá-la tiraria a garantia das zonas protegidas.
const SKIPPABLE: [&str; 17] = [
    "fmt",
    "clippy",
    "test",
    "config",
    "authz",
    "tenant",
    "security",
    "crypto",
    "boundaries",
    "migrations",
    "i18n",
    "contracts",
    "web",
    "quality",
    "context",
    "budgets",
    "memory",
];

/// `[verify] skip` do `rors.toml` (só dele, versionado e revisado no PR; docs/17 §17.6). Nome
/// desconhecido ou `protected` viram aviso `RORS-CFG-002` e não desligam nada.
pub(crate) fn skipped_steps(root: &Path, warnings: &mut Vec<String>) -> Vec<&'static str> {
    // `rors.toml` inválido ou ausente: nada é pulado (a etapa `config` aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    let Some(value) = table.as_ref().and_then(|t| t.get("verify")).and_then(|v| v.get("skip")) else {
        return Vec::new();
    };
    let Some(list) = value.as_array() else {
        warnings
            .push("[RORS-CFG-002] `verify.skip` inválido; use uma lista de nomes de etapa. Nada foi pulado".to_owned());
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in list {
        match item.as_str() {
            Some("protected") => warnings.push(
                "[RORS-CFG-002] a etapa `protected` não pode ser pulada por `verify.skip`: ela exige a aprovação \
                 humana das zonas protegidas"
                    .to_owned(),
            ),
            Some(name) => match SKIPPABLE.iter().find(|s| **s == name) {
                Some(step) if !out.contains(step) => out.push(*step),
                Some(_) => {}
                None => warnings.push(format!(
                    "[RORS-CFG-002] etapa desconhecida `{name}` em `verify.skip`; use {}",
                    SKIPPABLE.join(", ")
                )),
            },
            None => warnings.push(format!("[RORS-CFG-002] `{item}` em `verify.skip` não é um nome de etapa")),
        }
    }
    out
}

/// A etapa pulada por `[verify] skip`, visível no relatório.
fn skipped_by_config(name: &'static str) -> Step {
    Step {
        name,
        status: "skipped",
        seconds: 0.0,
        reason: Some("desligada em `[verify] skip` no rors.toml".to_owned()),
        output: None,
    }
}

impl Report {
    /// Alguma etapa falhou.
    pub(crate) fn failed(&self) -> bool {
        self.status == "failed"
    }
}

/// Prazo de cada etapa: um teste travado não pode prender o `verify` (nem o `rors mcp`).
const STEP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

struct Spec {
    name: &'static str,
    args: &'static [&'static str],
    /// Comando que indica se a ferramenta está instalada (etapa pulada se falhar).
    probe: Option<&'static [&'static str]>,
}

const STEPS: &[Spec] = &[
    Spec { name: "fmt", args: &["fmt", "--", "--check"], probe: Some(&["fmt", "--version"]) },
    Spec {
        name: "clippy",
        args: &["clippy", "--all-targets", "--quiet", "--", "-D", "warnings"],
        probe: Some(&["clippy", "--version"]),
    },
    Spec { name: "test", args: &["test", "--quiet"], probe: None },
    Spec { name: "config", args: &["run", "--quiet", "--", "config", "check"], probe: None },
];

pub(crate) fn tail(text: &str, lines: usize) -> String {
    let total = text.lines().count();
    text.lines().skip(total.saturating_sub(lines)).collect::<Vec<_>>().join("\n")
}

pub fn run(root: &Path, json: bool, impact: Option<&str>) -> Result<ExitCode> {
    let report = collect(root, !json, impact)?;
    let failed = report.status == "failed";
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if failed {
        println!("\n  ✗ verify falhou");
    } else {
        println!("\n  ✔ verify passou");
    }
    Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// Executa as etapas e devolve o relatório; com `progress`, mostra cada etapa no terminal.
/// Com `impact`, a etapa `test` roda só os testes afetados desde essa referência Git
/// (ADR 0110), pelas regras do `rors test --impact`.
pub(crate) fn collect(root: &Path, progress: bool, impact: Option<&str>) -> Result<Report> {
    let json = !progress;
    let mut steps = Vec::new();
    let mut failed = false;
    let mut warnings = Vec::new();
    let skip = skipped_steps(root, &mut warnings);
    if !json {
        for w in &warnings {
            println!("  ⚠ {w}");
        }
    }
    // A etapa sai `skipped` com o motivo, ou roda.
    let gate =
        |name: &'static str, run: &dyn Fn() -> Step| if skip.contains(&name) { skipped_by_config(name) } else { run() };

    for spec in STEPS {
        if skip.contains(&spec.name) {
            let step = skipped_by_config(spec.name);
            if !json {
                print_step(&step);
            }
            steps.push(step);
            continue;
        }
        if spec.name == "test"
            && let Some(reference) = impact
        {
            let step = impact_test_step(root, reference);
            failed |= step.status == "failed";
            if !json {
                print_step(&step);
            }
            steps.push(step);
            continue;
        }
        if !json {
            print!("  ▸ {:<10}", spec.name);
            use std::io::Write as _;
            let _ = std::io::stdout().flush();
        }
        if let Some(probe) = spec.probe {
            let installed = Command::new("cargo").args(probe).output().is_ok_and(|o| o.status.success());
            if !installed {
                if !json {
                    println!("⚠ pulado (componente não instalado: rustup component add {})", spec.name);
                }
                steps.push(Step {
                    name: spec.name,
                    status: "skipped",
                    seconds: 0.0,
                    reason: Some(format!("instale com `rustup component add {}`", spec.name)),
                    output: None,
                });
                continue;
            }
        }
        let start = Instant::now();
        let mut cmd = Command::new("cargo");
        cmd.current_dir(root).args(spec.args);
        let Some(out) = crate::process::output_with_timeout(cmd, STEP_TIMEOUT)? else {
            failed = true;
            let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
            let reason = format!("passou de {} min e foi interrompida", STEP_TIMEOUT.as_secs() / 60);
            if !json {
                println!("✗ {reason}");
            }
            steps.push(Step { name: spec.name, status: "failed", seconds, reason: Some(reason), output: None });
            continue;
        };
        let seconds = (start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let ok = out.status.success();
        failed |= !ok;
        let combined = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let reason = if spec.name == "test" {
            crate::testcmd::database_url_warning(std::env::var_os("RORS__DATABASE__URL").as_deref())
        } else {
            None
        };
        if !json {
            match (ok, reason) {
                (true, None) => println!("✔ {seconds}s"),
                (true, Some(r)) => println!("⚠ {seconds}s: {r}"),
                (false, _) => println!("✗ {seconds}s\n{}\n", tail(&combined, 40)),
            }
            if let (false, Some(r)) = (ok, reason) {
                println!("  ⚠ {r}\n");
            }
        }
        steps.push(Step {
            name: spec.name,
            status: match (ok, reason) {
                (false, _) => "failed",
                (true, Some(_)) => "warning",
                (true, None) => "passed",
            },
            seconds,
            reason: reason.map(str::to_owned),
            output: (!ok).then(|| tail(&combined, 60)),
        });
    }

    // Autorização (ADR 0025): actions de comando sem `authorize!(..)?;` nem `skip_authz` são
    // aviso aqui e falha no CI (`CI` definida), como o `typecheck`.
    let authz = gate("authz", &|| authz_step(root));
    failed |= authz.status == "failed";
    if !json {
        print_step(&authz);
    }
    steps.push(authz);

    // Tenant (ADR 0402): Records com tenant sem `.tenant::<T>()` são sempre aviso, também no CI,
    // porque abrir o escopo à mão com `with_tenant` é legítimo (ADR 0391).
    let tenant = gate("tenant", &|| tenant_step(root));
    failed |= tenant.status == "failed";
    if !json {
        print_step(&tenant);
    }
    steps.push(tenant);

    // Segurança (ADR 0192): o `rors check security` sem compilar. Regra que o boot recusaria
    // num ambiente estrito, ou `[[security.csrf.skip]]` sem motivo, é falha, também localmente.
    let security = gate("security", &|| security_step(root));
    failed |= security.status == "failed";
    if !json {
        print_step(&security);
    }
    steps.push(security);

    // Criptografia (ADR 0222): o `rors check crypto` sem compilar. Algoritmo depreciado, chave
    // RSA/ECDSA nova ou chave privada no código (`src/`, `build.rs`, testes, ADR 0243) sem `// rors:allow-crypto: <motivo>` é falha.
    let crypto = gate("crypto", &|| crypto_step(root));
    failed |= crypto.status == "failed";
    if !json {
        print_step(&crypto);
    }
    steps.push(crypto);

    // Fronteiras entre fatias (ADR 0055): aviso aqui e falha no CI, como a autorização.
    if root.join("src/features").is_dir() {
        let step = gate("boundaries", &|| boundaries_step(root, in_ci(), &crate::boundaries::architecture(root)));
        failed |= step.status == "failed";
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // Migrations (ADR 0043): risco que falha no deploy é falha; os outros, aviso.
    if root.join("db/migrations").is_dir() {
        let step = gate("migrations", &|| migrations_step(root));
        failed |= step.status == "failed";
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // Traduções (docs/14): chave faltando num idioma ou `.ftl` inválido é aviso aqui e falha
    // no CI, como a autorização; chave sem uso é sempre aviso.
    if root.join("config/locales").is_dir() {
        let step = gate("i18n", &|| i18n_step(root, in_ci()));
        failed |= step.status == "failed";
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // Frontend do preset fullstack (ADR 0017): tipos gerados em dia e TypeScript compilando.
    if root.join("web/package.json").is_file() {
        for step in [gate("contracts", &|| contracts_step(root)), gate("web", &|| web_step(root))] {
            failed |= step.status == "failed";
            if !json {
                print_step(&step);
            }
            steps.push(step);
        }
    }

    // Zonas protegidas (ADR 0129): alteração sem `Approved-By:` falha, também localmente.
    let mut protected_warnings = Vec::new();
    if let Some(config) = crate::protected::config(root, &mut protected_warnings) {
        let base = impact.map(str::to_owned).or_else(|| std::env::var("RORS_VERIFY_BASE").ok());
        let step = protected_step(root, &config, base.as_deref().unwrap_or("HEAD"), protected_warnings);
        failed |= step.status == "failed";
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // Testes junto das mudanças em comandos, policies e domínio (ADR 0135): só aviso.
    if root.join("src/features").is_dir() {
        let base = impact.map(str::to_owned).or_else(|| std::env::var("RORS_VERIFY_BASE").ok());
        let step = gate("quality", &|| quality_step(root, base.as_deref().unwrap_or("HEAD")));
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // `AGENTS.md` das fatias em dia com o `slice.toml` (ADR 0126): deriva é aviso.
    if root.join("src/features").is_dir() {
        let step = gate("context", &|| context_step(root));
        if !json {
            print_step(&step);
        }
        steps.push(step);
    }

    // Orçamento de tamanho de arquivo (ADR 0124): só aviso, como na docs/14 §14.7.
    let step = gate("budgets", &|| budgets_step(root));
    if !json {
        print_step(&step);
    }
    steps.push(step);

    let step = gate("memory", &|| memory_step(root));
    if !json {
        print_step(&step);
    }
    steps.push(step);

    let status = if failed { "failed" } else { "passed" };
    Ok(Report { tool: "verify", status, steps, warnings })
}

/// Memória do projeto: obsoleta ou inválida é aviso, não bloqueia (docs/14 §14.8). Com
/// `ai.memory.stale_check = false`, só as inválidas contam.
fn memory_step(root: &Path) -> Step {
    let mut warnings = Vec::new();
    let stale_check = crate::memory::stale_check(root, &mut warnings);
    let memory = crate::memory::check(root);
    let stale = if stale_check { memory.memories.iter().filter(|m| m.status != "ok").count() } else { 0 };
    let mut reasons = warnings;
    if stale > 0 || !memory.invalid.is_empty() {
        let invalid = memory.invalid.len();
        reasons.push(if stale_check {
            format!("{stale} memória(s) obsoleta(s) e {invalid} inválida(s); rode `rors ai memory check`")
        } else {
            format!("{invalid} memória(s) inválida(s); rode `rors ai memory check`")
        });
    }
    let warned = !reasons.is_empty();
    Step {
        name: "memory",
        status: if warned { "warning" } else { "passed" },
        seconds: 0.0,
        reason: warned.then(|| reasons.join("; ")),
        output: None,
    }
}

/// A etapa `test` só com os testes afetados desde `reference` (ADR 0110). Sem nenhum afetado,
/// é pulada; o `npm test` fica de fora, como no `verify` sem impacto.
fn impact_test_step(root: &Path, reference: &str) -> Step {
    let start = Instant::now();
    let opts = crate::testcmd::Options {
        impact: Some(reference.to_owned()),
        no_web: true,
        ..crate::testcmd::Options::default()
    };
    let runs = match crate::testcmd::plan(root, &opts) {
        Ok(runs) => runs,
        Err(e) => {
            return Step {
                name: "test",
                status: "failed",
                seconds: rounded(start),
                reason: Some(format!("impacto desde `{reference}` indisponível: {e}")),
                output: None,
            };
        }
    };
    if runs.is_empty() {
        return Step {
            name: "test",
            status: "skipped",
            seconds: rounded(start),
            reason: Some(format!("nenhum teste afetado desde `{reference}` (rors impact)")),
            output: None,
        };
    }
    let mut ok = true;
    let mut output = String::new();
    for run in &runs {
        let command = format!("{} {}", run.program, run.args.join(" "));
        let mut cmd = Command::new(&run.program);
        cmd.current_dir(root.join(&run.dir)).args(&run.args);
        match run_step(cmd) {
            Ran::Done(true, _, _) => {}
            Ran::Done(false, stdout, stderr) => {
                ok = false;
                output.push_str(&format!("$ {command}\n{stdout}{stderr}\n"));
            }
            Ran::TimedOut(reason) | Ran::NotStarted(reason) => {
                ok = false;
                output.push_str(&format!("$ {command}\n{reason}\n"));
            }
        }
    }
    let commands: Vec<String> = runs.iter().map(|r| format!("`{} {}`", r.program, r.args.join(" "))).collect();
    let mut reason = format!("só os afetados desde `{reference}`: {}", commands.join(", "));
    let database = crate::testcmd::database_url_warning(std::env::var_os("RORS__DATABASE__URL").as_deref());
    if let Some(warning) = database {
        reason = format!("{reason}; {warning}");
    }
    Step {
        name: "test",
        status: match (ok, database) {
            (false, _) => "failed",
            (true, Some(_)) => "warning",
            (true, None) => "passed",
        },
        seconds: rounded(start),
        reason: Some(reason),
        output: (!ok).then(|| tail(&output, 60)),
    }
}

pub(crate) fn print_step(step: &Step) {
    let mark = match step.status {
        "passed" => format!("✔ {}s", step.seconds),
        "failed" => format!("✗ {}s", step.seconds),
        _ => "⚠".to_owned(),
    };
    let reason = step.reason.as_deref().map(|r| format!(" {r}")).unwrap_or_default();
    println!("  ▸ {:<9} {mark}{reason}", step.name);
    if let Some(output) = &step.output {
        println!("{}\n", tail(output, 40));
    }
}

pub(crate) fn rounded(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 10.0).round() / 10.0
}

/// Resultado de um comando de etapa.
pub(crate) enum Ran {
    /// Terminou: sucesso, stdout e stderr.
    Done(bool, String, String),
    /// Passou do prazo e foi interrompido.
    TimedOut(String),
    /// Não iniciou (programa ausente).
    NotStarted(String),
}

pub(crate) fn run_step(cmd: Command) -> Ran {
    match crate::process::output_with_timeout(cmd, STEP_TIMEOUT) {
        Ok(Some(out)) => Ran::Done(
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ),
        Ok(None) => Ran::TimedOut(format!("passou de {} min e foi interrompida", STEP_TIMEOUT.as_secs() / 60)),
        Err(e) => Ran::NotStarted(e.to_string()),
    }
}

/// Status, motivo e saída de uma etapa.
pub(crate) type Outcome = (&'static str, Option<String>, Option<String>);

/// `contracts`: confere (`contracts --check --json`, sem gravar nada) se `contracts.ts` e
/// `routes.ts` estão em dia com o binário. Desatualizados são aviso, com a dica de rodar
/// `rors contracts`; o CI deve rodar `rors contracts --check`, que falha.
fn contracts_step(root: &Path) -> Step {
    let start = Instant::now();
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["run", "--quiet", "--", "contracts", "--check", "--json"]);
    let (status, reason, output) = match run_step(cmd) {
        Ran::TimedOut(reason) | Ran::NotStarted(reason) => ("failed", Some(reason), None),
        Ran::Done(ok, stdout, stderr) => classify_contracts(ok, &stdout, &stderr),
    };
    Step { name: "contracts", status, seconds: rounded(start), reason, output }
}

/// `authz`: `check authz --json`. Actions sem autorização são aviso, com a dica de rodar
/// `rors check authz`; no CI (`CI` definida), são falha. Uma falha de compilação ou de boot é
/// falha.
pub(crate) fn authz_step(root: &Path) -> Step {
    let start = Instant::now();
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["run", "--quiet", "--", "check", "authz", "--json"]);
    let (status, reason, output) = match run_step(cmd) {
        Ran::TimedOut(reason) | Ran::NotStarted(reason) => ("failed", Some(reason), None),
        Ran::Done(ok, stdout, stderr) => classify_authz(ok, &stdout, &stderr, in_ci()),
    };
    let (status, reason) = with_pending_policies(status, reason, &pending_policies(root));
    Step { name: "authz", status, seconds: rounded(start), reason, output }
}

/// `tenant`: `check tenant --json` (ADR 0402). Records com tenant sem resolvedor são aviso, com a
/// dica de rodar `rors check tenant`; uma falha de compilação ou de boot é falha.
fn tenant_step(root: &Path) -> Step {
    let start = Instant::now();
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["run", "--quiet", "--", "check", "tenant", "--json"]);
    let (status, reason, output) = match run_step(cmd) {
        Ran::TimedOut(reason) | Ran::NotStarted(reason) => ("failed", Some(reason), None),
        Ran::Done(ok, stdout, stderr) => classify_tenant(ok, &stdout, &stderr),
    };
    Step { name: "tenant", status, seconds: rounded(start), reason, output }
}

/// `security`: o `rors check security` sem compilar (ADR 0192). Os erros (`RORS-SEC-003`,
/// `RORS-SEC-004`, `RORS-SEC-006`) são o que o boot recusaria em produção: falha, também fora do
/// CI. As exceções com motivo passam, contadas no motivo, para revisão no PR.
pub(crate) fn security_step(root: &Path) -> Step {
    let start = Instant::now();
    let report = crate::security_check::check(root);
    let (status, reason) = match report.errors.first() {
        Some(first) => {
            ("failed", Some(format!("{} erro(s) (primeiro: {first}): rode `rors check security`", report.errors.len())))
        }
        None if report.exceptions.is_empty() => ("passed", None),
        None => (
            "passed",
            Some(format!("{} exceção(ões) com motivo: revise com `rors check security`", report.exceptions.len())),
        ),
    };
    Step { name: "security", status, seconds: rounded(start), reason, output: None }
}

/// `crypto`: o `rors check crypto` sem compilar (ADR 0222). Um uso recusado sem motivo é falha,
/// também fora do CI; as exceções com motivo passam, contadas no motivo, para revisão no PR.
pub(crate) fn crypto_step(root: &Path) -> Step {
    let start = Instant::now();
    let report = crate::crypto_check::check(root);
    let refused: Vec<&crate::crypto_check::Finding> = report.findings.iter().filter(|f| f.allowed.is_none()).collect();
    let (status, reason) = match refused.first() {
        Some(first) => (
            "failed",
            Some(format!(
                "{} uso(s) recusado(s) (primeiro: {} em {}:{}): rode `rors check crypto`",
                refused.len(),
                first.code,
                first.file,
                first.line
            )),
        ),
        None if report.findings.is_empty() => ("passed", None),
        None => (
            "passed",
            Some(format!("{} exceção(ões) com motivo: revise com `rors check crypto`", report.findings.len())),
        ),
    };
    Step { name: "crypto", status, seconds: rounded(start), reason, output: None }
}

/// `boundaries`: `rors check boundaries` sem compilar. Violação é aviso, com a dica de rodar o
/// comando; no CI, é falha.
/// Fronteiras entre fatias: com violação, falha conforme `architecture.enforce_boundaries`
/// (ADR 0057). Um `[architecture]` inválido conta como `true` e aparece no motivo.
fn boundaries_step(root: &Path, ci: bool, arch: &(crate::boundaries::Architecture, Vec<String>)) -> Step {
    use crate::boundaries::Enforce;
    let start = Instant::now();
    let (arch, warnings) = arch;
    let fail = match arch.enforce {
        Enforce::Always => true,
        Enforce::InCi => ci,
        Enforce::Never => false,
    };
    let (status, mut reason) = match crate::boundaries::check(root) {
        Ok(report) if report.violations.is_empty() => ("passed", None),
        Ok(report) => {
            let first = report
                .violations
                .first()
                .map(|v| format!(" (primeira: [{}] {}:{})", v.code, v.file, v.line))
                .unwrap_or_default();
            (
                if fail { "failed" } else { "warning" },
                Some(format!(
                    "{} violação(ões) das fronteiras entre fatias{first}: rode `rors check boundaries`",
                    report.violations.len()
                )),
            )
        }
        Err(e) => ("failed", Some(format!("{e:#}"))),
    };
    if !warnings.is_empty() {
        let joined = warnings.join("; ");
        reason = Some(reason.map_or(joined.clone(), |r| format!("{r}; {joined}")));
    }
    let status = if status == "passed" && !warnings.is_empty() { "warning" } else { status };
    Step { name: "boundaries", status, seconds: rounded(start), reason, output: None }
}

/// `i18n`: o `rors check i18n` sem compilar. `.ftl` inválido (`RORS-I18N-002`) e chave
/// ausente em algum idioma (`RORS-I18N-006`) são aviso, com a dica de rodar o comando; no CI,
/// falha. Chave sem uso (`RORS-I18N-007`) é sempre aviso: pode ser montada em tempo de execução.
fn i18n_step(root: &Path, ci: bool) -> Step {
    let start = Instant::now();
    let report = crate::i18n_check::check(root);
    let mut reasons = Vec::new();
    if let Some(first) = report.errors.first() {
        reasons
            .push(format!("[RORS-I18N-002] {} arquivo(s) `.ftl` inválido(s) (primeiro: {first})", report.errors.len()));
    }
    if let Some(first) = report.missing.first() {
        reasons.push(format!(
            "[RORS-I18N-006] {} chave(s) ausente(s) em algum idioma (primeira: `{}` falta em {})",
            report.missing.len(),
            first.key,
            first.missing_in.join(", ")
        ));
    }
    let broken = !reasons.is_empty();
    if let Some(first) = report.unused.first() {
        reasons.push(format!("[RORS-I18N-007] {} chave(s) sem uso (primeira: `{first}`)", report.unused.len()));
    }
    let status = match (broken, reasons.is_empty()) {
        (true, _) if ci => "failed",
        (_, false) => "warning",
        _ => "passed",
    };
    let reason = (!reasons.is_empty()).then(|| format!("{}: rode `rors check i18n`", reasons.join("; ")));
    Step { name: "i18n", status, seconds: rounded(start), reason, output: None }
}

/// Etapa `protected`: alterações desde `base` em `[ai.protected]` precisam de `Approved-By:`
/// em todos os commits que as trazem; sem isso (ou fora de commit), falha com `RORS-AI-001`.
fn protected_step(root: &Path, config: &crate::protected::Config, base: &str, warnings: Vec<String>) -> Step {
    let start = Instant::now();
    let findings = match crate::protected::check(root, config, base) {
        Ok(f) => f,
        Err(e) => {
            let reason =
                format!("não foi possível conferir as zonas protegidas ({e:#}); o projeto está num repositório Git?");
            return Step {
                name: "protected",
                status: "skipped",
                seconds: rounded(start),
                reason: Some(reason),
                output: None,
            };
        }
    };
    let pending: Vec<&crate::protected::Finding> = findings.iter().filter(|f| !f.approved).collect();
    let mut reasons = Vec::new();
    if let Some(first) = pending.first() {
        reasons.push(format!(
            "[RORS-AI-001] {} alteração(ões) em zona protegida sem aprovação humana desde `{base}` (primeira: {}, {}); \
             uma pessoa revisa e registra `Approved-By: Nome <email>` em cada commit que a traz",
            pending.len(),
            first.path,
            first.reason
        ));
    }
    reasons.extend(warnings);
    let output = (!findings.is_empty()).then(|| {
        findings
            .iter()
            .map(|f| format!("{} {}: {}", if f.approved { "✔" } else { "✗" }, f.path, f.reason))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let status = match (pending.is_empty(), reasons.is_empty()) {
        (false, _) => "failed",
        (true, true) => "passed",
        (true, false) => "warning",
    };
    let reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    Step { name: "protected", status, seconds: rounded(start), reason, output }
}

/// Etapa `quality`: fatias cuja ação de comando, policy ou domínio mudou desde `base` sem teste
/// dela no diff (aviso `RORS-AI-020`, ADR 0135). Nunca falha: a regra é uma heurística.
fn quality_step(root: &Path, base: &str) -> Step {
    let start = Instant::now();
    let mut warnings = Vec::new();
    let kinds = crate::quality::kinds(root, &mut warnings);
    if kinds.is_empty() {
        let mut reason = vec!["`ai.quality.require_tests_for = []` no rors.toml".to_owned()];
        reason.extend(warnings);
        return Step {
            name: "quality",
            status: "skipped",
            seconds: rounded(start),
            reason: Some(reason.join("; ")),
            output: None,
        };
    }
    // Repositório recém-criado (o `rors new` faz `git init` sem commit): não há base ainda.
    if crate::impact::git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_err() && base == "HEAD" {
        let reason = "o repositório ainda não tem commits; a comparação começa depois do primeiro".to_owned();
        return Step {
            name: "quality",
            status: "skipped",
            seconds: rounded(start),
            reason: Some(reason),
            output: None,
        };
    }
    let untested = match crate::quality::untested(root, &kinds, base) {
        Ok(found) => found,
        Err(e) => {
            let reason = format!("não foi possível comparar com `{base}` ({e:#}); o projeto está num repositório Git?");
            return Step {
                name: "quality",
                status: "skipped",
                seconds: rounded(start),
                reason: Some(reason),
                output: None,
            };
        }
    };
    let mut reasons = Vec::new();
    if let Some(first) = untested.first() {
        let kinds: Vec<&str> = first.kinds.iter().map(|k| k.as_str()).collect();
        reasons.push(format!(
            "[RORS-AI-020] {} fatia(s) com mudança em {} sem teste no diff desde `{base}` (primeira: {}); \
             acrescente um teste da fatia ou ajuste `[ai.quality] require_tests_for` no rors.toml",
            untested.len(),
            kinds.join(", "),
            first.slice
        ));
    }
    reasons.extend(warnings);
    let output = (!untested.is_empty()).then(|| {
        untested
            .iter()
            .map(|u| {
                let kinds: Vec<&str> = u.kinds.iter().map(|k| k.as_str()).collect();
                format!("{} ({}): {}", u.slice, kinds.join(", "), u.files.join(", "))
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let status = if reasons.is_empty() { "passed" } else { "warning" };
    let reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    Step { name: "quality", status, seconds: rounded(start), reason, output }
}

/// Etapa `context`: `AGENTS.md` de fatia ausente, desatualizado em relação ao `slice.toml`
/// ou sem os marcadores do bloco gerado (aviso `RORS-AI-010`). Nunca falha.
fn context_step(root: &Path) -> Step {
    let start = Instant::now();
    let (drift, warnings) = crate::slice_agents::drift(root);
    let mut reasons: Vec<String> = Vec::new();
    if crate::protected::codeowners_drift(root) {
        reasons.push(format!(
            "[RORS-AI-017] {} fora de sincronia com `[ai.protected] owners`; rode `rors ai sync`",
            crate::protected::CODEOWNERS
        ));
    }
    if let Some(first) = drift.first() {
        reasons.push(format!(
            "[RORS-AI-010] {} AGENTS.md de fatia ausente(s) ou fora de sincronia com o slice.toml (primeiro: {first}); \
             rode `rors ai sync`",
            drift.len()
        ));
    }
    reasons.extend(warnings);
    let output = (drift.len() > 1).then(|| drift.join("\n"));
    let status = if reasons.is_empty() { "passed" } else { "warning" };
    let reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    Step { name: "context", status, seconds: rounded(start), reason, output }
}

/// Etapa `budgets`: arquivos de `src/` acima de `ai.budgets.max_file_lines` (aviso
/// `RORS-AI-015`) e funções acima de `max_fn_lines` (`RORS-AI-016`). Nunca falha: o
/// orçamento orienta, não bloqueia.
fn budgets_step(root: &Path) -> Step {
    let start = Instant::now();
    let report = crate::budgets::check(root);
    let mut reasons = Vec::new();
    if let (Some(limit), Some(first)) = (report.limit, report.oversized.first()) {
        reasons.push(format!(
            "[RORS-AI-015] {} arquivo(s) acima de {limit} linhas (maior: {}, {} linhas); divida-os por \
             responsabilidade ou ajuste `[ai.budgets] max_file_lines` no rors.toml",
            report.oversized.len(),
            first.path,
            first.lines
        ));
    }
    if let (Some(limit), Some(first)) = (report.fn_limit, report.long_fns.first()) {
        reasons.push(format!(
            "[RORS-AI-016] {} função(ões) acima de {limit} linhas (maior: `{}` em {}:{}, {} linhas); extraia \
             partes com nome próprio ou ajuste `[ai.budgets] max_fn_lines` no rors.toml",
            report.long_fns.len(),
            first.name,
            first.path,
            first.line,
            first.lines
        ));
    }
    if let (Some(limit), Some(first)) = (report.complexity_limit, report.complex_fns.first()) {
        reasons.push(format!(
            "[RORS-AI-018] {} função(ões) com complexidade ciclomática acima de {limit} (maior: `{}` em {}:{}, {}); \
             separe os caminhos em funções com nome próprio ou ajuste `[ai.budgets] max_complexity` no rors.toml",
            report.complex_fns.len(),
            first.name,
            first.path,
            first.line,
            first.complexity
        ));
    }
    reasons.extend(report.warnings);
    let listed: Vec<String> = report
        .oversized
        .iter()
        .map(|o| format!("{}: {} linhas", o.path, o.lines))
        .chain(report.long_fns.iter().map(|f| format!("{}:{} `{}`: {} linhas", f.path, f.line, f.name, f.lines)))
        .chain(
            report
                .complex_fns
                .iter()
                .map(|f| format!("{}:{} `{}`: complexidade {}", f.path, f.line, f.name, f.complexity)),
        )
        .collect();
    let output = (listed.len() > 1).then(|| listed.join("\n"));
    let off = report.limit.is_none() && report.fn_limit.is_none() && report.complexity_limit.is_none();
    let status = match (off, reasons.is_empty()) {
        (true, true) => "skipped",
        (_, true) => "passed",
        (_, false) => "warning",
    };
    let reason = if reasons.is_empty() {
        off.then(|| "desligado (`ai.budgets.max_file_lines`, `max_fn_lines` e `max_complexity` = 0)".to_owned())
    } else {
        Some(reasons.join("; "))
    };
    Step { name: "budgets", status, seconds: rounded(start), reason, output }
}

/// Marcador da policy que o `generate scaffold` deixa para você escrever (ADR 0042).
const PENDING_POLICY: &str = "_policy_not_written\"";

/// `<fatia>/policies.rs: <motivo>` de cada policy gerada que ainda tem o marcador.
fn pending_policies(root: &Path) -> Vec<String> {
    let Ok(slices) = std::fs::read_dir(root.join("src/features")) else {
        return Vec::new();
    };
    let mut pending = Vec::new();
    for slice in slices.flatten() {
        let file = slice.path().join("policies.rs");
        // um link pode apontar para fora do projeto: só arquivos comuns
        if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&file) else { continue };
        for (i, _) in content.match_indices(PENDING_POLICY) {
            let before = content.get(..i).unwrap_or_default();
            let name = before.rfind('"').and_then(|q| before.get(q + 1..)).unwrap_or_default();
            pending.push(format!("{}/policies.rs: {name}_policy_not_written", slice.file_name().to_string_lossy()));
        }
    }
    pending.sort();
    pending
}

/// Policy gerada e não escrita: aviso (nunca falha, porque fora do `development` e do `test`, e
/// em qualquer build `--release`, ela já nega).
fn with_pending_policies(
    status: &'static str,
    reason: Option<String>,
    pending: &[String],
) -> (&'static str, Option<String>) {
    if pending.is_empty() || status == "failed" {
        return (status, reason);
    }
    let note = format!(
        "{} policy(ies) gerada(s) ainda sem regra, que só liberam em development e test ({}): escreva-as antes de publicar",
        pending.len(),
        pending.join(", ")
    );
    ("warning", Some(reason.map_or(note.clone(), |r| format!("{r}; {note}"))))
}

/// Interpreta a saída de `check authz --json`; uma saída que não se entende nunca vira `passed`.
fn classify_authz(ok: bool, stdout: &str, stderr: &str, ci: bool) -> Outcome {
    let report = stdout
        .find('{')
        .and_then(|i| stdout.get(i..))
        .and_then(|j| serde_json::Deserializer::from_str(j).into_iter::<serde_json::Value>().next())
        .and_then(Result::ok);
    let status = report.as_ref().and_then(|r| r.get("status")).and_then(|v| v.as_str());
    let count = |key: &str| report.as_ref().and_then(|r| r.get(key)).and_then(|v| v.as_array()).map(Vec::len);
    let code = report.as_ref().and_then(|r| r.get("code")).and_then(|v| v.as_str());
    match (ok, status, count("unchecked")) {
        (true, Some("ok"), _) => ("passed", None, None),
        // `security.authz.reads_by_id = "deny"` (ADR 0416): as leituras por `{id}` sem decisão.
        (false, Some("failed"), Some(0)) if code == Some("RORS-SEC-022") => (
            if ci { "failed" } else { "warning" },
            Some(format!(
                "{} leitura(s) por `{{id}}` sem `Load` nem `authorize!` (RORS-SEC-022): rode `rors check authz`",
                count("reads_unchecked").unwrap_or(0)
            )),
            None,
        ),
        (false, Some("failed"), Some(n)) => (
            if ci { "failed" } else { "warning" },
            Some(format!("{n} action(s) de comando sem `authorize!(..)?;` nem `skip_authz`: rode `rors check authz`")),
            None,
        ),
        (true, _, _) => ("warning", Some("saída de `check authz` não reconhecida".into()), None),
        (false, _, _) => ("failed", None, Some(tail(&format!("{stdout}{stderr}"), 60))),
    }
}

/// Interpreta a saída de `check tenant --json`; uma saída que não se entende nunca vira `passed`.
fn classify_tenant(ok: bool, stdout: &str, stderr: &str) -> Outcome {
    let report = stdout
        .find('{')
        .and_then(|i| stdout.get(i..))
        .and_then(|j| serde_json::Deserializer::from_str(j).into_iter::<serde_json::Value>().next())
        .and_then(Result::ok);
    let status = report.as_ref().and_then(|r| r.get("status")).and_then(|v| v.as_str());
    let records = report.as_ref().and_then(|r| r.get("records")).and_then(|v| v.as_array()).map(Vec::len);
    match (ok, status, records) {
        (true, Some("ok"), Some(_)) => ("passed", None, None),
        (true, Some("warning"), Some(n)) => (
            "warning",
            Some(format!(
                "[RORS-DB-046] {n} Record(s) com tenant e nenhum `.tenant::<T>()` em `App::builder()`: rode \
                 `rors check tenant`"
            )),
            None,
        ),
        (true, _, _) => ("warning", Some("saída de `check tenant` não reconhecida".into()), None),
        (false, _, _) => ("failed", None, Some(tail(&format!("{stdout}{stderr}"), 60))),
    }
}

/// `migrations`: `db lint --json`, sem consultar o banco.
fn migrations_step(root: &Path) -> Step {
    let start = Instant::now();
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["run", "--quiet", "--", "db", "lint", "--json"]);
    let (status, reason, output) = match run_step(cmd) {
        Ran::TimedOut(reason) | Ran::NotStarted(reason) => ("failed", Some(reason), None),
        Ran::Done(ok, stdout, stderr) => classify_lint(ok, &stdout, &stderr),
    };
    Step { name: "migrations", status, seconds: rounded(start), reason, output }
}

/// Interpreta a saída de `db lint --json`; uma saída que não se entende nunca vira `passed`.
fn classify_lint(ok: bool, stdout: &str, stderr: &str) -> Outcome {
    let report = stdout
        .find('{')
        .and_then(|i| stdout.get(i..))
        .and_then(|j| serde_json::Deserializer::from_str(j).into_iter::<serde_json::Value>().next())
        .and_then(Result::ok);
    let count = |name: &str| report.as_ref().and_then(|r| r.get(name)).and_then(serde_json::Value::as_u64);
    let status = report.as_ref().and_then(|r| r.get("status")).and_then(|v| v.as_str());
    match (ok, status, count("errors"), count("warnings")) {
        (true, Some("ok"), Some(0), Some(0)) => ("passed", None, None),
        (true, Some("ok"), Some(0), Some(n)) => {
            ("warning", Some(format!("{n} aviso(s) de risco no deploy: rode `rors db lint`")), None)
        }
        (false, Some("failed"), Some(n), _) => {
            ("failed", Some(format!("{n} erro(s) nas migrations (RORS-DB-021): rode `rors db lint`")), None)
        }
        (true, _, _, _) => ("warning", Some("saída de `db lint` não reconhecida".into()), None),
        (false, _, _, _) => ("failed", None, Some(tail(&format!("{stdout}{stderr}"), 60))),
    }
}

/// Interpreta a saída de `contracts --check --json`. Só o stdout é JSON (o stderr traz avisos
/// do compilador); uma saída que não se entende nunca vira `passed`.
fn classify_contracts(ok: bool, stdout: &str, stderr: &str) -> Outcome {
    let report = stdout
        .find('{')
        .and_then(|i| stdout.get(i..))
        .and_then(|j| serde_json::Deserializer::from_str(j).into_iter::<serde_json::Value>().next())
        .and_then(Result::ok);
    let field = |name: &str| report.as_ref().and_then(|r| r.get(name)).and_then(|v| v.as_str()).map(str::to_owned);
    let combined = || tail(&format!("{stdout}{stderr}"), 60);
    match (ok, field("status").as_deref(), field("error")) {
        (true, Some("up_to_date"), _) => ("passed", None, None),
        (false, Some("error"), Some(error)) if error.contains("RORS-CONTRACT-003") => (
            "warning",
            Some("web/src/generated desatualizado: rode `rors contracts` e versione os arquivos".into()),
            None,
        ),
        (false, Some("error"), Some(error)) => ("failed", Some(error), None),
        (true, _, _) => ("warning", Some("saída de `contracts --check` não reconhecida".into()), Some(combined())),
        (false, _, _) => ("failed", None, Some(combined())),
    }
}

/// `web`: `npm run typecheck` em `web/`. Sem `node_modules` ou sem npm, é aviso, para que o
/// backend continue verificável numa máquina sem Node; no CI (`CI` definida), é falha, para que
/// o typecheck não seja pulado em silêncio.
/// `CI` definida (e diferente de `false`/`0`).
pub(crate) fn in_ci() -> bool {
    std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "false" && v != "0")
}

fn web_step(root: &Path) -> Step {
    let ci = in_ci();
    let start = Instant::now();
    let (status, reason, output) = typecheck(&root.join("web"), ci);
    Step { name: "web", status, seconds: rounded(start), reason, output }
}

fn typecheck(web: &Path, ci: bool) -> Outcome {
    let missing = if ci { "failed" } else { "warning" };
    if !web.join("node_modules").is_dir() {
        return (missing, Some("dependências não instaladas: rode `npm ci` (ou `npm install`) em web/".into()), None);
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let mut cmd = Command::new(npm);
    cmd.current_dir(web).args(["run", "--silent", "typecheck"]);
    match run_step(cmd) {
        Ran::NotStarted(reason) => {
            (missing, Some(format!("npm não executou ({reason}); instale o Node.js para checar o TypeScript")), None)
        }
        Ran::TimedOut(reason) => ("failed", Some(reason), None),
        Ran::Done(true, _, _) => ("passed", None, None),
        Ran::Done(false, stdout, stderr) => (
            "failed",
            Some("o TypeScript não compila (`npm run typecheck` em web/)".into()),
            Some(tail(&format!("{stdout}{stderr}"), 60)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_skip_turns_steps_off_visibly_but_never_protected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("rors.toml"),
            "[verify]\nskip = [\"fmt\", \"clippy\", \"test\", \"config\", \"budgets\", \"protected\", \"nada\", \"fmt\"]\n",
        )
        .unwrap();
        let mut warnings = Vec::new();
        assert_eq!(skipped_steps(root, &mut warnings), ["fmt", "clippy", "test", "config", "budgets"]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("RORS-CFG-002")));
        assert!(warnings[0].contains("protected") && warnings[1].contains("nada"), "{warnings:?}");

        let report = collect(root, false, None).unwrap();
        let by_name = |n: &str| report.steps.iter().find(|s| s.name == n).unwrap();
        for name in ["fmt", "clippy", "test", "config", "budgets"] {
            let step = by_name(name);
            assert_eq!(step.status, "skipped", "{name}");
            assert!(step.reason.as_deref().is_some_and(|r| r.contains("[verify] skip")), "{name}: {step:?}");
        }
        assert_ne!(by_name("memory").status, "skipped", "o que não está na lista roda");
        assert_eq!(by_name("security").status, "passed", "a etapa security roda no verify");
        assert_eq!(by_name("crypto").status, "passed", "a etapa crypto roda no verify");
        assert_eq!(report.warnings.len(), 2);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["warnings"].as_array().map(Vec::len), Some(2));

        std::fs::write(root.join("rors.toml"), "[verify]\nskip = \"fmt\"\n").unwrap();
        let mut warnings = Vec::new();
        assert!(skipped_steps(root, &mut warnings).is_empty(), "valor inválido não pula nada");
        assert!(warnings[0].contains("RORS-CFG-002"));
    }

    #[test]
    fn i18n_step_warns_locally_and_fails_in_ci_on_missing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (locale, body) in [("pt-BR", "ola = Olá\nsobra = Sobra\n"), ("en", "ola = Hello\n")] {
            std::fs::create_dir_all(root.join("config/locales").join(locale)).unwrap();
            std::fs::write(root.join("config/locales").join(locale).join("app.ftl"), body).unwrap();
        }
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() { t!(\"ola\"); t!(\"sobra\"); }\n").unwrap();

        let local = i18n_step(root, false);
        assert_eq!(local.status, "warning", "{local:?}");
        let reason = local.reason.as_deref().unwrap();
        assert!(reason.contains("RORS-I18N-006") && reason.contains("`sobra` falta em en"), "{reason}");
        assert_eq!(i18n_step(root, true).status, "failed");

        std::fs::write(root.join("config/locales/en/app.ftl"), "ola = Hello\nsobra = Extra\n").unwrap();
        assert_eq!(i18n_step(root, true).status, "passed");

        // Chave sem uso é só aviso, mesmo no CI.
        std::fs::write(root.join("src/main.rs"), "fn main() { t!(\"ola\"); }\n").unwrap();
        let unused = i18n_step(root, true);
        assert_eq!(unused.status, "warning", "{unused:?}");
        assert!(unused.reason.as_deref().unwrap().contains("RORS-I18N-007"));
    }

    #[test]
    fn the_security_step_can_be_skipped_in_rors_toml() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[verify]\nskip = [\"security\"]\n").unwrap();
        let mut warnings = Vec::new();
        assert_eq!(skipped_steps(dir.path(), &mut warnings), ["security"]);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn security_step_fails_on_what_the_boot_would_refuse_even_locally() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("config")).unwrap();
        assert_eq!(security_step(root).status, "passed");

        std::fs::write(root.join("config/staging.toml"), "[security.csrf]\nenabled = false\n").unwrap();
        let step = security_step(root);
        assert_eq!(step.status, "failed", "fora do CI também: {step:?}");
        let reason = step.reason.as_deref().unwrap();
        assert!(reason.contains("RORS-SEC-003") && reason.contains("rors check security"), "{reason}");

        std::fs::write(
            root.join("config/staging.toml"),
            "[security.csrf]\nenabled = false\n\n[security.allow_insecure]\ncsrf = \"só API com token\"\n",
        )
        .unwrap();
        let step = security_step(root);
        assert_eq!(step.status, "passed", "{step:?}");
        assert!(step.reason.as_deref().unwrap().starts_with("1 exceção(ões) com motivo"), "{step:?}");
    }

    #[test]
    fn quality_step_warns_about_untested_policy_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |rel: &str, text: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("src/features/orders/policies.rs", "pub fn manage() -> bool { true }\n");
        let step = quality_step(root, "HEAD");
        assert_eq!(step.status, "skipped", "sem git: {:?}", step.reason);

        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        let step = quality_step(root, "HEAD");
        assert_eq!(step.status, "skipped");
        assert!(step.reason.as_deref().is_some_and(|r| r.contains("ainda não tem commits")), "{step:?}");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        assert_eq!(quality_step(root, "HEAD").status, "passed");

        write("src/features/orders/policies.rs", "pub fn manage() -> bool { false }\n");
        let step = quality_step(root, "HEAD");
        assert_eq!(step.status, "warning");
        assert!(step.reason.as_deref().is_some_and(|r| r.contains("RORS-AI-020") && r.contains("orders")), "{step:?}");

        write("rors.toml", "[ai.quality]\nrequire_tests_for = []\n");
        assert_eq!(quality_step(root, "HEAD").status, "skipped");
    }

    #[test]
    fn memory_step_skips_staleness_when_stale_check_is_false() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join(".rors/ai/memory/gotchas")).unwrap();
        std::fs::write(
            root.join(".rors/ai/memory/gotchas/gotcha-0001-sumiu.md"),
            "---\nid: gotcha-0001\ntype: gotcha\nscope: project\nrefs: [\"src/sumiu.rs\"]\n---\n# Sumiu\n\nO arquivo citado não existe mais.\n",
        )
        .unwrap();
        let step = memory_step(root);
        assert_eq!(step.status, "warning");
        assert!(step.reason.as_deref().unwrap_or_default().contains("1 memória(s) obsoleta(s)"), "{step:?}");

        std::fs::write(root.join("rors.toml"), "[ai.memory]\nstale_check = false\n").unwrap();
        let step = memory_step(root);
        assert_eq!((step.status, step.reason.as_deref()), ("passed", None));
    }

    #[test]
    fn impact_limits_the_test_step_to_what_changed_since_the_reference() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        std::fs::write(root.join("src/features/mod.rs"), "pub mod orders;\n").unwrap();
        std::fs::write(root.join("src/features/orders/mod.rs"), "").unwrap();
        // Sem alvo para compilar: o `cargo test` planejado falha logo, sem compilar nada.
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);

        let step = impact_test_step(root, "HEAD");
        assert_eq!(step.status, "skipped");
        assert!(step.reason.as_deref().unwrap().contains("nenhum teste afetado desde `HEAD`"), "{step:?}");

        let step = impact_test_step(root, "--output=x");
        assert_eq!(step.status, "failed");
        assert!(step.reason.as_deref().unwrap().contains("referência Git inválida"), "{step:?}");

        std::fs::write(root.join("src/features/orders/mod.rs"), "// mudou\n").unwrap();
        let step = impact_test_step(root, "HEAD");
        assert_eq!(step.status, "failed", "{step:?}");
        assert!(step.reason.as_deref().unwrap().contains("`cargo test --lib features::orders::`"), "{step:?}");
        assert!(step.output.as_deref().unwrap().contains("$ cargo test --lib features::orders::"), "{step:?}");
    }

    #[test]
    fn unapproved_protected_changes_fail_and_outside_git_the_step_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("rors.toml"), "[ai.protected]\npaths = [\"config/*.toml\"]\n").unwrap();
        let config = crate::protected::config(root, &mut Vec::new()).unwrap();
        assert_eq!(protected_step(root, &config, "HEAD", Vec::new()).status, "skipped");

        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        assert_eq!(protected_step(root, &config, "HEAD", Vec::new()).status, "passed");
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config/production.toml"), "[server]\n").unwrap();
        let step = protected_step(root, &config, "HEAD", Vec::new());
        assert_eq!(step.status, "failed");
        let reason = step.reason.unwrap();
        assert!(reason.contains("RORS-AI-001") && reason.contains("config/production.toml"), "{reason}");
    }

    #[test]
    fn slice_agents_md_drift_is_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        std::fs::write(root.join("src/features/orders/slice.toml"), "[slice]\nlevel = 1\n").unwrap();
        let step = context_step(root);
        assert_eq!(step.status, "warning");
        let reason = step.reason.unwrap();
        assert!(reason.contains("RORS-AI-010") && reason.contains("src/features/orders/AGENTS.md"), "{reason}");
        crate::slice_agents::sync(root).unwrap();
        assert_eq!(context_step(root).status, "passed");
        std::fs::write(root.join("rors.toml"), "[ai.protected]\nowners = [\"@acme/seguranca\"]\n").unwrap();
        let reason = context_step(root).reason.unwrap();
        assert!(reason.contains("RORS-AI-017") && reason.contains(".github/CODEOWNERS"), "{reason}");
        crate::protected::sync_codeowners(root).unwrap();
        assert_eq!(context_step(root).status, "passed");
    }

    #[test]
    fn oversized_files_are_a_warning_that_never_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert_eq!(budgets_step(root).status, "passed");
        std::fs::write(root.join("src/lib.rs"), "//\n".repeat(450)).unwrap();
        let step = budgets_step(root);
        assert_eq!(step.status, "warning");
        let reason = step.reason.unwrap();
        assert!(reason.contains("RORS-AI-015") && reason.contains("src/lib.rs, 450 linhas"), "{reason}");
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_file_lines = 0\n").unwrap();
        assert_eq!(budgets_step(root).status, "passed");
        let long = format!("fn main() {{\n{}}}\n", "    let _x = 1;\n".repeat(61));
        std::fs::write(root.join("src/main.rs"), long).unwrap();
        let reason = budgets_step(root).reason.unwrap();
        assert!(reason.contains("RORS-AI-016") && reason.contains("`main` em src/main.rs:1, 63 linhas"), "{reason}");
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_file_lines = 0\nmax_fn_lines = 0\n").unwrap();
        assert_eq!(budgets_step(root).status, "passed", "a complexidade continua ligada");
        let branchy = format!("fn main() {{\n{}}}\n", "    if true {}\n".repeat(16));
        std::fs::write(root.join("src/main.rs"), branchy).unwrap();
        let reason = budgets_step(root).reason.unwrap();
        assert!(reason.contains("RORS-AI-018") && reason.contains("`main` em src/main.rs:1, 17"), "{reason}");
        std::fs::write(
            root.join("rors.toml"),
            "[ai.budgets]\nmax_file_lines = 0\nmax_fn_lines = 0\nmax_complexity = 0\n",
        )
        .unwrap();
        assert_eq!(budgets_step(root).status, "skipped");
    }

    #[test]
    fn boundary_violations_are_a_warning_locally_and_fail_in_ci() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\n").unwrap();
        for (path, text) in [
            ("src/features/a/mod.rs", "mod records;\n"),
            ("src/features/a/records.rs", "pub struct A;\n"),
            ("src/features/b/mod.rs", "use crate::features::a::records::A;\n"),
        ] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        }
        let step = |ci| boundaries_step(root, ci, &crate::boundaries::architecture(root));
        let local = step(false);
        assert_eq!(local.status, "warning");
        let reason = local.reason.unwrap();
        assert!(reason.contains("RORS-ARCH-001") && reason.contains("rors check boundaries"), "{reason}");
        assert_eq!(step(true).status, "failed");

        // `enforce_boundaries = true` falha também localmente; `false` só avisa, mesmo no CI.
        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = true\n").unwrap();
        assert_eq!(step(false).status, "failed");
        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = false\n").unwrap();
        assert_eq!(step(true).status, "warning");
        // Valor inválido falha fechado e explica no motivo.
        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = \"sim\"\n").unwrap();
        let invalid = step(false);
        assert_eq!(invalid.status, "failed");
        assert!(invalid.reason.unwrap().contains("RORS-ARCH-007"));

        std::fs::write(root.join("src/features/b/mod.rs"), "").unwrap();
        assert_eq!(step(true).status, "warning", "sem violações, a configuração inválida ainda é aviso");
        std::fs::write(root.join("rors.toml"), "[architecture]\nenforce_boundaries = true\n").unwrap();
        assert_eq!(step(true).status, "passed");
    }

    #[test]
    fn contracts_up_to_date_passes_even_with_compiler_warnings_on_stderr() {
        let stdout = "{\"command\": \"contracts\", \"status\": \"up_to_date\", \"error\": null}\n";
        let (status, ..) = classify_contracts(true, stdout, "warning: unused variable `x`\n");
        assert_eq!(status, "passed");
    }

    #[test]
    fn stale_contracts_are_a_warning_that_says_how_to_fix() {
        let stdout = "{\"status\": \"error\", \"error\": \"[RORS-CONTRACT-003] routes.ts desatualizado(s)\"}";
        let (status, reason, _) = classify_contracts(false, stdout, "");
        assert_eq!(status, "warning");
        assert!(reason.unwrap().contains("rode `rors contracts`"));
    }

    #[test]
    fn other_contract_errors_fail_and_unknown_output_never_passes() {
        let stdout = "{\"status\": \"error\", \"error\": \"[RORS-CONTRACT-001] nome repetido\"}";
        assert_eq!(classify_contracts(false, stdout, "").0, "failed");
        assert_eq!(classify_contracts(true, "", "").0, "warning");
        assert_eq!(classify_contracts(true, "{\"status\": \"written\"}", "").0, "warning");
        assert_eq!(classify_contracts(false, "", "error[E0308]").0, "failed");
    }

    #[test]
    fn migration_lint_errors_fail_warnings_warn_and_unknown_output_never_passes() {
        let ok = "{\"status\": \"ok\", \"errors\": 0, \"warnings\": 0, \"findings\": []}";
        assert_eq!(classify_lint(true, ok, ""), ("passed", None, None));
        let warn = "{\"status\": \"ok\", \"errors\": 0, \"warnings\": 2}";
        let (status, reason, _) = classify_lint(true, warn, "");
        assert_eq!(
            (status, reason.as_deref()),
            ("warning", Some("2 aviso(s) de risco no deploy: rode `rors db lint`"))
        );
        let failed = "{\"status\": \"failed\", \"code\": \"RORS-DB-021\", \"errors\": 1, \"warnings\": 0}";
        let (status, reason, _) = classify_lint(false, failed, "");
        assert_eq!(status, "failed");
        assert!(reason.unwrap().contains("RORS-DB-021"));
        assert_eq!(classify_lint(true, "nada", "").0, "warning");
        let (status, _, output) = classify_lint(false, "", "error[E0425]: não compila");
        assert_eq!(status, "failed");
        assert!(output.unwrap().contains("E0425"));
    }

    #[test]
    fn generated_policies_without_a_rule_are_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(pending_policies(root).is_empty(), "sem src/features");
        for (slice, body) in [
            (
                "shop",
                "Decision::from(x).with_reason(\"product_policy_not_written\")\n.with_reason(\"tag_policy_not_written\")",
            ),
            ("blog", "Decision::from(owner).with_reason(\"owner_only\")"),
        ] {
            std::fs::create_dir_all(root.join("src/features").join(slice)).unwrap();
            std::fs::write(root.join("src/features").join(slice).join("policies.rs"), body).unwrap();
        }
        let pending = pending_policies(root);
        assert_eq!(
            pending,
            ["shop/policies.rs: product_policy_not_written", "shop/policies.rs: tag_policy_not_written"]
        );

        let (status, reason) = with_pending_policies("passed", None, &pending);
        assert_eq!(status, "warning");
        assert!(reason.unwrap().starts_with("2 policy(ies) gerada(s) ainda sem regra"));
        assert_eq!(with_pending_policies("failed", Some("x".into()), &pending), ("failed", Some("x".into())));
        assert_eq!(with_pending_policies("passed", None, &[]), ("passed", None));
    }

    #[test]
    fn authz_without_authorization_is_a_warning_and_a_broken_build_fails() {
        let ok = "{\"tool\": \"check.authz\", \"status\": \"ok\", \"unchecked\": []}";
        assert_eq!(classify_authz(true, ok, "", false).0, "passed");
        let missing = "{\"status\": \"failed\", \"code\": \"RORS-SEC-020\", \"unchecked\": [{}, {}]}";
        let (status, reason, _) = classify_authz(false, missing, "", false);
        assert_eq!(status, "warning");
        assert!(reason.unwrap().contains("2 action(s)"));
        assert_eq!(classify_authz(false, missing, "", true).0, "failed", "no CI, falha");
        let reads =
            "{\"status\": \"failed\", \"code\": \"RORS-SEC-022\", \"unchecked\": [], \"reads_unchecked\": [{}]}";
        let (status, reason, _) = classify_authz(false, reads, "", false);
        assert_eq!(status, "warning");
        assert!(reason.unwrap().contains("1 leitura(s) por `{id}`"));
        assert_eq!(classify_authz(false, reads, "", true).0, "failed", "no CI, falha");
        assert_eq!(classify_authz(false, "", "error[E0308]", false).0, "failed");
        assert_eq!(classify_authz(true, "", "", false).0, "warning");
    }

    #[test]
    fn records_with_a_tenant_and_no_resolver_are_only_a_warning() {
        let ok = "{\"command\": \"check tenant\", \"status\": \"ok\", \"resolver\": null, \"records\": []}";
        assert_eq!(classify_tenant(true, ok, ""), ("passed", None, None));
        let missing = "Compiling x\n{\"command\": \"check tenant\", \"status\": \"warning\", \"code\": \"RORS-DB-046\", \
                       \"resolver\": null, \"records\": [{}, {}]}";
        let (status, reason, _) = classify_tenant(true, missing, "");
        assert_eq!(status, "warning");
        let reason = reason.unwrap();
        assert!(reason.contains("RORS-DB-046") && reason.contains("2 Record(s)"), "{reason}");
        assert!(reason.contains("rors check tenant"), "{reason}");
        assert_eq!(classify_tenant(false, "", "error[E0308]").0, "failed", "build quebrado falha");
        assert_eq!(classify_tenant(true, "", "").0, "warning", "saída que não se entende não passa");
        assert_eq!(classify_tenant(true, "{\"status\": \"ok\"}", "").0, "warning", "sem `records`, não passa");
    }

    #[test]
    fn missing_web_dependencies_warn_locally_and_fail_in_ci() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(typecheck(tmp.path(), false).0, "warning");
        assert_eq!(typecheck(tmp.path(), true).0, "failed");
    }

    #[test]
    fn the_crypto_step_fails_on_a_refused_use_and_passes_a_reviewed_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        assert_eq!(crypto_step(dir.path()).status, "passed");
        std::fs::write(dir.path().join("src/a.rs"), "pub fn h(b: &[u8]) { let _ = md5::compute(b); }\n").unwrap();
        let step = crypto_step(dir.path());
        assert_eq!(step.status, "failed");
        assert!(step.reason.as_deref().is_some_and(|r| r.contains("RORS-SEC-030 em src/a.rs:1")), "{step:?}");
        std::fs::write(
            dir.path().join("src/a.rs"),
            "pub fn h(b: &[u8]) { let _ = md5::compute(b); } // rors:allow-crypto: ETag legado\n",
        )
        .unwrap();
        let step = crypto_step(dir.path());
        assert_eq!(step.status, "passed");
        assert!(step.reason.as_deref().is_some_and(|r| r.contains("1 exceção(ões) com motivo")), "{step:?}");
    }

    #[test]
    fn the_crypto_step_can_be_skipped_visibly() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[verify]\nskip = [\"crypto\"]\n").unwrap();
        let mut warnings = Vec::new();
        assert_eq!(skipped_steps(dir.path(), &mut warnings), ["crypto"]);
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
