//! `rors check crypto` (ADR 0222): o uso de criptografia no código do app que a docs/09 §9.9
//! recusa, lido sem compilar de `src/` e, desde o ADR 0243, também do `build.rs` e de `tests/`,
//! `benches/` e `examples/`.
//!
//! - `RORS-SEC-030`: algoritmo depreciado (SHA-1, MD5, AES-CBC sem MAC);
//! - `RORS-SEC-031`: geração de uma chave RSA ou ECDSA nova, vulnerável a um computador
//!   quântico (o perfil `classical` de `rors-crypto`, que a permitiria, ainda não existe);
//! - `RORS-SEC-032`: chave privada no código (PEM literal ou `include_str!`/`include_bytes!` de
//!   um `.key`).
//!
//! Uma exceção revisada leva `// rors:allow-crypto: <motivo>` na mesma linha ou na de cima e
//! aparece no relatório com o motivo; sem motivo, o comentário não vale.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use proc_macro2::Span;
use serde::Serialize;
use syn::visit::Visit;

use crate::security_check::{collect_rs, read_small};

/// O comentário que aceita um achado revisado.
const ALLOW: &str = "rors:allow-crypto:";

/// Crates de algoritmos depreciados (com `-` trocado por `_`, como no código).
const DEPRECATED_CRATES: &[&str] = &["md5", "md_5", "sha1", "sha_1", "cbc"];
/// Itens depreciados de outras crates (`ring`, `aws-lc-rs`, RustCrypto).
const DEPRECATED_ITEMS: &[&str] = &["SHA1_FOR_LEGACY_USE_ONLY", "HMAC_SHA1_FOR_LEGACY_USE_ONLY", "Md5", "Sha1"];
/// Geração de chave RSA ou ECDSA: os dois últimos segmentos do caminho.
const KEYGEN: &[(&str, &str)] = &[
    ("RsaPrivateKey", "new"),
    ("RsaKeyPair", "generate"),
    ("RsaKeyPair", "generate_pkcs8"),
    ("EcdsaKeyPair", "generate"),
    ("EcdsaKeyPair", "generate_pkcs8"),
];
/// Crates de ECDSA cujo `SigningKey::random` gera uma chave nova.
const ECDSA_CRATES: &[&str] = &["p256", "p384", "p521", "k256", "ecdsa"];

/// Um uso recusado de criptografia.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) code: &'static str,
    /// Relativo à raiz do projeto.
    pub(crate) file: String,
    pub(crate) line: usize,
    /// O caminho ou o trecho encontrado (`md5::compute`, `RsaPrivateKey::new`, `PEM`).
    pub(crate) subject: String,
    /// O motivo do `// rors:allow-crypto:`, quando há.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) allowed: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    /// `ok` (nada ou só exceções com motivo) ou `error`.
    pub(crate) status: &'static str,
    pub(crate) findings: Vec<Finding>,
}

pub(crate) fn run(root: &Path, json: bool) -> Result<ExitCode> {
    let report = check(root);
    let code = if report.status == "error" { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(code);
    }
    for f in &report.findings {
        let place = format!("{}:{}", f.file, f.line);
        match &f.allowed {
            Some(reason) => println!("  ⚠ {} `{}` ({place}): aceito: {reason}", f.code, f.subject),
            None => println!("  ✗ {} `{}` ({place}): {}", f.code, f.subject, message(f.code)),
        }
    }
    let refused = report.findings.iter().filter(|f| f.allowed.is_none()).count();
    match (refused, report.findings.len()) {
        (0, 0) => println!("✔ nenhum uso de criptografia recusado no código"),
        (0, n) => println!("✔ {n} exceção(ões) de criptografia, todas com motivo; revise-as no PR"),
        (n, _) => println!(
            "✗ {n} uso(s) de criptografia recusado(s): corrija ou, por decisão revisada, use `// {ALLOW} <motivo>`"
        ),
    }
    Ok(code)
}

fn message(code: &str) -> &'static str {
    match code {
        "RORS-SEC-030" => "algoritmo depreciado: use SHA-256 ou mais (hash), HMAC-SHA-256 (MAC) ou um AEAD (AES-GCM)",
        "RORS-SEC-031" => "chave RSA ou ECDSA nova é vulnerável a quântico: prefira ML-DSA ou ML-KEM (docs/09 §9.9)",
        _ => "chave privada no código: leia de RORS__SECAO__CHAVE ou de config/credentials/",
    }
}

/// As pastas de código do pacote, além do `build.rs`: o `build.rs` roda na compilação, e os
/// testes, benchmarks e exemplos também têm chaves e algoritmos que vazam ou viram cópia.
const CODE_DIRS: &[&str] = &["src", "tests", "benches", "examples"];

/// Os `.rs` do projeto: os do pacote da raiz e os de cada crate do workspace (ADR 0257).
fn code_files(root: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    package_files(root, &mut files);
    for member in workspace_members(root) {
        package_files(&member, &mut files);
    }
    files.sort();
    files.dedup();
    files
}

/// Os `.rs` de um pacote: o `build.rs` e os de [`CODE_DIRS`], sem seguir links simbólicos.
fn package_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    let build = dir.join("build.rs");
    if std::fs::symlink_metadata(&build).is_ok_and(|m| m.is_file()) {
        files.push(build);
    }
    for code in CODE_DIRS {
        let path = dir.join(code);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            collect_rs(&path, files);
        }
    }
}

/// Máximo de crates do workspace lidas: um `members` maior fica cortado.
const MAX_MEMBERS: usize = 256;

/// As pastas das crates de `[workspace] members` do `Cargo.toml` da raiz, sem as de `exclude`
/// (ADR 0257). Aceita caminhos relativos e o glob de um nível `pasta/*`; um caminho absoluto,
/// com `..` ou com outro glob fica de fora, e nenhum link simbólico é seguido: a leitura não
/// sai da raiz do projeto.
fn workspace_members(root: &Path) -> Vec<std::path::PathBuf> {
    let Some(text) = read_small(&root.join("Cargo.toml")) else { return Vec::new() };
    let Ok(manifest) = text.parse::<toml::Table>() else { return Vec::new() };
    let Some(workspace) = manifest.get("workspace").and_then(toml::Value::as_table) else { return Vec::new() };
    let list = |key: &str| -> Vec<&str> {
        workspace
            .get(key)
            .and_then(toml::Value::as_array)
            .map(|items| items.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default()
    };
    let exclude: Vec<std::path::PathBuf> = list("exclude").into_iter().filter_map(|e| inside(root, e)).collect();
    let mut members = Vec::new();
    for pattern in list("members") {
        match pattern.strip_suffix("/*") {
            Some(parent) => {
                let Some(parent) = inside(root, parent) else { continue };
                let Ok(entries) = std::fs::read_dir(&parent) else { continue };
                let mut found: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                found.sort();
                members.extend(found.into_iter().filter(|p| is_package(p)));
            }
            None => members.extend(inside(root, pattern).filter(|p| is_package(p))),
        }
    }
    members.retain(|m| m != root && !exclude.contains(m));
    members.truncate(MAX_MEMBERS);
    members
}

/// `rel` dentro de `root`: relativo, sem `..` nem glob, e sem link simbólico no caminho.
fn inside(root: &Path, rel: &str) -> Option<std::path::PathBuf> {
    let rel = rel.trim_end_matches('/');
    if rel.is_empty() || rel.contains(['*', '?', '[', '\\']) {
        return None;
    }
    let mut path = root.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            std::path::Component::Normal(name) => {
                path.push(name);
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                    return None;
                }
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(path)
}

/// Uma pasta de verdade (não um link) com `Cargo.toml`.
fn is_package(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) && dir.join("Cargo.toml").is_file()
}

pub(crate) fn check(root: &Path) -> Report {
    let files = code_files(root);
    let mut findings = Vec::new();
    for path in files {
        let Some(text) = read_small(&path) else { continue };
        // Arquivo que não faz parse: o `cargo build` aponta o erro.
        let Ok(ast) = syn::parse_file(&text) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let ecdsa = Uses { crates: ECDSA_CRATES, found: false }.scan(&ast);
        let mut visitor = Scan { file: rel, ecdsa, found: Vec::new() };
        visitor.visit_file(&ast);
        let lines: Vec<&str> = text.lines().collect();
        for mut f in visitor.found {
            f.allowed = allowance(&lines, f.line);
            findings.push(f);
        }
    }
    findings.sort_by(|a, b| (&a.file, a.line, &a.subject).cmp(&(&b.file, b.line, &b.subject)));
    findings.dedup_by(|a, b| a.file == b.file && a.line == b.line && a.code == b.code);
    let status = if findings.iter().any(|f| f.allowed.is_none()) { "error" } else { "ok" };
    Report { status, findings }
}

/// O motivo de `// rors:allow-crypto: <motivo>` no fim da linha (1-based) ou numa linha de cima
/// que é só o comentário: o comentário no fim de uma linha não libera a seguinte.
fn allowance(lines: &[&str], line: usize) -> Option<String> {
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    let above = line.checked_sub(1).and_then(at).filter(|text| text.trim_start().starts_with("//"));
    [at(line), above].into_iter().flatten().find_map(|text| {
        let reason = text.split_once(ALLOW)?.1.trim();
        (!reason.is_empty()).then(|| reason.to_owned())
    })
}

/// Se o arquivo usa alguma das crates (por caminho ou `use`).
struct Uses {
    crates: &'static [&'static str],
    found: bool,
}

impl Uses {
    fn scan(mut self, ast: &syn::File) -> bool {
        self.visit_file(ast);
        self.found
    }
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_path(&mut self, node: &'ast syn::Path) {
        if node.segments.first().is_some_and(|s| self.crates.iter().any(|c| s.ident == c)) {
            self.found = true;
        }
        syn::visit::visit_path(self, node);
    }

    fn visit_use_tree(&mut self, node: &'ast syn::UseTree) {
        if let syn::UseTree::Path(p) = node
            && self.crates.iter().any(|c| p.ident == c)
        {
            self.found = true;
        }
        syn::visit::visit_use_tree(self, node);
    }
}

struct Scan {
    file: String,
    /// O arquivo usa uma crate de ECDSA: `SigningKey::random` gera uma chave ECDSA.
    ecdsa: bool,
    found: Vec<Finding>,
}

impl Scan {
    fn push(&mut self, code: &'static str, span: Span, subject: String) {
        self.found.push(Finding { code, file: self.file.clone(), line: span.start().line, subject, allowed: None });
    }
}

fn path_text(path: &syn::Path) -> String {
    path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::")
}

fn is_private_key_pem(text: &str) -> bool {
    text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----")
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_path(&mut self, node: &'ast syn::Path) {
        let idents: Vec<String> = node.segments.iter().map(|s| s.ident.to_string()).collect();
        let span = node.segments.first().map_or_else(Span::call_site, |s| s.ident.span());
        let deprecated = idents.first().is_some_and(|first| DEPRECATED_CRATES.contains(&first.as_str()))
            || idents.iter().any(|i| DEPRECATED_ITEMS.contains(&i.as_str()));
        if deprecated {
            self.push("RORS-SEC-030", span, path_text(node));
        }
        if let [.., owner, func] = idents.as_slice() {
            let keygen = KEYGEN.iter().any(|(o, f)| owner == o && func == f)
                || (self.ecdsa && owner == "SigningKey" && func == "random");
            if keygen {
                self.push("RORS-SEC-031", span, path_text(node));
            }
        }
        syn::visit::visit_path(self, node);
    }

    fn visit_use_tree(&mut self, node: &'ast syn::UseTree) {
        let (ident, span) = match node {
            syn::UseTree::Path(p) => (&p.ident, p.ident.span()),
            syn::UseTree::Name(n) => (&n.ident, n.ident.span()),
            syn::UseTree::Rename(r) => (&r.ident, r.ident.span()),
            syn::UseTree::Glob(_) | syn::UseTree::Group(_) => {
                syn::visit::visit_use_tree(self, node);
                return;
            }
        };
        let name = ident.to_string();
        if DEPRECATED_CRATES.contains(&name.as_str()) || DEPRECATED_ITEMS.contains(&name.as_str()) {
            // Um achado por `use`: o que vem depois da crate depreciada já está coberto.
            self.push("RORS-SEC-030", span, name);
            return;
        }
        syn::visit::visit_use_tree(self, node);
    }

    fn visit_lit_str(&mut self, node: &'ast syn::LitStr) {
        if is_private_key_pem(&node.value()) {
            self.push("RORS-SEC-032", node.span(), "PEM de chave privada".to_owned());
        }
    }

    fn visit_lit_byte_str(&mut self, node: &'ast syn::LitByteStr) {
        if is_private_key_pem(&String::from_utf8_lossy(&node.value())) {
            self.push("RORS-SEC-032", node.span(), "PEM de chave privada".to_owned());
        }
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let name = node.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        if name == "include_str" || name == "include_bytes" {
            if let Ok(file) = node.parse_body::<syn::LitStr>()
                && file.value().ends_with(".key")
            {
                self.push("RORS-SEC-032", file.span(), format!("{name}!(\"{}\")", file.value()));
            }
        } else if let Ok(args) =
            node.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        {
            // `format!`, `vec!` e afins: os argumentos são expressões comuns.
            for arg in &args {
                self.visit_expr(arg);
            }
        }
        syn::visit::visit_macro(self, node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn codes(report: &Report) -> Vec<(&str, usize, &str)> {
        report.findings.iter().map(|f| (f.code, f.line, f.subject.as_str())).collect()
    }

    #[test]
    fn deprecated_algorithms_are_refused() {
        let dir = project(&[(
            "src/legado.rs",
            "use md5;\n\
             use sha1::{Digest, Sha1};\n\
             pub fn a(b: &[u8]) -> [u8; 16] { md5::compute(b).0 }\n\
             pub fn c() { let _ = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, b\"x\"); }\n\
             type Cifra = cbc::Encryptor<aes::Aes128>;\n",
        )]);
        let report = check(dir.path());
        assert_eq!(report.status, "error");
        let found = codes(&report);
        assert!(found.contains(&("RORS-SEC-030", 1, "md5")), "{found:?}");
        assert!(found.contains(&("RORS-SEC-030", 2, "sha1")), "{found:?}");
        assert!(found.contains(&("RORS-SEC-030", 3, "md5::compute")), "{found:?}");
        assert!(found.contains(&("RORS-SEC-030", 4, "ring::digest::SHA1_FOR_LEGACY_USE_ONLY")), "{found:?}");
        assert!(found.contains(&("RORS-SEC-030", 5, "cbc::Encryptor")), "{found:?}");
    }

    #[test]
    fn new_rsa_and_ecdsa_keys_are_refused_but_ed25519_signing_keys_are_not_ecdsa() {
        let dir = project(&[
            (
                "src/chaves.rs",
                "use p256::ecdsa::SigningKey;\n\
                 pub fn a(rng: &mut R) { let _ = rsa::RsaPrivateKey::new(rng, 2048); }\n\
                 pub fn b(rng: &mut R) { let _ = SigningKey::random(rng); }\n\
                 pub fn c(rng: &R) { let _ = EcdsaKeyPair::generate_pkcs8(&ALG, rng); }\n",
            ),
            (
                "src/ed.rs",
                "use ed25519_dalek::SigningKey;\npub fn d(rng: &mut R) { let _ = SigningKey::generate(rng); }\n",
            ),
        ]);
        let report = check(dir.path());
        let found = codes(&report);
        assert_eq!(
            found,
            [
                ("RORS-SEC-031", 2, "rsa::RsaPrivateKey::new"),
                ("RORS-SEC-031", 3, "SigningKey::random"),
                ("RORS-SEC-031", 4, "EcdsaKeyPair::generate_pkcs8"),
            ]
        );
    }

    #[test]
    fn private_keys_in_the_code_are_refused_even_inside_macros() {
        let dir = project(&[(
            "src/segredo.rs",
            "const K: &str = \"-----BEGIN PRIVATE KEY-----\\nMIIfake\\n-----END PRIVATE KEY-----\";\n\
             const C: &[u8] = include_bytes!(\"../config/servidor.key\");\n\
             const P: &str = include_str!(\"../config/servidor.pem\");\n\
             pub fn f() -> String { format!(\"{}\", \"-----BEGIN EC PRIVATE KEY-----\") }\n\
             const PUB: &str = \"-----BEGIN PUBLIC KEY-----\";\n",
        )]);
        let report = check(dir.path());
        let found = codes(&report);
        assert_eq!(
            found,
            [
                ("RORS-SEC-032", 1, "PEM de chave privada"),
                ("RORS-SEC-032", 2, "include_bytes!(\"../config/servidor.key\")"),
                ("RORS-SEC-032", 4, "PEM de chave privada"),
            ],
            "o certificado (.pem) e a chave pública passam"
        );
    }

    #[test]
    fn a_reviewed_exception_with_a_reason_is_accepted_and_without_one_is_not() {
        let dir = project(&[(
            "src/integracao.rs",
            "// rors:allow-crypto: o parceiro só aceita assinatura HMAC-SHA1 (contrato 42)\n\
             pub fn a() { let _ = ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY; }\n\
             pub fn b(x: &[u8]) { let _ = md5::compute(x); } // rors:allow-crypto: ETag legado do S3\n\
             pub fn c(x: &[u8]) { let _ = md5::compute(x); } // rors:allow-crypto:\n",
        )]);
        let report = check(dir.path());
        let allowed: Vec<(usize, Option<&str>)> =
            report.findings.iter().map(|f| (f.line, f.allowed.as_deref())).collect();
        assert_eq!(
            allowed,
            [
                (2, Some("o parceiro só aceita assinatura HMAC-SHA1 (contrato 42)")),
                (3, Some("ETag legado do S3")),
                (4, None),
            ]
        );
        assert_eq!(report.status, "error", "o comentário sem motivo não vale");
        std::fs::write(
            dir.path().join("src/integracao.rs"),
            "pub fn b(x: &[u8]) { let _ = md5::compute(x); } // rors:allow-crypto: ETag legado do S3\n",
        )
        .unwrap();
        assert_eq!(check(dir.path()).status, "ok");
    }

    #[test]
    fn a_clean_project_is_ok() {
        let dir = project(&[
            (
                "src/lib.rs",
                "use sha2::{Digest, Sha256};\npub fn h(b: &[u8]) -> Vec<u8> { Sha256::digest(b).to_vec() }\n",
            ),
            ("src/quebrado.rs", "fn (\n"),
        ]);
        let report = check(dir.path());
        assert_eq!(report.status, "ok");
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn build_rs_tests_benches_and_examples_are_read_too() {
        let md5 = "fn t() { md5::compute(b\"\"); }\n";
        let dir = project(&[
            ("build.rs", md5),
            ("tests/x.rs", md5),
            ("benches/b.rs", md5),
            ("examples/e.rs", md5),
            ("target/debug/build/gerado.rs", md5),
            ("vendor/outra/lib.rs", md5),
        ]);
        let report = check(dir.path());
        assert_eq!(report.status, "error");
        let files: Vec<&str> = report.findings.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(
            files,
            ["benches/b.rs", "build.rs", "examples/e.rs", "tests/x.rs"],
            "target/ e vendor/ ficam de fora"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_build_rs_symlink_is_not_followed() {
        let dir = project(&[("fora/build.rs", "fn t() { md5::compute(b\"\"); }\n")]);
        std::os::unix::fs::symlink(dir.path().join("fora/build.rs"), dir.path().join("build.rs")).unwrap();
        assert!(check(dir.path()).findings.is_empty());
    }

    #[test]
    fn the_crates_of_a_workspace_are_read_too() {
        let md5 = "fn t() { md5::compute(b\"\"); }\n";
        let manifest = "[package]\nname = \"x\"\n";
        let dir = project(&[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\".\", \"crates/*\", \"tools/gen\", \"../fora\", \"/etc\", \"x/**\"]\n\
                 exclude = [\"crates/velha\"]\n",
            ),
            ("crates/core/Cargo.toml", manifest),
            ("crates/core/src/lib.rs", md5),
            ("crates/core/build.rs", md5),
            ("crates/web/Cargo.toml", manifest),
            ("crates/web/tests/t.rs", md5),
            ("crates/velha/Cargo.toml", manifest),
            ("crates/velha/src/lib.rs", md5),
            ("crates/sem-manifesto/src/lib.rs", md5),
            ("tools/gen/Cargo.toml", manifest),
            ("tools/gen/src/main.rs", md5),
            ("x/y/Cargo.toml", manifest),
            ("x/y/src/lib.rs", md5),
        ]);
        let report = check(dir.path());
        let files: Vec<&str> = report.findings.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(
            files,
            ["crates/core/build.rs", "crates/core/src/lib.rs", "crates/web/tests/t.rs", "tools/gen/src/main.rs"],
            "exclude, pasta sem Cargo.toml, caminho fora da raiz e outro glob ficam de fora"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_workspace_member_behind_a_symlink_is_not_followed() {
        let md5 = "fn t() { md5::compute(b\"\"); }\n";
        let dir = project(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\", \"ligada\"]\n"),
            ("fora/Cargo.toml", "[package]\nname = \"x\"\n"),
            ("fora/src/lib.rs", md5),
        ]);
        std::fs::create_dir_all(dir.path().join("crates")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("fora"), dir.path().join("crates/fora")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("fora"), dir.path().join("ligada")).unwrap();
        assert!(check(dir.path()).findings.is_empty(), "{:?}", check(dir.path()).findings);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_in_the_middle_of_a_member_path_is_not_followed() {
        let dir = project(&[
            ("app/Cargo.toml", "[workspace]\nmembers = [\"ponte/core\"]\n"),
            ("fora/core/Cargo.toml", "[package]\nname = \"x\"\n"),
            ("fora/core/src/lib.rs", "fn t() { md5::compute(b\"\"); }\n"),
        ]);
        std::os::unix::fs::symlink(dir.path().join("fora"), dir.path().join("app/ponte")).unwrap();
        assert!(check(&dir.path().join("app")).findings.is_empty());
    }

    #[test]
    fn a_member_outside_the_project_root_is_not_read() {
        let dir = project(&[
            ("app/Cargo.toml", "[workspace]\nmembers = [\"../fora\", \"./../fora\"]\n"),
            ("fora/Cargo.toml", "[package]\nname = \"x\"\n"),
            ("fora/src/lib.rs", "fn t() { md5::compute(b\"\"); }\n"),
        ]);
        assert!(check(&dir.path().join("app")).findings.is_empty());
    }
}
