//! `rors ai memory compact` (docs/14 §14.8, consolidação): sugere a fusão de memórias parecidas e
//! a remoção das obsoletas. Só sugere: a mudança vai por PR, como a criação.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::memory::{self, Memory};

/// Semelhança mínima (Jaccard dos termos do título e do corpo) para sugerir a fusão.
const MIN_SIMILARITY: f64 = 0.6;
/// Termos mais curtos ficam de fora (artigos, preposições).
const MIN_TERM_CHARS: usize = 4;

/// As sugestões de consolidação.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) tool: &'static str,
    /// `ok` sem sugestões; `suggestions` com alguma.
    pub(crate) status: &'static str,
    pub(crate) merges: Vec<Merge>,
    pub(crate) removals: Vec<Removal>,
    /// Arquivos inválidos (`RORS-AI-013`), que não entram na comparação.
    pub(crate) invalid: usize,
}

/// Duas memórias do mesmo tipo e escopo que dizem quase o mesmo.
#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct Merge {
    /// A que fica (o menor `id`, normalmente a mais antiga).
    pub(crate) keep: String,
    /// A que é fundida nela e apagada.
    pub(crate) fold: String,
    pub(crate) keep_path: String,
    pub(crate) fold_path: String,
    pub(crate) similarity: f64,
}

/// Uma memória obsoleta: as `refs` sumiram (`RORS-AI-012`).
#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct Removal {
    pub(crate) id: String,
    pub(crate) path: String,
    pub(crate) missing: Vec<String>,
}

/// As sugestões para as memórias de `root`.
pub(crate) fn compact(root: &Path) -> Report {
    let (memories, invalid) = memory::load(root);
    let checked = memory::check(root);
    let removals: Vec<Removal> = checked
        .memories
        .into_iter()
        .filter(|s| s.status != "ok")
        .map(|s| Removal { id: s.id, path: s.path, missing: s.missing })
        .collect();
    let merges = merges(&memories);
    let status = if merges.is_empty() && removals.is_empty() { "ok" } else { "suggestions" };
    Report { tool: "ai.memory.compact", status, merges, removals, invalid: invalid.len() }
}

fn terms(memory: &Memory) -> BTreeSet<String> {
    memory::tokens(&format!("{} {}", memory.title, memory.body))
        .into_iter()
        .filter(|t| t.chars().count() >= MIN_TERM_CHARS)
        .collect()
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let union = a.union(b).count();
    if union == 0 {
        return 0.0;
    }
    #[expect(clippy::cast_precision_loss, reason = "contagens de termos de memórias pequenas, bem abaixo de 2^52")]
    let ratio = a.intersection(b).count() as f64 / union as f64;
    ratio
}

/// Pares parecidos, do mais ao menos semelhante. Cada memória entra em no máximo uma fusão
/// por vez, para as sugestões não se contradizerem.
fn merges(memories: &[Memory]) -> Vec<Merge> {
    let terms: Vec<BTreeSet<String>> = memories.iter().map(terms).collect();
    let mut pairs = Vec::new();
    for (i, a) in memories.iter().enumerate() {
        for (j, b) in memories.iter().enumerate().skip(i + 1) {
            if a.kind != b.kind || a.scope != b.scope {
                continue;
            }
            let (Some(ta), Some(tb)) = (terms.get(i), terms.get(j)) else { continue };
            let similarity = jaccard(ta, tb);
            if similarity >= MIN_SIMILARITY {
                pairs.push((similarity, a, b));
            }
        }
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| x.1.id.cmp(&y.1.id)));
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for (similarity, a, b) in pairs {
        if used.contains(&a.id) || used.contains(&b.id) {
            continue;
        }
        used.insert(a.id.clone());
        used.insert(b.id.clone());
        let (keep, fold) = if a.id <= b.id { (a, b) } else { (b, a) };
        out.push(Merge {
            keep: keep.id.clone(),
            fold: fold.id.clone(),
            keep_path: keep.path.clone(),
            fold_path: fold.path.clone(),
            similarity: (similarity * 100.0).round() / 100.0,
        });
    }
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

    fn memory(id: &str, kind: &str, scope: &str, refs: &str, title: &str, body: &str) -> String {
        format!("---\nid: {id}\ntype: {kind}\nscope: {scope}\nrefs: [{refs}]\n---\n# {title}\n\n{body}\n")
    }

    #[test]
    fn similar_memories_of_the_same_kind_and_scope_are_suggested_for_merging() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let money = "Valores monetários sempre em centavos inteiros, nunca ponto flutuante.";
        write(
            root,
            ".rors/ai/memory/conventions/convention-0001-dinheiro.md",
            &memory("convention-0001", "convention", "project", "", "Dinheiro em centavos", money),
        );
        write(
            root,
            ".rors/ai/memory/conventions/convention-0004-centavos.md",
            &memory(
                "convention-0004",
                "convention",
                "project",
                "",
                "Dinheiro sempre em centavos",
                "Valores monetários sempre em centavos inteiros; nunca ponto flutuante.",
            ),
        );
        // Mesmo texto, outro escopo: não é duplicata (a fatia existe, para não ficar obsoleta).
        std::fs::create_dir_all(root.join("src/features/orders")).unwrap();
        write(
            root,
            ".rors/ai/memory/conventions/convention-0002-dinheiro-pedidos.md",
            &memory("convention-0002", "convention", "slice:orders", "", "Dinheiro em centavos", money),
        );
        write(
            root,
            ".rors/ai/memory/conventions/convention-0003-datas.md",
            &memory("convention-0003", "convention", "project", "", "Datas em UTC", "Toda data gravada fica em UTC."),
        );

        let report = compact(root);
        assert_eq!(report.status, "suggestions");
        assert_eq!(report.merges.len(), 1, "{:?}", report.merges);
        let merge = &report.merges[0];
        assert_eq!((merge.keep.as_str(), merge.fold.as_str()), ("convention-0001", "convention-0004"));
        assert!(merge.similarity >= MIN_SIMILARITY, "{merge:?}");
        assert!(report.removals.is_empty());
    }

    #[test]
    fn stale_memories_are_suggested_for_removal_and_a_clean_set_has_no_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/pay.rs", "pub fn capture() {}\n");
        write(
            root,
            ".rors/ai/memory/gotchas/gotcha-0001-captura.md",
            &memory(
                "gotcha-0001",
                "gotcha",
                "project",
                "src/pay.rs",
                "Captura",
                "A captura pode falhar depois do 3DS.",
            ),
        );
        assert_eq!(compact(root).status, "ok");

        std::fs::remove_file(root.join("src/pay.rs")).unwrap();
        let report = compact(root);
        assert_eq!(
            report.removals,
            [Removal {
                id: "gotcha-0001".into(),
                path: ".rors/ai/memory/gotchas/gotcha-0001-captura.md".into(),
                missing: vec!["src/pay.rs".into()],
            }]
        );
    }

    #[test]
    fn each_memory_enters_at_most_one_merge() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let body = "Toda data gravada no banco fica em UTC, convertida só na tela.";
        for n in 1..=3 {
            write(
                root,
                &format!(".rors/ai/memory/conventions/convention-000{n}-datas.md"),
                &memory(&format!("convention-000{n}"), "convention", "project", "", "Datas em UTC", body),
            );
        }
        let merges = compact(root).merges;
        assert_eq!(merges.len(), 1, "{merges:?}");
        assert_eq!((merges[0].keep.as_str(), merges[0].fold.as_str()), ("convention-0001", "convention-0002"));
    }
}
