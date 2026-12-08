//! Skills para agentes de IA (formato Agent Skills: pasta com `SKILL.md`), docs/14 §14.6.
//!
//! As oficiais vêm embutidas no binário, versionadas com o framework. O projeto as
//! personaliza em `.rors/ai/skills/<nome>/SKILL.md`: mesmo nome substitui a oficial, nome novo
//! acrescenta. `rors new` e `rors ai sync` instalam o conjunto efetivo em `.claude/skills/`, e o
//! `rors mcp` as oferece como prompts.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::mcp::confined;

/// Skills oficiais: (nome, conteúdo do `SKILL.md`).
const OFFICIAL: &[(&str, &str)] = &[
    ("rors-api", include_str!("skills/rors-api.md")),
    ("rors-auth-policy", include_str!("skills/rors-auth-policy.md")),
    ("rors-crud", include_str!("skills/rors-crud.md")),
    ("rors-debug", include_str!("skills/rors-debug.md")),
    ("rors-feature", include_str!("skills/rors-feature.md")),
    ("rors-fix-test", include_str!("skills/rors-fix-test.md")),
    ("rors-i18n", include_str!("skills/rors-i18n.md")),
    ("rors-job", include_str!("skills/rors-job.md")),
    ("rors-migration", include_str!("skills/rors-migration.md")),
    ("rors-page", include_str!("skills/rors-page.md")),
    ("rors-performance", include_str!("skills/rors-performance.md")),
    ("rors-review", include_str!("skills/rors-review.md")),
    ("rors-security-review", include_str!("skills/rors-security-review.md")),
];

/// Pasta das skills do projeto.
pub(crate) const PROJECT_DIR: &str = ".rors/ai/skills";
/// Pasta onde as skills são instaladas para os agentes (adaptador do Claude Code).
pub(crate) const INSTALL_DIR: &str = ".claude/skills";

/// Maior `SKILL.md` aceito do projeto.
const MAX_SKILL: u64 = 64 * 1024;
/// Mais skills de projeto lidas.
const MAX_PROJECT_SKILLS: usize = 100;

/// De onde veio a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Origin {
    Framework,
    Project,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Skill {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) origin: Origin,
    /// `extends: <skill>` do cabeçalho: esta skill complementa outra em vez de existir sozinha.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) extends: Option<String>,
    /// As skills do projeto anexadas ao fim desta (`extends`), na ordem do nome.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) extended_by: Vec<String>,
    /// Conteúdo completo do `SKILL.md`, com o cabeçalho.
    #[serde(skip)]
    pub(crate) text: String,
}

impl Skill {
    /// Corpo sem o cabeçalho YAML.
    pub(crate) fn body(&self) -> &str {
        split_frontmatter(&self.text).map_or(self.text.as_str(), |(_, body)| body).trim_start()
    }
}

/// Separa o cabeçalho (entre linhas que são exatamente `---`) do corpo. Aceita BOM e CRLF.
pub(crate) fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    if lines.next()?.trim_end_matches(['\r', '\n']) != "---" {
        return None;
    }
    let header_start = text.find('\n')? + 1;
    let mut offset = header_start;
    for line in lines {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some((text.get(header_start..offset)?, text.get(offset + line.len()..)?));
        }
        offset += line.len();
    }
    None
}

/// Valor de uma linha `chave: valor` do cabeçalho: uma linha só, aspas opcionais (um par),
/// comentário `#` só fora de aspas.
pub(crate) fn header_value(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.starts_with(['>', '|', '[', '{']) {
        return Err("use um valor de uma linha só (sem `>`, `|`, listas ou mapas)".into());
    }
    for quote in ['"', '\''] {
        if let Some(rest) = raw.strip_prefix(quote) {
            let (inner, after) = rest.split_once(quote).ok_or("aspas sem fechamento")?;
            let after = after.trim();
            if !after.is_empty() && !after.starts_with('#') {
                return Err(format!("texto depois das aspas: `{after}`"));
            }
            return Ok(inner.to_owned());
        }
    }
    Ok(raw.split_once(" #").map_or(raw, |(v, _)| v).trim().to_owned())
}

/// Nome válido no formato Agent Skills: minúsculas, dígitos e hífens, até 64 caracteres.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

/// Lê `name` e `description` do cabeçalho.
///
/// # Errors
///
/// Mensagem que diz o que falta no cabeçalho.
pub(crate) fn parse(text: &str, origin: Origin) -> Result<Skill, String> {
    let (header, _) = split_frontmatter(text).ok_or("falta o cabeçalho `---` com `name` e `description`")?;
    let field = |key: &str| -> Result<Option<String>, String> {
        let raw = header.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix(':'));
        raw.map(|r| header_value(r).map_err(|e| format!("`{key}`: {e}"))).transpose()
    };
    let name = field("name")?.ok_or("falta `name` no cabeçalho")?;
    if !valid_name(&name) {
        return Err(format!("`name: {name}` inválido; use minúsculas, dígitos e hífens (até 64)"));
    }
    let description = field("description")?.filter(|d| !d.is_empty()).ok_or("falta `description` no cabeçalho")?;
    if description.chars().count() > 1024 {
        return Err("`description` passa de 1024 caracteres".into());
    }
    let extends = field("extends")?.filter(|e| !e.is_empty());
    if let Some(base) = extends.as_deref().filter(|b| !valid_name(b)) {
        return Err(format!("`extends: {base}` inválido; use o nome de uma skill"));
    }
    Ok(Skill { name, description, origin, extends, extended_by: Vec::new(), text: text.to_owned() })
}

/// As skills oficiais desta versão.
pub(crate) fn official() -> Vec<Skill> {
    OFFICIAL.iter().filter_map(|(name, text)| parse(text, Origin::Framework).ok().filter(|s| s.name == *name)).collect()
}

/// Skills do projeto em `.rors/ai/skills/`; inválidas ficam de fora com aviso `RORS-AI-011`.
pub(crate) fn project(root: &Path) -> (Vec<Skill>, Vec<String>) {
    let mut skills = Vec::new();
    let mut warnings = Vec::new();
    let Ok(dir) = confined(root, PROJECT_DIR) else {
        warnings.push(format!("[RORS-AI-011] {PROJECT_DIR} é um link simbólico; skills do projeto ignoradas"));
        return (skills, warnings);
    };
    let Ok(entries) = std::fs::read_dir(&dir) else { return (skills, warnings) };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        // Arquivos soltos (README.md, .DS_Store) não são skills. Links seguem adiante e são
        // recusados com aviso por `confined`.
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        match entry.file_name().into_string() {
            Ok(name) => names.push(name),
            Err(raw) => {
                warnings.push(format!("[RORS-AI-011] {PROJECT_DIR}/{raw:?}: nome fora do UTF-8; skill ignorada"))
            }
        }
    }
    names.sort();
    if names.len() > MAX_PROJECT_SKILLS {
        warnings.push(format!(
            "[RORS-AI-011] {PROJECT_DIR} tem {} pastas; só as {MAX_PROJECT_SKILLS} primeiras (ordem alfabética) são lidas",
            names.len()
        ));
    }
    for name in names.into_iter().take(MAX_PROJECT_SKILLS) {
        let rel = format!("{PROJECT_DIR}/{name}/SKILL.md");
        let mut warn = |why: String| warnings.push(format!("[RORS-AI-011] {rel}: {why}; skill ignorada"));
        if !valid_name(&name) {
            warn("nome de pasta inválido (use minúsculas, dígitos e hífens)".into());
            continue;
        }
        let path = match confined(root, &rel) {
            Ok(p) => p,
            Err(e) => {
                warn(e.to_string());
                continue;
            }
        };
        match std::fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() <= MAX_SKILL => {}
            Ok(m) if m.is_file() => {
                warn(format!("passa de {} KiB", MAX_SKILL / 1024));
                continue;
            }
            _ => {
                warn("SKILL.md não encontrado".into());
                continue;
            }
        }
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| parse(&t, Origin::Project)) {
            Ok(skill) if skill.name == name => skills.push(skill),
            Ok(skill) => warn(format!("`name: {}` difere da pasta `{name}`", skill.name)),
            Err(e) => warn(e),
        }
    }
    (skills, warnings)
}

/// Oficiais e do projeto, em ordem de nome; a do projeto vence. Uma skill do projeto com
/// `extends` é anexada ao fim da skill citada (que fica com o nome, a descrição e a origem
/// dela) e não aparece sozinha. Inclui as desligadas.
fn available(root: Option<&Path>) -> (Vec<Skill>, Vec<String>) {
    let mut skills = official();
    let mut warnings = Vec::new();
    let mut extensions = Vec::new();
    if let Some(root) = root {
        let (local, w) = project(root);
        warnings = w;
        for skill in local {
            // Mesmo nome com `extends` do próprio nome: complementa a oficial em vez de trocá-la.
            if skill.extends.is_some() {
                extensions.push(skill);
                continue;
            }
            skills.retain(|s| s.name != skill.name);
            skills.push(skill);
        }
    }
    for ext in extensions {
        let base_name = ext.extends.clone().unwrap_or_default();
        let Some(base) = skills.iter_mut().find(|s| s.name == base_name) else {
            warnings.push(format!(
                "[RORS-AI-011] {PROJECT_DIR}/{}/SKILL.md: `extends: {base_name}` cita uma skill que não existe \
                 (ou que também usa `extends`); skill ignorada",
                ext.name
            ));
            continue;
        };
        base.text = format!(
            "{}\n\n## Complemento do projeto: {}\n\n{}\n",
            base.text.trim_end(),
            ext.name,
            ext.body().trim_end()
        );
        base.extended_by.push(ext.name);
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    (skills, warnings)
}

/// Nomes de `ai.skills.disable` no `rors.toml` que existem em `skills`; o resto vira aviso
/// `RORS-AI-003`. Como as demais chaves de `[ai]`, só o `rors.toml` conta.
fn disabled(root: &Path, skills: &[Skill], warnings: &mut Vec<String>) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join("rors.toml")) else { return Vec::new() };
    // `rors.toml` inválido já é apontado por quem o lê (o `rors mcp`, o app).
    let Ok(table) = text.parse::<toml::Table>() else { return Vec::new() };
    let Some(value) = table.get("ai").and_then(|v| v.get("skills")).and_then(|v| v.get("disable")) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        warnings.push(format!(
            "[RORS-AI-003] `ai.skills.disable = {value}` inválido; use uma lista de nomes de skill \
             (ex.: [\"rors-page\"]). Nenhuma skill foi desligada"
        ));
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        match item.as_str().filter(|n| skills.iter().any(|s| s.name == *n)) {
            Some(name) if !out.iter().any(|n| n == name) => out.push(name.to_owned()),
            Some(_) => {}
            None => {
                let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
                warnings.push(format!(
                    "[RORS-AI-003] `ai.skills.disable` cita {item}, que não é uma skill do projeto nem do framework; \
                     nada foi desligado por ele. Skills: {}",
                    names.join(", ")
                ));
            }
        }
    }
    out
}

/// Conjunto efetivo: oficiais e do projeto, em ordem de nome (a do projeto vence), menos as
/// desligadas em `ai.skills.disable`.
pub(crate) fn effective(root: Option<&Path>) -> (Vec<Skill>, Vec<String>) {
    let (mut skills, mut warnings) = available(root);
    if let Some(root) = root {
        let off = disabled(root, &skills, &mut warnings);
        skills.retain(|s| !off.contains(&s.name));
    }
    (skills, warnings)
}

/// O que `rors ai sync` fez com cada arquivo.
#[derive(Debug, Serialize)]
pub(crate) struct Synced {
    pub(crate) path: String,
    /// `create`, `update`, `unchanged`, `remove` (skill desligada) ou `skipped` (alterado
    /// localmente, sem `--force`).
    pub(crate) action: &'static str,
    pub(crate) origin: Origin,
}

/// Registro do que o `rors ai sync` instalou (caminho → hash do conteúdo), para distinguir
/// uma cópia antiga nossa (atualizável) de uma edição à mão (mantida). Versionado com o projeto.
pub(crate) const LOCK_PATH: &str = ".rors/ai/skills.lock";

/// Conteúdo com fins de linha normalizados: o checkout no Windows (CRLF) não é edição.
fn normalized(text: &str) -> String {
    text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n")
}

/// FNV-1a de 64 bits: só detecta mudança, não é uso criptográfico.
fn fingerprint(text: &str) -> String {
    let hash = normalized(text)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

fn read_lock(root: &Path, warnings: &mut Vec<String>) -> BTreeMap<String, String> {
    let Ok(path) = confined(root, LOCK_PATH) else {
        warnings.push(format!("[RORS-AI-011] {LOCK_PATH} é um link simbólico; ignorado"));
        return BTreeMap::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else { return BTreeMap::new() };
    serde_json::from_str::<Lock>(&text).map(|l| l.installed).unwrap_or_else(|_| {
        warnings.push(format!("[RORS-AI-011] {LOCK_PATH} ilegível; arquivos instalados diferentes ficam mantidos"));
        BTreeMap::new()
    })
}

#[derive(Debug, Default, Serialize, serde::Deserialize)]
struct Lock {
    installed: BTreeMap<String, String>,
}

/// Grava `text` em `rel`, sem seguir links (conferido antes e depois de criar as pastas).
fn write_confined(root: &Path, rel: &str, text: &str) -> Result<()> {
    let path = confined(root, rel).with_context(|| format!("gravando {rel}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("criando {}", parent.display()))?;
    }
    let path = confined(root, rel).with_context(|| format!("gravando {rel}"))?;
    std::fs::write(&path, text).with_context(|| format!("escrevendo {rel}"))
}

/// Instala as skills efetivas em `.claude/skills/<nome>/SKILL.md`.
///
/// Um arquivo existente é atualizado se ainda for a cópia registrada em [`LOCK_PATH`] (ou
/// com `force`); se foi editado à mão, fica como está (`skipped`). A cópia instalada de uma
/// skill desligada em `ai.skills.disable` é apagada pela mesma regra.
///
/// # Errors
///
/// Falha de escrita ou caminho com link simbólico.
pub(crate) fn sync(root: &Path, force: bool) -> Result<(Vec<Synced>, Vec<String>)> {
    let (all, mut warnings) = available(Some(root));
    let off = disabled(root, &all, &mut warnings);
    let mut lock = read_lock(root, &mut warnings);
    let before = lock.clone();
    let mut out = Vec::new();
    let (skills, removed): (Vec<Skill>, Vec<Skill>) = all.into_iter().partition(|s| !off.contains(&s.name));
    for skill in removed {
        let rel = format!("{INSTALL_DIR}/{}/SKILL.md", skill.name);
        if let Some(synced) = uninstall(root, rel, skill.origin, force, &mut lock, &mut warnings)? {
            out.push(synced);
        }
    }
    for skill in skills {
        let rel = format!("{INSTALL_DIR}/{}/SKILL.md", skill.name);
        out.push(install(root, rel, &skill.text, skill.origin, force, &mut lock, &mut warnings)?);
    }
    // Adaptadores de outras ferramentas (ADR 0127): ligados instalam, desligados saem se
    // a cópia é nossa (registrada no lock); um arquivo da pessoa nunca é tocado.
    let enabled = crate::adapters::enabled(root, &mut warnings);
    for adapter in crate::adapters::ADAPTERS {
        let rel = adapter.path.to_owned();
        if enabled.contains(&adapter.name) {
            out.push(install(root, rel, adapter.text, Origin::Framework, force, &mut lock, &mut warnings)?);
        } else if lock.contains_key(&rel)
            && let Some(synced) = uninstall(root, rel, Origin::Framework, false, &mut lock, &mut warnings)?
        {
            out.push(synced);
        }
    }
    if lock != before || !root.join(LOCK_PATH).exists() {
        let text = serde_json::to_string_pretty(&Lock { installed: lock })? + "\n";
        write_confined(root, LOCK_PATH, &text)?;
    }
    Ok((out, warnings))
}

/// Grava `text` em `rel` se o arquivo não existe, se ainda é a cópia registrada no lock ou
/// com `force`; editado à mão, fica (`skipped`).
fn install(
    root: &Path,
    rel: String,
    text: &str,
    origin: Origin,
    force: bool,
    lock: &mut BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<Synced> {
    let path = confined(root, &rel).with_context(|| format!("instalando {rel}"))?;
    let current = match std::fs::read_to_string(&path) {
        Ok(c) => Some(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            // Ilegível (permissão, codificação): não é nosso para sobrescrever.
            warnings.push(format!("[RORS-AI-011] {rel} ilegível ({e}); mantido"));
            return Ok(Synced { path: rel, action: "skipped", origin });
        }
    };
    let wanted = fingerprint(text);
    let action = match current.as_deref().map(fingerprint) {
        None => "create",
        Some(f) if f == wanted => "unchanged",
        Some(f) if force || lock.get(&rel) == Some(&f) => "update",
        Some(_) => "skipped",
    };
    if action == "create" || action == "update" {
        write_confined(root, &rel, text)?;
    }
    if action != "skipped" {
        lock.insert(rel.clone(), wanted);
    }
    Ok(Synced { path: rel, action, origin })
}

/// Apaga a cópia instalada em `rel` (skill ou adaptador desligado) se ainda for a registrada
/// no lock (ou com `force`); editada à mão, fica (`skipped`). `None` quando não há cópia.
fn uninstall(
    root: &Path,
    rel: String,
    origin: Origin,
    force: bool,
    lock: &mut BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<Option<Synced>> {
    let path = confined(root, &rel).with_context(|| format!("removendo {rel}"))?;
    let current = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            lock.remove(&rel);
            return Ok(None);
        }
        Err(e) => {
            warnings.push(format!("[RORS-AI-011] {rel} ilegível ({e}); mantido"));
            return Ok(Some(Synced { path: rel, action: "skipped", origin }));
        }
    };
    if !force && lock.get(&rel) != Some(&fingerprint(&current)) {
        return Ok(Some(Synced { path: rel, action: "skipped", origin }));
    }
    std::fs::remove_file(&path).with_context(|| format!("removendo {rel}"))?;
    if let Some(dir) = path.parent() {
        // Só some se ficou vazia; com outros arquivos da pessoa, a pasta fica.
        let _ = std::fs::remove_dir(dir);
    }
    lock.remove(&rel);
    Ok(Some(Synced { path: rel, action: "remove", origin }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_skills_are_valid_and_named_after_their_file() {
        let skills = official();
        assert_eq!(skills.len(), OFFICIAL.len(), "toda skill oficial tem cabeçalho válido e nome igual ao arquivo");
        for s in &skills {
            assert!(s.description.len() > 40, "{}", s.name);
            assert!(s.body().starts_with("# "), "{}", s.name);
            assert!(s.text.contains("rors verify"), "{} termina com a definição de pronto", s.name);
        }
    }

    #[test]
    fn shortcut_skills_exist_and_skills_only_cite_official_skills() {
        let names: Vec<&str> = OFFICIAL.iter().map(|(n, _)| *n).collect();
        for shortcut in ["rors-fix-test", "rors-review"] {
            assert!(names.contains(&shortcut), "{shortcut} é um atalho do docs/14 §14.5");
        }
        // Skills da tabela do docs/14 §14.6 cujos recursos já existem.
        const DOCUMENTED: &[&str] = &["rors-api", "rors-auth-policy", "rors-job", "rors-i18n", "rors-performance"];
        for documented in DOCUMENTED {
            assert!(names.contains(documented), "{documented} está na tabela do docs/14 §14.6");
            assert!(crate::templates::AGENTS_MD.contains(&format!("`{documented}`")), "o AGENTS.md cita {documented}");
        }
        for (name, text) in OFFICIAL {
            for cited in text.split('`').filter(|t| t.starts_with("rors-") && !t.contains(' ')) {
                assert!(names.contains(&cited), "{name} cita a skill `{cited}`, que não existe");
            }
        }
    }

    #[test]
    fn official_skills_only_cite_documented_error_codes() {
        for (name, text) in OFFICIAL {
            let mut rest = *text;
            while let Some(at) = rest.find("RORS-") {
                let tail = rest.get(at..).unwrap_or_default();
                let code: String =
                    tail.chars().take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '-').collect();
                if code.len() > 9 && !code.ends_with('-') && code.split('-').count() == 3 {
                    assert!(rors_core::errors::explain(&code).is_some(), "{name} cita {code}, fora do catálogo");
                }
                rest = tail.get(5..).unwrap_or_default();
            }
        }
    }

    #[test]
    fn frontmatter_is_validated() {
        let ok = "---\nname: minha-skill\ndescription: \"Faz algo útil\"\n---\n\n# Corpo\n";
        let s = parse(ok, Origin::Project).unwrap();
        assert_eq!((s.name.as_str(), s.description.as_str(), s.body()), ("minha-skill", "Faz algo útil", "# Corpo\n"));
        for bad in [
            "# sem cabeçalho",
            "---\ndescription: x\n---\n",
            "---\nname: Maiuscula\ndescription: x\n---\n",
            "---\nname: a--b\ndescription: x\n---\n",
            "---\nname: ok\n---\n",
            "---\nname: ok\ndescription: >\n  várias linhas\n---\n",
            "---\nname: ok\ndescription: x\n----\n",
            "---\nname: \"ok\ndescription: x\n---\n",
        ] {
            assert!(parse(bad, Origin::Project).is_err(), "{bad}");
        }
        let crlf = "\u{feff}---\r\nname: 'com-aspas' # comentário\r\ndescription: Faz # algo\r\n---\r\n# Corpo\r\n";
        let s = parse(crlf, Origin::Project).unwrap();
        assert_eq!((s.name.as_str(), s.description.as_str()), ("com-aspas", "Faz"));
        assert!(s.body().starts_with("# Corpo"));
        let quoted = parse("---\nname: q\ndescription: \"usa # dentro\"\n---\n", Origin::Project).unwrap();
        assert_eq!(quoted.description, "usa # dentro");
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn project_skills_override_and_extend_the_official_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            ".rors/ai/skills/rors-crud/SKILL.md",
            "---\nname: rors-crud\ndescription: CRUD do time\n---\n# Time\n",
        );
        write(
            root,
            ".rors/ai/skills/design-system/SKILL.md",
            "---\nname: design-system\ndescription: Tokens\n---\n# DS\n",
        );
        write(root, ".rors/ai/skills/errada/SKILL.md", "---\nname: outra\ndescription: x\n---\n");
        write(root, ".rors/ai/skills/Ruim/SKILL.md", "---\nname: Ruim\ndescription: x\n---\n");
        let (skills, warnings) = effective(Some(root));
        let crud = skills.iter().find(|s| s.name == "rors-crud").unwrap();
        assert_eq!((crud.origin, crud.description.as_str()), (Origin::Project, "CRUD do time"));
        assert!(skills.iter().any(|s| s.name == "design-system" && s.origin == Origin::Project));
        assert!(skills.iter().any(|s| s.name == "rors-debug" && s.origin == Origin::Framework));
        assert_eq!(skills.len(), OFFICIAL.len() + 1);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("RORS-AI-011")));
    }

    #[test]
    fn extends_appends_a_project_skill_to_the_one_it_complements() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            ".rors/ai/skills/design-system/SKILL.md",
            "---\nname: design-system\ndescription: Tokens do time\nextends: rors-page\n---\n# Design system\n\nUse só os componentes de `web/src/ui`.\n",
        );
        write(
            root,
            ".rors/ai/skills/rors-crud/SKILL.md",
            "---\nname: rors-crud\ndescription: Regras do time\nextends: rors-crud\n---\n# Regra\n\nToda tabela tem `tenant_id`.\n",
        );
        write(
            root,
            ".rors/ai/skills/orfa/SKILL.md",
            "---\nname: orfa\ndescription: x\nextends: rors-nao-existe\n---\n# x\n",
        );
        write(
            root,
            ".rors/ai/skills/dupla/SKILL.md",
            "---\nname: dupla\ndescription: x\nextends: design-system\n---\n# x\n",
        );
        let (skills, warnings) = effective(Some(root));
        assert_eq!(skills.len(), OFFICIAL.len(), "as extensões não aparecem sozinhas");
        let page = skills.iter().find(|s| s.name == "rors-page").unwrap();
        assert_eq!((page.origin, page.extended_by.as_slice()), (Origin::Framework, &["design-system".to_owned()][..]));
        assert!(page.body().starts_with("# "), "o corpo oficial vem primeiro");
        assert!(page.text.ends_with("## Complemento do projeto: design-system\n\n# Design system\n\nUse só os componentes de `web/src/ui`.\n"), "{}", page.text);
        let crud = skills.iter().find(|s| s.name == "rors-crud").unwrap();
        assert!(
            crud.text.contains("CRUD") && crud.text.contains("Toda tabela tem `tenant_id`."),
            "a oficial fica e ganha o complemento"
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("orfa") && w.contains("RORS-AI-011")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("dupla")), "extensão de extensão não vale: {warnings:?}");
        let bad = parse("---\nname: x\ndescription: y\nextends: Errada\n---\n", Origin::Project).unwrap_err();
        assert!(bad.contains("`extends: Errada` inválido"), "{bad}");
    }

    #[test]
    fn disabled_skills_leave_the_set_and_their_installed_copies() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        sync(root, false).unwrap();
        write(root, ".claude/skills/rors-crud/SKILL.md", "editada à mão\n");
        write(root, "rors.toml", "[ai.skills]\ndisable = [\"rors-page\", \"rors-crud\", \"rors-realtime\"]\n");

        let (skills, warnings) = effective(Some(root));
        assert!(!skills.iter().any(|s| s.name == "rors-page" || s.name == "rors-crud"));
        assert_eq!(skills.len(), OFFICIAL.len() - 2);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("RORS-AI-003") && warnings[0].contains("rors-realtime"), "{warnings:?}");

        let (synced, _) = sync(root, false).unwrap();
        let action =
            |name: &str| synced.iter().find(|s| s.path == format!("{INSTALL_DIR}/{name}/SKILL.md")).map(|s| s.action);
        assert_eq!(action("rors-page"), Some("remove"));
        assert!(!root.join(".claude/skills/rors-page").exists());
        assert_eq!(action("rors-crud"), Some("skipped"), "a cópia editada fica");
        assert!(root.join(".claude/skills/rors-crud/SKILL.md").exists());
        let lock = std::fs::read_to_string(root.join(LOCK_PATH)).unwrap();
        assert!(!lock.contains("rors-page"), "{lock}");

        let (again, _) = sync(root, false).unwrap();
        assert_eq!(again.iter().filter(|s| s.path.contains("rors-page")).count(), 0);
        let (forced, _) = sync(root, true).unwrap();
        assert!(forced.iter().any(|s| s.path.contains("rors-crud") && s.action == "remove"));

        write(root, "rors.toml", "[ai.skills]\ndisable = \"rors-page\"\n");
        let (skills, warnings) = effective(Some(root));
        assert_eq!(skills.len(), OFFICIAL.len());
        assert!(warnings.iter().any(|w| w.contains("Nenhuma skill foi desligada")), "{warnings:?}");
    }

    #[test]
    fn sync_installs_and_never_overwrites_local_edits_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (first, _) = sync(root, false).unwrap();
        assert!(first.iter().all(|s| s.action == "create"));
        assert!(root.join(".claude/skills/rors-feature/SKILL.md").is_file());
        assert!(root.join(LOCK_PATH).is_file());

        let (again, _) = sync(root, false).unwrap();
        assert!(again.iter().all(|s| s.action == "unchanged"), "idempotente");

        let edited = root.join(".claude/skills/rors-debug/SKILL.md");
        std::fs::write(&edited, "editado à mão").unwrap();
        let (kept, _) = sync(root, false).unwrap();
        assert_eq!(kept.iter().find(|s| s.path.contains("rors-debug")).unwrap().action, "skipped");
        assert_eq!(std::fs::read_to_string(&edited).unwrap(), "editado à mão");
        let (forced, _) = sync(root, true).unwrap();
        assert_eq!(forced.iter().find(|s| s.path.contains("rors-debug")).unwrap().action, "update");
        assert!(std::fs::read_to_string(&edited).unwrap().contains("name: rors-debug"));
    }

    #[test]
    fn sync_updates_its_own_old_copies_and_applies_project_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        sync(root, false).unwrap();
        // A personalização documentada: mesma skill em .rors/ai/skills/ substitui a instalada.
        write(
            root,
            ".rors/ai/skills/rors-crud/SKILL.md",
            "---\nname: rors-crud\ndescription: CRUD do time\n---\n# Time\n",
        );
        let (synced, _) = sync(root, false).unwrap();
        assert_eq!(synced.iter().find(|s| s.path.contains("rors-crud")).unwrap().action, "update");
        assert!(std::fs::read_to_string(root.join(".claude/skills/rors-crud/SKILL.md")).unwrap().contains("# Time"));
        // E desfazê-la volta para a oficial, também sem --force.
        std::fs::remove_dir_all(root.join(".rors/ai/skills")).unwrap();
        let (synced, _) = sync(root, false).unwrap();
        assert_eq!(synced.iter().find(|s| s.path.contains("rors-crud")).unwrap().action, "update");
    }

    #[test]
    fn crlf_checkouts_are_not_local_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        sync(root, false).unwrap();
        let path = root.join(".claude/skills/rors-feature/SKILL.md");
        let crlf = std::fs::read_to_string(&path).unwrap().replace('\n', "\r\n");
        std::fs::write(&path, crlf).unwrap();
        let (synced, _) = sync(root, false).unwrap();
        assert!(synced.iter().all(|s| s.action == "unchanged"), "{synced:?}");
    }

    #[test]
    fn unreadable_installed_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        sync(root, false).unwrap();
        let path = root.join(".claude/skills/rors-debug/SKILL.md");
        std::fs::write(&path, [0xff_u8, 0xfe, b'x']).unwrap();
        let (synced, warnings) = sync(root, false).unwrap();
        assert_eq!(synced.iter().find(|s| s.path.contains("rors-debug")).unwrap().action, "skipped");
        assert!(warnings.iter().any(|w| w.contains("ilegível")), "{warnings:?}");
        assert_eq!(std::fs::read(&path).unwrap(), [0xff_u8, 0xfe, b'x']);
    }

    #[test]
    fn loose_files_in_the_project_folder_are_not_skills() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), ".rors/ai/skills/README.md", "notas");
        let (_, warnings) = project(dir.path());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[cfg(unix)]
    #[test]
    fn sync_does_not_follow_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join(".claude")).unwrap();
        assert!(sync(dir.path(), false).is_err());
        assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none(), "nada escrito fora do projeto");
    }
}
