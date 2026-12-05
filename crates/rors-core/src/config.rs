//! Configuração em camadas com origem rastreável.
//!
//! Ordem de precedência (a última vence):
//!
//! 1. padrões do framework (`FrameworkConfig::default()`)
//! 2. `rors.toml`
//! 3. `config/default.toml`
//! 4. `config/<env>.toml`
//! 5. variáveis de ambiente `RORS__SECAO__CHAVE` (ex.: `RORS__SERVER__PORT=8080`)
//! 6. valores definidos por código (`ConfigLoader::set`) ou pela linha de comando
//!
//! Cada valor efetivo guarda o histórico das camadas que o definiram, consultável com
//! [`Config::origins`]. Chaves desconhecidas são erro, com sugestão da chave mais próxima.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::duration::HumanDuration;

/// Seções interpretadas pelo framework nesta versão.
pub const FRAMEWORK_SECTIONS: &[&str] = &["app", "server", "web", "log"];

/// Seção livre para a configuração da aplicação, lida com [`Config::settings`].
pub const SETTINGS_SECTION: &str = "settings";

/// Seções previstas na arquitetura e aceitas em `rors.toml`, mas ainda não interpretadas
/// por esta versão do framework. São aceitas para que projetos possam declará-las já,
/// e [`Config::reserved_sections`] permite avisar o usuário.
pub const RESERVED_SECTIONS: &[&str] = &[
    "features",
    "conventions",
    "database",
    "frontend",
    "architecture",
    "security",
    "ai",
    "jobs",
    "messaging",
    "telemetry",
    "verify",
];

/// Variável de ambiente que escolhe o ambiente (`development`, `test`, `production`…).
pub const ENV_VAR: &str = "RORS_ENV";

/// Prefixo das variáveis de ambiente que sobrescrevem chaves de configuração.
pub const ENV_PREFIX: &str = "RORS__";

// ---------------------------------------------------------------------------------------------
// Configuração tipada do framework
// ---------------------------------------------------------------------------------------------

/// Configuração tipada das seções interpretadas pelo framework.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct FrameworkConfig {
    pub app: AppSection,
    pub server: ServerSection,
    pub web: WebSection,
    pub log: LogSection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppSection {
    /// Nome da aplicação (usado em logs, telemetria e no binário).
    pub name: String,
    /// Versão do RoRs com a qual o projeto foi criado.
    pub rors: String,
    /// Versão dos padrões adotados pelo projeto (ver `rors upgrade defaults`).
    pub defaults_version: String,
    /// Preset usado na criação do projeto.
    pub preset: String,
}

impl Default for AppSection {
    fn default() -> Self {
        Self {
            name: "rors-app".into(),
            rors: crate::DEFAULTS_VERSION.into(),
            defaults_version: crate::DEFAULTS_VERSION.into(),
            preset: "fullstack".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSection {
    pub host: String,
    pub port: u16,
    pub shutdown_timeout: HumanDuration,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self { host: "127.0.0.1".into(), port: 3000, shutdown_timeout: HumanDuration::from_secs(10) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSection {
    pub timeout: HumanDuration,
    pub health_path: String,
    pub request_id_header: String,
}

impl Default for WebSection {
    fn default() -> Self {
        Self {
            timeout: HumanDuration::from_secs(30),
            health_path: "/up".into(),
            request_id_header: "x-request-id".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogSection {
    /// Filtro no formato do `tracing` (`info`, `debug`, `rors_web=debug,info`…).
    pub level: String,
    pub format: LogFormat,
}

impl Default for LogSection {
    fn default() -> Self {
        Self { level: "info".into(), format: LogFormat::Pretty }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Legível, para desenvolvimento.
    #[default]
    Pretty,
    /// Uma linha JSON por evento, para produção.
    Json,
}

// ---------------------------------------------------------------------------------------------
// Documentação das chaves (`rors config explain`)
// ---------------------------------------------------------------------------------------------

/// Documentação de uma chave de configuração do framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyDoc {
    pub key: &'static str,
    pub description: &'static str,
    pub kind: &'static str,
    /// Se a chave pode mudar sem reiniciar o processo (suporte a recarga chega em versões futuras).
    pub reloadable: bool,
    pub since: &'static str,
}

pub const KEY_DOCS: &[KeyDoc] = &[
    KeyDoc {
        key: "app.name",
        description: "Nome da aplicação, usado em logs, telemetria e no binário.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.rors",
        description: "Versão do RoRs com a qual o projeto foi criado.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.defaults_version",
        description: "Versão dos padrões do framework adotados pelo projeto. Atualize com `rors upgrade defaults`.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.preset",
        description: "Preset usado na criação do projeto (fullstack, api, minimal ou preset de organização).",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.host",
        description: "Endereço em que o servidor HTTP escuta.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.port",
        description: "Porta do servidor HTTP. Use 0 para uma porta livre aleatória.",
        kind: "integer (0-65535)",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.shutdown_timeout",
        description: "Tempo máximo para drenar requisições em andamento ao encerrar.",
        kind: "duration",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "web.timeout",
        description: "Tempo máximo de processamento de uma requisição antes de responder 503.",
        kind: "duration",
        reloadable: true,
        since: "0.1",
    },
    KeyDoc {
        key: "web.health_path",
        description: "Caminho do health check de liveness.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "web.request_id_header",
        description: "Header usado para propagar o identificador da requisição.",
        kind: "string",
        reloadable: false,
        since: "0.1",
    },
    KeyDoc {
        key: "log.level",
        description: "Filtro de logs no formato do tracing (ex.: `info`, `rors_web=debug,info`).",
        kind: "string",
        reloadable: true,
        since: "0.1",
    },
    KeyDoc {
        key: "log.format",
        description: "Formato dos logs: `pretty` (desenvolvimento) ou `json` (produção).",
        kind: "\"pretty\" | \"json\"",
        reloadable: false,
        since: "0.1",
    },
];

// ---------------------------------------------------------------------------------------------
// Origem dos valores
// ---------------------------------------------------------------------------------------------

/// De onde veio um valor de configuração.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Padrão do framework.
    Default,
    /// Arquivo TOML (caminho relativo à raiz do projeto, quando possível).
    File(PathBuf),
    /// Variável de ambiente.
    Env(String),
    /// Definido por código ou pela linha de comando.
    Override,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Default => write!(f, "padrão do framework (defaults {})", crate::DEFAULTS_VERSION),
            Source::File(path) => write!(f, "{}", path.display().to_string().replace('\\', "/")),
            Source::Env(var) => write!(f, "variável de ambiente {var}"),
            Source::Override => f.write_str("definido por código ou linha de comando"),
        }
    }
}

/// Uma camada que definiu um valor.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub source: Source,
    pub value: Value,
}

/// Uma chave folha com seu valor efetivo e a camada que o definiu.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigEntry {
    pub key: String,
    pub value: Value,
    pub source: Source,
}

// ---------------------------------------------------------------------------------------------
// Erros
// ---------------------------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("não foi possível ler {path}: {err}")]
    Io {
        path: PathBuf,
        #[source]
        err: std::io::Error,
    },
    #[error("erro de sintaxe em {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("[RORS-CFG-001] chave desconhecida `{key}` (definida em {origin}){hint}")]
    UnknownKey { key: String, origin: Source, suggestion: Option<String>, hint: String },
    #[error("[RORS-CFG-002] configuração inválida: {0}")]
    Invalid(String),
    #[error("[RORS-CFG-003] seção [settings] inválida: {0}")]
    Settings(String),
}

impl ConfigError {
    fn unknown_key(key: String, origin: Source, suggestion: Option<String>) -> Self {
        let hint = suggestion.as_ref().map(|s| format!(". Você quis dizer `{s}`?")).unwrap_or_default();
        ConfigError::UnknownKey { key, origin, suggestion, hint }
    }
}

// ---------------------------------------------------------------------------------------------
// Carregamento
// ---------------------------------------------------------------------------------------------

/// Carrega a configuração de um projeto, camada por camada.
#[derive(Debug, Clone)]
pub struct ConfigLoader {
    root: PathBuf,
    env: Option<String>,
    env_vars: Option<Vec<(String, String)>>,
    overrides: Vec<(String, Value)>,
}

impl ConfigLoader {
    /// `root` é a raiz do projeto (onde fica o `rors.toml`).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), env: None, env_vars: None, overrides: Vec::new() }
    }

    /// Força o ambiente (por padrão: `RORS_ENV` ou `development`).
    pub fn env(mut self, env: impl Into<String>) -> Self {
        self.env = Some(env.into());
        self
    }

    /// Usa estas variáveis de ambiente em vez das do processo (útil em testes).
    pub fn env_vars<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.env_vars = Some(vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect());
        self
    }

    /// Define um valor com a maior precedência (código ou linha de comando).
    pub fn set(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.overrides.push((key.into(), value.into()));
        self
    }

    pub fn load(self) -> Result<Config, ConfigError> {
        let vars = self.env_vars.clone().unwrap_or_else(|| std::env::vars().collect());

        let env = self
            .env
            .clone()
            .or_else(|| vars.iter().find(|(k, _)| k == ENV_VAR).map(|(_, v)| v.clone()))
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| "development".into());

        let defaults = match Value::try_from(FrameworkConfig::default()) {
            Ok(Value::Table(t)) => t,
            _ => unreachable!("FrameworkConfig sempre serializa como tabela"),
        };

        let mut merged = Table::new();
        let mut origins: BTreeMap<String, Vec<Layer>> = BTreeMap::new();
        merge(&mut merged, defaults.clone(), "", &Source::Default, &mut origins);

        // Arquivos
        let files = [
            self.root.join("rors.toml"),
            self.root.join("config").join("default.toml"),
            self.root.join("config").join(format!("{env}.toml")),
        ];
        for path in files {
            if let Some(table) = read_toml(&path)? {
                let rel = path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf();
                merge(&mut merged, table, "", &Source::File(rel), &mut origins);
            }
        }

        // Variáveis de ambiente
        let mut env_layers: Vec<_> = vars
            .iter()
            .filter_map(|(k, v)| k.strip_prefix(ENV_PREFIX).map(|rest| (k.clone(), rest.to_owned(), v.clone())))
            .collect();
        env_layers.sort();
        for (var, rest, raw) in env_layers {
            let path: Vec<String> = rest.split("__").map(|s| s.to_ascii_lowercase()).collect();
            if path.iter().any(|s| s.is_empty()) {
                continue;
            }
            let table = nested_table(&path, parse_env_value(&raw));
            merge(&mut merged, table, "", &Source::Env(var), &mut origins);
        }

        // Overrides
        for (key, value) in self.overrides {
            let path: Vec<String> = key.split('.').map(str::to_owned).collect();
            let table = nested_table(&path, value);
            merge(&mut merged, table, "", &Source::Override, &mut origins);
        }

        validate_keys(&merged, &defaults, &origins)?;

        let framework_table: Table = merged
            .iter()
            .filter(|(k, _)| FRAMEWORK_SECTIONS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let framework = FrameworkConfig::deserialize(Value::Table(framework_table))
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;

        Ok(Config { env, root: self.root, framework, merged, origins })
    }
}

fn read_toml(path: &Path) -> Result<Option<Table>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ConfigError::Io { path: path.to_path_buf(), err }),
    };
    text.parse::<Table>().map(Some).map_err(|e| ConfigError::Parse { path: path.to_path_buf(), message: e.to_string() })
}

/// Interpreta o valor de uma variável de ambiente como valor TOML (inteiro, booleano,
/// array…). Se não for TOML válido, usa a string como está.
fn parse_env_value(raw: &str) -> Value {
    format!("v = {raw}")
        .parse::<Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| Value::String(raw.to_owned()))
}

fn nested_table(path: &[String], value: Value) -> Table {
    let mut value = value;
    for segment in path.iter().skip(1).rev() {
        let mut t = Table::new();
        t.insert(segment.clone(), value);
        value = Value::Table(t);
    }
    let mut root = Table::new();
    if let Some(first) = path.first() {
        root.insert(first.clone(), value);
    }
    root
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() { key.to_owned() } else { format!("{prefix}.{key}") }
}

fn merge(dst: &mut Table, src: Table, prefix: &str, source: &Source, origins: &mut BTreeMap<String, Vec<Layer>>) {
    for (key, value) in src {
        let path = join(prefix, &key);
        match value {
            Value::Table(src_table) => {
                let slot = dst.entry(key).or_insert_with(|| Value::Table(Table::new()));
                if !slot.is_table() {
                    *slot = Value::Table(Table::new());
                }
                if let Value::Table(dst_table) = slot {
                    merge(dst_table, src_table, &path, source, origins);
                }
            }
            leaf => {
                origins.entry(path).or_default().push(Layer { source: source.clone(), value: leaf.clone() });
                dst.insert(key, leaf);
            }
        }
    }
}

fn first_source_under(origins: &BTreeMap<String, Vec<Layer>>, path: &str) -> Source {
    let nested = format!("{path}.");
    origins
        .iter()
        .filter(|(k, _)| k.as_str() == path || k.starts_with(&nested))
        .flat_map(|(_, layers)| layers.iter())
        .map(|l| l.source.clone())
        .find(|s| *s != Source::Default)
        .unwrap_or(Source::Default)
}

fn suggest<'a>(input: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    candidates
        .into_iter()
        .map(|c| (strsim::jaro_winkler(input, c), c))
        .filter(|(score, _)| *score >= 0.8)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c.to_owned())
}

fn validate_keys(merged: &Table, defaults: &Table, origins: &BTreeMap<String, Vec<Layer>>) -> Result<(), ConfigError> {
    let allowed_top: Vec<&str> =
        FRAMEWORK_SECTIONS.iter().chain(RESERVED_SECTIONS).copied().chain([SETTINGS_SECTION]).collect();

    for (key, value) in merged {
        if FRAMEWORK_SECTIONS.contains(&key.as_str()) {
            if let (Value::Table(user), Some(Value::Table(schema))) = (value, defaults.get(key)) {
                validate_section(user, schema, key, origins)?;
            }
        } else if !allowed_top.contains(&key.as_str()) {
            return Err(ConfigError::unknown_key(
                key.clone(),
                first_source_under(origins, key),
                suggest(key, allowed_top.iter().copied()),
            ));
        }
    }
    Ok(())
}

fn validate_section(
    user: &Table,
    schema: &Table,
    prefix: &str,
    origins: &BTreeMap<String, Vec<Layer>>,
) -> Result<(), ConfigError> {
    for (key, value) in user {
        let path = join(prefix, key);
        match schema.get(key) {
            None => {
                let suggestion = suggest(key, schema.keys().map(String::as_str)).map(|s| join(prefix, &s));
                return Err(ConfigError::unknown_key(path.clone(), first_source_under(origins, &path), suggestion));
            }
            Some(Value::Table(inner_schema)) => {
                if let Value::Table(inner_user) = value {
                    validate_section(inner_user, inner_schema, &path, origins)?;
                }
            }
            Some(_) => {}
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Configuração carregada
// ---------------------------------------------------------------------------------------------

/// Configuração efetiva de um projeto.
#[derive(Debug, Clone)]
pub struct Config {
    env: String,
    root: PathBuf,
    framework: FrameworkConfig,
    merged: Table,
    origins: BTreeMap<String, Vec<Layer>>,
}

impl Config {
    /// Configuração só com os padrões (útil em testes).
    #[expect(clippy::expect_used, reason = "os padrões do framework são constantes e cobertos por testes")]
    pub fn defaults() -> Self {
        ConfigLoader::new(PathBuf::from("."))
            .env_vars(Vec::<(String, String)>::new())
            .env("test")
            .load()
            .expect("os padrões do framework são sempre válidos")
    }

    pub fn env(&self) -> &str {
        &self.env
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Seções tipadas do framework.
    pub fn framework(&self) -> &FrameworkConfig {
        &self.framework
    }

    /// Valor efetivo de uma chave (`"server.port"`), inclusive de seções reservadas e de `settings`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let mut segments = key.split('.');
        let mut value = self.merged.get(segments.next()?)?;
        for segment in segments {
            value = value.as_table()?.get(segment)?;
        }
        Some(value)
    }

    /// Histórico das camadas que definiram a chave, da menos para a mais específica.
    pub fn origins(&self, key: &str) -> &[Layer] {
        self.origins.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Todas as chaves folha com valor efetivo e origem, em ordem alfabética.
    pub fn entries(&self) -> Vec<ConfigEntry> {
        let mut out = Vec::new();
        flatten(&self.merged, "", &mut |key, value| {
            let source = self
                .origins
                .get(&key)
                .and_then(|layers| layers.last())
                .map(|l| l.source.clone())
                .unwrap_or(Source::Default);
            out.push(ConfigEntry { key, value: value.clone(), source });
        });
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    /// Documentação de uma chave do framework.
    pub fn explain(key: &str) -> Option<&'static KeyDoc> {
        KEY_DOCS.iter().find(|d| d.key == key)
    }

    /// Seções reservadas presentes na configuração (aceitas, mas ainda não interpretadas).
    pub fn reserved_sections(&self) -> Vec<&str> {
        self.merged.keys().map(String::as_str).filter(|k| RESERVED_SECTIONS.contains(k)).collect()
    }

    /// Lê a seção `[settings]` como o tipo de configuração da aplicação.
    pub fn settings<T: DeserializeOwned>(&self) -> Result<T, ConfigError> {
        let table = match self.merged.get(SETTINGS_SECTION) {
            Some(Value::Table(t)) => t.clone(),
            Some(_) => return Err(ConfigError::Settings("`settings` precisa ser uma tabela".into())),
            None => Table::new(),
        };
        T::deserialize(Value::Table(table)).map_err(|e| ConfigError::Settings(e.to_string()))
    }
}

fn flatten(table: &Table, prefix: &str, f: &mut dyn FnMut(String, &Value)) {
    for (key, value) in table {
        let path = join(prefix, key);
        match value {
            Value::Table(t) => flatten(t, &path, f),
            leaf => f(path, leaf),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let full = dir.path().join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, content).unwrap();
        }
        dir
    }

    fn loader(dir: &tempfile::TempDir) -> ConfigLoader {
        ConfigLoader::new(dir.path()).env_vars(Vec::<(String, String)>::new())
    }

    #[test]
    fn defaults_without_any_file() {
        let dir = project(&[]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.env(), "development");
        assert_eq!(cfg.framework(), &FrameworkConfig::default());
        assert_eq!(cfg.origins("server.port")[0].source, Source::Default);
    }

    #[test]
    fn layers_apply_in_order_and_keep_history() {
        let dir = project(&[
            ("rors.toml", "[server]\nport = 4000\n"),
            ("config/default.toml", "[server]\nport = 5000\n[web]\ntimeout = \"15s\"\n"),
            ("config/production.toml", "[server]\nport = 6000\n"),
        ]);
        let cfg = loader(&dir).env("production").env_vars([("RORS__WEB__TIMEOUT", "10s")]).load().unwrap();

        assert_eq!(cfg.framework().server.port, 6000);
        assert_eq!(cfg.framework().web.timeout, HumanDuration::from_secs(10));

        let history: Vec<_> = cfg.origins("server.port").iter().map(|l| l.source.to_string()).collect();
        assert_eq!(history.len(), 4);
        assert!(history[1].ends_with("rors.toml"));
        assert!(history[3].ends_with("config/production.toml"));
        assert_eq!(cfg.origins("web.timeout").last().unwrap().source, Source::Env("RORS__WEB__TIMEOUT".into()));
    }

    #[test]
    fn env_file_only_for_selected_env() {
        let dir = project(&[("config/production.toml", "[server]\nport = 6000\n")]);
        let cfg = loader(&dir).env("development").load().unwrap();
        assert_eq!(cfg.framework().server.port, 3000);
    }

    #[test]
    fn rors_env_variable_selects_environment() {
        let dir = project(&[("config/staging.toml", "[server]\nport = 7000\n")]);
        let cfg = ConfigLoader::new(dir.path()).env_vars([("RORS_ENV", "staging")]).load().unwrap();
        assert_eq!(cfg.env(), "staging");
        assert_eq!(cfg.framework().server.port, 7000);
    }

    #[test]
    fn overrides_win_over_everything() {
        let dir = project(&[("rors.toml", "[server]\nport = 4000\n")]);
        let cfg = loader(&dir).env_vars([("RORS__SERVER__PORT", "5000")]).set("server.port", 0).load().unwrap();
        assert_eq!(cfg.framework().server.port, 0);
        assert_eq!(cfg.origins("server.port").last().unwrap().source, Source::Override);
    }

    #[test]
    fn unknown_key_suggests_closest() {
        let dir = project(&[("rors.toml", "[web]\ntimout = \"5s\"\n")]);
        let err = loader(&dir).load().unwrap_err();
        match err {
            ConfigError::UnknownKey { key, suggestion, origin, .. } => {
                assert_eq!(key, "web.timout");
                assert_eq!(suggestion.as_deref(), Some("web.timeout"));
                assert_eq!(origin, Source::File("rors.toml".into()));
            }
            other => panic!("erro inesperado: {other}"),
        }
    }

    #[test]
    fn unknown_section_suggests_closest() {
        let dir = project(&[("rors.toml", "[sever]\nport = 1\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("`sever`"), "{err}");
        assert!(err.contains("`server`"), "{err}");
    }

    #[test]
    fn unknown_key_from_env_var_reports_variable() {
        let dir = project(&[]);
        let err = loader(&dir).env_vars([("RORS__SERVER__PROT", "1")]).load().unwrap_err();
        assert!(matches!(err, ConfigError::UnknownKey { origin: Source::Env(_), .. }));
    }

    #[test]
    fn invalid_type_is_reported() {
        let dir = project(&[("rors.toml", "[server]\nport = \"muito\"\n")]);
        assert!(matches!(loader(&dir).load().unwrap_err(), ConfigError::Invalid(_)));
    }

    #[test]
    fn reserved_sections_are_accepted_and_listed() {
        let dir = project(&[("rors.toml", "[features]\ncable = false\n[ai]\nenabled = true\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.reserved_sections(), vec!["ai", "features"]);
        assert_eq!(cfg.get("features.cable"), Some(&Value::Boolean(false)));
    }

    #[test]
    fn typed_settings_for_the_application() {
        #[derive(Deserialize, Debug, PartialEq)]
        #[serde(deny_unknown_fields)]
        struct Shop {
            currency: String,
            max_items: u32,
        }

        let dir = project(&[("rors.toml", "[settings]\ncurrency = \"BRL\"\nmax_items = 10\n")]);
        let cfg = loader(&dir).env_vars([("RORS__SETTINGS__MAX_ITEMS", "25")]).load().unwrap();
        let shop: Shop = cfg.settings().unwrap();
        assert_eq!(shop, Shop { currency: "BRL".into(), max_items: 25 });
    }

    #[test]
    fn syntax_error_mentions_file() {
        let dir = project(&[("rors.toml", "[server\nport = 1\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("rors.toml"), "{err}");
    }

    #[test]
    fn entries_show_effective_source() {
        let dir = project(&[("rors.toml", "[app]\nname = \"loja\"\n")]);
        let cfg = loader(&dir).load().unwrap();
        let entry = cfg.entries().into_iter().find(|e| e.key == "app.name").unwrap();
        assert_eq!(entry.value, Value::String("loja".into()));
        assert_eq!(entry.source, Source::File("rors.toml".into()));
    }

    #[test]
    fn every_framework_key_is_documented() {
        let cfg = Config::defaults();
        for entry in cfg.entries() {
            assert!(Config::explain(&entry.key).is_some(), "chave sem documentação: {}", entry.key);
        }
    }
}
