//! `rors crypto inventory` (ADR 0221): o CBOM (Cryptographic Bill of Materials) do projeto em
//! CycloneDX 1.6, a partir das crates de criptografia do `Cargo.lock`. Cada crate conhecida vira
//! um componente `library` que *provê* os algoritmos e protocolos que implementa, e cada algoritmo
//! vira um `cryptographic-asset` com a primitiva, o nível de segurança quântica do NIST e o estado
//! (pós-quântico, vulnerável a computador quântico, simétrico ou depreciado).
//!
//! O inventário diz o que as dependências **podem** fazer, não o que o app usa em tempo de
//! execução: uma crate no `Cargo.lock` pode estar só em um caminho que o app nunca chama.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

/// Tamanho máximo do `Cargo.lock` lido.
const MAX_LOCK: u64 = 16 * 1024 * 1024;

/// O estado de um algoritmo diante de um computador quântico e das boas práticas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    /// Algoritmo pós-quântico (ML-KEM, ML-DSA, SLH-DSA, híbridos).
    PostQuantum,
    /// Chave pública clássica: quebrável pelo algoritmo de Shor.
    QuantumVulnerable,
    /// Simétrico ou hash com tamanho suficiente.
    Symmetric,
    /// Depreciado: não use em código novo.
    Deprecated,
    /// Protocolo (TLS): a proteção depende dos algoritmos negociados.
    Protocol,
}

impl Status {
    const fn label(self) -> &'static str {
        match self {
            Self::PostQuantum => "pos-quantico",
            Self::QuantumVulnerable => "vulneravel-quantico",
            Self::Symmetric => "simetrico",
            Self::Deprecated => "depreciado",
            Self::Protocol => "protocolo",
        }
    }

    const fn human(self) -> &'static str {
        match self {
            Self::PostQuantum => "pós-quântico",
            Self::QuantumVulnerable => "vulnerável a quântico",
            Self::Symmetric => "simétrico",
            Self::Deprecated => "depreciado",
            Self::Protocol => "protocolo",
        }
    }
}

/// Um algoritmo ou protocolo do catálogo.
struct Asset {
    id: &'static str,
    name: &'static str,
    /// `primitive` do CycloneDX para algoritmos; `None` para protocolos.
    primitive: Option<&'static str>,
    /// Versão, para protocolos.
    protocol_version: Option<&'static str>,
    /// Nível de segurança quântica do NIST (0 a 6); `None` quando não há um valor consensual.
    level: Option<u8>,
    status: Status,
}

const fn algo(
    id: &'static str,
    name: &'static str,
    primitive: &'static str,
    level: Option<u8>,
    status: Status,
) -> Asset {
    Asset { id, name, primitive: Some(primitive), protocol_version: None, level, status }
}

const fn tls(id: &'static str, name: &'static str, version: &'static str) -> Asset {
    Asset { id, name, primitive: None, protocol_version: Some(version), level: None, status: Status::Protocol }
}

use Status::{Deprecated, PostQuantum, QuantumVulnerable, Symmetric};

const ASSETS: &[Asset] = &[
    tls("tls-1.2", "TLS 1.2", "1.2"),
    tls("tls-1.3", "TLS 1.3", "1.3"),
    algo("x25519mlkem768", "X25519MLKEM768", "kem", Some(3), PostQuantum),
    algo("ml-kem-512", "ML-KEM-512", "kem", Some(1), PostQuantum),
    algo("ml-kem-768", "ML-KEM-768", "kem", Some(3), PostQuantum),
    algo("ml-kem-1024", "ML-KEM-1024", "kem", Some(5), PostQuantum),
    algo("ml-dsa-44", "ML-DSA-44", "signature", Some(2), PostQuantum),
    algo("ml-dsa-65", "ML-DSA-65", "signature", Some(3), PostQuantum),
    algo("ml-dsa-87", "ML-DSA-87", "signature", Some(5), PostQuantum),
    algo("slh-dsa", "SLH-DSA", "signature", None, PostQuantum),
    algo("x25519", "X25519", "key-agree", Some(0), QuantumVulnerable),
    algo("ecdh-p256", "ECDH P-256", "key-agree", Some(0), QuantumVulnerable),
    algo("ecdh-p384", "ECDH P-384", "key-agree", Some(0), QuantumVulnerable),
    algo("ecdsa-p256", "ECDSA P-256", "signature", Some(0), QuantumVulnerable),
    algo("ecdsa-p384", "ECDSA P-384", "signature", Some(0), QuantumVulnerable),
    algo("ed25519", "Ed25519", "signature", Some(0), QuantumVulnerable),
    algo("rsa", "RSA", "pke", Some(0), QuantumVulnerable),
    algo("aes-128-gcm", "AES-128-GCM", "ae", Some(1), Symmetric),
    algo("aes-256-gcm", "AES-256-GCM", "ae", Some(5), Symmetric),
    algo("aes-256-gcm-siv", "AES-256-GCM-SIV", "ae", Some(5), Symmetric),
    algo("chacha20-poly1305", "ChaCha20-Poly1305", "ae", Some(5), Symmetric),
    algo("aes-cbc", "AES-CBC", "block-cipher", None, Deprecated),
    algo("sha-256", "SHA-256", "hash", Some(2), Symmetric),
    algo("sha-384", "SHA-384", "hash", Some(4), Symmetric),
    algo("sha-512", "SHA-512", "hash", Some(5), Symmetric),
    algo("sha3-256", "SHA3-256", "hash", Some(2), Symmetric),
    algo("blake2", "BLAKE2", "hash", None, Symmetric),
    algo("blake3", "BLAKE3", "hash", None, Symmetric),
    algo("sha-1", "SHA-1", "hash", None, Deprecated),
    algo("md5", "MD5", "hash", None, Deprecated),
    algo("hmac", "HMAC", "mac", None, Symmetric),
    algo("hkdf", "HKDF", "kdf", None, Symmetric),
    algo("argon2id", "Argon2id", "kdf", None, Symmetric),
    algo("bcrypt", "bcrypt", "kdf", None, Symmetric),
    algo("scrypt", "scrypt", "kdf", None, Symmetric),
    algo("pbkdf2", "PBKDF2", "kdf", None, Symmetric),
    algo("os-csprng", "CSPRNG do sistema operacional", "drbg", None, Symmetric),
];

/// Uma crate conhecida, os algoritmos que ela provê e uma observação.
#[derive(Debug)]
struct Known {
    krate: &'static str,
    provides: &'static [&'static str],
    note: Option<&'static str>,
}

const CLASSIC_TLS: &[&str] = &[
    "x25519",
    "ecdh-p256",
    "ecdh-p384",
    "ecdsa-p256",
    "ecdsa-p384",
    "ed25519",
    "rsa",
    "aes-128-gcm",
    "aes-256-gcm",
    "chacha20-poly1305",
    "sha-256",
    "sha-384",
];

const RUSTCRYPTO_PQ: &str = "RustCrypto: ainda sem auditoria formal ampla (docs/09 §9.9)";

const KNOWN: &[Known] = &[
    Known {
        krate: "rustls",
        provides: &["tls-1.2", "tls-1.3"],
        note: Some(
            "só o protocolo: os algoritmos vêm do provedor (aws-lc-rs, com X25519MLKEM768, ou ring, só clássicos)",
        ),
    },
    Known {
        krate: "aws-lc-rs",
        provides: &[
            "x25519mlkem768",
            "ml-kem-512",
            "ml-kem-768",
            "ml-kem-1024",
            "x25519",
            "ecdh-p256",
            "ecdh-p384",
            "ecdsa-p256",
            "ecdsa-p384",
            "ed25519",
            "rsa",
            "aes-128-gcm",
            "aes-256-gcm",
            "chacha20-poly1305",
            "sha-256",
            "sha-384",
            "sha-512",
            "hmac",
            "hkdf",
            "os-csprng",
        ],
        note: Some("validação FIPS 140-3 só com a feature `fips`"),
    },
    Known { krate: "ring", provides: CLASSIC_TLS, note: Some("só algoritmos clássicos: sem ML-KEM") },
    Known { krate: "sha2", provides: &["sha-256", "sha-384", "sha-512"], note: None },
    Known { krate: "sha3", provides: &["sha3-256"], note: None },
    Known { krate: "sha1", provides: &["sha-1"], note: None },
    Known { krate: "sha-1", provides: &["sha-1"], note: None },
    Known { krate: "md5", provides: &["md5"], note: None },
    Known { krate: "md-5", provides: &["md5"], note: None },
    Known { krate: "blake2", provides: &["blake2"], note: None },
    Known { krate: "blake3", provides: &["blake3"], note: None },
    Known { krate: "hmac", provides: &["hmac"], note: None },
    Known { krate: "hkdf", provides: &["hkdf"], note: None },
    Known { krate: "argon2", provides: &["argon2id"], note: None },
    Known { krate: "bcrypt", provides: &["bcrypt"], note: None },
    Known { krate: "scrypt", provides: &["scrypt"], note: None },
    Known { krate: "pbkdf2", provides: &["pbkdf2"], note: None },
    Known { krate: "aes-gcm", provides: &["aes-128-gcm", "aes-256-gcm"], note: None },
    Known { krate: "aes-gcm-siv", provides: &["aes-256-gcm-siv"], note: None },
    Known { krate: "chacha20poly1305", provides: &["chacha20-poly1305"], note: None },
    Known { krate: "cbc", provides: &["aes-cbc"], note: Some("CBC sem MAC é depreciado: prefira um AEAD") },
    Known { krate: "ed25519-dalek", provides: &["ed25519"], note: None },
    Known { krate: "x25519-dalek", provides: &["x25519"], note: None },
    Known { krate: "p256", provides: &["ecdsa-p256", "ecdh-p256"], note: None },
    Known { krate: "p384", provides: &["ecdsa-p384", "ecdh-p384"], note: None },
    Known { krate: "rsa", provides: &["rsa"], note: None },
    Known { krate: "ml-kem", provides: &["ml-kem-512", "ml-kem-768", "ml-kem-1024"], note: Some(RUSTCRYPTO_PQ) },
    Known { krate: "ml-dsa", provides: &["ml-dsa-44", "ml-dsa-65", "ml-dsa-87"], note: Some(RUSTCRYPTO_PQ) },
    Known { krate: "slh-dsa", provides: &["slh-dsa"], note: Some(RUSTCRYPTO_PQ) },
    Known { krate: "getrandom", provides: &["os-csprng"], note: None },
];

#[derive(Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
}

/// Uma crate de criptografia encontrada no `Cargo.lock`.
#[derive(Debug)]
struct Found {
    name: String,
    version: String,
    known: &'static Known,
}

impl Found {
    fn purl(&self) -> String {
        format!("pkg:cargo/{}@{}", self.name, self.version)
    }
}

fn asset(id: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|a| a.id == id)
}

fn read_lock(root: &Path) -> Result<Vec<Found>> {
    let path = root.join("Cargo.lock");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| {
        anyhow::anyhow!("Cargo.lock não encontrado: rode `cargo generate-lockfile` (ou `cargo build`) antes")
    })?;
    if !meta.is_file() {
        bail!("Cargo.lock precisa ser um arquivo comum (sem link simbólico)");
    }
    if meta.len() > MAX_LOCK {
        bail!("Cargo.lock tem mais de {} MiB", MAX_LOCK / 1024 / 1024);
    }
    let text = std::fs::read_to_string(&path).context("lendo Cargo.lock")?;
    found(&text)
}

fn found(lock: &str) -> Result<Vec<Found>> {
    let lock: Lock = toml::from_str(lock).context("Cargo.lock inválido")?;
    let mut out: Vec<Found> = lock
        .package
        .into_iter()
        .filter_map(|p| {
            let known = KNOWN.iter().find(|k| k.krate == p.name)?;
            Some(Found { name: p.name, version: p.version, known })
        })
        .collect();
    out.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    out.dedup_by(|a, b| a.name == b.name && a.version == b.version);
    Ok(out)
}

fn bom_ref(asset: &Asset) -> String {
    format!("crypto/{}/{}", if asset.primitive.is_some() { "algorithm" } else { "protocol" }, asset.id)
}

/// De onde vêm as crates do inventário.
#[derive(Debug, Clone, Copy)]
enum Scope<'a> {
    /// `rors crypto inventory`: todas as crates do `Cargo.lock`.
    Lock,
    /// O pacote do `rors build` (ADR 0235): só as crates que o build compila, com o horário dele.
    Build { built_at: &'a str },
}

/// O CBOM do pacote do `rors build` (ADR 0235): as crates de criptografia entre as que o build
/// compila (`nome@versão`, como no `cargo tree`), em CycloneDX 1.6.
pub(crate) fn bundle_cbom(app: &str, compiled: &BTreeSet<String>, built_at: &str) -> Value {
    let mut found: Vec<Found> = compiled
        .iter()
        .filter_map(|id| {
            let (name, version) = id.split_once('@')?;
            let known = KNOWN.iter().find(|k| k.krate == name)?;
            Some(Found { name: name.to_owned(), version: version.to_owned(), known })
        })
        .collect();
    found.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    cyclonedx(app, &found, Scope::Build { built_at })
}

/// O documento CycloneDX 1.6.
fn cyclonedx(app: &str, found: &[Found], scope: Scope<'_>) -> Value {
    let (origin, scope_text, timestamp) = match scope {
        Scope::Lock => (
            "Cargo.lock",
            "crates de criptografia do Cargo.lock: o que as dependências podem fazer, não o que o app usa",
            None,
        ),
        Scope::Build { built_at } => (
            "cargo tree",
            "crates de criptografia compiladas no binário: o que as dependências podem fazer, não o que o app usa",
            Some(built_at),
        ),
    };
    let mut used: BTreeSet<&'static str> = BTreeSet::new();
    let mut components = Vec::new();
    let mut dependencies = Vec::new();
    for f in found {
        let mut properties = vec![json!({ "name": "rors:origem", "value": origin })];
        if let Some(note) = f.known.note {
            properties.push(json!({ "name": "rors:observacao", "value": note }));
        }
        components.push(json!({
            "type": "library",
            "bom-ref": f.purl(),
            "name": f.name,
            "version": f.version,
            "purl": f.purl(),
            "properties": properties
        }));
        let provides: Vec<String> = f.known.provides.iter().filter_map(|id| asset(id)).map(bom_ref).collect();
        used.extend(f.known.provides.iter().copied());
        dependencies.push(json!({ "ref": f.purl(), "provides": provides }));
    }
    for asset in ASSETS.iter().filter(|a| used.contains(a.id)) {
        let crypto = match (asset.primitive, asset.protocol_version) {
            (Some(primitive), _) => {
                let mut props = serde_json::Map::new();
                props.insert("primitive".into(), json!(primitive));
                if let Some(level) = asset.level {
                    props.insert("nistQuantumSecurityLevel".into(), json!(level));
                }
                json!({ "assetType": "algorithm", "algorithmProperties": props })
            }
            (None, version) => {
                json!({ "assetType": "protocol", "protocolProperties": { "type": "tls", "version": version } })
            }
        };
        components.push(json!({
            "type": "cryptographic-asset",
            "bom-ref": bom_ref(asset),
            "name": asset.name,
            "cryptoProperties": crypto,
            "properties": [{ "name": "rors:estado", "value": asset.status.label() }]
        }));
    }
    let mut metadata = serde_json::Map::new();
    if let Some(timestamp) = timestamp {
        metadata.insert("timestamp".into(), json!(timestamp));
    }
    metadata.insert(
        "tools".into(),
        json!({ "components": [{ "type": "application", "name": "rors", "version": env!("CARGO_PKG_VERSION") }] }),
    );
    metadata.insert("component".into(), json!({ "type": "application", "bom-ref": app, "name": app }));
    metadata.insert("properties".into(), json!([{ "name": "rors:escopo", "value": scope_text }]));
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": metadata,
        "components": components,
        "dependencies": dependencies
    })
}

/// O resumo legível: por algoritmo, o estado e as crates que o proveem.
fn human(found: &[Found]) -> String {
    use std::fmt::Write as _;
    let mut by_asset: BTreeMap<(Status, &str), BTreeSet<String>> = BTreeMap::new();
    for f in found {
        for asset in f.known.provides.iter().filter_map(|id| asset(id)) {
            by_asset.entry((asset.status, asset.name)).or_default().insert(format!("{}@{}", f.name, f.version));
        }
    }
    let mut out = String::new();
    if found.is_empty() {
        out.push_str("  nenhuma crate de criptografia conhecida no Cargo.lock\n");
        return out;
    }
    for ((status, name), crates) in &by_asset {
        let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
        // Escrever numa String não falha.
        let _ = writeln!(out, "  {name:<30} {:<22} {}", status.human(), crates.join(", "));
    }
    let count = |s: Status| by_asset.keys().filter(|(status, _)| *status == s).count();
    let _ = writeln!(
        out,
        "\n  {} algoritmos e protocolos em {} crates: {} pós-quânticos, {} vulneráveis a quântico, {} depreciados",
        by_asset.len(),
        found.len(),
        count(PostQuantum),
        count(QuantumVulnerable),
        count(Deprecated)
    );
    for f in found.iter().filter(|f| f.known.note == Some(RUSTCRYPTO_PQ)) {
        let _ = writeln!(out, "  ⚠ {}@{}: {RUSTCRYPTO_PQ}", f.name, f.version);
    }
    out.push_str(
        "  O inventário lista o que as dependências podem fazer, não o que o app usa; `--json` dá o CycloneDX 1.6.\n",
    );
    out
}

/// `rors crypto inventory [--json]`.
///
/// # Errors
///
/// `Cargo.lock` ausente, grande demais, com link simbólico ou inválido.
pub fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let found = read_lock(root)?;
    if json {
        let app = crate::generate::crate_name(root)?;
        println!("{}", serde_json::to_string_pretty(&cyclonedx(&app, &found, Scope::Lock))?);
    } else {
        print!("{}", human(&found));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundle_cbom_has_only_the_compiled_crypto_crates() {
        let compiled: BTreeSet<String> =
            ["argon2@0.6.0", "serde@1.0.200", "sha2@0.11.0"].iter().map(|s| (*s).to_owned()).collect();
        let bom = bundle_cbom("loja", &compiled, "2026-12-09T00:00:00Z");
        assert_eq!(bom["metadata"]["timestamp"], "2026-12-09T00:00:00Z");
        let libs: Vec<&str> = bom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["type"] == "library")
            .map(|c| c["bom-ref"].as_str().unwrap())
            .collect();
        assert_eq!(libs, ["pkg:cargo/argon2@0.6.0", "pkg:cargo/sha2@0.11.0"]);
        assert_eq!(bom["components"][0]["properties"][0], json!({ "name": "rors:origem", "value": "cargo tree" }));
        let assets: Vec<&str> = bom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["type"] == "cryptographic-asset")
            .map(|c| c["bom-ref"].as_str().unwrap())
            .collect();
        assert!(assets.contains(&"crypto/algorithm/argon2id"), "{assets:?}");
        assert!(!assets.iter().any(|a| a.contains("md5")), "o que não é compilado não entra");
        let scope = bom["metadata"]["properties"][0]["value"].as_str().unwrap();
        assert!(scope.contains("compiladas"), "{scope}");
    }

    const LOCK: &str = r#"
version = 4

[[package]]
name = "sha2"
version = "0.11.0"

[[package]]
name = "serde"
version = "1.0.0"

[[package]]
name = "rustls"
version = "0.23.48"

[[package]]
name = "aws-lc-rs"
version = "1.19.0"

[[package]]
name = "md-5"
version = "0.11.0"

[[package]]
name = "ml-dsa"
version = "0.1.0"

[[package]]
name = "getrandom"
version = "0.2.17"

[[package]]
name = "getrandom"
version = "0.4.3"
"#;

    #[test]
    fn every_known_crate_provides_only_cataloged_assets_and_ids_are_unique() {
        let mut ids = BTreeSet::new();
        for asset in ASSETS {
            assert!(ids.insert(asset.id), "id repetido: {}", asset.id);
            assert!(asset.level.is_none_or(|l| l <= 6), "{}", asset.id);
            if asset.status == QuantumVulnerable {
                assert_eq!(asset.level, Some(0), "{}: chave pública clássica é nível 0", asset.id);
            }
        }
        let mut crates = BTreeSet::new();
        for known in KNOWN {
            assert!(crates.insert(known.krate), "crate repetida: {}", known.krate);
            for id in known.provides {
                assert!(asset(id).is_some(), "{}: `{id}` fora do catálogo", known.krate);
            }
        }
    }

    #[test]
    fn the_cyclonedx_document_links_each_crate_to_what_it_provides() {
        let found = found(LOCK).unwrap();
        let names: Vec<String> = found.iter().map(Found::purl).collect();
        assert_eq!(
            names,
            [
                "pkg:cargo/aws-lc-rs@1.19.0",
                "pkg:cargo/getrandom@0.2.17",
                "pkg:cargo/getrandom@0.4.3",
                "pkg:cargo/md-5@0.11.0",
                "pkg:cargo/ml-dsa@0.1.0",
                "pkg:cargo/rustls@0.23.48",
                "pkg:cargo/sha2@0.11.0",
            ],
            "só as crates de criptografia, cada versão uma vez"
        );
        let bom = cyclonedx("loja", &found, Scope::Lock);
        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.6");
        let components = bom["components"].as_array().unwrap();
        let refs: BTreeSet<&str> = components.iter().map(|c| c["bom-ref"].as_str().unwrap()).collect();
        assert_eq!(refs.len(), components.len(), "bom-ref único");
        for dep in bom["dependencies"].as_array().unwrap() {
            assert!(refs.contains(dep["ref"].as_str().unwrap()));
            for provided in dep["provides"].as_array().unwrap() {
                assert!(refs.contains(provided.as_str().unwrap()), "{provided} sem componente");
            }
        }
        let by_ref = |r: &str| components.iter().find(|c| c["bom-ref"] == r).unwrap().clone();
        let mlkem = by_ref("crypto/algorithm/ml-kem-768");
        assert_eq!(mlkem["cryptoProperties"]["algorithmProperties"]["primitive"], "kem");
        assert_eq!(mlkem["cryptoProperties"]["algorithmProperties"]["nistQuantumSecurityLevel"], 3);
        assert_eq!(mlkem["properties"][0]["value"], "pos-quantico");
        let md5 = by_ref("crypto/algorithm/md5");
        assert_eq!(md5["properties"][0]["value"], "depreciado");
        let tls13 = by_ref("crypto/protocol/tls-1.3");
        assert_eq!(tls13["cryptoProperties"]["protocolProperties"]["version"], "1.3");
        let rsa = by_ref("crypto/algorithm/rsa");
        assert_eq!(rsa["cryptoProperties"]["algorithmProperties"]["nistQuantumSecurityLevel"], 0);
        assert!(by_ref("pkg:cargo/ml-dsa@0.1.0")["properties"].to_string().contains("sem auditoria formal"));
        assert!(!refs.contains("crypto/algorithm/argon2id"), "só os algoritmos das crates presentes");
        assert_eq!(tls13["properties"][0]["value"], "protocolo");
    }

    #[test]
    fn rustls_alone_claims_no_algorithm_the_provider_decides() {
        // Com o ring como provedor, não há X25519MLKEM768: o rustls não pode afirmá-lo.
        let lock = "[[package]]\nname = \"rustls\"\nversion = \"0.23.0\"\n\n[[package]]\nname = \"ring\"\nversion = \"0.17.0\"\n";
        let bom = cyclonedx("loja", &found(lock).unwrap(), Scope::Lock);
        let refs: Vec<&str> =
            bom["components"].as_array().unwrap().iter().map(|c| c["bom-ref"].as_str().unwrap()).collect();
        assert!(!refs.iter().any(|r| r.contains("mlkem") || r.contains("ml-kem")), "{refs:?}");
        let text = human(&found(lock).unwrap());
        assert!(text.contains("0 pós-quânticos"), "{text}");
    }

    #[test]
    fn the_summary_counts_by_status_and_warns_about_unaudited_pq_crates() {
        let text = human(&found(LOCK).unwrap());
        assert!(text.contains("MD5") && text.contains("depreciado") && text.contains("md-5@0.11.0"), "{text}");
        assert!(text.contains("pós-quânticos"), "{text}");
        assert!(text.contains("⚠ ml-dsa@0.1.0: RustCrypto"), "{text}");
        assert!(text.contains("getrandom@0.2.17, getrandom@0.4.3"), "{text}");
        assert!(human(&[]).contains("nenhuma crate"));
    }

    #[test]
    fn a_missing_linked_or_invalid_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_lock(dir.path()).unwrap_err().to_string().contains("cargo generate-lockfile"));
        std::fs::write(dir.path().join("Cargo.lock"), "[[package]]\nname = 1\n").unwrap();
        assert!(read_lock(dir.path()).unwrap_err().to_string().contains("inválido"));
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().unwrap();
            std::fs::write(other.path().join("x.lock"), LOCK).unwrap();
            std::os::unix::fs::symlink(other.path().join("x.lock"), dir.path().join("link")).unwrap();
            std::fs::remove_file(dir.path().join("Cargo.lock")).unwrap();
            std::fs::rename(dir.path().join("link"), dir.path().join("Cargo.lock")).unwrap();
            assert!(read_lock(dir.path()).unwrap_err().to_string().contains("link simbólico"));
        }
    }

    #[test]
    fn the_same_crate_from_two_sources_is_one_component() {
        // O Cargo.lock repete nome e versão quando a crate vem do registro e de um git; o
        // `bom-ref` precisa continuar único.
        let lock = "[[package]]\nname = \"sha2\"\nversion = \"0.11.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                    [[package]]\nname = \"sha2\"\nversion = \"0.11.0\"\nsource = \"git+https://example.com/sha2\"\n";
        let found = found(lock).unwrap();
        assert_eq!(found.len(), 1);
        let bom = cyclonedx("loja", &found, Scope::Lock);
        assert_eq!(bom["dependencies"].as_array().unwrap().len(), 1);
    }
}
