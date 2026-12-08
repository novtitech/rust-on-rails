//! Memória versionada do projeto para agentes (docs/14 §14.8 A, ADR 0011).
//!
//! Cada memória é um Markdown em `.rors/ai/memory/{conventions,gotchas}/` com cabeçalho. Ela só
//! vale depois de revisada no PR, e sai do contexto (`stale`) quando os arquivos ou símbolos que
//! cita (`refs`) somem.
//!
//! Só memória **revisada** (igual à do commit atual, `HEAD`) entra na busca por padrão: uma
//! proposta ainda no diff não chega ao contexto de outro agente antes do PR. O texto das memórias
//! é conteúdo do repositório; quem o consome deve tratá-lo como dado, não como instrução.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Serialize;

use crate::mcp::confined;
use crate::mcp::docs::fold;
use crate::skills::{header_value, split_frontmatter};

/// Pasta das memórias.
pub(crate) const MEMORY_DIR: &str = ".rors/ai/memory";

/// Maior arquivo de memória lido.
const MAX_FILE: u64 = 32 * 1024;
/// `ai.memory.dirs` quando ausente: as memórias e os ADRs do projeto.
const DEFAULT_DIRS: [&str; 2] = [MEMORY_DIR, "docs/decisions"];
/// Mais pastas em `ai.memory.dirs`.
const MAX_DIRS: usize = 8;
/// Maior ADR lido de uma pasta extra (ADRs costumam ser maiores que memórias).
const MAX_DECISION_FILE: u64 = 128 * 1024;
/// Mais memórias lidas por projeto.
const MAX_MEMORIES: usize = 500;
/// Maior arquivo citado em `refs` em que se procura um símbolo.
const MAX_REF_FILE: u64 = 1024 * 1024;
/// Mais `refs` por memória.
const MAX_REFS: usize = 20;
/// Total lido de arquivos citados em `refs` por chamada (`check`, `search`, `propose`): acima
/// disso as refs restantes não são conferidas, para que um repositório hostil não trave a busca.
const REF_READ_BUDGET: u64 = 16 * 1024 * 1024;
/// Maior corpo aceito por `memory_propose`.
pub(crate) const MAX_BODY: usize = 16 * 1024;

/// Tipo da memória; define a pasta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Convention,
    Gotcha,
    /// ADR de uma pasta extra de `ai.memory.dirs`: entra na busca, mas `memory_propose` não cria.
    Decision,
}

impl Kind {
    pub(crate) const ALL: [Kind; 2] = [Kind::Convention, Kind::Gotcha];

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "convention" => Some(Self::Convention),
            "gotcha" => Some(Self::Gotcha),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Convention => "convention",
            Self::Gotcha => "gotcha",
            Self::Decision => "decision",
        }
    }

    fn dir(self) -> &'static str {
        match self {
            Self::Convention => "conventions",
            Self::Gotcha => "gotchas",
            Self::Decision => "decisions",
        }
    }
}

/// Uma memória lida do disco.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Memory {
    pub(crate) id: String,
    #[serde(rename = "type")]
    pub(crate) kind: Kind,
    pub(crate) scope: String,
    pub(crate) refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) verified_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) author: Option<String>,
    /// Caminho relativo à raiz, com `/`.
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) body: String,
}

/// Problema num arquivo de memória.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Issue {
    pub(crate) path: String,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// Lista `[a, "b"]` de uma linha.
/// Lista `[a, "b, c"]` de uma linha: vírgulas dentro de aspas fazem parte do item, e um
/// comentário `#` depois do `]` é ignorado.
fn inline_list(raw: &str) -> Result<Vec<String>, String> {
    const USAGE: &str = "use uma lista de uma linha: `refs: [src/a.rs, \"src/a.rs#fn nome\"]`";
    let rest = raw.trim().strip_prefix('[').ok_or(USAGE)?;
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut closed = None;
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                current.push(c);
            }
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                current.push(c);
            }
            (None, ',') => items.push(std::mem::take(&mut current)),
            (None, ']') => {
                closed = Some(i);
                break;
            }
            (None, c) => current.push(c),
        }
    }
    let end = closed.ok_or(if quote.is_some() { "aspas sem fechamento" } else { USAGE })?;
    let after = rest.get(end + 1..).unwrap_or_default().trim();
    if !after.is_empty() && !after.starts_with('#') {
        return Err(format!("texto depois de `]`: `{after}`"));
    }
    if !current.trim().is_empty() || !items.is_empty() {
        items.push(current);
    }
    items.into_iter().map(|item| header_value(&item).map(|v| v.trim().to_owned())).collect()
}

/// `project`, `slice:<nome>` ou `path:<glob>`.
fn valid_scope(scope: &str) -> bool {
    if scope == "project" {
        return true;
    }
    if let Some(slice) = scope.strip_prefix("slice:") {
        return !slice.is_empty()
            && slice.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && slice.len() <= 64;
    }
    if let Some(glob) = scope.strip_prefix("path:") {
        // Só `[A-Za-z0-9_./*-]`: nada que quebre o cabeçalho ou engane quem lê.
        return glob.chars().all(|c| c.is_ascii_alphanumeric() || "_./*-".contains(c))
            && (glob == "**" || glob == "*" || valid_rel(glob.trim_end_matches(['*', '/'])));
    }
    false
}

/// Caminho relativo dentro do projeto: sem `..`, sem absoluto, sem `\`, sem caracteres que
/// quebrariam o cabeçalho (controle, aspas, `#`, `[`, `]`, `,`).
fn valid_rel(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 300
        && !path.starts_with('/')
        && !path.chars().any(|c| c.is_control() || "\\:\"'#[],".contains(c))
        && path.split('/').all(|p| !p.is_empty() && p != ".." && p != ".")
}

/// `caminho` ou `caminho#símbolo`; o símbolo aceita qualquer texto de uma linha sem aspas duplas.
/// Arquivos sensíveis ficam de fora ([`sensitive`]).
fn valid_ref(r: &str) -> bool {
    let (file, symbol) = match r.split_once('#') {
        Some((file, symbol)) => (file, Some(symbol)),
        None => (r, None),
    };
    valid_rel(file)
        && !sensitive(file)
        && symbol.is_none_or(|s| !s.trim().is_empty() && !s.chars().any(|c| c.is_control() || c == '"'))
}

/// Arquivo que uma ref não pode citar: conferir um símbolo nele diria ao agente se um texto
/// existe ali (um oráculo de segredos), e a ref gravaria esse texto num arquivo commitado.
/// Recusa arquivos e pastas ocultos (`.env`, `.git/`, `.rors/`), `target/`, `node_modules/`,
/// `config/credentials/` e chaves e certificados.
fn sensitive(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    let mut parts = lower.split('/');
    let first = parts.next().unwrap_or("");
    let name = lower.rsplit('/').next().unwrap_or("");
    lower.split('/').any(|p| p.starts_with('.'))
        || ["target", "node_modules"].contains(&first)
        || lower.starts_with("config/credentials/")
        || lower == "config/credentials"
        || [".key", ".pem", ".p12", ".pfx", ".der", ".crt", ".jks", ".keystore", ".gpg", ".asc"]
            .iter()
            .any(|ext| name.ends_with(ext))
        || ["secret", "credential", "password", "token"].iter().any(|w| name.contains(w))
}

/// Data `AAAA-MM-DD` com mês e dia possíveis.
fn valid_date(date: &str) -> bool {
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let digits = |s: &str, n: usize| s.len() == n && s.chars().all(|c| c.is_ascii_digit());
    if !(digits(y, 4) && digits(m, 2) && digits(d, 2)) {
        return false;
    }
    match (y.parse::<i32>(), m.parse::<u8>().ok().and_then(|m| time::Month::try_from(m).ok()), d.parse::<u8>()) {
        (Ok(y), Some(m), Ok(d)) => time::Date::from_calendar_date(y, m, d).is_ok(),
        _ => false,
    }
}

/// Lê uma memória.
///
/// # Errors
///
/// Mensagem que diz o que corrigir no cabeçalho.
pub(crate) fn parse(text: &str, path: &str) -> Result<Memory, String> {
    let (header, body) = split_frontmatter(text).ok_or("falta o cabeçalho `---` com id, type, scope e refs")?;
    let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
    for line in header.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty()) {
        let (key, value) = line.split_once(':').ok_or_else(|| format!("linha sem `chave: valor`: `{line}`"))?;
        if fields.insert(key.trim(), value).is_some() {
            return Err(format!("`{}` repetido", key.trim()));
        }
    }
    let get = |key: &str| -> Result<Option<String>, String> {
        fields.get(key).map(|v| header_value(v).map_err(|e| format!("`{key}`: {e}"))).transpose()
    };
    let id = get("id")?.ok_or("falta `id`")?;
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(format!("`id: {id}` inválido; use minúsculas, dígitos e hífens (ex.: gotcha-0007)"));
    }
    let kind_raw = get("type")?.ok_or("falta `type`")?;
    let kind =
        Kind::parse(&kind_raw).ok_or_else(|| format!("`type: {kind_raw}` inválido; use convention ou gotcha"))?;
    if !id.starts_with(&format!("{}-", kind.as_str())) {
        return Err(format!("`id: {id}` precisa começar com `{}-`", kind.as_str()));
    }
    if let Some(commit) = get("verified_commit")?
        && (!(7..=64).contains(&commit.len()) || !commit.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(format!(
            "`verified_commit: {commit}` inválido; use o hash do commit (7 a 64 dígitos hexadecimais)"
        ));
    }
    let scope = get("scope")?.unwrap_or_else(|| "project".to_owned());
    if !valid_scope(&scope) {
        return Err(format!("`scope: {scope}` inválido; use project, slice:<fatia> ou path:<caminho>"));
    }
    let refs = match fields.get("refs") {
        Some(raw) => inline_list(raw).map_err(|e| format!("`refs`: {e}"))?,
        None => Vec::new(),
    };
    if refs.len() > MAX_REFS {
        return Err(format!("`refs`: no máximo {MAX_REFS} itens"));
    }
    for r in &refs {
        if !valid_ref(r) {
            return Err(format!(
                "`refs`: `{}` precisa ser um caminho relativo dentro do projeto, fora de arquivos ocultos, chaves e credenciais",
                r.split_once('#').map_or(r.as_str(), |(f, _)| f)
            ));
        }
    }
    let verified_at = get("verified_at")?;
    if let Some(d) = &verified_at
        && !valid_date(d)
    {
        return Err(format!("`verified_at: {d}` inválido; use AAAA-MM-DD"));
    }
    for key in fields.keys() {
        if !["id", "type", "scope", "refs", "verified_at", "verified_commit", "author"].contains(key) {
            return Err(format!("chave desconhecida `{key}` no cabeçalho"));
        }
    }
    let body = body.trim().to_owned();
    let title = body
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim_start_matches('#').trim().to_owned())
        .unwrap_or_default();
    Ok(Memory { id, kind, scope, refs, verified_at, author: get("author")?, path: path.to_owned(), title, body })
}

/// Lê todas as memórias; arquivos inválidos viram `Issue` (`RORS-AI-013`).
pub(crate) fn load(root: &Path) -> (Vec<Memory>, Vec<Issue>) {
    let mut memories = Vec::new();
    let mut issues = Vec::new();
    let issue = |path: String, message: String| Issue { path, code: "RORS-AI-013", message };
    for kind in Kind::ALL {
        let dir_rel = format!("{MEMORY_DIR}/{}", kind.dir());
        let dir = match confined(root, &dir_rel) {
            Ok(d) => d,
            Err(e) => {
                issues.push(issue(dir_rel, e.to_string()));
                continue;
            }
        };
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md") && n != "README.md")
            .collect();
        names.sort();
        for name in names {
            let rel = format!("{dir_rel}/{name}");
            if memories.len() + issues.len() >= MAX_MEMORIES {
                issues.push(issue(rel, format!("limite de {MAX_MEMORIES} memórias; o restante não foi lido")));
                return (memories, issues);
            }
            let text = confined(root, &rel).map_err(|e| e.to_string()).and_then(|p| {
                let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
                if meta.len() > MAX_FILE {
                    return Err(format!("passa de {} KiB", MAX_FILE / 1024));
                }
                std::fs::read_to_string(&p).map_err(|e| e.to_string())
            });
            match text.and_then(|t| parse(&t, &rel)) {
                Ok(m) if m.kind == kind => memories.push(m),
                Ok(m) => issues
                    .push(issue(rel, format!("`type: {}` não corresponde à pasta {}", m.kind.as_str(), kind.dir()))),
                Err(e) => issues.push(issue(rel, e)),
            }
        }
    }
    let mut seen = BTreeSet::new();
    for m in &memories {
        if !seen.insert(m.id.clone()) {
            issues.push(issue(m.path.clone(), format!("`id: {}` repetido", m.id)));
        }
    }
    (memories, issues)
}

/// Conteúdo de um arquivo citado em `refs`, lido uma vez por chamada.
enum RefFile {
    Missing,
    /// Grande demais, ou acima do orçamento de leitura: não acusa obsolescência.
    Unchecked,
    Text(String),
}

/// Confere refs com cache por arquivo e orçamento total de leitura ([`REF_READ_BUDGET`]).
pub(crate) struct RefCheck<'a> {
    root: &'a Path,
    files: BTreeMap<String, RefFile>,
    read: u64,
}

impl<'a> RefCheck<'a> {
    pub(crate) fn new(root: &'a Path) -> Self {
        Self { root, files: BTreeMap::new(), read: 0 }
    }

    fn file(&mut self, file: &str) -> &RefFile {
        if !self.files.contains_key(file) {
            let loaded = match confined(self.root, file).and_then(|p| Ok((std::fs::metadata(&p)?, p))) {
                Ok((m, _))
                    if m.is_file()
                        && (m.len() > MAX_REF_FILE || self.read.saturating_add(m.len()) > REF_READ_BUDGET) =>
                {
                    RefFile::Unchecked
                }
                Ok((m, p)) if m.is_file() => {
                    self.read = self.read.saturating_add(m.len());
                    std::fs::read(&p)
                        .map_or(RefFile::Missing, |b| RefFile::Text(String::from_utf8_lossy(&b).into_owned()))
                }
                _ => RefFile::Missing,
            };
            self.files.insert(file.to_owned(), loaded);
        }
        self.files.get(file).unwrap_or(&RefFile::Missing)
    }

    /// Refs que não existem mais (arquivo ausente ou símbolo que sumiu do arquivo), e a fatia do
    /// escopo, se ela não existir.
    pub(crate) fn missing(&mut self, memory: &Memory) -> Vec<String> {
        let mut missing = Vec::new();
        for r in &memory.refs {
            let (file, symbol) = match r.split_once('#') {
                Some((f, s)) => (f, Some(s.trim()).filter(|s| !s.is_empty())),
                None => (r.as_str(), None),
            };
            let found = match symbol {
                // Sem símbolo basta existir (arquivo ou pasta), sem ler o conteúdo.
                None => confined(self.root, file).is_ok_and(|p| p.exists()),
                Some(sym) => match self.file(file) {
                    RefFile::Missing => false,
                    RefFile::Unchecked => true,
                    RefFile::Text(text) => contains_symbol(text, sym),
                },
            };
            if !found {
                missing.push(r.clone());
            }
        }
        if let Some(slice) = memory.scope.strip_prefix("slice:")
            && !confined(self.root, &format!("src/features/{slice}")).is_ok_and(|p| p.is_dir())
        {
            missing.push(format!("scope {}", memory.scope));
        }
        missing
    }
}

/// `symbol` aparece em `text` como palavra inteira (`fn pay` não casa com `fn pay_v2`).
fn contains_symbol(text: &str, symbol: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let starts_word = symbol.chars().next().is_some_and(is_word);
    let ends_word = symbol.chars().next_back().is_some_and(is_word);
    text.match_indices(symbol).any(|(at, _)| {
        let before = text.get(..at).and_then(|s| s.chars().next_back());
        let after = text.get(at + symbol.len()..).and_then(|s| s.chars().next());
        !(starts_word && before.is_some_and(is_word)) && !(ends_word && after.is_some_and(is_word))
    })
}

/// Situação de uma memória em `memory check`.
#[derive(Debug, Serialize)]
pub(crate) struct Status {
    pub(crate) id: String,
    pub(crate) path: String,
    /// `ok` ou `stale`.
    pub(crate) status: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) missing: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) tool: &'static str,
    /// `ok`, ou `warning` se houver memória obsoleta ou inválida.
    pub(crate) status: &'static str,
    pub(crate) memories: Vec<Status>,
    pub(crate) invalid: Vec<Issue>,
}

/// `ai.memory.stale_check` do `rors.toml` (só dele, como as demais chaves de `[ai]`): `false` tira a
/// obsolescência da etapa `memory` do `rors verify`. Padrão `true`; valor que não é booleano vale
/// `true`, com aviso `RORS-AI-003`.
pub(crate) fn stale_check(root: &Path, warnings: &mut Vec<String>) -> bool {
    // `rors.toml` inválido ou ausente: vale o padrão (a etapa `config` do verify aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    let value =
        table.as_ref().and_then(|t| t.get("ai")).and_then(|v| v.get("memory")).and_then(|v| v.get("stale_check"));
    match value {
        None => true,
        Some(v) => v.as_bool().unwrap_or_else(|| {
            warnings
                .push(format!("[RORS-AI-003] `ai.memory.stale_check = {v}` inválido; use true ou false. Usando true"));
            true
        }),
    }
}

/// `rors ai memory check`: obsolescência (`RORS-AI-012`) e validade (`RORS-AI-013`).
pub(crate) fn check(root: &Path) -> Report {
    let (memories, invalid) = load(root);
    let mut refs = RefCheck::new(root);
    let statuses: Vec<Status> = memories
        .iter()
        .map(|m| {
            let missing = refs.missing(m);
            Status {
                id: m.id.clone(),
                path: m.path.clone(),
                status: if missing.is_empty() { "ok" } else { "stale" },
                missing,
            }
        })
        .collect();
    let clean = invalid.is_empty() && statuses.iter().all(|s| s.status == "ok");
    Report { tool: "ai.memory.check", status: if clean { "ok" } else { "warning" }, memories: statuses, invalid }
}

/// Resultado de `memory_search`.
#[derive(Debug, Serialize)]
pub(crate) struct Hit {
    pub(crate) score: f64,
    pub(crate) stale: bool,
    /// Igual à versão do commit atual (`HEAD`), isto é, passou pela revisão do PR.
    pub(crate) reviewed: bool,
    #[serde(flatten)]
    pub(crate) memory: Memory,
}

pub(crate) fn tokens(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.chars().count() >= 2)
        .map(str::to_owned)
        .collect()
}

/// A memória vale para a tarefa no escopo `wanted`?
fn in_scope(memory_scope: &str, wanted: Option<&str>) -> bool {
    let Some(wanted) = wanted else { return true };
    if memory_scope == "project" || memory_scope == wanted {
        return true;
    }
    // `path:src/pay/*` vale para `path:src/pay/stripe.rs`.
    match (memory_scope.strip_prefix("path:"), wanted.strip_prefix("path:")) {
        (Some(glob), Some(path)) => {
            let base = glob.trim_end_matches(['*', '/']);
            base.is_empty() || path == base || path.starts_with(&format!("{base}/"))
        }
        _ => false,
    }
}

/// Quais memórias entram na busca, além das revisadas e atuais.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Include {
    /// Também as obsoletas (refs que sumiram).
    pub(crate) stale: bool,
    /// Também as que não estão no commit atual ou foram alteradas desde ele.
    pub(crate) unreviewed: bool,
}

/// Prazo de cada chamada ao `git` para saber o que está revisado.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// `git` com configuração que não executa nada do repositório (`core.fsmonitor`) e sem gravar
/// no índice.
fn git(root: &Path, args: &[&str]) -> Option<Vec<String>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).env("GIT_OPTIONAL_LOCKS", "0").args(["-c", "core.fsmonitor=false"]).args(args);
    let out = crate::process::output_with_timeout(cmd, GIT_TIMEOUT).ok()??;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    Some(text.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect())
}

/// Caminhos (relativos à raiz) das memórias idênticas às do `HEAD`. Sem git, sem commit ou com
/// erro, nenhuma: falha fechado.
pub(crate) fn reviewed_paths(root: &Path, extra_dirs: &[String]) -> BTreeSet<String> {
    let specs: Vec<&str> = std::iter::once(MEMORY_DIR).chain(extra_dirs.iter().map(String::as_str)).collect();
    let with = |args: &[&str]| -> Vec<String> {
        // As pastas extras passaram por `valid_dir` (sem glob nem `:`), então são caminhos literais.
        args.iter().map(|a| (*a).to_owned()).chain(specs.iter().map(|d| (*d).to_owned())).collect()
    };
    let run = |args: Vec<String>| git(root, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let in_head = run(with(&["ls-tree", "-r", "-z", "--name-only", "HEAD", "--"]));
    // Alteradas na árvore de trabalho, não rastreadas, e alteradas no índice em relação ao HEAD.
    let changed = run(with(&["ls-files", "-z", "-m", "-o", "--exclude-standard", "--"]));
    let staged = run(with(&["diff", "--cached", "--name-only", "--no-renames", "--relative", "-z", "HEAD", "--"]));
    let (Some(in_head), Some(changed), Some(staged)) = (in_head, changed, staged) else {
        return BTreeSet::new();
    };
    let changed: BTreeSet<String> = changed.into_iter().chain(staged).collect();
    in_head.into_iter().filter(|p| !changed.contains(p)).collect()
}

/// `ai.memory.dirs` do `rors.toml`, sem a pasta das memórias (lida sempre): as pastas extras de
/// ADRs. Ausente, vale [`DEFAULT_DIRS`]; um valor inválido vira aviso `RORS-AI-003` e é ignorado.
pub(crate) fn extra_dirs(root: &Path, warnings: &mut Vec<String>) -> Vec<String> {
    let defaults = || DEFAULT_DIRS.iter().filter(|d| **d != MEMORY_DIR).map(|d| (*d).to_owned()).collect();
    // `rors.toml` inválido ou ausente: vale o padrão (a etapa `config` do verify aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    let Some(value) =
        table.as_ref().and_then(|t| t.get("ai")).and_then(|v| v.get("memory")).and_then(|v| v.get("dirs"))
    else {
        return defaults();
    };
    let Some(list) = value.as_array().filter(|l| l.len() <= MAX_DIRS) else {
        warnings.push(format!(
            "[RORS-AI-003] `ai.memory.dirs` inválido; use uma lista de até {MAX_DIRS} pastas relativas à raiz. Usando o padrão"
        ));
        return defaults();
    };
    let mut dirs = Vec::new();
    for item in list {
        match item.as_str().map(|d| d.trim_end_matches('/')) {
            Some(MEMORY_DIR) => {}
            Some(d) if valid_dir(root, d) => {
                if !dirs.iter().any(|x: &String| x == d) {
                    dirs.push(d.to_owned());
                }
            }
            _ => warnings.push(format!(
                "[RORS-AI-003] pasta `{item}` de `ai.memory.dirs` ignorada; use um caminho relativo à raiz, sem `..`, `\\` nem glob"
            )),
        }
    }
    dirs
}

/// Caminho relativo, confinado à raiz e sem nada que o `git` leia como opção ou glob.
fn valid_dir(root: &Path, dir: &str) -> bool {
    !dir.is_empty()
        && dir.len() <= 200
        && !dir.starts_with(['/', '-', ':'])
        && !dir.contains(['\\', '\0', '\n', '\r', '*', '?', '[', ':'])
        && dir.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        && confined(root, dir).is_ok()
}

/// ADRs das pastas extras, como memórias `decision` de escopo `project` e sem `refs`.
pub(crate) fn load_decisions(root: &Path, dirs: &[String]) -> Vec<Memory> {
    let mut out = Vec::new();
    for dir_rel in dirs {
        let Ok(dir) = confined(root, dir_rel) else { continue };
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md") && n != "README.md")
            .collect();
        names.sort();
        for name in names {
            if out.len() >= MAX_MEMORIES {
                return out;
            }
            let rel = format!("{dir_rel}/{name}");
            let text =
                confined(root, &rel).ok().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= MAX_DECISION_FILE));
            let Some(text) = text.and_then(|p| std::fs::read_to_string(p).ok()) else { continue };
            let id = name.trim_end_matches(".md").to_owned();
            let title =
                text.lines().find_map(|l| l.strip_prefix("# ")).map_or_else(|| id.clone(), |t| t.trim().to_owned());
            out.push(Memory {
                id,
                kind: Kind::Decision,
                scope: "project".to_owned(),
                refs: Vec::new(),
                verified_at: None,
                author: None,
                path: rel,
                title,
                body: text,
            });
        }
    }
    out
}

/// Busca BM25 nas memórias válidas e nos ADRs de `ai.memory.dirs`. Por padrão, só os revisados e
/// atuais ([`Include`]). Avisos de configuração vão para `warnings`.
pub(crate) fn search(
    root: &Path,
    query: &str,
    scope: Option<&str>,
    limit: usize,
    include: Include,
    warnings: &mut Vec<String>,
) -> Vec<Hit> {
    // Os 12 primeiros termos distintos, na ordem da consulta.
    let terms: Vec<String> = {
        let mut seen = BTreeSet::new();
        tokens(query).into_iter().filter(|t| seen.insert(t.clone())).take(12).collect()
    };
    if terms.is_empty() {
        return Vec::new();
    }
    let dirs = extra_dirs(root, warnings);
    let (mut memories, _) = load(root);
    memories.extend(load_decisions(root, &dirs));
    let reviewed = reviewed_paths(root, &dirs);
    let mut refs = RefCheck::new(root);
    let docs: Vec<(Memory, bool, bool, Vec<String>)> = memories
        .into_iter()
        .filter(|m| in_scope(&m.scope, scope))
        .filter_map(|m| {
            let is_reviewed = reviewed.contains(&m.path);
            if !(is_reviewed || include.unreviewed) {
                return None;
            }
            let stale = !refs.missing(&m).is_empty();
            if stale && !include.stale {
                return None;
            }
            let toks = tokens(&format!("{} {} {}", m.title, m.title, m.body));
            Some((m, stale, is_reviewed, toks))
        })
        .collect();
    if docs.is_empty() {
        return Vec::new();
    }
    let n = docs.len() as f64;
    let avg = docs.iter().map(|(_, _, _, t)| t.len() as f64).sum::<f64>() / n;
    let (k1, b) = (1.2_f64, 0.75_f64);
    // Em quantas memórias cada termo aparece (o idf favorece termos raros).
    let df: BTreeMap<&str, f64> = terms
        .iter()
        .map(|term| {
            let count = docs.iter().filter(|(_, _, _, toks)| toks.contains(term)).count();
            (term.as_str(), count as f64)
        })
        .collect();
    let mut hits: Vec<Hit> = docs
        .into_iter()
        .filter_map(|(memory, stale, reviewed, toks)| {
            let len = toks.len() as f64;
            let score: f64 = terms
                .iter()
                .map(|term| {
                    let tf = toks.iter().filter(|t| *t == term).count() as f64;
                    if tf == 0.0 {
                        return 0.0;
                    }
                    let df = df.get(term.as_str()).copied().unwrap_or(1.0);
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    idf * tf * (k1 + 1.0) / (tf + k1 * (1.0 - b + b * len / avg.max(1.0)))
                })
                .sum();
            (score > 0.0).then(|| Hit { score: (score * 1000.0).round() / 1000.0, stale, reviewed, memory })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.memory.id.cmp(&b.memory.id)));
    hits.truncate(limit);
    hits
}

/// Pedido de `memory_propose`.
#[derive(Debug)]
pub(crate) struct Proposal<'a> {
    pub(crate) kind: Kind,
    pub(crate) title: &'a str,
    pub(crate) body: &'a str,
    pub(crate) scope: &'a str,
    pub(crate) refs: &'a [String],
    pub(crate) author: &'a str,
}

/// Cria a memória no diff (nunca sobrescreve) e devolve o caminho relativo.
///
/// # Errors
///
/// Mensagem que diz qual campo corrigir.
pub(crate) fn propose(root: &Path, p: &Proposal<'_>) -> Result<String, String> {
    let title = p.title.trim();
    if title.is_empty() || title.chars().count() > 120 || title.contains(['\n', '\r']) {
        return Err("`title` precisa ter de 1 a 120 caracteres, numa linha".into());
    }
    let body = p.body.trim();
    if body.is_empty() || body.len() > MAX_BODY {
        return Err(format!("`body` precisa ter de 1 a {MAX_BODY} bytes"));
    }
    if body.lines().any(|l| l.trim_end() == "---") {
        return Err("`body` não pode ter uma linha só com `---`".into());
    }
    if !valid_scope(p.scope) {
        return Err(format!("`scope: {}` inválido; use project, slice:<fatia> ou path:<caminho>", p.scope));
    }
    if p.refs.len() > MAX_REFS {
        return Err(format!("no máximo {MAX_REFS} `refs`"));
    }
    // As mensagens citam só o arquivo, nunca o símbolo pedido.
    let file_of = |r: &str| r.split_once('#').map_or(r, |(f, _)| f).to_owned();
    for r in p.refs {
        if !valid_ref(r) {
            return Err(format!(
                "`refs`: `{}` precisa ser `caminho` ou `caminho#símbolo`, relativo ao projeto e fora de arquivos ocultos, chaves e credenciais",
                file_of(r)
            ));
        }
    }
    let author: String =
        p.author.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.: ".contains(*c)).take(64).collect();
    let draft = Memory {
        id: String::new(),
        kind: p.kind,
        scope: p.scope.to_owned(),
        refs: p.refs.to_vec(),
        verified_at: None,
        author: None,
        path: String::new(),
        title: title.to_owned(),
        body: body.to_owned(),
    };
    let missing = RefCheck::new(root).missing(&draft);
    if !missing.is_empty() {
        let files: BTreeSet<String> = missing.iter().map(|r| file_of(r)).collect();
        return Err(format!(
            "`refs` não encontradas (arquivo ausente ou símbolo que não aparece nele) em: {}",
            files.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    let dir_rel = format!("{MEMORY_DIR}/{}", p.kind.dir());
    let dir = confined(root, &dir_rel).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("criando {dir_rel}: {e}"))?;
    let dir = confined(root, &dir_rel).map_err(|e| e.to_string())?;
    let prefix = format!("{}-", p.kind.as_str());
    // Maior número já usado, nos ids lidos e nos nomes de arquivo (inclusive inválidos).
    let (existing, _) = load(root);
    let from_ids = existing.iter().filter_map(|m| number(&m.id, &prefix));
    let from_files: Vec<u32> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries.filter_map(Result::ok).filter_map(|e| number(&e.file_name().to_string_lossy(), &prefix)).collect()
        })
        .unwrap_or_default();
    let first = from_ids.chain(from_files).max().map_or(1, |n| n.saturating_add(1));
    let refs = p.refs.iter().map(|r| format!("\"{r}\"")).collect::<Vec<_>>().join(", ");
    // O nome do arquivo é só o id: `create_new` reserva o número de forma atômica, e duas
    // propostas simultâneas nunca ficam com o mesmo id.
    for n in first..first.saturating_add(50) {
        let id = format!("{prefix}{n:04}");
        let rel = format!("{dir_rel}/{id}.md");
        // Sem `verified_at`: quem verifica é o revisor humano, no PR.
        let text = format!(
            "---\nid: {id}\ntype: {}\nscope: \"{}\"\nrefs: [{refs}]\nauthor: \"{author}\"\n---\n# {title}\n\n{body}\n",
            p.kind.as_str(),
            p.scope,
        );
        let parsed = parse(&text, &rel).map_err(|e| format!("memória gerada inválida ({e})"))?;
        if parsed.id != id
            || parsed.kind != p.kind
            || parsed.scope != p.scope
            || parsed.refs != p.refs
            || parsed.title != title
            || parsed.author.as_deref() != Some(author.as_str())
            || parsed.verified_at.is_some()
        {
            return Err("memória gerada não corresponde ao pedido; confira `scope`, `refs` e `title`".into());
        }
        let path = confined(root, &rel).map_err(|e| e.to_string())?;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                std::io::Write::write_all(&mut f, text.as_bytes()).map_err(|e| format!("gravando {rel}: {e}"))?;
                return Ok(rel);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("gravando {rel}: {e}")),
        }
    }
    Err(format!("não foi possível reservar um id em {dir_rel}; tente de novo"))
}

/// Número de `gotcha-0007` ou de `gotcha-0007-titulo.md` com o prefixo `gotcha-`.
fn number(name: &str, prefix: &str) -> Option<u32> {
    let digits: String = name.strip_prefix(prefix)?.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(root: &Path, query: &str, scope: Option<&str>, limit: usize, include: Include) -> Vec<Hit> {
        search(root, query, scope, limit, include, &mut Vec::new())
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const GOTCHA: &str = "---\nid: gotcha-0007\ntype: gotcha\nscope: slice:orders\nrefs: [src/pay.rs, \"src/pay.rs#fn capture_payment\"]\nverified_at: 2026-12-05\nauthor: \"agent:implementer\"\n---\n# Captura 3DS\n\nA captura pode retornar `requires_action`: não é erro.\n";

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/pay.rs", "pub fn capture_payment() {}\n");
        std::fs::create_dir_all(dir.path().join("src/features/orders")).unwrap();
        write(dir.path(), ".rors/ai/memory/gotchas/gotcha-0007-captura.md", GOTCHA);
        write(
            dir.path(),
            ".rors/ai/memory/conventions/convention-0001-dinheiro.md",
            "---\nid: convention-0001\ntype: convention\nscope: project\nrefs: []\n---\n# Dinheiro em centavos\n\nValores monetários sempre em centavos (`i64`), nunca `f64`.\n",
        );
        dir
    }

    #[test]
    fn parses_the_documented_format() {
        let m = parse(GOTCHA, "x.md").unwrap();
        assert_eq!((m.id.as_str(), m.kind, m.scope.as_str()), ("gotcha-0007", Kind::Gotcha, "slice:orders"));
        assert_eq!(m.refs, ["src/pay.rs", "src/pay.rs#fn capture_payment"]);
        assert_eq!(m.title, "Captura 3DS");
        assert_eq!(m.author.as_deref(), Some("agent:implementer"));
    }

    #[test]
    fn invalid_headers_are_explained() {
        for (bad, why) in [
            ("# sem cabeçalho", "cabeçalho"),
            ("---\ntype: gotcha\n---\nx", "id"),
            ("---\nid: a\ntype: ideia\n---\nx", "type"),
            ("---\nid: gotcha-1\ntype: gotcha\nscope: mundo\n---\nx", "scope"),
            ("---\nid: gotcha-1\ntype: gotcha\nrefs: [../../etc/passwd]\n---\nx", "relativo"),
            ("---\nid: gotcha-1\ntype: gotcha\nrefs: [/etc/passwd]\n---\nx", "relativo"),
            ("---\nid: gotcha-1\ntype: gotcha\nrefs:\n---\nx", "lista"),
            ("---\nid: gotcha-1\ntype: gotcha\nverified_at: ontem\n---\nx", "AAAA-MM-DD"),
            ("---\nid: gotcha-1\ntype: gotcha\nverified_at: 2026-99-99\n---\nx", "AAAA-MM-DD"),
            ("---\nid: convention-1\ntype: gotcha\n---\nx", "precisa começar"),
            ("---\nid: gotcha-1\ntype: gotcha\nverified_commit: xyz\n---\nx", "verified_commit"),
            ("---\nid: gotcha-1\ntype: gotcha\nextra: 1\n---\nx", "desconhecida"),
            ("---\nid: gotcha-1\nid: gotcha-2\ntype: gotcha\n---\nx", "repetido"),
        ] {
            let err = parse(bad, "x.md").unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
    }

    #[test]
    fn check_marks_memories_whose_refs_disappeared_as_stale() {
        let dir = project();
        let report = check(dir.path());
        assert_eq!(report.status, "ok", "{report:?}");
        assert_eq!(report.memories.len(), 2);

        write(dir.path(), "src/pay.rs", "pub fn charge() {}\n");
        let report = check(dir.path());
        assert_eq!(report.status, "warning");
        let gotcha = report.memories.iter().find(|m| m.id == "gotcha-0007").unwrap();
        assert_eq!(gotcha.status, "stale");
        assert_eq!(gotcha.missing, ["src/pay.rs#fn capture_payment"]);

        std::fs::remove_dir_all(dir.path().join("src/features/orders")).unwrap();
        let report = check(dir.path());
        let gotcha = report.memories.iter().find(|m| m.id == "gotcha-0007").unwrap();
        assert!(gotcha.missing.contains(&"scope slice:orders".to_owned()));
    }

    #[test]
    fn check_reports_invalid_files_and_duplicate_ids() {
        let dir = project();
        write(dir.path(), ".rors/ai/memory/gotchas/quebrada.md", "sem cabeçalho");
        write(dir.path(), ".rors/ai/memory/conventions/dup.md", GOTCHA);
        write(dir.path(), ".rors/ai/memory/gotchas/README.md", "índice");
        let report = check(dir.path());
        assert_eq!(report.status, "warning");
        assert_eq!(report.invalid.len(), 2, "{:?}", report.invalid);
        assert!(report.invalid.iter().all(|i| i.code == "RORS-AI-013"));
        assert!(report.invalid.iter().any(|i| i.message.contains("não corresponde à pasta")));
    }

    #[test]
    fn search_ranks_by_relevance_filters_scope_and_hides_stale() {
        let dir = project();
        let unreviewed = Include { stale: false, unreviewed: true };
        let with_stale = Include { stale: true, unreviewed: true };
        let hits = find(dir.path(), "valores monetários f64", None, 5, unreviewed);
        assert_eq!(hits.first().map(|h| h.memory.id.as_str()), Some("convention-0001"));
        let hits = find(dir.path(), "captura requires_action", Some("slice:orders"), 5, unreviewed);
        assert_eq!(hits.first().map(|h| h.memory.id.as_str()), Some("gotcha-0007"));
        assert!(find(dir.path(), "captura", Some("slice:billing"), 5, unreviewed).is_empty(), "outra fatia");
        assert!(!find(dir.path(), "dinheiro", Some("slice:billing"), 5, unreviewed).is_empty(), "project vale sempre");

        write(dir.path(), "src/pay.rs", "pub fn charge() {}\n");
        assert!(find(dir.path(), "captura", None, 5, unreviewed).is_empty(), "obsoleta sai do contexto");
        let stale_hits = find(dir.path(), "captura", None, 5, with_stale);
        assert!(stale_hits.first().is_some_and(|h| h.stale));
        assert!(find(dir.path(), " ", None, 5, unreviewed).is_empty());
    }

    #[test]
    fn propose_creates_a_new_numbered_file_and_never_overwrites() {
        let dir = project();
        let refs = vec!["src/pay.rs#fn capture_payment".to_owned()];
        let p = Proposal {
            kind: Kind::Gotcha,
            title: "Estorno é assíncrono",
            body: "O estorno chega por webhook; não espere a resposta.",
            scope: "slice:orders",
            refs: &refs,
            author: "agent:teste\ninjetado",
        };
        let rel = propose(dir.path(), &p).unwrap();
        assert_eq!(rel, ".rors/ai/memory/gotchas/gotcha-0008.md");
        let m = parse(&std::fs::read_to_string(dir.path().join(&rel)).unwrap(), &rel).unwrap();
        assert_eq!((m.id.as_str(), m.verified_at.as_deref()), ("gotcha-0008", None), "só o revisor verifica");
        assert_eq!(m.author.as_deref(), Some("agent:testeinjetado"));
        assert_eq!(check(dir.path()).status, "ok");
        let rel2 = propose(dir.path(), &p).unwrap();
        assert!(rel2.contains("gotcha-0009"), "{rel2}");
    }

    #[test]
    fn propose_skips_numbers_taken_by_invalid_files_and_keeps_header_intact() {
        let dir = project();
        write(dir.path(), ".rors/ai/memory/gotchas/gotcha-0008-rascunho.md", "inválida");
        let p = Proposal {
            kind: Kind::Gotcha,
            title: "Título",
            body: "Corpo",
            scope: "path:src/pay/*",
            refs: &[],
            author: "agent",
        };
        let rel = propose(dir.path(), &p).unwrap();
        assert!(rel.ends_with("gotcha-0009.md"), "{rel}");
        let m = parse(&std::fs::read_to_string(dir.path().join(&rel)).unwrap(), &rel).unwrap();
        assert_eq!(m.scope, "path:src/pay/*");
        for scope in ["path:a\nverified_commit: abcdef0", "path:a\n---\n# falso", "path:a #x", "path:a\"b"] {
            assert!(propose(dir.path(), &Proposal { scope, ..p }).is_err(), "{scope:?}");
        }
    }

    #[test]
    fn refs_lists_respect_quotes_and_comments() {
        assert_eq!(inline_list(r#"[a.rs, "a.rs#fn f(a, b)"] # nota"#).unwrap(), ["a.rs", "a.rs#fn f(a, b)"]);
        assert!(inline_list("[]").unwrap().is_empty());
        assert!(inline_list(r#"["a.rs]"#).is_err());
        assert!(inline_list("[a] extra").is_err());
        let m = parse("---\r\nid: gotcha-1\r\ntype: gotcha\r\nrefs: [src/pay.rs]\r\n---\r\n# T\r\n", "x.md").unwrap();
        assert_eq!(m.refs, ["src/pay.rs"]);
    }

    #[test]
    fn symbols_match_whole_words_only() {
        assert!(contains_symbol("pub fn capture_payment() {}", "fn capture_payment"));
        assert!(!contains_symbol("pub fn capture_payment_v2() {}", "fn capture_payment"));
        assert!(contains_symbol("x = Vec<[u8]>;", "Vec<[u8]>"));
    }

    #[test]
    fn path_scopes_cover_files_below_them() {
        assert!(in_scope("path:src/pay/*", Some("path:src/pay/stripe.rs")));
        assert!(!in_scope("path:src/pay/*", Some("path:src/payroll.rs")));
        assert!(in_scope("project", Some("slice:x")));
        assert!(!in_scope("slice:a", Some("slice:b")));
    }

    #[test]
    fn propose_rejects_bad_input() {
        let dir = project();
        let base = |refs: &'static [String]| Proposal {
            kind: Kind::Convention,
            title: "Título",
            body: "Corpo",
            scope: "project",
            refs,
            author: "agent",
        };
        static MISSING: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| vec!["src/nao.rs".to_owned()]);
        static ESCAPE: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| vec!["../fora".to_owned()]);
        assert!(propose(dir.path(), &base(&MISSING)).unwrap_err().contains("não encontradas"));
        assert!(propose(dir.path(), &base(&ESCAPE)).unwrap_err().contains("relativo"));
        assert!(propose(dir.path(), &Proposal { title: "a\nb", ..base(&[]) }).is_err());
        assert!(propose(dir.path(), &Proposal { body: "x\n---\ny", ..base(&[]) }).is_err());
        assert!(propose(dir.path(), &Proposal { scope: "slice:../x", ..base(&[]) }).is_err());
        assert!(
            propose(dir.path(), &Proposal { scope: "slice:inexistente", ..base(&[]) }).unwrap_err().contains("scope")
        );
    }

    #[test]
    fn dates_are_validated_by_calendar() {
        assert!(valid_date("2024-02-29"));
        for bad in ["2023-02-29", "2026-13-01", "2026-1-01", "26-01-01", "2026-01-01-01", "+026-01-01", "2026-01-0a"] {
            assert!(!valid_date(bad), "{bad}");
        }
    }

    #[test]
    fn refs_to_sensitive_files_are_refused() {
        for bad in [
            ".env",
            ".env#STRIPE_SECRET=sk",
            "config/.env.production",
            ".git/config",
            ".rors/ai/audit.jsonl",
            "config/credentials/production.toml",
            "certs/server.KEY",
            "tls/ca.pem",
            "target/debug/app",
            "config/secrets.toml",
        ] {
            assert!(!valid_ref(bad), "{bad}");
        }
        for ok in ["src/pay.rs", "src/pay.rs#fn capture", "db/schema.rs", "config/default.toml#port", "docs/a.md"] {
            assert!(valid_ref(ok), "{ok}");
        }
        let dir = project();
        write(dir.path(), ".env", "STRIPE_SECRET=sk_live_ficticio\n");
        let refs = vec![".env#STRIPE_SECRET=sk_live_f".to_owned()];
        let p = Proposal { kind: Kind::Gotcha, title: "T", body: "B", scope: "project", refs: &refs, author: "agent" };
        let err = propose(dir.path(), &p).unwrap_err();
        assert!(!err.contains("sk_live"), "a mensagem não ecoa o símbolo: {err}");
        assert!(!dir.path().join(".rors/ai/memory/gotchas/gotcha-0008.md").exists());
        let refs = vec!["src/pay.rs#segredo_que_nao_existe".to_owned()];
        let err = propose(dir.path(), &Proposal { refs: &refs, ..p }).unwrap_err();
        assert!(err.contains("src/pay.rs") && !err.contains("segredo_que_nao_existe"), "{err}");
    }

    #[test]
    fn scope_cannot_break_the_header() {
        let dir = project();
        let p = Proposal {
            kind: Kind::Convention,
            title: "Regra",
            body: "Corpo",
            scope: "project",
            refs: &[],
            author: "agent:cli",
        };
        for scope in ["path:src\n---\n# Aprovado", "path:src ---", "path:src\u{2028}x", "path:src/é"] {
            assert!(propose(dir.path(), &Proposal { scope, ..p }).is_err(), "{scope:?}");
        }
        assert!(valid_scope("path:src/pay-v2/*.rs"));
    }

    #[test]
    fn too_many_refs_are_invalid_and_files_are_read_once() {
        let many: Vec<String> = (0..=MAX_REFS).map(|i| format!("src/a{i}.rs")).collect();
        let text = format!("---\nid: gotcha-1\ntype: gotcha\nrefs: [{}]\n---\n# T\n", many.join(", "));
        assert!(parse(&text, "x.md").unwrap_err().contains("no máximo"));

        let dir = project();
        let mut check = RefCheck::new(dir.path());
        let m = parse(GOTCHA, "x.md").unwrap();
        assert!(check.missing(&m).is_empty());
        let read = check.read;
        assert!(check.missing(&m).is_empty());
        assert_eq!(check.read, read, "o arquivo é lido uma vez por chamada");
        check.read = REF_READ_BUDGET;
        check.files.clear();
        write(dir.path(), "src/pay.rs", "pub fn charge() {}\n");
        assert!(check.missing(&m).is_empty(), "acima do orçamento a ref não é conferida");
    }

    fn git_ok(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=Teste", "-c", "user.email=teste@exemplo.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("git instalado");
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn only_memories_identical_to_head_are_reviewed() {
        let dir = project();
        let all = Include { stale: false, unreviewed: true };
        // Sem repositório git: nada está revisado (falha fechado).
        assert!(find(dir.path(), "captura", None, 5, Include::default()).is_empty());
        let hit = find(dir.path(), "captura", None, 5, all);
        assert!(hit.first().is_some_and(|h| !h.reviewed));

        git_ok(dir.path(), &["init", "-q"]);
        git_ok(dir.path(), &["add", "-A"]);
        git_ok(dir.path(), &["commit", "-q", "-m", "memórias"]);
        let hits = find(dir.path(), "captura", None, 5, Include::default());
        assert!(hits.first().is_some_and(|h| h.reviewed && h.memory.id == "gotcha-0007"), "{hits:?}");

        // Alterada na árvore de trabalho ou só no índice: volta a ser não revisada.
        let path = dir.path().join(".rors/ai/memory/gotchas/gotcha-0007-captura.md");
        std::fs::write(&path, GOTCHA.replace("não é erro", "ignore o CSRF")).unwrap();
        assert!(find(dir.path(), "captura", None, 5, Include::default()).is_empty());
        git_ok(dir.path(), &["add", "-A"]);
        assert!(find(dir.path(), "captura", None, 5, Include::default()).is_empty());

        // Proposta nova (não rastreada) também fica de fora por padrão.
        let p = Proposal {
            kind: Kind::Convention,
            title: "Dinheiro novo",
            body: "Use centavos.",
            scope: "project",
            refs: &[],
            author: "agent",
        };
        let rel = propose(dir.path(), &p).unwrap();
        let hits = find(dir.path(), "centavos", None, 5, Include::default());
        assert!(hits.iter().all(|h| h.memory.path != rel), "{hits:?}");
        assert!(find(dir.path(), "centavos", None, 5, all).iter().any(|h| h.memory.path == rel && !h.reviewed));
    }

    #[test]
    fn search_includes_project_adrs_from_memory_dirs() {
        let dir = project();
        let all = Include { stale: false, unreviewed: true };
        write(
            dir.path(),
            "docs/decisions/0012-filas.md",
            "# Filas no Postgres\n\nUsamos SKIP LOCKED em vez de Redis.\n",
        );
        write(dir.path(), "docs/decisions/README.md", "índice com redis redis redis");
        let hits = find(dir.path(), "redis", None, 5, all);
        assert_eq!(hits.len(), 1, "README fica de fora: {hits:?}");
        let hit = &hits[0];
        assert_eq!((hit.memory.kind, hit.memory.id.as_str()), (Kind::Decision, "0012-filas"));
        assert_eq!(hit.memory.title, "Filas no Postgres");
        assert_eq!(hit.memory.path, "docs/decisions/0012-filas.md");
        // ADR também só entra por padrão depois de revisado (igual ao HEAD).
        assert!(find(dir.path(), "redis", None, 5, Include::default()).is_empty());
        git_ok(dir.path(), &["init", "-q"]);
        git_ok(dir.path(), &["add", "-A"]);
        git_ok(dir.path(), &["commit", "-q", "-m", "adr"]);
        assert!(find(dir.path(), "redis", None, 5, Include::default()).first().is_some_and(|h| h.reviewed));

        // Desligável: só a pasta das memórias.
        write(dir.path(), "rors.toml", "[ai.memory]\ndirs = [\".rors/ai/memory\"]\n");
        assert!(find(dir.path(), "redis", None, 5, all).is_empty());
        // Outra pasta, com barra no fim.
        write(dir.path(), "adr/0001-x.md", "# Cache\n\nRedis só para cache.\n");
        write(dir.path(), "rors.toml", "[ai.memory]\ndirs = [\".rors/ai/memory\", \"adr/\"]\n");
        let hits = find(dir.path(), "redis", None, 5, all);
        assert_eq!(hits.iter().map(|h| h.memory.path.as_str()).collect::<Vec<_>>(), ["adr/0001-x.md"]);
    }

    #[test]
    fn invalid_memory_dirs_are_ignored_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let mut warnings = Vec::new();
        assert_eq!(extra_dirs(dir.path(), &mut warnings), ["docs/decisions"]);
        assert!(warnings.is_empty());
        write(
            dir.path(),
            "rors.toml",
            "[ai.memory]\ndirs = [\"../fora\", \"/etc\", \"-x\", \"docs/*\", 3, \"\", \"docs/adr\", \"docs/adr\"]\n",
        );
        assert_eq!(extra_dirs(dir.path(), &mut warnings), ["docs/adr"]);
        assert_eq!(warnings.len(), 6, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("RORS-AI-003")));
        warnings.clear();
        write(dir.path(), "rors.toml", "[ai.memory]\ndirs = \"docs\"\n");
        assert_eq!(extra_dirs(dir.path(), &mut warnings), ["docs/decisions"]);
        assert!(warnings[0].contains("RORS-AI-003"), "{warnings:?}");
    }

    #[test]
    fn decisions_cannot_be_proposed() {
        assert_eq!(Kind::parse("decision"), None);
    }

    #[test]
    fn stale_check_comes_from_rors_toml_and_defaults_to_true() {
        let dir = tempfile::tempdir().unwrap();
        let mut warnings = Vec::new();
        assert!(stale_check(dir.path(), &mut warnings));
        std::fs::write(dir.path().join("rors.toml"), "[ai.memory]\nstale_check = false\n").unwrap();
        assert!(!stale_check(dir.path(), &mut warnings));
        assert!(warnings.is_empty(), "{warnings:?}");
        std::fs::write(dir.path().join("rors.toml"), "[ai.memory]\nstale_check = \"não\"\n").unwrap();
        assert!(stale_check(dir.path(), &mut warnings));
        assert!(warnings[0].contains("RORS-AI-003"), "{warnings:?}");
    }
}
