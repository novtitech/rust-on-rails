//! `rors check security`: as exceções de segurança do projeto, cada uma com o motivo, lidas
//! sem compilar (docs/17 §17.6; ADR 0137).
//!
//! - `allow_insecure`: cada chave de `[security.allow_insecure]` no `rors.toml` e em
//!   `config/*.toml` (proteção desligada fora de `development` e `test`);
//! - `csrf_skip`: cada `[[security.csrf.skip]]` (path isento de CSRF);
//! - `skip_authz`: cada `#[action(.., skip_authz = "motivo")]` em `src/` e no `src/` das crates
//!   de `[workspace] members` (ADR 0258).
//! - `allow_private_networks`: cada `[outgoing_webhooks.<nome>]` com
//!   `allow_private_networks = true` no `rors.toml` e em `config/*.toml`, fora de
//!   `config/development.toml` e `config/test.toml` (ADR 0430).
//!
//! `[[security.csrf.skip]]` sem motivo é erro (`RORS-SEC-004`), como no boot. Um `skip_authz`
//! sem motivo nem compila (o `#[action]` o recusa), e um `allow_insecure` vazio não desliga nada.
//!
//! O comando também confere, em cada ambiente fora de `development` e `test` (`production` e os
//! de `config/<env>.toml`), as regras que o boot recusaria (ADR 0188): uma proteção desligada sem
//! motivo (`RORS-SEC-003`) e senhas abaixo do mínimo da OWASP (`RORS-SEC-006`). Só os arquivos
//! versionados contam; as variáveis de ambiente do deploy ficam para o boot.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use serde::Serialize;
use syn::visit::Visit;

/// Limites da leitura de `src/`: um projeto anômalo não prende o comando.
const MAX_FILES: usize = 5_000;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Uma exceção de segurança declarada no projeto.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Exception {
    /// `allow_insecure`, `csrf_skip`, `skip_authz` ou `allow_private_networks`.
    pub(crate) kind: &'static str,
    /// Relativo à raiz do projeto.
    pub(crate) file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) line: Option<usize>,
    /// A proteção (`csp`), o path (`/webhooks`) ou a rota (`POST /login`).
    pub(crate) subject: String,
    pub(crate) reason: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    /// `ok` ou `error` (exceção sem motivo).
    pub(crate) status: &'static str,
    pub(crate) exceptions: Vec<Exception>,
    pub(crate) errors: Vec<String>,
}

pub(crate) fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let report = check(root);
    let code = if report.status == "error" { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(code);
    }
    for e in &report.errors {
        println!("  ✗ {e}");
    }
    for ex in &report.exceptions {
        let place = ex.line.map_or_else(|| ex.file.clone(), |l| format!("{}:{l}", ex.file));
        println!("  ⚠ {} `{}` ({place}): {}", ex.kind, ex.subject, ex.reason);
    }
    match (report.status, report.exceptions.len()) {
        ("error", _) => {
            println!("✗ exceção de segurança sem motivo ou regra que o boot recusaria: corrija a configuração")
        }
        (_, 0) => println!("✔ nenhuma exceção de segurança"),
        (_, n) => println!("✔ {n} exceção(ões) de segurança, todas com motivo; revise-as no PR"),
    }
    Ok(code)
}

pub(crate) fn check(root: &Path) -> Report {
    let mut exceptions = Vec::new();
    let mut errors = Vec::new();
    for rel in config_files(root) {
        // Ausente ou inválido: a etapa `config` do `rors verify` aponta o erro.
        let Some(table) = std::fs::read_to_string(root.join(&rel)).ok().and_then(|t| t.parse::<toml::Table>().ok())
        else {
            continue;
        };
        config_exceptions(&rel, &table, &mut exceptions, &mut errors);
        webhook_exceptions(&rel, &table, &mut exceptions);
    }
    for env in strict_envs(root) {
        // Configuração inválida: a etapa `config` do `rors verify` aponta o erro.
        let Ok(config) = rors_core::config::ConfigLoader::new(root)
            .env(env.as_str())
            .env_vars(std::iter::empty::<(String, String)>())
            .load()
        else {
            continue;
        };
        if let Some(issue) = config.framework().security.strict_issue(&env) {
            errors.push(format!("[{}] ambiente `{env}`: {}", issue.code, issue.message));
        }
    }
    let mut files = Vec::new();
    // O `src/` da raiz e o de cada crate do workspace (ADR 0258), sem seguir links simbólicos.
    for package in std::iter::once(root.to_path_buf()).chain(crate::workspace::members(root)) {
        let src = package.join("src");
        if std::fs::symlink_metadata(&src).is_ok_and(|m| m.is_dir()) {
            collect_rs(&src, &mut files);
        }
    }
    files.sort();
    for path in files {
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let Some(source) = read_small(&path) else { continue };
        // Arquivo que não compila: o `cargo check` aponta; aqui não há o que ler.
        let Ok(ast) = syn::parse_file(&source) else { continue };
        let mut finder = SkipAuthz { file: rel, found: Vec::new() };
        finder.visit_file(&ast);
        exceptions.extend(finder.found);
    }
    let status = if errors.is_empty() { "ok" } else { "error" };
    Report { status, exceptions, errors }
}

/// `production` e os ambientes de `config/<env>.toml` fora de `development` e `test`.
fn strict_envs(root: &Path) -> Vec<String> {
    let mut envs: Vec<String> = config_files(root)
        .iter()
        .filter_map(|rel| rel.strip_prefix("config/")?.strip_suffix(".toml").map(str::to_owned))
        .filter(|env| !matches!(env.as_str(), "default" | "development" | "test"))
        .collect();
    if !envs.iter().any(|e| e == "production") {
        envs.push("production".to_owned());
    }
    envs.sort();
    envs
}

/// `rors.toml` e `config/*.toml`, sem as credenciais.
fn config_files(root: &Path) -> Vec<String> {
    let mut configs: Vec<String> = std::fs::read_dir(root.join("config"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        // Credenciais nunca são lidas aqui.
        .filter(|n| n.ends_with(".toml") && !n.starts_with("credentials"))
        .map(|n| format!("config/{n}"))
        .collect();
    configs.sort();
    let mut files = vec!["rors.toml".to_owned()];
    files.extend(configs);
    files
}

/// Destinos de webhook enviado abertos a loopback e redes privadas (ADR 0430). Os arquivos dos
/// ambientes locais ficam de fora: neles a opção serve ao receptor local dos testes.
fn webhook_exceptions(rel: &str, table: &toml::Table, out: &mut Vec<Exception>) {
    if matches!(rel, "config/development.toml" | "config/test.toml") {
        return;
    }
    let Some(destinations) = table.get("outgoing_webhooks").and_then(toml::Value::as_table) else { return };
    for (name, dest) in destinations {
        if dest.get("allow_private_networks").and_then(toml::Value::as_bool) == Some(true) {
            out.push(Exception {
                kind: "allow_private_networks",
                file: rel.to_owned(),
                line: None,
                subject: format!("outgoing_webhooks.{name}"),
                reason: "o destino aceita loopback e redes privadas (link-local e os metadados de nuvem continuam \
                         recusados); confirme que é um serviço interno conhecido"
                    .to_owned(),
            });
        }
    }
}

fn config_exceptions(rel: &str, table: &toml::Table, out: &mut Vec<Exception>, errors: &mut Vec<String>) {
    let Some(security) = table.get("security") else { return };
    if let Some(allow) = security.get("allow_insecure").and_then(toml::Value::as_table) {
        for (protection, reason) in allow {
            let reason = reason.as_str().unwrap_or("").trim();
            // Motivo vazio não desliga nada: o boot recusa a proteção desligada (`RORS-SEC-003`).
            if reason.is_empty() {
                continue;
            }
            out.push(Exception {
                kind: "allow_insecure",
                file: rel.to_owned(),
                line: None,
                subject: protection.clone(),
                reason: reason.to_owned(),
            });
        }
    }
    let skips = security.get("csrf").and_then(|c| c.get("skip")).and_then(toml::Value::as_array);
    for skip in skips.into_iter().flatten() {
        let path = skip.get("path").and_then(toml::Value::as_str).unwrap_or("").trim();
        let reason = skip.get("reason").and_then(toml::Value::as_str).unwrap_or("").trim();
        if reason.is_empty() {
            errors.push(format!(
                "[RORS-SEC-004] {rel}: `[[security.csrf.skip]]` com path `{path}` sem `reason`; escreva por que o path \
                 dispensa CSRF ou remova a isenção"
            ));
            continue;
        }
        out.push(Exception {
            kind: "csrf_skip",
            file: rel.to_owned(),
            line: None,
            subject: path.to_owned(),
            reason: reason.to_owned(),
        });
    }
}

pub(crate) fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Os `.rs` sob `dir`, sem seguir links simbólicos e com no máximo `MAX_FILES`.
pub(crate) fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            collect_rs(&path, out);
        } else if meta.is_file() && path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

struct SkipAuthz {
    file: String,
    found: Vec<Exception>,
}

impl<'ast> Visit<'ast> for SkipAuthz {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        for attr in &node.attrs {
            if !attr.path().segments.last().is_some_and(|s| s.ident == "action") {
                continue;
            }
            let Ok((route, skip)) = attr.parse_args_with(parse_action) else { continue };
            let Some((reason, line)) = skip else { continue };
            let reason = reason.trim().to_owned();
            // Sem motivo, o `#[action]` não compila: nada a listar.
            if reason.is_empty() {
                continue;
            }
            self.found.push(Exception {
                kind: "skip_authz",
                file: self.file.clone(),
                line: Some(line),
                subject: route,
                reason,
            });
        }
        syn::visit::visit_item_fn(self, node);
    }
}

/// `MÉTODO "path", chave = valor, …`: a rota e, se houver, o `skip_authz` com a linha.
type Action = (String, Option<(String, usize)>);

fn parse_action(input: syn::parse::ParseStream<'_>) -> syn::Result<Action> {
    let method: syn::Ident = input.parse()?;
    let path: syn::LitStr = input.parse()?;
    let mut skip = None;
    while !input.is_empty() {
        input.parse::<syn::Token![,]>()?;
        if input.is_empty() {
            break;
        }
        let key: syn::Ident = input.parse()?;
        input.parse::<syn::Token![=]>()?;
        let value: syn::Expr = input.parse()?;
        if key == "skip_authz"
            && let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &value
        {
            skip = Some((s.value(), key.span().start().line));
        }
    }
    Ok((format!("{method} {}", path.value()), skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn lists_every_security_exception_with_its_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "rors.toml", "[app]\nname = \"loja\"\n");
        write(
            root,
            "config/production.toml",
            "[security.allow_insecure]\ncsp = \"painel legado\"\nheaders = \"\"\n\n[[security.csrf.skip]]\npath = \"/webhooks\"\nreason = \"assinado por HMAC\"\n",
        );
        write(root, "config/credentials.toml", "[security.allow_insecure]\ncsp = \"nunca lido\"\n");
        write(
            root,
            "src/features/accounts/actions.rs",
            "#[action(GET \"/conta\", name = \"account.show\")]\nasync fn show() {}\n\n#[action(POST \"/conta/login\", name = \"account.login\", skip_authz = \"login\")]\nasync fn login() {}\n",
        );

        let report = check(root);
        assert_eq!(report.status, "ok", "{:?}", report.errors);
        let summary: Vec<String> = report
            .exceptions
            .iter()
            .map(|e| format!("{} {}:{} {} ({})", e.kind, e.file, e.line.unwrap_or(0), e.subject, e.reason))
            .collect();
        assert_eq!(
            summary,
            [
                "allow_insecure config/production.toml:0 csp (painel legado)",
                "csrf_skip config/production.toml:0 /webhooks (assinado por HMAC)",
                "skip_authz src/features/accounts/actions.rs:4 POST /conta/login (login)",
            ]
        );
    }

    #[test]
    fn a_webhook_destination_open_to_private_networks_is_listed_outside_local_env_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "rors.toml", "[outgoing_webhooks.parceiro]\ntimeout = \"5s\"\n");
        write(root, "config/production.toml", "[outgoing_webhooks.interno]\nallow_private_networks = true\n");
        write(root, "config/test.toml", "[outgoing_webhooks.local]\nallow_private_networks = true\n");
        write(root, "config/staging.toml", "[outgoing_webhooks.fechado]\nallow_private_networks = false\n");
        let report = check(root);
        assert_eq!(report.status, "ok", "um aviso, não um erro: {:?}", report.errors);
        let found: Vec<(&str, &str, &str)> =
            report.exceptions.iter().map(|e| (e.kind, e.file.as_str(), e.subject.as_str())).collect();
        assert_eq!(found, [("allow_private_networks", "config/production.toml", "outgoing_webhooks.interno")]);
        assert!(report.exceptions[0].reason.contains("redes privadas"), "{:?}", report.exceptions);
    }

    #[test]
    fn skip_authz_in_a_workspace_crate_is_listed_too() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "Cargo.toml", "[package]\nname = \"loja\"\n\n[workspace]\nmembers = [\".\", \"crates/*\"]\n");
        write(root, "crates/pagamentos/Cargo.toml", "[package]\nname = \"pagamentos\"\n");
        write(
            root,
            "crates/pagamentos/src/actions.rs",
            "#[action(POST \"/webhooks/pix\", skip_authz = \"assinado pelo PSP\")]\nasync fn pix() {}\n",
        );
        let report = check(root);
        let found: Vec<(&str, &str)> =
            report.exceptions.iter().map(|e| (e.file.as_str(), e.subject.as_str())).collect();
        assert_eq!(found, [("crates/pagamentos/src/actions.rs", "POST /webhooks/pix")]);
    }

    #[test]
    fn an_exception_without_a_reason_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "config/production.toml", "[[security.csrf.skip]]\npath = \"/hook\"\nreason = \"  \"\n");
        let report = check(root);
        assert_eq!(report.status, "error");
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(
            report.errors[0].starts_with("[RORS-SEC-004] config/production.toml") && report.errors[0].contains("/hook")
        );
        assert!(report.exceptions.is_empty());
    }

    #[test]
    fn rules_the_boot_would_refuse_are_errors_per_environment() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "config/staging.toml", "[security.csrf]\nenabled = false\n");
        write(root, "config/production.toml", "[security.password]\nmemory_kib = 8192\niterations = 1\n");
        write(root, "config/development.toml", "[security.headers]\nenabled = false\n");
        let report = check(root);
        assert_eq!(report.status, "error");
        let codes: Vec<String> =
            report.errors.iter().map(|e| e.split(' ').take(3).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(
            codes,
            ["[RORS-SEC-006] ambiente `production`:", "[RORS-SEC-003] ambiente `staging`:"],
            "development dispensa o motivo: {:?}",
            report.errors
        );
        assert!(report.errors[1].contains("security.allow_insecure.csrf"), "{:?}", report.errors);

        // Com o motivo num arquivo versionado, vira exceção listada, não erro.
        write(
            root,
            "config/staging.toml",
            "[security.csrf]\nenabled = false\n\n[security.allow_insecure]\ncsrf = \"só API com token\"\n",
        );
        write(root, "config/production.toml", "");
        let report = check(root);
        assert_eq!((report.status, report.errors.len()), ("ok", 0), "{:?}", report.errors);
    }

    #[test]
    fn a_project_without_exceptions_is_ok() {
        let tmp = tempfile::tempdir().unwrap();
        let report = check(tmp.path());
        assert_eq!((report.status, report.exceptions.len(), report.errors.len()), ("ok", 0, 0));
    }
}
