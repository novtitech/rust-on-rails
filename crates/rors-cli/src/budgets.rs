//! Orçamentos de tamanho e complexidade (`[ai.budgets] max_file_lines`, `max_fn_lines` e
//! `max_complexity`, docs/14 §14.2 e §14.7): arquivos e funções grandes ou com muitos caminhos
//! degradam a precisão dos agentes. A etapa `budgets` do `rors verify` só avisa.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use syn::spanned::Spanned;
use syn::visit::Visit;

/// Padrão de `ai.budgets.max_file_lines`.
pub(crate) const DEFAULT_MAX_FILE_LINES: u64 = 400;
/// Padrão de `ai.budgets.max_fn_lines`.
pub(crate) const DEFAULT_MAX_FN_LINES: u64 = 60;
/// Padrão de `ai.budgets.max_complexity`.
pub(crate) const DEFAULT_MAX_COMPLEXITY: u64 = 15;
/// Maior arquivo analisado em busca de funções longas.
const MAX_PARSED: u64 = 1024 * 1024;
/// Mais arquivos lidos em `src/`; acima disso a etapa para e avisa.
const MAX_FILES: usize = 20_000;
/// Mais linhas contadas por arquivo (o relatório mostra no máximo isso).
const MAX_COUNTED: usize = 1_000_000;
/// Mais níveis de pasta percorridos.
const MAX_DEPTH: usize = 32;

/// Um arquivo acima do orçamento.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Oversized {
    /// Caminho relativo à raiz do projeto, com `/`.
    pub(crate) path: String,
    pub(crate) lines: u64,
}

/// Uma função acima do orçamento.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LongFn {
    /// Caminho relativo à raiz do projeto, com `/`.
    pub(crate) path: String,
    pub(crate) name: String,
    /// Linha da assinatura.
    pub(crate) line: usize,
    pub(crate) lines: u64,
}

/// Uma função acima do orçamento de complexidade ciclomática.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ComplexFn {
    /// Caminho relativo à raiz do projeto, com `/`.
    pub(crate) path: String,
    pub(crate) name: String,
    /// Linha da assinatura.
    pub(crate) line: usize,
    pub(crate) complexity: u64,
}

/// Resultado da conferência.
#[derive(Debug, Default)]
pub(crate) struct Report {
    /// Limite de linhas por arquivo; `None` quando desligado (`max_file_lines = 0`).
    pub(crate) limit: Option<u64>,
    /// Acima do limite, do maior para o menor.
    pub(crate) oversized: Vec<Oversized>,
    /// Limite de linhas por função; `None` quando desligado (`max_fn_lines = 0`).
    pub(crate) fn_limit: Option<u64>,
    /// Funções acima do limite, da maior para a menor.
    pub(crate) long_fns: Vec<LongFn>,
    /// Limite de complexidade por função; `None` quando desligado (`max_complexity = 0`).
    pub(crate) complexity_limit: Option<u64>,
    /// Funções acima do limite de complexidade, da mais complexa para a menos.
    pub(crate) complex_fns: Vec<ComplexFn>,
    /// Avisos de configuração ou de leitura (`RORS-AI-003`, pasta grande demais).
    pub(crate) warnings: Vec<String>,
}

/// `ai.budgets.<key>` do `rors.toml` (só dele, como as demais chaves de `[ai]`). `0` desliga;
/// valor inválido usa `default`, com aviso `RORS-AI-003`.
fn budget(table: Option<&toml::Table>, key: &str, default: u64, warnings: &mut Vec<String>) -> Option<u64> {
    let Some(value) = table.and_then(|t| t.get("ai")).and_then(|v| v.get("budgets")).and_then(|v| v.get(key)) else {
        return Some(default);
    };
    match value.as_integer().map(u64::try_from) {
        Some(Ok(0)) => None,
        Some(Ok(n)) => Some(n),
        _ => {
            warnings.push(format!(
                "[RORS-AI-003] `ai.budgets.{key} = {value}` inválido; use um inteiro (0 desliga). Usando {default}"
            ));
            Some(default)
        }
    }
}

/// Caminho relativo a `root`, com `/`.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Confere os `.rs` de `src/`, o da raiz e o de cada crate do workspace (ADR 0259), contra o
/// orçamento de linhas.
pub(crate) fn check(root: &Path) -> Report {
    let mut report = Report::default();
    // `rors.toml` inválido ou ausente: valem os padrões (a etapa `config` aponta o erro).
    let table = std::fs::read_to_string(root.join("rors.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    report.limit = budget(table.as_ref(), "max_file_lines", DEFAULT_MAX_FILE_LINES, &mut report.warnings);
    report.fn_limit = budget(table.as_ref(), "max_fn_lines", DEFAULT_MAX_FN_LINES, &mut report.warnings);
    report.complexity_limit = budget(table.as_ref(), "max_complexity", DEFAULT_MAX_COMPLEXITY, &mut report.warnings);
    if report.limit.is_none() && report.fn_limit.is_none() && report.complexity_limit.is_none() {
        return report;
    }
    let mut files = Vec::new();
    for package in std::iter::once(root.to_path_buf()).chain(crate::workspace::members(root)) {
        let src = package.join("src");
        // Um `src/` que é link simbólico não é seguido, como as pastas de dentro.
        if !std::fs::symlink_metadata(&src).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if let Err(why) = collect_rs(&src, 0, &mut files) {
            report.warnings.push(why);
            break;
        }
    }
    for path in files {
        if let Some(limit) = report.limit {
            let Ok(file) = std::fs::File::open(&path) else { continue };
            // Lido em blocos, sem guardar o arquivo; a contagem para em `MAX_COUNTED` linhas.
            let lines = BufReader::new(file).split(b'\n').take_while(Result::is_ok).take(MAX_COUNTED).count();
            let lines = u64::try_from(lines).unwrap_or(u64::MAX);
            if lines > limit {
                report.oversized.push(Oversized { path: relative(root, &path), lines });
            }
        }
        if report.fn_limit.is_some() || report.complexity_limit.is_some() {
            let mut visitor = FnVisitor {
                rel: &relative(root, &path),
                limit: report.fn_limit,
                complexity_limit: report.complexity_limit,
                long: &mut report.long_fns,
                complex: &mut report.complex_fns,
            };
            visitor.visit_path(&path);
        }
    }
    report.oversized.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.path.cmp(&b.path)));
    report.long_fns.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| (&a.path, a.line).cmp(&(&b.path, b.line))));
    report
        .complex_fns
        .sort_by(|a, b| b.complexity.cmp(&a.complexity).then_with(|| (&a.path, a.line).cmp(&(&b.path, b.line))));
    report
}

/// Mede as funções de um arquivo: linhas (da assinatura ao fim do corpo) e complexidade
/// ciclomática. Testes (`#[test]`, `#[cfg(test)]`) ficam de fora; arquivo grande demais ou que
/// não compila, também.
struct FnVisitor<'a> {
    rel: &'a str,
    limit: Option<u64>,
    complexity_limit: Option<u64>,
    long: &'a mut Vec<LongFn>,
    complex: &'a mut Vec<ComplexFn>,
}

/// `#[test]`, `#[cfg(test)]` e semelhantes (`#[tokio::test]`).
fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        let path = a.path();
        path.segments.last().is_some_and(|s| s.ident == "test")
            || (path.is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|i| i == "test"))
    })
}

impl FnVisitor<'_> {
    fn visit_path(&mut self, path: &Path) {
        if std::fs::metadata(path).map_or(true, |m| m.len() > MAX_PARSED) {
            return;
        }
        let Some(file) = std::fs::read_to_string(path).ok().and_then(|t| syn::parse_file(&t).ok()) else { return };
        self.visit_file(&file);
    }

    fn check(&mut self, ident: &syn::Ident, sig: &syn::Signature, block: &syn::Block) {
        let start = sig.span().start().line;
        if let Some(limit) = self.limit {
            let end = block.span().end().line;
            let lines = u64::try_from(end.saturating_sub(start).saturating_add(1)).unwrap_or(u64::MAX);
            if lines > limit {
                self.long.push(LongFn { path: self.rel.to_owned(), name: ident.to_string(), line: start, lines });
            }
        }
        if let Some(limit) = self.complexity_limit {
            let complexity = complexity(block);
            if complexity > limit {
                self.complex.push(ComplexFn {
                    path: self.rel.to_owned(),
                    name: ident.to_string(),
                    line: start,
                    complexity,
                });
            }
        }
    }
}

/// Complexidade ciclomática de McCabe: 1 + cada `if`, `while`, `for`, `loop`, braço de `match`
/// além do primeiro, `&&` e `||`. Closures contam na função; funções aninhadas, não (são
/// medidas à parte).
fn complexity(block: &syn::Block) -> u64 {
    struct Counter(u64);
    impl<'ast> Visit<'ast> for Counter {
        fn visit_expr(&mut self, expr: &'ast syn::Expr) {
            let add = match expr {
                syn::Expr::If(_) | syn::Expr::While(_) | syn::Expr::ForLoop(_) | syn::Expr::Loop(_) => 1,
                syn::Expr::Match(m) => u64::try_from(m.arms.len().saturating_sub(1)).unwrap_or(u64::MAX),
                syn::Expr::Binary(b) if matches!(b.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) => 1,
                _ => 0,
            };
            self.0 = self.0.saturating_add(add);
            syn::visit::visit_expr(self, expr);
        }

        fn visit_item_fn(&mut self, _: &'ast syn::ItemFn) {}

        fn visit_item_impl(&mut self, _: &'ast syn::ItemImpl) {}
    }
    let mut counter = Counter(1);
    counter.visit_block(block);
    counter.0
}

impl<'ast> Visit<'ast> for FnVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if !is_test(&node.attrs) {
            syn::visit::visit_item_mod(self, node);
        }
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        if !is_test(&node.attrs) {
            self.check(&node.sig.ident, &node.sig, &node.block);
            syn::visit::visit_item_fn(self, node);
        }
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if !is_test(&node.attrs) {
            self.check(&node.sig.ident, &node.sig, &node.block);
            syn::visit::visit_impl_item_fn(self, node);
        }
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        if let Some(block) = &node.default
            && !is_test(&node.attrs)
        {
            self.check(&node.sig.ident, &node.sig, block);
        }
        syn::visit::visit_trait_item_fn(self, node);
    }
}

fn collect_rs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("pastas com mais de {MAX_DEPTH} níveis em src/ não foram conferidas"));
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if out.len() >= MAX_FILES {
            return Err(format!("mais de {MAX_FILES} arquivos em src/; só os primeiros foram conferidos"));
        }
        // Links simbólicos podem sair do projeto ou formar ciclos: não são seguidos.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            collect_rs(&path, depth + 1, out)?;
        } else if meta.is_file() && path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, lines: usize) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "// linha\n".repeat(lines)).unwrap();
    }

    #[test]
    fn files_over_the_budget_are_listed_largest_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/main.rs", 400);
        write(root, "src/features/orders/actions.rs", 401);
        write(root, "src/features/orders/records.rs", 900);
        write(root, "src/notas.txt", 2000);
        let report = check(root);
        assert_eq!(report.limit, Some(DEFAULT_MAX_FILE_LINES));
        assert_eq!(
            report.oversized,
            [
                Oversized { path: "src/features/orders/records.rs".into(), lines: 900 },
                Oversized { path: "src/features/orders/actions.rs".into(), lines: 401 },
            ]
        );
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn the_budget_comes_from_rors_toml_and_zero_turns_it_off() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/main.rs", 120);
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_file_lines = 100\n").unwrap();
        assert_eq!(check(root).oversized.len(), 1);
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_file_lines = 0\n").unwrap();
        let off = check(root);
        assert_eq!(off.limit, None);
        assert!(off.oversized.is_empty());
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_file_lines = -5\n").unwrap();
        let invalid = check(root);
        assert_eq!(invalid.limit, Some(DEFAULT_MAX_FILE_LINES));
        assert!(invalid.warnings[0].contains("RORS-AI-003"), "{:?}", invalid.warnings);
    }

    #[test]
    fn long_functions_are_listed_but_tests_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let body = |n: usize| "    let _x = 1;\n".repeat(n);
        let text = format!(
            "fn curta() {{\n{}}}\n\nstruct S;\nimpl S {{\n    fn longa(&self) {{\n{}    }}\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n    #[test]\n    fn teste_longo() {{\n{}    }}\n}}\n",
            body(58),
            body(70),
            body(90)
        );
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), text).unwrap();
        let report = check(root);
        assert_eq!(report.fn_limit, Some(DEFAULT_MAX_FN_LINES));
        assert_eq!(report.long_fns, [LongFn { path: "src/lib.rs".into(), name: "longa".into(), line: 64, lines: 72 }]);

        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_fn_lines = 0\n").unwrap();
        assert!(check(root).long_fns.is_empty());
        std::fs::write(root.join("src/lib.rs"), "fn quebrado( {\n").unwrap();
        std::fs::write(root.join("rors.toml"), "").unwrap();
        assert!(check(root).long_fns.is_empty(), "arquivo que não compila é pulado");
    }

    #[test]
    fn the_crates_of_a_workspace_are_measured_too() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\".\", \"crates/*\"]\n").unwrap();
        std::fs::create_dir_all(root.join("crates/core/src")).unwrap();
        std::fs::write(root.join("crates/core/Cargo.toml"), "[package]\nname = \"core\"\n").unwrap();
        write(&root.join("crates/core/src"), "grande.rs", 500);
        let report = check(root);
        let paths: Vec<&str> = report.oversized.iter().map(|o| o.path.as_str()).collect();
        assert_eq!(paths, ["crates/core/src/grande.rs"]);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "grande.rs", 1000);
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("src/fora")).unwrap();
        assert!(check(dir.path()).oversized.is_empty());
    }

    #[test]
    fn complex_functions_are_listed_by_cyclomatic_complexity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        // 1 + 3 `if` + 2 braços extras + `&&` + `for` = 8; a aninhada (1 + 1 `if`) é medida à parte.
        let text = "fn decide(a: i32, b: bool) -> i32 {\n\
                    \x20   fn ajuda(x: i32) -> i32 { if x > 0 { 1 } else { 0 } }\n\
                    \x20   if a > 0 && b { return 1; }\n\
                    \x20   if a < -10 { return 2; } else if a < 0 { return 3; }\n\
                    \x20   for _ in 0..a { }\n\
                    \x20   match a { 0 => 4, 1 => 5, _ => ajuda(a) }\n\
                    }\n\
                    fn simples() -> i32 { 1 }\n";
        std::fs::write(root.join("src/lib.rs"), text).unwrap();
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_complexity = 3\n").unwrap();
        let report = check(root);
        assert_eq!(report.complexity_limit, Some(3));
        assert_eq!(
            report.complex_fns,
            [ComplexFn { path: "src/lib.rs".into(), name: "decide".into(), line: 1, complexity: 8 }]
        );
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_complexity = 8\n").unwrap();
        assert!(check(root).complex_fns.is_empty(), "no limite não avisa");
        std::fs::write(root.join("rors.toml"), "[ai.budgets]\nmax_complexity = 0\n").unwrap();
        let off = check(root);
        assert_eq!((off.complexity_limit, off.complex_fns.len()), (None, 0));
        assert_eq!(check(tempfile::tempdir().unwrap().path()).complexity_limit, Some(DEFAULT_MAX_COMPLEXITY));
    }
}
