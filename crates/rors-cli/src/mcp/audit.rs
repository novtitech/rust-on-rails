//! Auditoria das chamadas do `rors mcp` em `.rors/ai/audit.jsonl` (docs/14 §14.7).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// Caminho do log de auditoria, relativo à raiz do projeto.
pub(crate) const AUDIT_PATH: &str = ".rors/ai/audit.jsonl";

/// Partes de nomes de argumento cujo valor nunca é registrado.
const SENSITIVE: &[&str] =
    &["password", "senha", "secret", "segredo", "token", "key", "credential", "authorization", "cookie", "url"];

/// Strings maiores que isto são truncadas no log.
const MAX_STRING: usize = 256;

/// Chaves registradas por objeto e tamanho máximo de cada nome.
const MAX_KEYS: usize = 50;
const MAX_KEY: usize = 64;

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() > max { format!("{}…", s.chars().take(max).collect::<String>()) } else { s.to_owned() }
}

/// Profundidade máxima registrada dos argumentos (o resto vira `"…"`).
const MAX_DEPTH: usize = 6;

/// Uma linha do log.
#[derive(Debug)]
pub(crate) struct Entry<'a> {
    pub(crate) client: &'a str,
    pub(crate) profile: &'a str,
    pub(crate) tool: &'a str,
    pub(crate) args: &'a Value,
    pub(crate) status: &'a str,
    pub(crate) millis: u128,
}

/// Destino do log; `None` quando a auditoria está desligada ou não há projeto.
#[derive(Debug)]
pub(crate) struct Audit {
    /// Raiz do projeto, se a auditoria estiver ligada.
    root: Option<PathBuf>,
}

impl Audit {
    pub(crate) fn new(root: Option<&Path>, enabled: bool) -> Self {
        Self { root: root.filter(|_| enabled).map(Path::to_path_buf) }
    }

    #[cfg(test)]
    pub(crate) fn disabled() -> Self {
        Self { root: None }
    }

    /// Acrescenta a linha (sem efeito com a auditoria desligada).
    ///
    /// # Errors
    ///
    /// Falha de escrita; quem chama decide se a chamada pode seguir.
    pub(crate) fn record(&self, entry: &Entry<'_>) -> std::io::Result<()> {
        let Some(root) = &self.root else { return Ok(()) };
        let ts =
            time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default();
        let line = json!({
            "ts": ts,
            "client": entry.client,
            "profile": entry.profile,
            "tool": entry.tool,
            "args": redact(entry.args, 0),
            "status": entry.status,
            "ms": entry.millis,
        });
        append(root, &line)
    }
}

fn append(root: &Path, line: &Value) -> std::io::Result<()> {
    // Confere antes e depois de criar a pasta: `.rors` versionado como link não desvia o log.
    let path = super::confined(root, AUDIT_PATH)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let path = super::confined(root, AUDIT_PATH)?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    let mut bytes = serde_json::to_vec(line)?;
    bytes.push(b'\n');
    // Uma escrita só por linha: chamadas concorrentes de dois servidores não se misturam.
    file.write_all(&bytes)
}

/// Copia `value` sem segredos: chaves sensíveis viram `"[redacted]"`, strings longas são
/// truncadas e estruturas muito profundas são cortadas.
pub(crate) fn redact(value: &Value, depth: usize) -> Value {
    if depth >= MAX_DEPTH {
        return Value::String("…".into());
    }
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map.iter().take(MAX_KEYS) {
                let k = &truncate(k, MAX_KEY);
                let lower = k.to_lowercase();
                let hidden = SENSITIVE.iter().any(|s| lower.contains(s));
                out.insert(k.clone(), if hidden { Value::String("[redacted]".into()) } else { redact(v, depth + 1) });
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().take(50).map(|v| redact(v, depth + 1)).collect()),
        Value::String(s) => Value::String(truncate(s, MAX_STRING)),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_hides_secrets_and_truncates() {
        let long = "x".repeat(1000);
        let args = json!({
            "name": "Product",
            "api_token": "abc",
            "nested": { "Password": "p", "database_url": "postgres://u:p@h/db", "ok": [1, 2] },
            "big": long,
        });
        let out = redact(&args, 0);
        assert_eq!(out["name"], "Product");
        assert_eq!(out["api_token"], "[redacted]");
        assert_eq!(out["nested"]["Password"], "[redacted]");
        assert_eq!(out["nested"]["database_url"], "[redacted]");
        assert_eq!(out["nested"]["ok"], json!([1, 2]));
        assert!(out["big"].as_str().unwrap().chars().count() <= MAX_STRING + 1);
        let mut deep = json!(1);
        for _ in 0..20 {
            deep = json!([deep]);
        }
        assert!(redact(&deep, 0).to_string().contains('…'));
    }

    #[test]
    fn entries_are_appended_one_per_line() {
        let dir = tempfile::tempdir().unwrap();
        let audit = Audit::new(Some(dir.path()), true);
        let args = json!({ "token": "segredo-ficticio" });
        for tool in ["explain", "verify"] {
            audit
                .record(&Entry { client: "teste", profile: "read", tool, args: &args, status: "ok", millis: 1 })
                .unwrap();
        }
        let text = std::fs::read_to_string(dir.path().join(AUDIT_PATH)).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["tool"], "verify");
        assert!(!text.contains("segredo-ficticio"));
        assert!(lines[0]["ts"].as_str().unwrap().ends_with('Z'));

        Audit::new(Some(dir.path()), false)
            .record(&Entry { client: "teste", profile: "read", tool: "explain", args: &args, status: "ok", millis: 1 })
            .unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join(AUDIT_PATH)).unwrap().lines().count(), 2);
    }
}
