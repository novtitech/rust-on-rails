//! `rors mcp`: servidor MCP do projeto via stdio (docs/14 §14.5, ADR 0009).
//!
//! JSON-RPC 2.0, uma mensagem por linha. stdout é exclusivo do protocolo; avisos vão para
//! stderr.

mod audit;
pub(crate) mod docs;
mod mail;
mod resources;
mod runtime;
pub(crate) mod tools;

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use audit::{Audit, Entry};
use tools::{Env, Profile, ToolError};

/// Versões do protocolo aceitas, da mais nova para a mais antiga.
pub(crate) const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Maior texto aceito em `task` de `prompts/get`.
const MAX_TASK: usize = 4000;

/// Versão oferecida quando o cliente pede uma desconhecida.
const LATEST: &str = "2025-11-25";

/// Maior mensagem aceita (bytes por linha). Acima disso a linha é descartada.
const MAX_MESSAGE: usize = 1024 * 1024;

const INSTRUCTIONS: &str = "Servidor do projeto Rust on Rails. Antes de escrever código, leia `conventions_get`; \
na dúvida sobre a API, use `docs_search`/`docs_get` (documentação da versão instalada) em vez de supor. \
Erros `RORS-*` se explicam com `explain`. Geradores (`generate`) simulam por padrão. Termine com `verify`.";

// Códigos JSON-RPC.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
/// Recurso não encontrado (especificação MCP).
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Perfil, auditoria e ferramentas desligadas vindos de `[ai]` no `rors.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) profile: Profile,
    pub(crate) audit: bool,
    /// Ferramentas de `ai.mcp.tools.disable`: somem de `tools/list` e são negadas em `tools/call`.
    pub(crate) disabled: Vec<&'static str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { profile: Profile::Read, audit: true, disabled: Vec::new() }
    }
}

/// Chaves de `[ai]` que decidem o que o agente pode fazer.
const GUARDED_KEYS: [&str; 3] = ["ai.permissions.default", "ai.mcp.audit", "ai.mcp.tools.disable"];

/// Lê `ai.permissions.default` e `ai.mcp.audit` **só do `rors.toml`**: `config/*.toml` e
/// variáveis de ambiente estão ao alcance do agente (editor, `.mcp.json`), e ampliar o perfil
/// ou desligar a auditoria é decisão humana no arquivo revisado. Qualquer problema cai no
/// padrão seguro (`read`, auditoria ligada) com aviso `RORS-AI-003`.
pub(crate) fn settings(root: Option<&Path>) -> (Settings, Vec<String>) {
    let mut warnings = Vec::new();
    let mut out = Settings::default();
    let Some(root) = root else { return (out, warnings) };
    let table = match std::fs::read_to_string(root.join("rors.toml")) {
        Ok(text) => match text.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("[RORS-AI-003] rors.toml inválido ({e}); usando o perfil `read`"));
                return (out, warnings);
            }
        },
        Err(_) => toml::Table::new(),
    };
    let lookup = |key: &str| {
        let mut parts = key.split('.');
        let mut v = table.get(parts.next()?)?;
        for p in parts {
            v = v.as_table()?.get(p)?;
        }
        Some(v.clone())
    };
    if let Some(v) = lookup("ai.permissions.default") {
        match v.as_str().and_then(Profile::parse) {
            Some(p) => out.profile = p,
            None => warnings.push(format!(
                "[RORS-AI-003] `ai.permissions.default = {v}` inválido; use \"read\" ou \"develop\". Usando `read`"
            )),
        }
    }
    if let Some(v) = lookup("ai.mcp.audit") {
        match v.as_bool() {
            Some(b) => out.audit = b,
            None => warnings
                .push(format!("[RORS-AI-003] `ai.mcp.audit = {v}` inválido; use true ou false. Auditoria ligada")),
        }
    }
    if let Some(v) = lookup("ai.mcp.tools.disable") {
        out.disabled = disabled_tools(&v, &mut warnings);
    }
    // Outras camadas que tentem mudar essas chaves são ignoradas, com aviso.
    if let Ok(cfg) = rors_core::config::ConfigLoader::new(root).load() {
        for key in GUARDED_KEYS {
            let layered = cfg.get(key).cloned();
            if layered.is_some() && layered != lookup(key) {
                warnings.push(format!(
                    "[RORS-AI-003] `{key}` definido fora do rors.toml (config/*.toml ou RORS__…) foi ignorado: \
                     só o rors.toml decide o perfil, a auditoria e as ferramentas do `rors mcp`"
                ));
            }
        }
    }
    (out, warnings)
}

/// Nomes de `ai.mcp.tools.disable` que existem; o resto vira aviso `RORS-AI-003` (um nome
/// errado não desliga nada, e o aviso diz isso).
fn disabled_tools(value: &toml::Value, warnings: &mut Vec<String>) -> Vec<&'static str> {
    let Some(items) = value.as_array() else {
        warnings.push(format!(
            "[RORS-AI-003] `ai.mcp.tools.disable = {value}` inválido; use uma lista de nomes de ferramenta \
             (ex.: [\"db_migrate\"]). Nenhuma ferramenta foi desligada"
        ));
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        match item.as_str().and_then(tools::find) {
            Some(tool) if !out.contains(&tool.name) => out.push(tool.name),
            Some(_) => {}
            None => {
                let names: Vec<&str> = tools::TOOLS.iter().map(|t| t.name).collect();
                warnings.push(format!(
                    "[RORS-AI-003] `ai.mcp.tools.disable` cita {item}, que não é uma ferramenta do `rors mcp`; \
                     nada foi desligado por ele. Ferramentas: {}",
                    names.join(", ")
                ));
            }
        }
    }
    out
}

/// Perfil efetivo: o `--profile` só restringe o configurado.
pub(crate) fn effective_profile(configured: Profile, requested: Option<Profile>) -> Result<Profile> {
    match requested {
        None => Ok(configured),
        Some(p) if p <= configured => Ok(p),
        Some(p) => bail!(
            "[RORS-AI-004] `--profile {}` está acima do perfil do projeto (`{}`). O `--profile` só restringe; \
             para ampliar, um humano altera `[ai.permissions] default` no rors.toml",
            p.as_str(),
            configured.as_str()
        ),
    }
}

/// `root/rel`, desde que nenhum componente de `rel` seja um link simbólico: um repositório não
/// confiável não pode desviar leituras nem a auditoria para fora do projeto.
///
/// # Errors
///
/// `PermissionDenied` se algum componente existente for um link simbólico.
pub(crate) fn confined(root: &Path, rel: &str) -> std::io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            std::path::Component::Normal(p) => path.push(p),
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("caminho inválido: {rel}"),
                ));
            }
        }
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} é um link simbólico; o `rors mcp` não o segue", path.display()),
            ));
        }
    }
    Ok(path)
}

/// Estado do servidor durante a sessão.
pub(crate) struct Server {
    env: Env,
    audit: Audit,
    disabled: Vec<&'static str>,
}

impl Server {
    pub(crate) fn new(root: Option<PathBuf>, profile: Profile, audit_enabled: bool) -> Self {
        let audit = Audit::new(root.as_deref(), audit_enabled);
        Self { env: Env { root, profile, client: "desconhecido".into() }, audit, disabled: Vec::new() }
    }

    #[cfg(test)]
    fn without_audit(root: Option<PathBuf>, profile: Profile) -> Self {
        Self { env: Env { root, profile, client: "teste".into() }, audit: Audit::disabled(), disabled: Vec::new() }
    }

    /// Desliga as ferramentas `names` (de `ai.mcp.tools.disable`).
    pub(crate) fn with_disabled(mut self, names: Vec<&'static str>) -> Self {
        self.disabled = names;
        self
    }

    /// Ferramentas oferecidas nesta sessão (todas menos as desligadas).
    fn enabled_tools(&self) -> impl Iterator<Item = &'static tools::Tool> + '_ {
        tools::TOOLS.iter().filter(|t| !self.disabled.contains(&t.name))
    }

    /// Processa uma linha recebida; devolve a resposta, se houver (notificações não têm).
    pub(crate) fn handle_line(&mut self, line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(error(Value::Null, PARSE_ERROR, &format!("JSON inválido: {e}"))),
        };
        self.handle(msg)
    }

    fn handle(&mut self, msg: Value) -> Option<Value> {
        let Value::Object(obj) = msg else {
            // Lotes (arrays) saíram do protocolo em 2025-06-18.
            return Some(error(Value::Null, INVALID_REQUEST, "esperado um objeto JSON-RPC (lotes não são aceitos)"));
        };
        let id = obj.get("id").cloned();
        let method = obj.get("method").and_then(Value::as_str);
        let reply_id = || match &id {
            Some(v @ (Value::String(_) | Value::Number(_))) => v.clone(),
            _ => Value::Null,
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(reply_id(), INVALID_REQUEST, "`jsonrpc` precisa ser \"2.0\""));
        }
        let Some(method) = method else {
            // Respostas a pedidos do servidor (não fazemos nenhum) são ignoradas.
            if obj.contains_key("result") || obj.contains_key("error") {
                return None;
            }
            return Some(error(reply_id(), INVALID_REQUEST, "falta `method` (texto)"));
        };
        let id = match id {
            // Notificação (`notifications/initialized`, `notifications/cancelled`…): sem resposta.
            None => return None,
            Some(id @ (Value::String(_) | Value::Number(_))) => id,
            Some(_) => return Some(error(Value::Null, INVALID_REQUEST, "`id` precisa ser texto ou número")),
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        Some(match self.dispatch(method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => error(id, code, &message),
        })
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.enabled_tools().map(tools::Tool::to_json).collect::<Vec<_>>() })),
            "tools/call" => self.call_tool(params),
            "resources/list" => Ok(json!({ "resources": resource_list() })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [
                { "uriTemplate": "rors://errors/{code}", "name": "error", "title": "Código de erro RORS-*", "mimeType": "application/json" },
                { "uriTemplate": "rors://docs/{id}", "name": "doc", "title": "Documento do RoRs", "mimeType": "text/markdown" },
                { "uriTemplate": "rors://decisions/{id}", "name": "decision", "title": "Decisão (ADR) do projeto em docs/decisions/", "mimeType": "text/markdown" },
                { "uriTemplate": "rors://slices/{name}", "name": "slice", "title": "Fatia: AGENTS.md, slice.toml, rotas e arquivos", "mimeType": "text/markdown" }
            ] })),
            "resources/read" => self.read_resource(params),
            "prompts/list" => Ok(self.prompt_list()),
            "prompts/get" => self.prompt_get(params),
            other => Err((METHOD_NOT_FOUND, format!("método `{other}` não suportado"))),
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        let version = asked.filter(|v| PROTOCOL_VERSIONS.contains(v)).unwrap_or(LATEST);
        if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
            self.env.client = name.chars().filter(|c| !c.is_control()).take(64).collect();
        }
        json!({
            "protocolVersion": version,
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "listChanged": false, "subscribe": false },
                "prompts": { "listChanged": false }
            },
            "serverInfo": { "name": "rors", "title": "Rust on Rails", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS
        })
    }

    fn call_tool(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "falta `name`".to_owned()))?;
        let tool = tools::find(name).ok_or_else(|| {
            let names: Vec<&str> = self.enabled_tools().map(|t| t.name).collect();
            (INVALID_PARAMS, format!("ferramenta `{name}` não existe; disponíveis: {}", names.join(", ")))
        })?;
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        let start = Instant::now();
        let outcome = if self.disabled.contains(&tool.name) {
            Err(ToolError {
                code: "RORS-AI-014",
                message: format!(
                    "a ferramenta `{}` está desligada neste projeto (`[ai.mcp.tools] disable` no rors.toml); \
                     siga sem ela ou peça a um humano para religá-la",
                    tool.name
                ),
            })
        } else {
            self.run_audited(tool, &args)
        };
        let status = match &outcome {
            Ok(_) => "ok",
            Err(e) if matches!(e.code, "RORS-AI-002" | "RORS-AI-005" | "RORS-AI-014") => "denied",
            Err(_) => "error",
        };
        if let Err(e) = self.audit.record(&Entry {
            client: &self.env.client,
            profile: self.env.profile.as_str(),
            tool: tool.name,
            args: &args,
            status,
            millis: start.elapsed().as_millis(),
        }) {
            // A chamada já aconteceu: o resultado vai ao agente e o problema, ao stderr.
            eprintln!("⚠ não foi possível gravar a auditoria em {}: {e}", audit::AUDIT_PATH);
        }
        let (value, is_error) = match outcome {
            Ok(v) => (v, false),
            Err(e) => (e.to_json(), true),
        };
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        Ok(json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": value,
            "isError": is_error
        }))
    }

    /// Roda `tool`; as que têm efeito são registradas antes.
    fn run_audited(&mut self, tool: &tools::Tool, args: &Value) -> tools::ToolResult {
        // Ferramentas com efeito ficam registradas antes de rodar: se o processo morrer no meio,
        // a tentativa consta. Sem conseguir registrar, não rodam (falha fechada).
        let started = if tool.read_only && !tool.runs_code {
            Ok(())
        } else {
            self.audit.record(&Entry {
                client: &self.env.client,
                profile: self.env.profile.as_str(),
                tool: tool.name,
                args,
                status: "started",
                millis: 0,
            })
        };
        match started {
            Ok(()) => tools::call(&self.env, tool.name, args),
            Err(e) => Err(ToolError {
                code: "RORS-AI-009",
                message: format!(
                    "a auditoria está ligada e não foi possível gravar {} ({e}); `{}` não rodou",
                    audit::AUDIT_PATH,
                    tool.name
                ),
            }),
        }
    }

    /// Skills efetivas (oficiais e do projeto) como prompts.
    fn prompt_list(&self) -> Value {
        let (skills, _) = crate::skills::effective(self.env.root.as_deref());
        let prompts: Vec<Value> = skills
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "description": s.description,
                    "arguments": [{ "name": "task", "description": "A tarefa a realizar (opcional)", "required": false }]
                })
            })
            .collect();
        json!({ "prompts": prompts })
    }

    fn prompt_get(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "falta `name`".to_owned()))?;
        let (skills, _) = crate::skills::effective(self.env.root.as_deref());
        let skill = skills.iter().find(|s| s.name == name).ok_or_else(|| {
            let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
            (INVALID_PARAMS, format!("prompt `{name}` não existe; disponíveis: {}", names.join(", ")))
        })?;
        let mut text = skill.body().to_owned();
        match params.pointer("/arguments/task") {
            None | Some(Value::Null) => {}
            Some(Value::String(task)) if task.trim().is_empty() => {}
            Some(Value::String(task)) if task.chars().count() <= MAX_TASK => {
                text.push_str("\n\n## Tarefa\n\n");
                text.push_str(task.trim());
                text.push('\n');
            }
            Some(Value::String(_)) => return Err((INVALID_PARAMS, format!("`task` passa de {MAX_TASK} caracteres"))),
            Some(_) => return Err((INVALID_PARAMS, "`task` precisa ser texto".to_owned())),
        }
        Ok(json!({
            "description": skill.description,
            "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
        }))
    }

    fn read_resource(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).ok_or((INVALID_PARAMS, "falta `uri`".to_owned()))?;
        let not_found = |e: ToolError| (RESOURCE_NOT_FOUND, format!("[{}] {}", e.code, e.message));
        let (mime, text) = if uri == "rors://conventions" {
            let root =
                self.env.root.as_deref().ok_or_else(|| (RESOURCE_NOT_FOUND, "nenhum projeto RoRs".to_owned()))?;
            let text = tools::read_project_file(root, "AGENTS.md")
                .map_err(not_found)?
                .ok_or_else(|| (RESOURCE_NOT_FOUND, "AGENTS.md não existe".to_owned()))?;
            ("text/markdown", text)
        } else if uri == "rors://schema" {
            let root =
                self.env.root.as_deref().ok_or_else(|| (RESOURCE_NOT_FOUND, "nenhum projeto RoRs".to_owned()))?;
            let text = tools::read_project_file(root, "db/schema.rs")
                .map_err(not_found)?
                .ok_or_else(|| (RESOURCE_NOT_FOUND, "db/schema.rs não existe; rode `rors db migrate`".to_owned()))?;
            ("text/x-rust", text)
        } else if uri == "rors://routes" {
            let root =
                self.env.root.as_deref().ok_or_else(|| (RESOURCE_NOT_FOUND, "nenhum projeto RoRs".to_owned()))?;
            ("application/json", serde_json::to_string_pretty(&resources::routes(root)).unwrap_or_default())
        } else if let Some(name) = uri.strip_prefix("rors://slices/") {
            let root =
                self.env.root.as_deref().ok_or_else(|| (RESOURCE_NOT_FOUND, "nenhum projeto RoRs".to_owned()))?;
            ("text/markdown", resources::slice(root, name).map_err(not_found)?)
        } else if let Some(id) = uri.strip_prefix("rors://decisions/") {
            let root =
                self.env.root.as_deref().ok_or_else(|| (RESOURCE_NOT_FOUND, "nenhum projeto RoRs".to_owned()))?;
            ("text/markdown", resources::decision(root, id).map_err(not_found)?)
        } else if let Some(code) = uri.strip_prefix("rors://errors/") {
            let value = tools::explain(code).map_err(not_found)?;
            ("application/json", serde_json::to_string_pretty(&value).unwrap_or_default())
        } else if let Some(id) = uri.strip_prefix("rors://docs/") {
            let doc = docs::get(id).ok_or_else(|| (RESOURCE_NOT_FOUND, format!("documento `{id}` não existe")))?;
            ("text/markdown", doc.text.to_owned())
        } else {
            return Err((RESOURCE_NOT_FOUND, format!("recurso `{uri}` não existe; veja `resources/list`")));
        };
        Ok(json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }))
    }
}

fn resource_list() -> Vec<Value> {
    let mut list = vec![
        json!({ "uri": "rors://conventions", "name": "conventions", "title": "Convenções do projeto (AGENTS.md)", "mimeType": "text/markdown" }),
        json!({ "uri": "rors://schema", "name": "schema", "title": "Schema do banco (db/schema.rs)", "mimeType": "text/x-rust" }),
        json!({ "uri": "rors://routes", "name": "routes", "title": "Rotas das fatias (#[action], sem compilar)", "mimeType": "application/json" }),
    ];
    list.extend(docs::DOCS.iter().map(|d| {
        json!({ "uri": format!("rors://docs/{}", d.id), "name": d.id, "title": d.title(), "mimeType": "text/markdown" })
    }));
    list
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Lê uma linha de até `MAX_MESSAGE` bytes. `Ok(None)` no fim da entrada; linhas maiores são
/// consumidas até o `\n` e devolvidas como `Err(())`, sem alocar além do limite.
fn read_message(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<Option<Result<(), ()>>> {
    buf.clear();
    let limit = u64::try_from(MAX_MESSAGE).unwrap_or(u64::MAX).saturating_add(1);
    let n = std::io::Read::take(&mut *reader, limit).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_MESSAGE && buf.last() != Some(&b'\n') {
        // Descarta o resto da linha em blocos.
        loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            if let Some(pos) = chunk.iter().position(|b| *b == b'\n') {
                reader.consume(pos + 1);
                break;
            }
            let len = chunk.len();
            reader.consume(len);
        }
        return Ok(Some(Err(())));
    }
    Ok(Some(Ok(())))
}

/// Laço principal sobre `input`/`output` (stdin/stdout em produção).
pub(crate) fn serve(server: &mut Server, input: &mut impl BufRead, output: &mut impl Write) -> std::io::Result<()> {
    let mut buf = Vec::new();
    while let Some(read) = read_message(input, &mut buf)? {
        let response = match read {
            Err(()) => Some(error(Value::Null, INVALID_REQUEST, &format!("mensagem maior que {MAX_MESSAGE} bytes"))),
            Ok(()) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                server.handle_line(line)
            }
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut *output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// `rors mcp`: atende pelo stdio até a entrada fechar.
pub fn run(requested: Option<&str>) -> Result<ExitCode> {
    let requested = requested
        .map(|p| {
            Profile::parse(p).ok_or_else(|| anyhow::anyhow!("[RORS-AI-008] perfil `{p}` inválido; use read ou develop"))
        })
        .transpose()?;
    let root = crate::project_root().ok();
    let (settings, warnings) = settings(root.as_deref());
    for w in warnings {
        eprintln!("⚠ {w}");
    }
    let profile = effective_profile(settings.profile, requested)?;
    if root.is_none() {
        eprintln!("⚠ fora de um projeto RoRs: só documentação e `explain` estão disponíveis");
    }
    let mut server = Server::new(root, profile, settings.audit).with_disabled(settings.disabled);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve(&mut server, &mut stdin.lock(), &mut stdout.lock())?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(server: &mut Server, msg: Value) -> Value {
        server.handle_line(&msg.to_string()).expect("resposta")
    }

    #[test]
    fn initialize_negotiates_the_protocol_version() {
        let mut s = Server::without_audit(None, Profile::Read);
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "cli\nent", "version": "1" } } }),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["serverInfo"]["name"], "rors");
        assert_eq!(s.env.client, "client", "caracteres de controle saem do nome do cliente");
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": { "protocolVersion": "1999-01-01" } }),
        );
        assert_eq!(r["result"]["protocolVersion"], LATEST);
        assert_eq!(PROTOCOL_VERSIONS.first(), Some(&LATEST));
        assert_eq!(r["id"], "a");
    }

    #[test]
    fn notifications_and_responses_get_no_reply() {
        let mut s = Server::without_audit(None, Profile::Read);
        assert!(s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        assert!(s.handle_line(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#).is_none());
        assert!(s.handle_line(r#"{"jsonrpc":"2.0","id":8,"error":{"code":1,"message":"x"}}"#).is_none());
    }

    #[test]
    fn malformed_requests_get_invalid_request() {
        let mut s = Server::without_audit(None, Profile::Read);
        for (line, id) in [
            (r#"{"jsonrpc":"2.0","id":1}"#, json!(1)),
            (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, Value::Null),
            (r#"{"jsonrpc":"2.0","id":{"a":1},"method":"ping"}"#, Value::Null),
            (r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#, Value::Null),
            (r#"{"id":"x","method":"ping"}"#, json!("x")),
        ] {
            let r = s.handle_line(line).unwrap_or_else(|| panic!("sem resposta para {line}"));
            assert_eq!(r["error"]["code"], INVALID_REQUEST, "{line}");
            assert_eq!(r["id"], id, "{line}");
        }
    }

    #[test]
    fn protocol_errors_use_json_rpc_codes() {
        let mut s = Server::without_audit(None, Profile::Read);
        assert_eq!(s.handle_line("{nao json").unwrap()["error"]["code"], PARSE_ERROR);
        assert_eq!(s.handle_line("[]").unwrap()["error"]["code"], INVALID_REQUEST);
        assert_eq!(
            rpc(&mut s, json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" }))["error"]["code"],
            INVALID_REQUEST
        );
        assert_eq!(
            rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "nada" }))["error"]["code"],
            METHOD_NOT_FOUND
        );
        let r =
            rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "deploy" } }));
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
        assert_eq!(rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }))["result"], json!({}));
    }

    #[test]
    fn tools_are_listed_and_called() {
        let mut s = Server::without_audit(None, Profile::Read);
        let list = rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let names: Vec<&str> =
            list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        for expected in [
            "conventions_get",
            "routes_list",
            "schema_get",
            "explain",
            "explain_action",
            "explain_model",
            "docs_search",
            "docs_get",
            "verify",
            "generate",
            "db_status",
            "db_query",
            "db_migrate",
            "db_setup",
            "db_seed",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
        let ok = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "explain", "arguments": { "code": "RORS-SQL-004" } } }),
        );
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["structuredContent"]["code"], "RORS-SQL-004");
        assert!(ok["result"]["content"][0]["text"].as_str().unwrap().contains("RORS-SQL-004"));
        let denied = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "db_migrate" } }),
        );
        assert_eq!(denied["result"]["isError"], true);
        assert_eq!(denied["result"]["structuredContent"]["code"], "RORS-AI-002");
    }

    #[test]
    fn skills_are_offered_as_prompts() {
        let mut s = Server::without_audit(None, Profile::Read);
        let list = rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "prompts/list" }));
        let names: Vec<&str> =
            list["result"]["prompts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"rors-feature") && names.contains(&"rors-security-review"), "{names:?}");
        let got = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "prompts/get",
            "params": { "name": "rors-crud", "arguments": { "task": "cadastro de produtos" } } }),
        );
        let text = got["result"]["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.starts_with("# Cadastro") && text.ends_with("cadastro de produtos\n"), "{text}");
        assert!(!text.contains("---\nname:"), "sem o cabeçalho YAML");
        let missing =
            rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 3, "method": "prompts/get", "params": { "name": "nada" } }));
        assert_eq!(missing["error"]["code"], INVALID_PARAMS);
        let big = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "prompts/get",
            "params": { "name": "rors-crud", "arguments": { "task": "x".repeat(MAX_TASK + 1) } } }),
        );
        assert_eq!(big["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn project_resources_routes_and_slices_are_served() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/features/orders")).unwrap();
        std::fs::write(
            dir.path().join("src/features/orders/actions.rs"),
            "#[action(GET \"/orders\")]\npub async fn index() {}\n",
        )
        .unwrap();
        let mut s = Server::without_audit(Some(dir.path().to_path_buf()), Profile::Read);
        let templates = rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/templates/list" }));
        assert!(templates.to_string().contains("rors://slices/{name}"));
        let read = |s: &mut Server, uri: &str| {
            rpc(s, json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/read", "params": { "uri": uri } }))
        };
        let routes = read(&mut s, "rors://routes");
        assert!(routes["result"]["contents"][0]["text"].as_str().unwrap().contains("\"/orders\""), "{routes}");
        let slice = read(&mut s, "rors://slices/orders");
        assert!(slice["result"]["contents"][0]["text"].as_str().unwrap().contains("`GET /orders`"), "{slice}");
        let outside = read(&mut s, "rors://slices/../../etc");
        assert_eq!(outside["error"]["code"], RESOURCE_NOT_FOUND);
        std::fs::create_dir_all(dir.path().join("docs/decisions")).unwrap();
        std::fs::write(dir.path().join("docs/decisions/0001-filas.md"), "# 0001: Filas\n").unwrap();
        let adr = read(&mut s, "rors://decisions/0001");
        assert_eq!(adr["result"]["contents"][0]["text"], "# 0001: Filas\n");
    }

    #[test]
    fn resources_are_listed_and_read() {
        let mut s = Server::without_audit(None, Profile::Read);
        let list = rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" }));
        assert!(list["result"]["resources"].as_array().unwrap().len() > 20);
        let doc = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/read", "params": { "uri": "rors://docs/07-cli" } }),
        );
        assert!(doc["result"]["contents"][0]["text"].as_str().unwrap().starts_with("# 7."));
        let err = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": "rors://errors/RORS-WEB-404" } }),
        );
        assert!(err["result"]["contents"][0]["text"].as_str().unwrap().contains("RORS-WEB-404"));
        for uri in ["rors://docs/../../Cargo", "file:///etc/passwd", "rors://schema"] {
            let r =
                rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": uri } }));
            assert_eq!(r["error"]["code"], RESOURCE_NOT_FOUND, "{uri}");
        }
    }

    #[test]
    fn serve_answers_each_line_and_skips_oversized_messages() {
        let mut s = Server::without_audit(None, Profile::Read);
        let big =
            format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"x\":\"{}\"}}", "a".repeat(MAX_MESSAGE + 10));
        let input = format!(
            "{big}\n\n{}\n{}\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#
        );
        let mut out = Vec::new();
        serve(&mut s, &mut std::io::Cursor::new(input.into_bytes()), &mut out).unwrap();
        let lines: Vec<Value> =
            String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0]["error"]["code"], INVALID_REQUEST);
        assert_eq!(lines[1]["id"], 2);
    }

    #[test]
    fn profile_flag_only_restricts() {
        assert_eq!(effective_profile(Profile::Develop, Some(Profile::Read)).unwrap(), Profile::Read);
        assert_eq!(effective_profile(Profile::Read, None).unwrap(), Profile::Read);
        let err = effective_profile(Profile::Read, Some(Profile::Develop)).unwrap_err().to_string();
        assert!(err.contains("RORS-AI-004"), "{err}");
    }

    #[test]
    fn settings_fall_back_to_safe_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(settings(None).0, Settings::default());
        std::fs::write(dir.path().join("rors.toml"), "[app]\nname = \"x\"\n").unwrap();
        assert_eq!(settings(Some(dir.path())).0, Settings::default());
        std::fs::write(
            dir.path().join("rors.toml"),
            "[ai.permissions]\ndefault = \"develop\"\n[ai.mcp]\naudit = false\n",
        )
        .unwrap();
        assert_eq!(
            settings(Some(dir.path())).0,
            Settings { profile: Profile::Develop, audit: false, disabled: Vec::new() }
        );
        std::fs::write(
            dir.path().join("rors.toml"),
            "[ai.permissions]\ndefault = \"root\"\n[ai.mcp]\naudit = \"nao\"\n",
        )
        .unwrap();
        let (s, warnings) = settings(Some(dir.path()));
        assert_eq!(s, Settings::default());
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("RORS-AI-003")));
        std::fs::write(dir.path().join("rors.toml"), "rors = [quebrado\n").unwrap();
        assert_eq!(settings(Some(dir.path())).0, Settings::default());
    }

    #[test]
    fn only_rors_toml_can_widen_the_profile_or_disable_audit() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[app]\nname = \"x\"\n").unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(
            dir.path().join("config/development.toml"),
            "[ai.permissions]\ndefault = \"develop\"\n[ai.mcp]\naudit = false\n",
        )
        .unwrap();
        let (s, warnings) = settings(Some(dir.path()));
        assert_eq!(s, Settings::default());
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("ignorado")));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("segredo"), "conteudo-ficticio").unwrap();
        std::fs::create_dir_all(dir.path().join("db")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("segredo"), dir.path().join("db/schema.rs")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join(".rors")).unwrap();
        assert!(confined(dir.path(), "db/schema.rs").is_err());
        assert!(confined(dir.path(), "../x").is_err());
        assert!(confined(dir.path(), "db/nao-existe.rs").is_ok());

        let mut s = Server::new(Some(dir.path().to_path_buf()), Profile::Read, true);
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "schema_get" } }),
        );
        assert_eq!(r["result"]["isError"], true);
        assert!(!r.to_string().contains("conteudo-ficticio"));
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/read", "params": { "uri": "rors://schema" } }),
        );
        assert!(!r.to_string().contains("conteudo-ficticio"));
        assert!(!outside.path().join("ai").exists(), "a auditoria não segue o link");
    }

    #[test]
    fn disabled_tools_are_read_only_from_rors_toml_and_checked_by_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("rors.toml"),
            "[ai.mcp.tools]\ndisable = [\"db_migrate\", \"db.query\", \"db_migrate\", 3]\n",
        )
        .unwrap();
        let (s, warnings) = settings(Some(dir.path()));
        assert_eq!(s.disabled, ["db_migrate"]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("RORS-AI-003") && warnings[0].contains("\"db.query\""), "{warnings:?}");

        std::fs::write(dir.path().join("rors.toml"), "[ai.mcp.tools]\ndisable = \"db_migrate\"\n").unwrap();
        let (s, warnings) = settings(Some(dir.path()));
        assert!(s.disabled.is_empty());
        assert!(warnings.iter().any(|w| w.contains("Nenhuma ferramenta foi desligada")), "{warnings:?}");

        // Outra camada não religa nem desliga ferramentas.
        std::fs::write(dir.path().join("rors.toml"), "[ai.mcp.tools]\ndisable = [\"verify\"]\n").unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/development.toml"), "[ai.mcp.tools]\ndisable = []\n").unwrap();
        let (s, warnings) = settings(Some(dir.path()));
        assert_eq!(s.disabled, ["verify"]);
        assert!(warnings.iter().any(|w| w.contains("ai.mcp.tools.disable") && w.contains("ignorado")), "{warnings:?}");
    }

    #[test]
    fn context_pack_returns_the_slices_of_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/features/checkout")).unwrap();
        std::fs::write(root.join("src/features/checkout/mod.rs"), "pub fn total() -> i64 { 0 }\n").unwrap();
        let mut s = Server::without_audit(Some(root.to_path_buf()), Profile::Read);
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "context_pack", "arguments": { "task": "total do checkout", "budget": 5000 } } }),
        );
        assert_eq!(r["result"]["isError"], false, "{r}");
        let pack = &r["result"]["structuredContent"];
        assert_eq!(pack["slices"][0]["name"], "checkout", "{pack}");
        assert_eq!(pack["untrusted_data"], true);
        assert_eq!(pack["budget_tokens"], 5000);
    }

    #[test]
    fn impact_tool_maps_files_relative_to_the_root_to_slices_and_rejects_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        std::fs::write(root.join("src/features/mod.rs"), "pub mod orders;\n").unwrap();
        std::fs::write(
            root.join("src/features/orders/mod.rs"),
            "#[action(GET \"/orders\")]\npub async fn index() {}\n",
        )
        .unwrap();
        let mut s = Server::without_audit(Some(root.to_path_buf()), Profile::Read);
        let call = |s: &mut Server, args: Value| {
            rpc(
                s,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "impact", "arguments": args } }),
            )
        };
        let r = call(&mut s, json!({ "files": ["src/features/orders/mod.rs"] }));
        assert_eq!(r["result"]["isError"], false, "{r}");
        let report = &r["result"]["structuredContent"];
        assert_eq!(report["slices"][0]["name"], "orders", "{report}");
        assert_eq!(report["changed"][0], "src/features/orders/mod.rs");

        let escape = call(&mut s, json!({ "files": ["../../etc/passwd"] }));
        assert_eq!(escape["result"]["isError"], true, "{escape}");
        let both = call(&mut s, json!({ "files": ["src/x.rs"], "diff": "HEAD" }));
        assert!(both.to_string().contains("não os dois"), "{both}");
        let option = call(&mut s, json!({ "diff": "--output=/tmp/x" }));
        assert!(option.to_string().contains("referência Git inválida"), "{option}");
    }

    #[test]
    fn test_run_rejects_filters_that_could_be_cargo_options_before_running() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Server::without_audit(Some(dir.path().to_path_buf()), Profile::Read);
        let call = |s: &mut Server, args: Value| {
            rpc(
                s,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "test_run", "arguments": args } }),
            )
        };
        for bad in ["--config=x", "-q", "a b", "a;b", ""] {
            let r = call(&mut s, json!({ "filter": bad }));
            assert_eq!(r["result"]["isError"], true, "{bad}: {r}");
            assert!(r.to_string().contains("`filter` inválido"), "{bad}: {r}");
        }
        let r = call(&mut s, json!({ "base": "develop" }));
        assert!(r.to_string().contains("só vale com `impacted_only: true`"), "{r}");
        let r = call(&mut s, json!({ "slice": "../x" }));
        assert_eq!(r["result"]["isError"], true, "{r}");
        let r = call(&mut s, json!({ "slice": "billing" }));
        assert!(r.to_string().contains("não existe"), "{r}");
    }

    #[test]
    fn check_slice_describe_and_contracts_get_read_the_project_without_compiling() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        std::fs::write(root.join("src/features/mod.rs"), "pub mod orders;\n").unwrap();
        std::fs::write(
            root.join("src/features/orders/mod.rs"),
            "#[action(GET \"/orders\")]\npub async fn index() {}\n",
        )
        .unwrap();
        let mut s = Server::without_audit(Some(root.to_path_buf()), Profile::Read);
        let call = |s: &mut Server, name: &str, args: Value| {
            rpc(
                s,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }),
            )
        };
        for kind in ["boundaries", "crypto", "i18n", "memory", "security"] {
            let r = call(&mut s, "check", json!({ "kind": kind }));
            assert_eq!(r["result"]["isError"], false, "{kind}: {r}");
        }
        let r = call(&mut s, "check", json!({ "kind": "security" }));
        assert_eq!(r["result"]["structuredContent"]["status"], "ok", "{r}");
        std::fs::write(root.join("src/legado.rs"), "pub fn h(b: &[u8]) { let _ = md5::compute(b); }\n").unwrap();
        let r = call(&mut s, "check", json!({ "kind": "crypto" }));
        let got = &r["result"]["structuredContent"];
        assert_eq!(got["status"], "error", "{r}");
        assert_eq!(got["findings"][0]["code"], "RORS-SEC-030", "{r}");
        std::fs::remove_file(root.join("src/legado.rs")).unwrap();
        let r = call(&mut s, "check", json!({ "kind": "authz" }));
        assert!(r.to_string().contains("`kind` desconhecido"), "{r}");

        let r = call(&mut s, "slice_describe", json!({ "name": "orders" }));
        assert!(r["result"]["structuredContent"]["text"].as_str().unwrap().contains("`GET /orders`"), "{r}");
        let r = call(&mut s, "slice_describe", json!({ "name": "../x" }));
        assert_eq!(r["result"]["isError"], true, "{r}");

        let r = call(&mut s, "contracts_get", json!({}));
        assert!(r.to_string().contains("não tem `web/`"), "{r}");
        std::fs::create_dir_all(root.join("web/src/generated")).unwrap();
        std::fs::write(
            root.join("web/src/generated/contracts.ts"),
            "// GERADO\n\n/**\n * Um pedido.\n */\nexport interface Order {\n  id: number;\n}\n\nexport interface Product {\n  id: number;\n}\n",
        )
        .unwrap();
        let r = call(&mut s, "contracts_get", json!({ "name": "order" }));
        let got = &r["result"]["structuredContent"];
        assert_eq!(got["matches"], 1, "{r}");
        assert!(got["text"].as_str().unwrap().starts_with("/**\n * Um pedido."), "{r}");
        assert!(!got["text"].as_str().unwrap().contains("Product"), "{r}");
    }

    #[test]
    fn jobs_status_checks_its_arguments_before_running_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Server::without_audit(Some(dir.path().to_path_buf()), Profile::Read);
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "jobs_status", "arguments": { "failed": "sim" } } }),
        );
        assert!(r.to_string().contains("`failed` precisa ser true ou false"), "{r}");
    }

    #[test]
    fn disabled_tools_leave_the_list_and_are_denied_with_audit() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Server::new(Some(dir.path().to_path_buf()), Profile::Develop, true).with_disabled(vec!["explain"]);
        let r = rpc(&mut s, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let names: Vec<&str> =
            r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(!names.contains(&"explain"), "{names:?}");
        assert!(names.contains(&"docs_search"), "{names:?}");
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "explain", "arguments": { "code": "RORS-DB-001" } } }),
        );
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["structuredContent"]["code"], "RORS-AI-014", "{r}");
        let log = std::fs::read_to_string(dir.path().join(audit::AUDIT_PATH)).unwrap();
        let lines: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 1, "{log}");
        assert_eq!(lines[0]["tool"], "explain");
        assert_eq!(lines[0]["status"], "denied");
    }

    #[test]
    fn security_scan_reports_each_step_and_is_audited_before_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("web")).unwrap();
        std::fs::write(root.join("web/package.json"), "{}").unwrap();
        std::fs::write(root.join("web/pnpm-lock.yaml"), "").unwrap();
        let mut s = Server::new(Some(root.to_path_buf()), Profile::Read, true);
        let call = |s: &mut Server, args: Value| {
            rpc(
                s,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "security_scan", "arguments": args } }),
            )
        };
        // Sem rede e sem compilar: as ferramentas externas rodam (ou faltam), e o resultado delas
        // depende da máquina; o que importa aqui são as etapas e o motivo das puladas.
        let r = call(&mut s, json!({ "offline": true, "no_authz": true }));
        let got = &r["result"]["structuredContent"];
        assert_eq!(got["tool"], "rors security scan", "{r}");
        let steps: Vec<(&str, &str)> = got["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|st| (st["name"].as_str().unwrap(), st["status"].as_str().unwrap()))
            .collect();
        let names: Vec<&str> = steps.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["security", "crypto", "deny", "audit", "authz", "pnpm-audit"], "{r}");
        assert_eq!(steps[0].1, "passed", "{r}");
        assert_eq!(steps[4].1, "skipped", "{r}");
        assert_eq!(steps[5].1, "skipped", "{r}");
        assert!(["passed", "warning", "failed"].contains(&got["status"].as_str().unwrap()), "{r}");

        let r = call(&mut s, json!({ "offline": "sim" }));
        assert_eq!(r["result"]["isError"], true, "{r}");

        let log = std::fs::read_to_string(root.join(audit::AUDIT_PATH)).unwrap();
        let lines: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["tool"], "security_scan", "{log}");
        assert_eq!(lines[0]["status"], "started", "roda ferramentas externas: registra antes: {log}");
    }

    #[test]
    fn tool_calls_are_audited() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Server::new(Some(dir.path().to_path_buf()), Profile::Read, true);
        rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "db_migrate", "arguments": {} } }),
        );
        rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "explain", "arguments": { "code": "RORS-DB-001" } } }),
        );
        let log = std::fs::read_to_string(dir.path().join(audit::AUDIT_PATH)).unwrap();
        let lines: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3, "db_migrate registra a tentativa antes de rodar: {log}");
        assert_eq!(lines[0]["status"], "started");
        assert_eq!(lines[1]["status"], "denied");
        assert_eq!(lines[2]["tool"], "explain");
        assert_eq!(lines[2]["status"], "ok");
    }

    #[test]
    fn tools_with_effects_do_not_run_without_audit() {
        let dir = tempfile::tempdir().unwrap();
        // `.rors` como arquivo impede criar `.rors/ai/`.
        std::fs::write(dir.path().join(".rors"), "").unwrap();
        let mut s = Server::new(Some(dir.path().to_path_buf()), Profile::Develop, true);
        let r = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "generate",
            "arguments": { "kind": "migration", "name": "CreateX", "apply": true } } }),
        );
        assert_eq!(r["result"]["structuredContent"]["code"], "RORS-AI-009");
        let ok = rpc(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "explain",
            "arguments": { "code": "RORS-DB-001" } } }),
        );
        assert_eq!(ok["result"]["isError"], false, "consulta segue funcionando");
    }
}
