//! SBOM do pacote do `rors build` (ADR 0234): um documento CycloneDX 1.6 com as crates que entram
//! no binário. O `cargo tree` (resolver de features da edição, só a plataforma do build) diz
//! quais crates entram; o `cargo metadata` dá a origem, a licença e o grafo; o `Cargo.lock` dá o
//! SHA-256 de cada crate do registro.
//!
//! Entram as dependências normais e de build, a partir do pacote do app; as de desenvolvimento
//! ficam de fora. O `cargo metadata` sozinho unifica as features de todas as dependências e
//! listaria crates que o build não compila (como os drivers de banco desligados). A origem de cada crate fora do crates.io aparece só pelo tipo (`git`, `path`,
//! `registry`): URLs e caminhos locais não vão para o documento.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

/// Nome do SBOM dentro do pacote.
pub const FILE: &str = "sbom.cdx.json";

/// Nome do CBOM dentro do pacote (ADR 0235).
pub const CBOM_FILE: &str = "cbom.cdx.json";

/// Os documentos do pacote, em JSON.
#[derive(Debug, Clone)]
pub struct Boms {
    /// O SBOM: todas as crates compiladas.
    pub sbom: String,
    /// O CBOM: os algoritmos e protocolos das crates de criptografia compiladas (ADR 0235).
    pub cbom: String,
}

/// A origem do crates.io no `cargo metadata` e no `Cargo.lock`, nos dois protocolos.
const CRATES_IO: [&str; 2] =
    ["registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/"];

/// O SBOM e o CBOM do projeto em `root`, com o horário do build, para a plataforma do build:
/// `target` (`rors build --target`, ADR 0238) ou a do `rustc`.
pub fn collect(root: &Path, built_at: &str, target: Option<&str>) -> Result<Boms> {
    let host = match target {
        Some(target) => target.to_owned(),
        None => host_triple()?,
    };
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["metadata", "--format-version", "1", "--filter-platform", &host]);
    if root.join("Cargo.lock").is_file() {
        cmd.arg("--locked");
    }
    let out = crate::process::output_with_timeout(cmd, Duration::from_secs(120))
        .context("não foi possível executar `cargo metadata` (o cargo está no PATH?)")?
        .context("`cargo metadata` passou de 2 min")?;
    if !out.status.success() {
        bail!("`cargo metadata` falhou ao montar o SBOM:\n{}", String::from_utf8_lossy(&out.stderr));
    }
    let meta: Value = serde_json::from_slice(&out.stdout).context("saída do `cargo metadata` não é JSON")?;
    let lock = meta
        .get("workspace_root")
        .and_then(Value::as_str)
        .and_then(|ws| std::fs::read_to_string(Path::new(ws).join("Cargo.lock")).ok())
        .map(|text| text.parse::<toml::Table>())
        .transpose()
        .context("Cargo.lock inválido")?;
    boms(&meta, lock.as_ref(), tree_packages(root, &host)?, built_at)
}

/// O SBOM e, das mesmas crates (sem o app), o CBOM.
fn boms(meta: &Value, lock: Option<&toml::Table>, mut keep: BTreeSet<String>, built_at: &str) -> Result<Boms> {
    let doc = document(meta, lock, Some(&keep), built_at)?;
    let app =
        doc.pointer("/metadata/component/name").and_then(Value::as_str).context("SBOM sem o nome do app")?.to_owned();
    if let Some(version) = doc.pointer("/metadata/component/version").and_then(Value::as_str) {
        keep.remove(&format!("{app}@{version}"));
    }
    let cbom = crate::crypto_inventory::bundle_cbom(&app, &keep, built_at);
    Ok(Boms { sbom: serde_json::to_string_pretty(&doc)? + "\n", cbom: serde_json::to_string_pretty(&cbom)? + "\n" })
}

/// As crates (`nome@versão`) que o `cargo build` compila para a plataforma do build.
fn tree_packages(root: &Path, target: &str) -> Result<BTreeSet<String>> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).args(["tree", "--edges", "normal,build", "--prefix", "none", "--format", "{p}"]);
    cmd.args(["--target", target]);
    if root.join("Cargo.lock").is_file() {
        cmd.arg("--locked");
    }
    let out = crate::process::output_with_timeout(cmd, Duration::from_secs(120))
        .context("não foi possível executar `cargo tree` (o cargo está no PATH?)")?
        .context("`cargo tree` passou de 2 min")?;
    if !out.status.success() {
        bail!("`cargo tree` falhou ao montar o SBOM:\n{}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(parse_tree(&String::from_utf8_lossy(&out.stdout)))
}

/// Cada linha do `cargo tree --format {p}` começa com `nome vVERSÃO`.
fn parse_tree(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?;
            let version = words.next()?.strip_prefix('v')?;
            Some(format!("{name}@{version}"))
        })
        .collect()
}

/// A plataforma do `rustc` (`host:` do `rustc -vV`): o build de release é para ela.
fn host_triple() -> Result<String> {
    let mut cmd = Command::new("rustc");
    cmd.arg("-vV");
    let out = crate::process::output_with_timeout(cmd, Duration::from_secs(30))
        .context("não foi possível executar `rustc -vV` (o rustc está no PATH?)")?
        .context("`rustc -vV` passou de 30 s")?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(|h| h.trim().to_owned())
        .context("`rustc -vV` sem a linha `host:`")
}

/// Uma crate do grafo.
struct Crate<'a> {
    name: &'a str,
    version: &'a str,
    source: Option<&'a str>,
    license: Option<&'a str>,
}

impl Crate<'_> {
    fn is_crates_io(&self) -> bool {
        self.source.is_some_and(|s| CRATES_IO.contains(&s))
    }

    /// O tipo da origem, sem a URL nem o caminho.
    fn source_kind(&self) -> &'static str {
        match self.source {
            None => "path",
            Some(s) if s.starts_with("git+") => "git",
            Some(_) => "registry",
        }
    }
}

/// O documento CycloneDX 1.6 a partir da saída do `cargo metadata` e do `Cargo.lock`.
///
/// Com `keep`, só as crates dele (`nome@versão`) entram, além do app.
fn document(
    meta: &Value,
    lock: Option<&toml::Table>,
    keep: Option<&BTreeSet<String>>,
    built_at: &str,
) -> Result<Value> {
    let packages: BTreeMap<&str, Crate<'_>> = meta
        .get("packages")
        .and_then(Value::as_array)
        .context("`cargo metadata` sem packages")?
        .iter()
        .filter_map(|p| {
            let field = |k: &str| p.get(k).and_then(Value::as_str);
            Some((
                field("id")?,
                Crate {
                    name: field("name")?,
                    version: field("version")?,
                    source: field("source"),
                    license: field("license"),
                },
            ))
        })
        .collect();
    let resolve = meta.get("resolve").context("`cargo metadata` sem resolve")?;
    let root = resolve
        .get("root")
        .and_then(Value::as_str)
        .context("o Cargo.toml da raiz não tem [package]: o SBOM parte do pacote do app")?;
    // Para cada crate, as dependências que vão para o binário (normais e de build).
    let edges: BTreeMap<&str, Vec<&str>> = resolve
        .get("nodes")
        .and_then(Value::as_array)
        .context("`cargo metadata` sem resolve.nodes")?
        .iter()
        .filter_map(|node| {
            let id = node.get("id")?.as_str()?;
            let deps = node
                .get("deps")?
                .as_array()?
                .iter()
                .filter(|d| {
                    d.get("dep_kinds")
                        .and_then(Value::as_array)
                        .is_some_and(|kinds| kinds.iter().any(|k| k.get("kind").and_then(Value::as_str) != Some("dev")))
                })
                .filter_map(|d| d.get("pkg")?.as_str())
                .collect();
            Some((id, deps))
        })
        .collect();

    let mut reached = BTreeSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(id) = queue.pop_front() {
        for dep in edges.get(id).into_iter().flatten() {
            let kept = keep.is_none_or(|keep| {
                packages.get(dep).is_some_and(|c| keep.contains(&format!("{}@{}", c.name, c.version)))
            });
            if kept && reached.insert(dep) {
                queue.push_back(dep);
            }
        }
    }

    let checksums = lock_checksums(lock);
    // A referência de cada crate: o purl no crates.io, `nome@versão` nas demais, sem repetir.
    let mut refs: BTreeMap<&str, String> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for id in &reached {
        let c = packages.get(id).with_context(|| format!("`cargo metadata` sem o pacote {id}"))?;
        let base = if c.is_crates_io() { purl(c) } else { format!("{}@{}#{}", c.name, c.version, c.source_kind()) };
        let mut candidate = base.clone();
        let mut n = 2;
        while !taken.insert(candidate.clone()) {
            candidate = format!("{base}-{n}");
            n += 1;
        }
        refs.insert(id, candidate);
    }
    let reference = |id: &str| refs.get(id).cloned().unwrap_or_default();

    // Em ordem pela referência, para o documento sair igual a cada build.
    let components: BTreeMap<String, Value> = reached
        .iter()
        .filter(|id| **id != root)
        .filter_map(|id| {
            let c = packages.get(id)?;
            let mut component = Map::new();
            component.insert("type".into(), json!("library"));
            component.insert("bom-ref".into(), json!(reference(id)));
            component.insert("name".into(), json!(c.name));
            component.insert("version".into(), json!(c.version));
            if c.is_crates_io() {
                component.insert("purl".into(), json!(purl(c)));
            } else {
                component.insert("properties".into(), json!([{ "name": "rors:source", "value": c.source_kind() }]));
            }
            if let Some(license) = c.license {
                component.insert("licenses".into(), json!([{ "expression": license }]));
            }
            if let Some(sum) = c.source.and_then(|s| checksums.get(&(c.name, c.version, s))) {
                component.insert("hashes".into(), json!([{ "alg": "SHA-256", "content": sum }]));
            }
            Some((reference(id), Value::Object(component)))
        })
        .collect();

    let dependencies: BTreeMap<String, Value> = reached
        .iter()
        .map(|id| {
            let on: BTreeSet<String> =
                edges.get(id).into_iter().flatten().filter(|d| reached.contains(*d)).map(|d| reference(d)).collect();
            (reference(id), json!({ "ref": reference(id), "dependsOn": on }))
        })
        .collect();

    let app = packages.get(root).context("`cargo metadata` sem o pacote do app")?;
    let mut application = Map::new();
    application.insert("type".into(), json!("application"));
    application.insert("bom-ref".into(), json!(reference(root)));
    application.insert("name".into(), json!(app.name));
    application.insert("version".into(), json!(app.version));
    if let Some(license) = app.license {
        application.insert("licenses".into(), json!([{ "expression": license }]));
    }
    Ok(json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "timestamp": built_at,
            "tools": { "components": [{ "type": "application", "name": "rors", "version": env!("CARGO_PKG_VERSION") }] },
            "component": application,
        },
        "components": components.into_values().collect::<Vec<_>>(),
        "dependencies": dependencies.into_values().collect::<Vec<_>>(),
    }))
}

/// `pkg:cargo/<nome>@<versão>`: nomes e versões de crates não precisam de escape no purl.
fn purl(c: &Crate<'_>) -> String {
    format!("pkg:cargo/{}@{}", c.name, c.version)
}

/// O `checksum` de cada `[[package]]` do `Cargo.lock`, por nome, versão e origem.
fn lock_checksums(lock: Option<&toml::Table>) -> BTreeMap<(&str, &str, &str), &str> {
    lock.and_then(|l| l.get("package"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let field = |k: &str| p.get(k).and_then(toml::Value::as_str);
            Some(((field("name")?, field("version")?, field("source")?), field("checksum")?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn pkg(id: &str, name: &str, version: &str, source: Option<&str>, license: Option<&str>) -> Value {
        json!({ "id": id, "name": name, "version": version, "source": source, "license": license })
    }

    fn dep(pkg: &str, kinds: &[Option<&str>]) -> Value {
        json!({ "pkg": pkg, "dep_kinds": kinds.iter().map(|k| json!({ "kind": k, "target": null })).collect::<Vec<_>>() })
    }

    /// O app depende de `serde` (normal), `cc` (build), `proptest` (dev), uma crate local e uma
    /// de git; `serde` depende de `serde_derive`.
    fn metadata() -> Value {
        json!({
            "packages": [
                pkg("path+file:///home/alguem/loja#0.1.0", "loja", "0.1.0", None, Some("MIT")),
                pkg("serde", "serde", "1.0.200", Some(IO), Some("MIT OR Apache-2.0")),
                pkg("serde_derive", "serde_derive", "1.0.200", Some(IO), Some("MIT OR Apache-2.0")),
                pkg("cc", "cc", "1.1.0", Some("sparse+https://index.crates.io/"), Some("MIT")),
                pkg("proptest", "proptest", "1.5.0", Some(IO), Some("MIT")),
                pkg("path+file:///home/alguem/loja/crates/util#0.1.0", "util", "0.1.0", None, None),
                pkg("gitdep", "segredo", "0.2.0", Some("git+https://token@git.exemplo.invalid/x.git?rev=1#abc"), None),
            ],
            "resolve": {
                "root": "path+file:///home/alguem/loja#0.1.0",
                "nodes": [
                    { "id": "path+file:///home/alguem/loja#0.1.0", "deps": [
                        dep("serde", &[None]),
                        dep("cc", &[Some("build")]),
                        dep("proptest", &[Some("dev")]),
                        dep("path+file:///home/alguem/loja/crates/util#0.1.0", &[None]),
                        dep("gitdep", &[None, Some("dev")]),
                    ]},
                    { "id": "serde", "deps": [dep("serde_derive", &[None])] },
                    { "id": "serde_derive", "deps": [] },
                    { "id": "cc", "deps": [] },
                    { "id": "proptest", "deps": [dep("serde", &[None])] },
                    { "id": "path+file:///home/alguem/loja/crates/util#0.1.0", "deps": [] },
                    { "id": "gitdep", "deps": [] },
                ]
            }
        })
    }

    fn lock() -> toml::Table {
        format!(
            "[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\nsource = \"{IO}\"\nchecksum = \"{}\"\n",
            "a".repeat(64)
        )
        .parse()
        .unwrap()
    }

    #[test]
    fn the_sbom_lists_what_goes_into_the_binary() {
        let doc = document(&metadata(), Some(&lock()), None, "2026-12-09T00:00:00Z").unwrap();
        assert_eq!(doc["bomFormat"], "CycloneDX");
        assert_eq!(doc["specVersion"], "1.6");
        assert_eq!(doc["metadata"]["timestamp"], "2026-12-09T00:00:00Z");
        assert_eq!(doc["metadata"]["component"]["name"], "loja");
        assert_eq!(doc["metadata"]["component"]["licenses"][0]["expression"], "MIT");
        let refs: Vec<&str> =
            doc["components"].as_array().unwrap().iter().map(|c| c["bom-ref"].as_str().unwrap()).collect();
        assert_eq!(
            refs,
            [
                "pkg:cargo/cc@1.1.0",
                "pkg:cargo/serde@1.0.200",
                "pkg:cargo/serde_derive@1.0.200",
                "segredo@0.2.0#git",
                "util@0.1.0#path",
            ]
        );
        let serde = &doc["components"][1];
        assert_eq!(serde["purl"], "pkg:cargo/serde@1.0.200");
        assert_eq!(serde["licenses"][0]["expression"], "MIT OR Apache-2.0");
        assert_eq!(serde["hashes"][0], json!({ "alg": "SHA-256", "content": "a".repeat(64) }));
        assert!(doc["components"][0].get("hashes").is_none(), "sem checksum no Cargo.lock, sem hash");
        let git = &doc["components"][3];
        assert!(git.get("purl").is_none());
        assert_eq!(git["properties"][0], json!({ "name": "rors:source", "value": "git" }));
    }

    #[test]
    fn dev_dependencies_urls_and_local_paths_stay_out() {
        let doc = document(&metadata(), None, None, "t").unwrap();
        let text = doc.to_string();
        assert!(!text.contains("proptest"), "dependência de desenvolvimento");
        assert!(!text.contains("token@") && !text.contains("git.exemplo"), "URL de git");
        assert!(!text.contains("/home/alguem"), "caminho local");
    }

    #[test]
    fn the_dependency_graph_follows_the_components() {
        let doc = document(&metadata(), None, None, "t").unwrap();
        let deps = doc["dependencies"].as_array().unwrap();
        let of = |r: &str| deps.iter().find(|d| d["ref"] == r).unwrap()["dependsOn"].clone();
        assert_eq!(
            of("loja@0.1.0#path"),
            json!(["pkg:cargo/cc@1.1.0", "pkg:cargo/serde@1.0.200", "segredo@0.2.0#git", "util@0.1.0#path"])
        );
        assert_eq!(of("pkg:cargo/serde@1.0.200"), json!(["pkg:cargo/serde_derive@1.0.200"]));
        assert_eq!(deps.len(), 6, "o app e as cinco crates");
    }

    #[test]
    fn only_crates_that_cargo_tree_builds_enter() {
        let tree = "loja v0.1.0 (/home/alguem/loja)\nserde v1.0.200\nutil v0.1.0 (/home/alguem/loja/crates/util)\nserde v1.0.200\n";
        let keep = parse_tree(tree);
        assert_eq!(
            keep,
            BTreeSet::from(["loja@0.1.0".to_owned(), "serde@1.0.200".to_owned(), "util@0.1.0".to_owned()])
        );
        let doc = document(&metadata(), None, Some(&keep), "t").unwrap();
        let refs: Vec<&str> =
            doc["components"].as_array().unwrap().iter().map(|c| c["bom-ref"].as_str().unwrap()).collect();
        assert_eq!(refs, ["pkg:cargo/serde@1.0.200", "util@0.1.0#path"], "serde_derive e cc não são compilados");
        let deps = doc["dependencies"].as_array().unwrap();
        let app = deps.iter().find(|d| d["ref"] == "loja@0.1.0#path").unwrap();
        assert_eq!(app["dependsOn"], json!(["pkg:cargo/serde@1.0.200", "util@0.1.0#path"]));
        let serde = deps.iter().find(|d| d["ref"] == "pkg:cargo/serde@1.0.200").unwrap();
        assert_eq!(serde["dependsOn"], json!([]), "sem referência a componente que não está no SBOM");
    }

    #[test]
    fn the_cbom_covers_the_same_compiled_crates() {
        let mut meta = metadata();
        let hmac = pkg("hmac", "hmac", "0.13.0", Some(IO), Some("MIT"));
        meta["packages"].as_array_mut().unwrap().push(hmac);
        meta["resolve"]["nodes"].as_array_mut().unwrap().push(json!({ "id": "hmac", "deps": [] }));
        meta["resolve"]["nodes"][0]["deps"].as_array_mut().unwrap().push(dep("hmac", &[None]));
        let keep: BTreeSet<String> =
            ["loja@0.1.0", "serde@1.0.200", "hmac@0.13.0"].iter().map(|s| (*s).to_owned()).collect();
        let boms = boms(&meta, None, keep, "t").unwrap();
        let cbom: Value = serde_json::from_str(&boms.cbom).unwrap();
        assert_eq!(cbom["metadata"]["component"]["name"], "loja");
        let libs: Vec<&str> = cbom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["type"] == "library")
            .map(|c| c["bom-ref"].as_str().unwrap())
            .collect();
        assert_eq!(libs, ["pkg:cargo/hmac@0.13.0"]);
        let sbom: Value = serde_json::from_str(&boms.sbom).unwrap();
        assert_eq!(sbom["components"].as_array().unwrap().len(), 2, "serde e hmac");
        assert!(boms.sbom.ends_with("}\n") && boms.cbom.ends_with("}\n"));
    }

    #[test]
    fn a_virtual_workspace_root_is_refused() {
        let mut meta = metadata();
        meta["resolve"]["root"] = Value::Null;
        let err = document(&meta, None, None, "t").unwrap_err().to_string();
        assert!(err.contains("[package]"), "{err}");
    }
}
