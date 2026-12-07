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
