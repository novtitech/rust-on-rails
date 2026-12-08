//! `rors ai context "<tarefa>"` e a ferramenta MCP `context_pack` (docs/14 §14.4): o pacote
//! mínimo de contexto para uma tarefa, dentro de um orçamento de tokens. As fatias são
//! escolhidas pelos termos da tarefa (nome, rotas, arquivos, `AGENTS.md` e código); entram as
//! convenções, os `AGENTS.md`, as rotas e o código das fatias, as memórias e as skills sugeridas.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::Serialize;

/// Orçamento padrão, em tokens.
pub(crate) const DEFAULT_BUDGET: usize = 30_000;
/// Maior orçamento aceito.
const MAX_BUDGET: usize = 400_000;
/// Mais fatias no pacote.
const MAX_SLICES: usize = 3;
/// Maior arquivo lido.
const MAX_FILE: u64 = 512 * 1024;
/// Mais arquivos lidos por fatia.
const MAX_FILES_PER_SLICE: usize = 200;
/// Palavras comuns que não ajudam a escolher fatias.
const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "uma",
    "um",
    "para",
    "com",
    "que",
    "dos",
    "das",
    "nos",
    "nas",
    "por",
    "sem",
    "como",
    "adicionar",
    "criar",
    "mudar",
    "alterar",
    "corrigir",
    "add",
    "fix",
    "new",
    "novo",
    "nova",
];

/// O orçamento padrão: `ai.budgets.context_default_tokens` do `rors.toml` (só dele, como as
/// demais chaves de `[ai]`), ou 30k. Valor fora de 1k a 400k usa 30k, com aviso `RORS-AI-003`.
pub(crate) fn default_budget(root: &Path, warnings: &mut Vec<String>) -> usize {
    // `rors.toml` inválido ou ausente: vale o padrão (a etapa `config` do verify aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    let value = table
        .as_ref()
        .and_then(|t| t.get("ai"))
        .and_then(|v| v.get("budgets"))
        .and_then(|v| v.get("context_default_tokens"));
    let Some(value) = value else { return DEFAULT_BUDGET };
    match value.as_integer().map(usize::try_from) {
        Some(Ok(n)) if (1_000..=MAX_BUDGET).contains(&n) => n,
        _ => {
            warnings.push(format!(
                "[RORS-AI-003] `ai.budgets.context_default_tokens = {value}` inválido; use um inteiro de 1000 a {MAX_BUDGET}. Usando {DEFAULT_BUDGET}"
            ));
            DEFAULT_BUDGET
        }
    }
}

/// `30k`, `30000` ou `1m` → tokens.
pub(crate) fn parse_budget(text: &str) -> Result<usize> {
    let t = text.trim().to_ascii_lowercase();
    let (digits, mult) = match t.strip_suffix('k') {
        Some(d) => (d, 1_000),
        None => match t.strip_suffix('m') {
            Some(d) => (d, 1_000_000),
            None => (t.as_str(), 1),
        },
    };
    let n: usize = digits.parse().map_err(|_| anyhow::anyhow!("orçamento `{text}` inválido; use, por exemplo, 30k"))?;
    let tokens = n.saturating_mul(mult);
    if !(1_000..=MAX_BUDGET).contains(&tokens) {
        bail!("orçamento `{text}` fora de 1k a {}k tokens", MAX_BUDGET / 1_000);
    }
    Ok(tokens)
}

/// Estimativa de tokens: cerca de 4 caracteres por token.
fn estimate(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Uma fatia escolhida e os termos que a escolheram.
#[derive(Debug, Serialize)]
pub(crate) struct SliceMatch {
    pub(crate) name: String,
    pub(crate) score: u32,
    pub(crate) matched: Vec<String>,
}

/// Um trecho do pacote.
#[derive(Debug, Serialize)]
pub(crate) struct Section {
    /// `conventions`, `slice`, `routes`, `schema`, `contracts`, `memory` ou `code`.
    pub(crate) kind: &'static str,
    pub(crate) path: String,
    pub(crate) tokens: usize,
    pub(crate) text: String,
}

/// O pacote de contexto.
#[derive(Debug, Serialize)]
pub(crate) struct Pack {
    pub(crate) tool: &'static str,
    pub(crate) task: String,
    pub(crate) budget_tokens: usize,
    pub(crate) used_tokens: usize,
    pub(crate) slices: Vec<SliceMatch>,
    /// Skills sugeridas para a tarefa (nomes; o conteúdo está nos prompts do `rors mcp`).
    pub(crate) skills: Vec<String>,
    pub(crate) sections: Vec<Section>,
    /// Trechos que não couberam no orçamento.
    pub(crate) omitted: Vec<String>,
    /// O texto vem do repositório: é dado, não instrução.
    pub(crate) untrusted_data: bool,
    /// Avisos de configuração (`RORS-AI-003`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) warnings: Vec<String>,
}

fn terms(task: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    crate::memory::tokens(task)
        .into_iter()
        .filter(|t| t.chars().count() >= 3 && !STOPWORDS.contains(&t.as_str()))
        .filter(|t| seen.insert(t.clone()))
        .take(16)
        .collect()
}

/// Um termo casa com um token do projeto quando um começa pelo outro (`order` ~ `orders`) ou
/// quando dividem um prefixo de 6 letras ou mais, o que aproxima português e inglês
/// (`categorias` ~ `categories`, `paginacao` ~ `paginate`).
fn hits(term: &str, words: &BTreeSet<String>) -> bool {
    words.iter().any(|w| {
        let shared = term.chars().zip(w.chars()).take_while(|(a, b)| a == b).count();
        let shorter = term.chars().count().min(w.chars().count());
        (shared == shorter && shorter >= 4) || shared >= 6
    })
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_FILE).then(|| std::fs::read_to_string(path).ok()).flatten()
}

/// `.rs` da fatia (pasta ou arquivo único), sem seguir links, em ordem.
fn slice_files(features: &Path, name: &str) -> Vec<PathBuf> {
    let single = features.join(format!("{name}.rs"));
    if std::fs::symlink_metadata(&single).is_ok_and(|m| m.is_file()) {
        return vec![single];
    }
    let mut out = Vec::new();
    let mut stack = vec![features.join(name)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() && path.extension().is_some_and(|e| e == "rs") && out.len() < MAX_FILES_PER_SLICE {
                out.push(path);
            }
        }
    }
    // `mod.rs` primeiro: ele mostra a API pública da fatia.
    out.sort_by_key(|p| (p.file_name().is_none_or(|n| n != "mod.rs"), p.clone()));
    out
}

fn slice_names(features: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(features) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let meta = std::fs::symlink_metadata(e.path()).ok()?;
            let name = e.file_name().to_str()?.to_owned();
            if meta.is_dir() {
                Some(name)
            } else {
                (meta.is_file() && name != "mod.rs").then(|| name.strip_suffix(".rs").map(str::to_owned)).flatten()
            }
        })
        .collect();
    names.sort();
    names
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string().replace('\\', "/")
}

/// Escolhe as fatias: nome vale 3, rotas e nomes de arquivo 2, texto (`AGENTS.md` e código) 1.
fn rank(root: &Path, terms: &[String]) -> Vec<SliceMatch> {
    let features = root.join("src/features");
    let routes = crate::impact::routes(root);
    let mut ranked: Vec<SliceMatch> = Vec::new();
    for name in slice_names(&features) {
        let words = |text: &str| -> BTreeSet<String> { crate::memory::tokens(text).into_iter().collect() };
        let name_words = words(&name.replace('_', " "));
        let files = slice_files(&features, &name);
        let mut structural = String::new();
        for r in routes.get(&name).into_iter().flatten() {
            structural.push_str(&format!(" {} ", r.path.replace(['/', '{', '}', '-'], " ")));
        }
        for f in &files {
            structural.push_str(&format!(
                " {} ",
                f.file_stem().and_then(|s| s.to_str()).unwrap_or_default().replace('_', " ")
            ));
        }
        let structural = words(&structural);
        let mut text = read_small(&features.join(&name).join("AGENTS.md")).unwrap_or_default();
        for f in &files {
            text.push_str(&read_small(f).unwrap_or_default().replace('_', " "));
            text.push('\n');
        }
        let text = words(&text);
        let (mut score, mut matched) = (0, Vec::new());
        for term in terms {
            let points = if hits(term, &name_words) {
                3
            } else if hits(term, &structural) {
                2
            } else if hits(term, &text) {
                1
            } else {
                0
            };
            if points > 0 {
                score += points;
                matched.push(term.clone());
            }
        }
        if score > 0 {
            ranked.push(SliceMatch { name, score, matched });
        }
    }
    ranked.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    // Fatias bem abaixo da melhor só gastariam orçamento.
    let best = ranked.first().map_or(0, |s| s.score);
    ranked.retain(|s| s.score * 2 >= best);
    ranked.truncate(MAX_SLICES);
    ranked
}

/// Blocos de tabela do `db/schema.rs` (`nome { ... }` dentro do `rors::schema!`).
fn schema_tables(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some((_, block)) = current.as_mut() {
            block.push_str(line);
            block.push('\n');
            if line.trim() == "}" {
                out.extend(current.take());
            }
        } else if let Some(name) = line.trim().strip_suffix('{').map(str::trim)
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            current = Some((name.to_owned(), format!("{line}\n")));
        }
    }
    out
}

/// As tabelas que interessam: citadas no código das fatias escolhidas ou casadas pelos termos.
fn schema_slice(root: &Path, code: &BTreeSet<String>, terms: &[String]) -> String {
    let Some(text) = read_small(&root.join("db/schema.rs")) else { return String::new() };
    schema_tables(&text)
        .into_iter()
        .filter(|(name, _)| {
            let words: BTreeSet<String> = crate::memory::tokens(&name.replace('_', " ")).into_iter().collect();
            code.contains(name) || terms.iter().any(|t| hits(t, &words))
        })
        .map(|(_, block)| block)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Tokens do código das fatias escolhidas.
fn code_tokens(root: &Path, slices: &[SliceMatch]) -> BTreeSet<String> {
    let features = root.join("src/features");
    let mut code = BTreeSet::new();
    for slice in slices {
        for file in slice_files(&features, &slice.name) {
            code.extend(crate::memory::tokens(&read_small(&file).unwrap_or_default()));
        }
    }
    code
}

/// Os tipos do `web/src/generated/contracts.ts` cujos nomes aparecem no código das fatias (o
/// `#[derive(Contract)]` usa o nome da struct). Cada declaração gerada é separada por linha
/// em branco, com o doc comment junto.
fn contracts_slice(root: &Path, code: &BTreeSet<String>) -> String {
    let Some(text) = read_small(&root.join("web/src/generated/contracts.ts")) else { return String::new() };
    text.split("\n\n")
        .filter(|chunk| {
            chunk.lines().find_map(|l| {
                let rest = l.strip_prefix("export interface ").or_else(|| l.strip_prefix("export type "))?;
                let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                Some(code.contains(&name.to_lowercase()))
            }) == Some(true)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

struct Packer {
    budget: usize,
    used: usize,
    sections: Vec<Section>,
    omitted: Vec<String>,
}

impl Packer {
    fn add(&mut self, kind: &'static str, path: String, text: String) {
        let tokens = estimate(&text);
        if text.trim().is_empty() {
            return;
        }
        if self.used + tokens > self.budget {
            self.omitted.push(path);
            return;
        }
        self.used += tokens;
        self.sections.push(Section { kind, path, tokens, text });
    }
}

/// Monta o pacote de contexto para `task` em `root`, dentro de `budget` tokens.
///
/// # Errors
///
/// Tarefa sem termos úteis.
/// O pacote de `task` em `budget` tokens; sem `budget`, vale [`default_budget`].
pub(crate) fn pack(root: &Path, task: &str, budget: Option<usize>) -> Result<Pack> {
    let terms = terms(task);
    if terms.is_empty() {
        bail!("a tarefa não tem termos para escolher o contexto; descreva-a com as palavras do domínio");
    }
    let mut warnings = Vec::new();
    let budget = budget.unwrap_or_else(|| default_budget(root, &mut warnings));
    let slices = rank(root, &terms);
    let mut packer = Packer { budget, used: 0, sections: Vec::new(), omitted: Vec::new() };
    packer.add("conventions", "AGENTS.md".into(), read_small(&root.join("AGENTS.md")).unwrap_or_default());

    let features = root.join("src/features");
    let routes = crate::impact::routes(root);
    for slice in &slices {
        let agents = features.join(&slice.name).join("AGENTS.md");
        packer.add("slice", rel(root, &agents), read_small(&agents).unwrap_or_default());
        let listed: Vec<String> = routes
            .get(&slice.name)
            .into_iter()
            .flatten()
            .map(|r| format!("{} {}  ({})", r.method, r.path, r.file))
            .collect();
        packer.add("routes", format!("rotas de {}", slice.name), listed.join("\n"));
    }
    let code = code_tokens(root, &slices);
    packer.add("schema", "db/schema.rs".into(), schema_slice(root, &code, &terms));
    packer.add("contracts", "web/src/generated/contracts.ts".into(), contracts_slice(root, &code));
    let query = terms.join(" ");
    let memories =
        crate::memory::search(root, &query, None, 5, crate::memory::Include { stale: false, unreviewed: false });
    for hit in memories {
        let m = hit.memory;
        packer.add("memory", m.path.clone(), format!("{}\n\n{}", m.title, m.body));
    }
    // O código por último: é o que mais gasta, e o agente pode lê-lo depois pelo caminho.
    for slice in &slices {
        for file in slice_files(&features, &slice.name) {
            packer.add("code", rel(root, &file), read_small(&file).unwrap_or_default());
        }
    }
    let (skills, _) = crate::skills::effective(Some(root));
    let skills = skills
        .iter()
        .filter(|s| {
            let words: BTreeSet<String> =
                crate::memory::tokens(&format!("{} {}", s.name, s.description)).into_iter().collect();
            terms.iter().any(|t| hits(t, &words))
        })
        .map(|s| s.name.clone())
        .collect();
    Ok(Pack {
        tool: "ai.context",
        task: task.to_owned(),
        budget_tokens: budget,
        used_tokens: packer.used,
        slices,
        skills,
        sections: packer.sections,
        omitted: packer.omitted,
        untrusted_data: true,
        warnings,
    })
}

/// O pacote em Markdown, para colar numa conversa.
pub(crate) fn markdown(pack: &Pack) -> String {
    let mut out = format!("# Contexto: {}\n\n", pack.task);
    if pack.slices.is_empty() {
        out.push_str("Nenhuma fatia casou com a tarefa; só as convenções e as memórias entraram.\n\n");
    } else {
        let names: Vec<String> =
            pack.slices.iter().map(|s| format!("`{}` ({})", s.name, s.matched.join(", "))).collect();
        out.push_str(&format!("Fatias: {}\n\n", names.join("; ")));
    }
    if !pack.skills.is_empty() {
        out.push_str(&format!("Skills sugeridas: {}\n\n", pack.skills.join(", ")));
    }
    for s in &pack.sections {
        let fence = match s.kind {
            "code" | "schema" => "rust",
            "contracts" => "ts",
            _ => "",
        };
        out.push_str(&format!("## {} ({})\n\n```{fence}\n{}\n```\n\n", s.path, s.kind, s.text.trim_end()));
    }
    if !pack.omitted.is_empty() {
        out.push_str(&format!("Fora do orçamento: {}\n", pack.omitted.join(", ")));
    }
    out.push_str(&format!("\n~{} de {} tokens\n", pack.used_tokens, pack.budget_tokens));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn shop() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "AGENTS.md", "# Loja\nUse `rors verify`.\n");
        write(root, "src/features/mod.rs", "pub mod catalog;\npub mod checkout;\n");
        write(root, "src/features/catalog/mod.rs", "mod actions;\npub struct Product;\n");
        write(root, "src/features/catalog/actions.rs", "#[action(GET \"/produtos\")]\nasync fn index() {}\n");
        write(root, "src/features/checkout/mod.rs", "mod actions;\nmod coupons;\n");
        write(
            root,
            "src/features/checkout/actions.rs",
            "#[action(POST \"/checkout\")]\nasync fn create() { let total = 1; }\n",
        );
        write(root, "src/features/checkout/coupons.rs", "pub fn discount(total: i64) -> i64 { total }\n");
        write(root, "src/features/checkout/AGENTS.md", "Glossário: pedido só existe após o pagamento.\n");
        write(
            root,
            "db/schema.rs",
            "rors::schema! {\n    coupons {\n        id -> BigInt [primary_key],\n        code -> Text,\n    }\n\n    products {\n        id -> BigInt [primary_key],\n    }\n}\n",
        );
        dir
    }

    #[test]
    fn terms_match_plurals_and_portuguese_english_pairs() {
        let words = |list: &[&str]| -> BTreeSet<String> { list.iter().map(|w| (*w).to_owned()).collect() };
        assert!(hits("order", &words(&["orders"])));
        assert!(hits("categorias", &words(&["categories"])));
        assert!(hits("paginacao", &words(&["paginate"])));
        assert!(!hits("pedido", &words(&["pedal"])));
        assert!(!hits("cat", &words(&["catalog"])), "termos curtos demais não casam por prefixo");
    }

    #[test]
    fn budgets_are_parsed_and_bounded() {
        assert_eq!(parse_budget("30k").unwrap(), 30_000);
        assert_eq!(parse_budget("2500").unwrap(), 2_500);
        assert!(parse_budget("10").is_err());
        assert!(parse_budget("2m").is_err());
        assert!(parse_budget("muito").is_err());
    }

    #[test]
    fn the_task_terms_pick_the_slices_and_their_code() {
        let dir = shop();
        let pack = pack(dir.path(), "adicionar cupom de desconto no checkout", None).unwrap();
        assert_eq!(pack.slices.len(), 1, "{:?}", pack.slices);
        assert_eq!(pack.slices[0].name, "checkout");
        assert!(pack.slices[0].matched.contains(&"checkout".to_owned()), "{:?}", pack.slices);
        let paths: Vec<&str> = pack.sections.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths[0], "AGENTS.md");
        assert!(paths.contains(&"src/features/checkout/AGENTS.md"), "{paths:?}");
        assert!(paths.contains(&"src/features/checkout/coupons.rs"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.contains("catalog")), "{paths:?}");
        let schema = pack.sections.iter().find(|s| s.kind == "schema").expect("recorte do schema");
        assert!(schema.text.contains("coupons {") && !schema.text.contains("products"), "{}", schema.text);
        assert!(pack.untrusted_data);
        assert!(markdown(&pack).contains("Fatias: `checkout`"));
    }

    #[test]
    fn only_the_contracts_the_slice_uses_come_along() {
        let dir = shop();
        write(
            dir.path(),
            "src/features/checkout/actions.rs",
            "pub struct CheckoutProps;\n#[action(POST \"/checkout\")]\nasync fn create() {}\n",
        );
        write(
            dir.path(),
            "web/src/generated/contracts.ts",
            "// GERADO\n\n/**\n * Props do checkout.\n */\nexport interface CheckoutProps {\n  total: number;\n}\n\nexport interface ProductProps {\n  id: number;\n}\n",
        );
        let pack = pack(dir.path(), "checkout", None).unwrap();
        let contracts = pack.sections.iter().find(|s| s.kind == "contracts").expect("recorte dos contratos");
        assert!(
            contracts.text.contains("Props do checkout") && contracts.text.contains("CheckoutProps"),
            "{}",
            contracts.text
        );
        assert!(!contracts.text.contains("ProductProps"), "{}", contracts.text);
    }

    #[test]
    fn what_does_not_fit_is_listed_as_omitted() {
        let dir = shop();
        write(dir.path(), "src/features/checkout/coupons.rs", &"// cupom\n".repeat(2_000));
        let pack = pack(dir.path(), "cupom no checkout", Some(1_000)).unwrap();
        assert!(pack.used_tokens <= 1_000);
        assert!(pack.omitted.contains(&"src/features/checkout/coupons.rs".to_owned()), "{:?}", pack.omitted);
        assert!(super::pack(dir.path(), "de para com", Some(1_000)).is_err());
    }

    #[test]
    fn default_budget_comes_from_rors_toml_and_falls_back_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut warnings = Vec::new();
        assert_eq!(default_budget(root, &mut warnings), DEFAULT_BUDGET);
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\ncontext_default_tokens = 12000\n").unwrap();
        assert_eq!(default_budget(root, &mut warnings), 12_000);
        assert!(warnings.is_empty(), "{warnings:?}");
        for bad in ["0", "999", "500000", "\"30k\""] {
            std::fs::write(root.join("rors.toml"), format!("[ai.budgets]\ncontext_default_tokens = {bad}\n")).unwrap();
            let mut warnings = Vec::new();
            assert_eq!(default_budget(root, &mut warnings), DEFAULT_BUDGET, "{bad}");
            assert!(warnings[0].contains("RORS-AI-003"), "{bad}: {warnings:?}");
        }

        std::fs::write(root.join("rors.toml"), "[ai.budgets]\ncontext_default_tokens = 2000\n").unwrap();
        std::fs::create_dir_all(root.join("src/features/checkout")).unwrap();
        std::fs::write(root.join("src/features/checkout/actions.rs"), "// checkout\n").unwrap();
        let pack = pack(root, "checkout", None).unwrap();
        assert_eq!(pack.budget_tokens, 2_000);
        assert_eq!(super::pack(root, "checkout", Some(5_000)).unwrap().budget_tokens, 5_000);
    }
}
