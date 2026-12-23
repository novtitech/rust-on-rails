//! O `rors new` cria os arquivos de contêiner do projeto (ADR 0445).

#![expect(clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::path::Path;
use std::process::Command;

/// Roda `rors new loja` em `dir` com `extra` e devolve a saída padrão.
fn rors_new(dir: &Path, extra: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_rors"))
        .args(["new", "loja", "--path"])
        .arg(dir)
        .args(["--no-git", "--rors-path", "/opt/rors/crates/rors"])
        .args(extra)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn new_projects_come_with_a_dockerfile_and_postgres_ones_with_compose() {
    let tmp = tempfile::tempdir().unwrap();

    let sqlite = tmp.path().join("sqlite");
    let out = rors_new(&sqlite, &[]);
    let dockerfile = std::fs::read_to_string(sqlite.join("Dockerfile")).expect("o Dockerfile");
    assert!(dockerfile.contains("distroless") && dockerfile.contains("USER 65532:65532"), "{dockerfile}");
    assert!(dockerfile.contains("AS web"), "o fullstack leva o estágio do web/: {dockerfile}");
    let ignore = std::fs::read_to_string(sqlite.join(".dockerignore")).expect("o .dockerignore");
    assert!(ignore.contains(".env") && ignore.contains("storage"), "{ignore}");
    assert!(!sqlite.join("deploy/docker-compose.yml").exists(), "SQLite não precisa de serviço");
    assert!(out.contains("/sqlite/Dockerfile") && out.contains("/sqlite/.dockerignore"), "{out}");
    // O `rors` fora do projeto quebra o `docker build`: o aviso sai já na criação. O da falta
    // do `Cargo.lock` não, porque o primeiro `cargo build` o cria.
    assert!(out.contains("⚠ Dockerfile: a dependência `rors`"), "{out}");
    assert!(!out.contains("Cargo.lock"), "{out}");

    let postgres = tmp.path().join("postgres");
    rors_new(&postgres, &["--db", "postgres", "--preset", "api"]);
    let compose = std::fs::read_to_string(postgres.join("deploy/docker-compose.yml")).expect("o compose");
    assert!(compose.contains("postgres:") && compose.contains("loja_development"), "{compose}");
    let dockerfile = std::fs::read_to_string(postgres.join("Dockerfile")).unwrap();
    assert!(!dockerfile.contains("AS web"), "o preset api não tem web/: {dockerfile}");
}

#[test]
fn no_docker_leaves_the_container_files_out() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("loja");
    let out = rors_new(&dir, &["--db", "postgres", "--no-docker"]);
    for file in ["Dockerfile", ".dockerignore", "deploy/docker-compose.yml"] {
        assert!(!dir.join(file).exists(), "{file} não devia existir");
    }
    assert!(!out.contains("Dockerfile"), "{out}");
    assert!(dir.join("rors.toml").is_file(), "o resto do projeto é criado");
}
