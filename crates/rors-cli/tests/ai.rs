//! `rors ai sync` e `rors ai skills` com o binário real.

#![expect(clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn rors(dir: &Path, args: &[&str]) -> (Value, bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_rors")).args(args).current_dir(dir).output().unwrap();
    (serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), out.status.success())
}

#[test]
fn sync_installs_official_and_project_skills() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("rors.toml"), "[app]\nname = \"loja\"\n").unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
    let skill = root.join(".rors/ai/skills/design-system/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(&skill, "---\nname: design-system\ndescription: Tokens e componentes do time\n---\n# DS\n").unwrap();

    let (report, ok) = rors(root, &["ai", "sync", "--json"]);
    assert!(ok, "{report}");
    let skills = report["skills"].as_array().unwrap();
    assert!(skills.iter().all(|s| s["action"] == "create"));
    assert!(skills.iter().any(|s| s["path"] == ".claude/skills/design-system/SKILL.md" && s["origin"] == "project"));
    assert!(root.join(".claude/skills/rors-migration/SKILL.md").is_file());

    let (list, ok) = rors(root, &["ai", "skills", "--json"]);
    assert!(ok);
    let names: Vec<&str> = list["skills"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"design-system") && names.contains(&"rors-feature"), "{names:?}");
}

#[test]
fn sync_requires_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rors")).args(["ai", "sync"]).current_dir(dir.path()).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("rors.toml"));
}

#[test]
fn memory_check_fails_on_stale_memories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("rors.toml"), "[app]\nname = \"loja\"\n").unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
    std::fs::write(root.join("pay.rs"), "fn capture() {}\n").unwrap();
    let memory = root.join(".rors/ai/memory/gotchas/gotcha-0001-captura.md");
    std::fs::create_dir_all(memory.parent().unwrap()).unwrap();
    std::fs::write(
        &memory,
        "---\nid: gotcha-0001\ntype: gotcha\nrefs: [\"pay.rs#fn capture\"]\n---\n# Captura\n\nTexto.\n",
    )
    .unwrap();

    let (report, ok) = rors(root, &["ai", "memory", "check", "--json"]);
    assert!(ok, "{report}");
    assert_eq!(report["memories"][0]["status"], "ok");

    std::fs::write(root.join("pay.rs"), "fn charge() {}\n").unwrap();
    let (report, ok) = rors(root, &["ai", "memory", "check", "--json"]);
    assert!(!ok, "memória obsoleta falha o comando");
    assert_eq!(report["status"], "warning");
    assert_eq!(report["memories"][0]["missing"][0], "pay.rs#fn capture");
}
