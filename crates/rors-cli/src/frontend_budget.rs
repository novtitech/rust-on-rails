//! Orçamento por página (`[frontend.budget] page_js` e `page_css`, docs/05 §5.10, ADRs 0354 e
//! 0355): depois do `npm run build`, o `rors build` soma pelo manifest do Vite o que cada página
//! carrega e falha (`RORS-VIEW-006`) se uma passar do limite.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use rors_core::config::FrontendSection;
use serde_json::Value;

/// Manifest do Vite dentro de `frontend.build_dir`.
const MANIFEST: &str = ".vite/manifest.json";
/// Maior manifest lido: um projeto grande tem dezenas de KiB.
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
/// Mais chunks visitados por página (proteção contra manifests forjados).
const MAX_CHUNKS: usize = 10_000;
/// Arquivos citados na mensagem de cada página, dos maiores para os menores.
const LARGEST: usize = 3;

/// O tipo de arquivo de um orçamento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Asset {
    Js,
    Css,
}

impl Asset {
    /// A chave de `[frontend.budget]`.
    fn key(self) -> &'static str {
        match self {
            Self::Js => "page_js",
            Self::Css => "page_css",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Js => "JavaScript",
            Self::Css => "CSS",
        }
    }
}

/// Os limites de `[frontend.budget]`, em bytes; `None` desliga o do tipo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Limits {
    pub(crate) js: Option<u64>,
    pub(crate) css: Option<u64>,
}

impl Limits {
    fn of(self, asset: Asset) -> Option<u64> {
        match asset {
            Asset::Js => self.js,
            Asset::Css => self.css,
        }
    }
}

/// Uma página acima do orçamento.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Oversized {
    pub(crate) asset: Asset,
    /// Chave da página no manifest (`src/pages/Home.tsx`), ou a entrada quando não há páginas.
    pub(crate) page: String,
    pub(crate) bytes: u64,
    /// Os maiores arquivos da página, com o tamanho.
    pub(crate) largest: Vec<(String, u64)>,
}

/// O orçamento lido do `rors.toml`, ou `None` sem `[frontend]` com React ou sem orçamento.
///
/// # Errors
///
/// O texto do erro se o `rors.toml` ou o orçamento forem inválidos.
pub(crate) fn configured(root: &Path) -> Result<Option<(FrontendSection, Limits)>, String> {
    let Ok(text) = std::fs::read_to_string(root.join("rors.toml")) else { return Ok(None) };
    let table: toml::Table = text.parse().map_err(|e| format!("rors.toml inválido: {e}"))?;
    let Some(section) = table.get("frontend") else { return Ok(None) };
    let frontend: FrontendSection =
        section.clone().try_into().map_err(|e| format!("`[frontend]` inválido no rors.toml: {e}"))?;
    if !frontend.is_react() {
        return Ok(None);
    }
    let limits = Limits { js: frontend.budget.page_js_bytes()?, css: frontend.budget.page_css_bytes()? };
    if limits == Limits::default() {
        return Ok(None);
    }
    Ok(Some((frontend, limits)))
}

/// As páginas acima dos limites: o JavaScript antes do CSS, e em cada um da maior para a menor.
///
/// # Errors
///
/// O texto do erro se o manifest faltar, for inválido ou não tiver `frontend.entry`.
pub(crate) fn check(root: &Path, frontend: &FrontendSection, limits: Limits) -> Result<Vec<Oversized>, String> {
    let build = root.join(&frontend.build_dir);
    let path = build.join(MANIFEST);
    let size = std::fs::metadata(&path)
        .map_err(|_| format!("[RORS-VIEW-002] {} não existe; o `npm run build` em web/ o gera", display(root, &path)))?
        .len();
    if size > MAX_MANIFEST_BYTES {
        return Err(format!("[RORS-VIEW-002] {} passa de 4 MiB", display(root, &path)));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("[RORS-VIEW-002] {}: {e}", display(root, &path)))?;
    let manifest: BTreeMap<String, Value> = serde_json::from_str(&text)
        .map_err(|e| format!("[RORS-VIEW-002] {} não é um manifest do Vite: {e}", display(root, &path)))?;
    if !manifest.contains_key(&frontend.entry) {
        return Err(format!("[RORS-VIEW-002] o manifest não tem a entrada `{}` (`frontend.entry`)", frontend.entry));
    }
    // Cada página é uma entrada dinâmica (o `import.meta.glob` do `createBridgeApp`); sem
    // nenhuma, a entrada sozinha é a página.
    let pages: Vec<&String> = manifest
        .iter()
        .filter(|(_, chunk)| chunk.get("isDynamicEntry").and_then(Value::as_bool) == Some(true))
        .map(|(key, _)| key)
        .collect();
    let pages = if pages.is_empty() { vec![&frontend.entry] } else { pages };
    let mut sizes = BTreeMap::new();
    let mut out = Vec::new();
    for page in pages {
        let loaded = static_files(&manifest, [frontend.entry.as_str(), page.as_str()])?;
        for (asset, files) in [(Asset::Js, loaded.js), (Asset::Css, loaded.css)] {
            let Some(limit) = limits.of(asset) else { continue };
            let mut weighed = Vec::with_capacity(files.len());
            for file in files {
                let bytes = match sizes.get(&file) {
                    Some(bytes) => *bytes,
                    None => {
                        let bytes = file_size(&build, &file)?;
                        sizes.insert(file.clone(), bytes);
                        bytes
                    }
                };
                weighed.push((file, bytes));
            }
            let total = weighed.iter().fold(0_u64, |sum, (_, b)| sum.saturating_add(*b));
            if total > limit {
                weighed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                weighed.truncate(LARGEST);
                out.push(Oversized { asset, page: page.clone(), bytes: total, largest: weighed });
            }
        }
    }
    out.sort_by(|a, b| a.asset.cmp(&b.asset).then_with(|| b.bytes.cmp(&a.bytes)).then_with(|| a.page.cmp(&b.page)));
    Ok(out)
}

/// Os arquivos que uma página carrega ao abrir, por tipo.
#[derive(Debug, Default)]
struct Loaded {
    js: BTreeSet<String>,
    css: BTreeSet<String>,
}

/// Os arquivos `.js` e o `css` que os chunks `roots` carregam, eles e os `imports` estáticos,
/// cada um uma vez. Os `dynamicImports` ficam de fora: só carregam quando o código pede.
fn static_files<'a>(
    manifest: &BTreeMap<String, Value>,
    roots: impl IntoIterator<Item = &'a str>,
) -> Result<Loaded, String> {
    let mut seen = BTreeSet::new();
    let mut files = Loaded::default();
    let mut pending: Vec<&str> = roots.into_iter().collect();
    while let Some(key) = pending.pop() {
        if !seen.insert(key) {
            continue;
        }
        if seen.len() > MAX_CHUNKS {
            return Err(format!("[RORS-VIEW-002] o manifest passa de {MAX_CHUNKS} chunks por página"));
        }
        let Some(chunk) = manifest.get(key) else {
            return Err(format!("[RORS-VIEW-002] o manifest cita o chunk `{key}`, que não está nele"));
        };
        if let Some(file) = chunk.get("file").and_then(Value::as_str) {
            // Todo caminho do manifest é conferido, não só o dos `.js`: um manifest forjado falha.
            inside_build(file)?;
            if file.ends_with(".js") || file.ends_with(".mjs") {
                files.js.insert(file.to_owned());
            } else if file.ends_with(".css") {
                files.css.insert(file.to_owned());
            }
        }
        // O CSS que o Vite extrai de um chunk vem em `css`, e o navegador o carrega junto.
        for css in chunk.get("css").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            inside_build(css)?;
            files.css.insert(css.to_owned());
        }
        if let Some(imports) = chunk.get("imports").and_then(Value::as_array) {
            pending.extend(imports.iter().filter_map(Value::as_str));
        }
    }
    Ok(files)
}

/// O tamanho de `file`, relativo a `build`. O caminho vem do manifest: só partes normais, sem
/// `..` nem raiz, para não sair da pasta do build.
fn file_size(build: &Path, file: &str) -> Result<u64, String> {
    std::fs::metadata(build.join(inside_build(file)?))
        .map(|m| m.len())
        .map_err(|_| format!("[RORS-VIEW-002] o manifest cita `{file}`, que não está na pasta do build"))
}

/// `file` como caminho relativo só com partes normais.
fn inside_build(file: &str) -> Result<&Path, String> {
    let relative = Path::new(file);
    if file.is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("[RORS-VIEW-002] o manifest cita `{file}`, fora da pasta do build"));
    }
    Ok(relative)
}

/// A mensagem do `RORS-VIEW-006` para as páginas acima dos limites.
pub(crate) fn message(oversized: &[Oversized], limits: Limits) -> String {
    let mut text = format!("[RORS-VIEW-006] {} página(s) passa(m) do orçamento:", oversized.len());
    for asset in [Asset::Js, Asset::Css] {
        let (Some(limit), true) = (limits.of(asset), oversized.iter().any(|p| p.asset == asset)) else { continue };
        text.push_str(&format!("\n  {} acima de `frontend.budget.{}` ({}):", asset.label(), asset.key(), kb(limit)));
        for page in oversized.iter().filter(|p| p.asset == asset) {
            let files: Vec<String> = page.largest.iter().map(|(f, b)| format!("{f} {}", kb(*b))).collect();
            text.push_str(&format!("\n  - {}: {} (maiores: {})", page.page, kb(page.bytes), files.join(", ")));
        }
    }
    text.push_str(
        "\n  Carregue sob demanda com `import()`, troque bibliotecas grandes, tire o CSS sem uso ou aumente \
         `[frontend.budget]` no rors.toml",
    );
    text
}

/// `151.2 KB` (potências de 1000, como o `KB` do orçamento).
fn kb(bytes: u64) -> String {
    let tenths = bytes.saturating_add(50) / 100;
    format!("{}.{} KB", tenths / 10, tenths % 10)
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let full = dir.path().join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, content).unwrap();
        }
        dir
    }

    fn react() -> FrontendSection {
        toml::from_str("kind = \"react\"").unwrap()
    }

    fn js(limit: u64) -> Limits {
        Limits { js: Some(limit), css: None }
    }

    fn css(limit: u64) -> Limits {
        Limits { js: None, css: Some(limit) }
    }

    /// A entrada importa o vendor e traz o `main.css`; o vendor importa um chunk que é só CSS;
    /// `Home` é pequena; `Report` importa um gráfico pesado, que importa de volta o vendor
    /// (ciclo), e tem CSS próprio; o `_lazy.js` só entra por `dynamicImports`.
    const MANIFEST_JSON: &str = r#"{
        "src/main.tsx": { "file": "assets/main.js", "isEntry": true, "imports": ["_vendor.js"],
                          "dynamicImports": ["src/pages/Home.tsx", "src/pages/Report.tsx"], "css": ["assets/main.css"] },
        "_vendor.js": { "file": "assets/vendor.js", "imports": ["_chart.js"] },
        "src/pages/Home.tsx": { "file": "assets/Home.js", "isDynamicEntry": true, "imports": ["_vendor.js"] },
        "src/pages/Report.tsx": { "file": "assets/Report.js", "isDynamicEntry": true, "imports": ["_heavy.js"],
                                  "dynamicImports": ["_lazy.js"], "css": ["assets/Report.css"] },
        "_heavy.js": { "file": "assets/heavy.js", "imports": ["_vendor.js"] },
        "_chart.js": { "file": "assets/chart.css" },
        "_lazy.js": { "file": "assets/lazy.js", "css": ["assets/lazy.css"] }
    }"#;

    fn built(manifest: &str) -> tempfile::TempDir {
        let x = |n: usize| "x".repeat(n);
        project(&[
            ("public/build/.vite/manifest.json", manifest),
            ("public/build/assets/main.js", &x(1_000)),
            ("public/build/assets/vendor.js", &x(40_000)),
            ("public/build/assets/Home.js", &x(2_000)),
            ("public/build/assets/Report.js", &x(3_000)),
            ("public/build/assets/heavy.js", &x(60_000)),
            ("public/build/assets/lazy.js", &x(500_000)),
            ("public/build/assets/main.css", &x(5_000)),
            ("public/build/assets/chart.css", &x(7_000)),
            ("public/build/assets/Report.css", &x(4_000)),
            ("public/build/assets/lazy.css", &x(500_000)),
        ])
    }

    #[test]
    fn each_page_weighs_the_entry_plus_its_static_imports_once() {
        let dir = built(MANIFEST_JSON);
        // Home: main 1000 + vendor 40000 + Home 2000 = 43000. Report: main + vendor + Report 3000
        // + heavy 60000 = 104000. O CSS e o `dynamicImports` não contam; o vendor conta uma vez.
        assert_eq!(check(dir.path(), &react(), js(104_000)).unwrap(), []);
        let over = check(dir.path(), &react(), js(50_000)).unwrap();
        assert_eq!(
            over,
            [Oversized {
                asset: Asset::Js,
                page: "src/pages/Report.tsx".into(),
                bytes: 104_000,
                largest: vec![
                    ("assets/heavy.js".into(), 60_000),
                    ("assets/vendor.js".into(), 40_000),
                    ("assets/Report.js".into(), 3_000)
                ],
            }]
        );
        let text = message(&over, js(50_000));
        assert!(text.starts_with("[RORS-VIEW-006] 1 página(s)"), "{text}");
        assert!(text.contains("JavaScript acima de `frontend.budget.page_js` (50.0 KB)"), "{text}");
        assert!(text.contains("src/pages/Report.tsx: 104.0 KB (maiores: assets/heavy.js 60.0 KB"), "{text}");
        assert!(!text.contains("CSS acima"), "{text}");
        let both = check(dir.path(), &react(), js(1_000)).unwrap();
        assert_eq!(
            both.iter().map(|p| p.page.as_str()).collect::<Vec<_>>(),
            ["src/pages/Report.tsx", "src/pages/Home.tsx"]
        );
    }

    #[test]
    fn the_css_budget_counts_the_css_each_page_loads_with_it() {
        let dir = built(MANIFEST_JSON);
        // Home: main.css 5000 + chart.css 7000 = 12000. Report: + Report.css 4000 = 16000. O
        // `lazy.css` vem de um `dynamicImports` e não conta.
        assert_eq!(check(dir.path(), &react(), css(16_000)).unwrap(), []);
        let over = check(dir.path(), &react(), css(12_000)).unwrap();
        assert_eq!(
            over.iter().map(|p| (p.asset, p.page.as_str(), p.bytes)).collect::<Vec<_>>(),
            [(Asset::Css, "src/pages/Report.tsx", 16_000)]
        );
        // Os dois orçamentos juntos: o JavaScript primeiro, cada um com a sua chave na mensagem.
        let limits = Limits { js: Some(50_000), css: Some(12_000) };
        let over = check(dir.path(), &react(), limits).unwrap();
        assert_eq!(over.iter().map(|p| p.asset).collect::<Vec<_>>(), [Asset::Js, Asset::Css]);
        let text = message(&over, limits);
        assert!(text.starts_with("[RORS-VIEW-006] 2 página(s)"), "{text}");
        let js_at = text.find("JavaScript acima de `frontend.budget.page_js` (50.0 KB)").expect("JavaScript");
        let css_at = text.find("CSS acima de `frontend.budget.page_css` (12.0 KB)").expect("CSS");
        assert!(js_at < css_at, "{text}");
        assert!(text.contains("src/pages/Report.tsx: 16.0 KB (maiores: assets/chart.css 7.0 KB"), "{text}");
        let forged = built(r#"{ "src/main.tsx": { "file": "assets/main.js", "css": ["../segredo.css"] } }"#);
        assert!(check(forged.path(), &react(), css(1)).unwrap_err().contains("fora da pasta do build"));
        // Mesmo só com o orçamento de JavaScript, um caminho de CSS forjado falha o manifest.
        assert!(check(forged.path(), &react(), js(1_000_000)).unwrap_err().contains("fora da pasta do build"));
    }

    #[test]
    fn without_pages_the_entry_alone_is_weighed() {
        let dir = built(
            r#"{ "src/main.tsx": { "file": "assets/main.js", "isEntry": true, "imports": ["_vendor.js"] },
                             "_vendor.js": { "file": "assets/vendor.js" } }"#,
        );
        let over = check(dir.path(), &react(), js(40_000)).unwrap();
        assert_eq!(over.iter().map(|p| (p.page.as_str(), p.bytes)).collect::<Vec<_>>(), [("src/main.tsx", 41_000)]);
    }

    #[test]
    fn a_broken_or_forged_manifest_fails_instead_of_passing() {
        let missing = project(&[]);
        assert!(check(missing.path(), &react(), js(1)).unwrap_err().contains("RORS-VIEW-002"));
        let no_entry = built(r#"{ "src/other.tsx": { "file": "assets/main.js" } }"#);
        assert!(check(no_entry.path(), &react(), js(1)).unwrap_err().contains("`src/main.tsx`"));
        let escaping = built(r#"{ "src/main.tsx": { "file": "../../rors.toml", "isEntry": true } }"#);
        assert!(check(escaping.path(), &react(), js(1)).unwrap_err().contains("fora da pasta do build"));
        let absolute = built(r#"{ "src/main.tsx": { "file": "/etc/passwd.js", "isEntry": true } }"#);
        assert!(check(absolute.path(), &react(), js(1)).unwrap_err().contains("fora da pasta do build"));
        let dangling = built(r#"{ "src/main.tsx": { "file": "assets/main.js", "imports": ["_sumiu.js"] } }"#);
        assert!(check(dangling.path(), &react(), js(1)).unwrap_err().contains("`_sumiu.js`"));
        let absent = built(r#"{ "src/main.tsx": { "file": "assets/nao-gerado.js" } }"#);
        assert!(check(absent.path(), &react(), js(1)).unwrap_err().contains("não está na pasta do build"));
    }

    #[test]
    fn the_budget_comes_from_rors_toml_only_for_react_with_a_limit() {
        let read = |toml: &str| configured(project(&[("rors.toml", toml)]).path()).map(|c| c.map(|(_, limits)| limits));
        let react = |budget: &str| format!("[frontend]\nkind = \"react\"\n[frontend.budget]\n{budget}\n");
        assert_eq!(read("[app]\nname = \"x\"\n"), Ok(None));
        assert_eq!(read("[frontend]\nkind = \"react\"\n"), Ok(None), "sem orçamento, desligado");
        assert_eq!(read("[frontend]\nkind = \"none\"\n[frontend.budget]\npage_js = \"1KB\"\n"), Ok(None));
        assert_eq!(read(&react("page_js = \"150KB\"")), Ok(Some(js(150_000))));
        assert_eq!(read(&react("page_css = \"30KB\"")), Ok(Some(css(30_000))));
        assert_eq!(
            read(&react("page_js = \"150KB\"\npage_css = \"30KB\"")),
            Ok(Some(Limits { js: Some(150_000), css: Some(30_000) }))
        );
        let err = read(&react("page_js = \"150kb\"")).unwrap_err();
        assert!(err.contains("frontend.budget.page_js"), "{err}");
        let err = read(&react("page_css = \"0\"")).unwrap_err();
        assert!(err.contains("frontend.budget.page_css"), "{err}");
        assert!(read(&react("pagejs = \"1KB\"")).is_err());
        assert_eq!(configured(project(&[]).path()), Ok(None), "sem rors.toml");
    }
}
