//! `contracts`: grava os tipos TypeScript gerados (`contracts.ts` e `routes.ts`, ADR 0016, e o
//! `i18n.ts` com `.i18n(..)`, ADR 0047).

use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use rors_contract::client::{ClientOp, api_client_ts};
use rors_contract::openapi::{Operation, openapi_json};
use rors_contract::{CONTRACTS, ContractError, RouteSpec, contracts_ts, routes_ts};

use crate::app::{App, Cli};

/// Os arquivos gerados para o frontend: nome do arquivo e conteúdo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeScriptFile {
    /// Nome do arquivo dentro de `frontend.generated_dir` (`contracts.ts`, `routes.ts`).
    pub name: &'static str,
    /// Conteúdo gerado.
    pub content: String,
}

impl App {
    /// Os arquivos gerados da aplicação: `contracts.ts` (todo `#[derive(Contract)]` do
    /// binário), `routes.ts` (toda action, pelo nome), com `.i18n(..)` o `i18n.ts` (as
    /// mensagens dos `.ftl`) e, com actions em `/api`, o `openapi.json` (ADR 0075) e o
    /// `api-client.ts` (ADR 0196).
    ///
    /// # Errors
    ///
    /// `RORS-CONTRACT-001` (nomes TypeScript repetidos), `RORS-CONTRACT-002` (nomes de
    /// rotas incompatíveis) ou `RORS-I18N-002` (`.ftl` ilegível).
    pub fn typescript(&self) -> Result<Vec<TypeScriptFile>, ContractError> {
        let infos = self.routes().infos();
        let routes: Vec<RouteSpec<'_>> =
            infos.iter().map(|r| RouteSpec { name: r.name, method: r.method.as_str(), path: r.path }).collect();
        let mut files = vec![
            TypeScriptFile { name: "contracts.ts", content: contracts_ts(&CONTRACTS)? },
            TypeScriptFile { name: "routes.ts", content: routes_ts(&routes)? },
        ];
        if let Some(i18n) = self.ctx().try_get::<dyn rors_core::I18nTypeScript>() {
            files.push(TypeScriptFile { name: "i18n.ts", content: i18n.i18n_ts().map_err(ContractError::I18n)? });
        }
        if let Some(openapi) = self.openapi()? {
            files.push(TypeScriptFile { name: "openapi.json", content: openapi });
            let web = &self.ctx().config().framework().web;
            let deprecations = crate::deprecation::Deprecations::from_config(&web.deprecations);
            files.push(TypeScriptFile {
                name: "api-client.ts",
                content: api_client(self.routes().actions(), &deprecations),
            });
        }
        Ok(files)
    }

    /// O documento OpenAPI 3.1 das actions em `/api` (ADR 0075), ou `None` se não houver
    /// nenhuma.
    ///
    /// # Errors
    ///
    /// `RORS-CONTRACT-001` (nomes de contratos repetidos).
    pub fn openapi(&self) -> Result<Option<String>, ContractError> {
        let web = &self.ctx().config().framework().web;
        openapi_document(
            self.routes().actions(),
            &self.ctx().config().framework().app.name,
            &crate::deprecation::Deprecations::from_config(&web.deprecations),
        )
    }
}

/// O `openapi.json` das actions em `/api`, ou `None` sem nenhuma.
pub(crate) fn openapi_document(
    actions: &[&'static crate::action::ActionDef],
    title: &str,
    deprecations: &crate::deprecation::Deprecations,
) -> Result<Option<String>, ContractError> {
    let ops: Vec<Operation<'_>> = actions
        .iter()
        .filter(|d| is_api_path(d.path))
        .map(|d| Operation {
            name: d.name,
            method: d.method.as_str(),
            path: d.path,
            shape: &d.api,
            deprecated: d.deprecated.is_some() || deprecations.covers(d.path),
        })
        .collect();
    if ops.is_empty() {
        return Ok(None);
    }
    openapi_json(title, &ops, &CONTRACTS).map(Some)
}

/// O `api-client.ts` (ADR 0196): uma função tipada por action em `/api`. A de uma rota
/// depreciada leva `@deprecated`, com as datas da action ou da regra de prefixo (ADR 0335).
fn api_client(
    actions: &[&'static crate::action::ActionDef],
    deprecations: &crate::deprecation::Deprecations,
) -> String {
    let ops: Vec<ClientOp<'_>> = actions
        .iter()
        .filter(|d| is_api_path(d.path))
        .map(|d| ClientOp {
            name: d.name,
            method: d.method.as_str(),
            path: d.path,
            // Um corpo ou uma query sem tipo TypeScript (sem `Contract`) continua um argumento,
            // sem tipo: a action ainda os lê.
            body: d.api.body_ts.and_then(|f| f()).or_else(|| d.api.body.map(|_| "unknown".to_owned())),
            query: d.api.query_ts.and_then(|f| f()).or_else(|| {
                d.api.query.map(|_| "Record<string, string | number | boolean | null | undefined>".to_owned())
            }),
            // Uma resposta descrita mas sem tipo TypeScript é `unknown`; sem corpo, `void`.
            response: d.api.response_ts.and_then(|f| f()).or_else(|| d.api.response.map(|_| "unknown".to_owned())),
            // A action vence a regra de prefixo, como nos cabeçalhos (ADR 0334).
            deprecated: match d.deprecated.and_then(|dep| dep.notice()) {
                Some(own) => Some(own.jsdoc()),
                None => deprecations.notice(d.path).map(crate::deprecation::Notice::jsdoc),
            },
        })
        .collect();
    let names: Vec<&str> = CONTRACTS.iter().map(|c| c.name).collect();
    api_client_ts(&ops, &names)
}

/// `/api` e tudo abaixo dele (`/api/v1/…`), mas não `/apis`.
pub(crate) fn is_api_path(path: &str) -> bool {
    path.strip_prefix("/api").is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `frontend.generated_dir` dentro da raiz do projeto.
fn generated_dir(root: &Path, dir: &str) -> Result<PathBuf, String> {
    let rel = Path::new(dir);
    if dir.trim().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!(
            "[RORS-CONTRACT-004] `frontend.generated_dir = \"{dir}\"` precisa ser uma pasta relativa à raiz do projeto, sem `.` nem `..`"
        ));
    }
    let dir = root.join(rel);
    // Um link simbólico (na pasta ou num ancestral dentro da raiz) não pode levar a gravação
    // para fora do projeto.
    if let (Ok(real_root), Some(existing)) = (root.canonicalize(), dir.ancestors().find(|p| p.exists()))
        && existing.canonicalize().map_or(true, |real| !real.starts_with(&real_root))
    {
        return Err(format!(
            "[RORS-CONTRACT-004] `frontend.generated_dir = \"{dir_setting}\"` aponta para fora da raiz do projeto (link simbólico)",
            dir_setting = rel.display()
        ));
    }
    Ok(dir)
}

/// O conteúdo de um arquivo, com `\r\n` como `\n`: um checkout no Windows com `autocrlf` não
/// deixa os arquivos "desatualizados".
fn read_normalized(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.replace("\r\n", "\n"))
}

pub(crate) async fn run_contracts(app: &App, cli: &Cli) -> ExitCode {
    let config = app.ctx().config();
    let dir_setting = config.framework().frontend.generated_dir.clone();
    let mut names: Vec<&'static str> = Vec::new();
    let outcome = match (app.typescript(), generated_dir(config.root(), &dir_setting)) {
        (Err(e), _) => Err(e.to_string()),
        (_, Err(e)) => Err(e),
        (Ok(files), Ok(dir)) => {
            names = files.iter().map(|f| f.name).collect();
            let mode = if cli.check {
                Sync::Check
            } else if cli.allow_breaking {
                Sync::WriteAllowingBreaks
            } else {
                Sync::Write
            };
            tokio::task::spawn_blocking(move || sync_files(&dir, &files, mode))
                .await
                .unwrap_or_else(|_| Err("[RORS-CONTRACT-004] gravação interrompida".into()))
        }
    };
    if cli.json {
        let report = serde_json::json!({
            "command": "contracts",
            "dir": dir_setting,
            "status": outcome.as_ref().map_or("error", |s| s.as_str()),
            "files": names,
            "error": outcome.as_ref().err(),
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return if outcome.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    match outcome {
        Ok(status) => {
            let msg = match status.as_str() {
                "written" => "gravados",
                "unchanged" => "já estavam em dia",
                _ => "em dia com o código",
            };
            println!("✔ {} em {dir_setting} {msg}", list(&names));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

/// `a.ts`, `a.ts e b.ts`, `a.ts, b.ts e c.ts`.
fn list(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} e {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    }
}

/// O que o `rors contracts` faz com os arquivos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sync {
    /// `--check`: só confere.
    Check,
    /// Grava, mas recusa uma quebra de compatibilidade no `openapi.json` (ADR 0181).
    Write,
    /// `--allow-breaking`: grava mesmo com quebras.
    WriteAllowingBreaks,
}

/// As quebras de compatibilidade do `openapi.json` versionado em `dir` para o novo `content`.
/// Sem arquivo anterior, nenhuma; um arquivo anterior que não é JSON conta como quebra.
fn openapi_breaks(dir: &Path, content: &str) -> Vec<String> {
    let Some(old) = read_normalized(&dir.join("openapi.json")) else { return Vec::new() };
    match (serde_json::from_str(&old), serde_json::from_str(content)) {
        (Ok(old), Ok(new)) => rors_contract::breaking::breaking_changes(&old, &new),
        _ => vec!["o `openapi.json` versionado não é um JSON válido".to_owned()],
    }
}

/// Grava (ou, com [`Sync::Check`], só confere) os arquivos; devolve `written`, `unchanged` ou
/// `up_to_date`.
fn sync_files(dir: &Path, files: &[TypeScriptFile], mode: Sync) -> Result<String, String> {
    let stale: Vec<&TypeScriptFile> =
        files.iter().filter(|f| read_normalized(&dir.join(f.name)).as_deref() != Some(f.content.as_str())).collect();
    let breaks =
        stale.iter().find(|f| f.name == "openapi.json").map(|f| openapi_breaks(dir, &f.content)).unwrap_or_default();
    let listed = || breaks.iter().map(|b| format!("\n  - {b}")).collect::<String>();
    if mode == Sync::Check {
        if stale.is_empty() {
            return Ok("up_to_date".into());
        }
        let names: Vec<_> = stale.iter().map(|f| f.name).collect();
        let breaks = if breaks.is_empty() {
            String::new()
        } else {
            format!("; o `openapi.json` novo quebra a compatibilidade:{}", listed())
        };
        return Err(format!(
            "[RORS-CONTRACT-003] {} desatualizado(s) ou ausente(s) em `{}`; rode `rors contracts` e versione os arquivos{breaks}",
            names.join(" e "),
            dir.display()
        ));
    }
    if stale.is_empty() {
        return Ok("unchanged".into());
    }
    if mode == Sync::Write && !breaks.is_empty() {
        return Err(format!(
            "[RORS-CONTRACT-006] o `openapi.json` novo quebra clientes da versão publicada:{}\nPublique a mudança numa versão nova (`rors g api <Record> --version v2`) ou, se a quebra for intencional, rode `rors contracts --allow-breaking`",
            listed()
        ));
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("[RORS-CONTRACT-004] não foi possível criar `{}`: {e}", dir.display()))?;
    for file in stale {
        let path = dir.join(file.name);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!(
                "[RORS-CONTRACT-004] `{}` é um link simbólico; apague-o para que o arquivo seja gerado",
                path.display()
            ));
        }
        // Arquivo temporário + `rename`: o Vite nunca lê um arquivo pela metade.
        let tmp = dir.join(format!(".{}.tmp", file.name));
        std::fs::write(&tmp, &file.content).and_then(|()| std::fs::rename(&tmp, &path)).map_err(|e| {
            // Limpeza de melhor esforço: o erro que importa é o da gravação.
            let _ = std::fs::remove_file(&tmp);
            format!("[RORS-CONTRACT-004] não foi possível gravar `{}`: {e}", path.display())
        })?;
    }
    Ok("written".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_files_are_listed_in_portuguese() {
        assert_eq!(list(&["contracts.ts", "routes.ts"]), "contracts.ts e routes.ts");
        assert_eq!(list(&["contracts.ts", "routes.ts", "i18n.ts"]), "contracts.ts, routes.ts e i18n.ts");
        assert_eq!(list(&["a.ts"]), "a.ts");
        assert_eq!(list(&[]), "");
    }

    /// ADR 0334: a action com a própria depreciação sai `deprecated: true` no OpenAPI, sem
    /// nenhuma regra de prefixo.
    #[test]
    fn an_action_deprecated_in_its_attribute_is_deprecated_in_the_openapi() {
        use crate::action::{ActionDeprecation, HttpMethod, tests::def_with};
        let since = Some(ActionDeprecation { since: "2026-11-01", sunset: None, link: None });
        let actions = [
            def_with("api.velha", HttpMethod::Get, "/api/velha", since),
            def_with("api.nova", HttpMethod::Get, "/api/nova", None),
        ];
        let doc = openapi_document(&actions, "loja", &crate::deprecation::Deprecations::default()).unwrap().unwrap();
        let doc: serde_json::Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(doc["paths"]["/api/velha"]["get"]["deprecated"], true, "{doc}");
        assert_eq!(doc["paths"]["/api/nova"]["get"].get("deprecated"), None, "{doc}");
    }

    /// ADR 0335: no `api-client.ts`, a função de uma action depreciada leva `@deprecated` com as
    /// datas e o link dela; a de uma rota do prefixo, os da regra; a action vence o prefixo.
    #[test]
    fn the_api_client_marks_deprecated_actions_and_prefixes_with_jsdoc() {
        use crate::action::{ActionDeprecation, HttpMethod, tests::def_with};
        let own = Some(ActionDeprecation {
            since: "2026-11-01",
            sunset: Some("2027-03-31"),
            link: Some("https://exemplo.com/migracao"),
        });
        let actions = [
            def_with("api.v1.velha", HttpMethod::Get, "/api/v1/velha", own),
            def_with("api.v1.lista", HttpMethod::Get, "/api/v1/lista", None),
            def_with("api.v2.nova", HttpMethod::Get, "/api/v2/nova", None),
        ];
        let rule = rors_core::config::Deprecation {
            path: "/api/v1".into(),
            since: "2026-12-15".into(),
            sunset: String::new(),
            link: String::new(),
        };
        let ts = api_client(&actions, &crate::deprecation::Deprecations::from_config(&[rule]));
        assert!(
            ts.contains(
                "/** @deprecated Depreciada desde 2026-11-01; sai em 2027-03-31. Veja https://exemplo.com/migracao */\n      velha:"
            ),
            "{ts}"
        );
        assert!(ts.contains("/** @deprecated Depreciada desde 2026-12-15. */\n      lista:"), "{ts}");
        assert_eq!(ts.matches("@deprecated").count(), 2, "a v2 não é depreciada: {ts}");
    }

    #[test]
    fn generated_dir_stays_inside_the_project() {
        let root = Path::new("/projeto");
        assert_eq!(generated_dir(root, "web/src/generated").unwrap(), Path::new("/projeto/web/src/generated"));
        for bad in ["", "/tmp", "../fora", "./web", "a/../../b"] {
            assert!(generated_dir(root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn files_are_written_then_checked() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("gen");
        let files = [TypeScriptFile { name: "routes.ts", content: "x".into() }];
        assert!(sync_files(&out, &files, Sync::Check).unwrap_err().contains("RORS-CONTRACT-003"));
        assert_eq!(sync_files(&out, &files, Sync::Write).unwrap(), "written");
        assert_eq!(sync_files(&out, &files, Sync::Write).unwrap(), "unchanged");
        assert_eq!(sync_files(&out, &files, Sync::Check).unwrap(), "up_to_date");
        assert!(!out.join(".routes.ts.tmp").exists());
        // CRLF de um checkout no Windows não conta como diferença.
        std::fs::write(out.join("routes.ts"), "a\r\nb\r\n").unwrap();
        let crlf = [TypeScriptFile { name: "routes.ts", content: "a\nb\n".into() }];
        assert_eq!(sync_files(&out, &crlf, Sync::Check).unwrap(), "up_to_date");
    }

    #[test]
    fn a_breaking_openapi_change_is_refused_unless_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("gen");
        let doc = |paths: &str| TypeScriptFile { name: "openapi.json", content: format!("{{\"paths\":{paths}}}") };
        let v1 =
            [doc(r#"{"/api/v1/a":{"get":{"responses":{"200":{}}}},"/api/v1/b":{"get":{"responses":{"200":{}}}}}"#)];
        assert_eq!(sync_files(&out, &v1, Sync::Write).unwrap(), "written", "sem versão anterior, grava");

        // Uma operação nova é compatível.
        let added = [doc(
            r#"{"/api/v1/a":{"get":{"responses":{"200":{}}}},"/api/v1/b":{"get":{"responses":{"200":{}}}},"/api/v1/c":{"get":{"responses":{"200":{}}}}}"#,
        )];
        assert_eq!(sync_files(&out, &added, Sync::Write).unwrap(), "written");

        // Tirar uma é quebra: recusada, e o arquivo versionado fica como estava.
        let removed = [doc(r#"{"/api/v1/a":{"get":{"responses":{"200":{}}}}}"#)];
        let err = sync_files(&out, &removed, Sync::Write).unwrap_err();
        assert!(err.contains("RORS-CONTRACT-006") && err.contains("`GET /api/v1/b` foi removida"), "{err}");
        assert_eq!(read_normalized(&out.join("openapi.json")).as_deref(), Some(added[0].content.as_str()));
        let check = sync_files(&out, &removed, Sync::Check).unwrap_err();
        assert!(check.contains("RORS-CONTRACT-003") && check.contains("`GET /api/v1/c` foi removida"), "{check}");
        assert_eq!(sync_files(&out, &removed, Sync::WriteAllowingBreaks).unwrap(), "written");

        // Um `openapi.json` versionado que não é JSON também exige a confirmação.
        std::fs::write(out.join("openapi.json"), "{").unwrap();
        assert!(sync_files(&out, &v1, Sync::Write).unwrap_err().contains("não é um JSON válido"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_send_the_files_outside_the_project() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("web/src")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("web/src/generated")).unwrap();
        assert!(generated_dir(root.path(), "web/src/generated").unwrap_err().contains("fora da raiz"));

        let dir = root.path().join("gen");
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(outside.path().join("alvo.ts"), dir.join("routes.ts")).unwrap();
        let files = [TypeScriptFile { name: "routes.ts", content: "x".into() }];
        assert!(sync_files(&dir, &files, Sync::Write).unwrap_err().contains("link simbólico"));
        assert!(!outside.path().join("alvo.ts").exists());
    }
}
