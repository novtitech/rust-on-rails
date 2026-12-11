//! `rors mcp` de ponta a ponta: o binário real falando JSON-RPC pelo stdio.

#![expect(clippy::unwrap_used, clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Envia as mensagens, fecha a entrada e devolve as respostas (uma por linha) e o stderr.
fn session(dir: &Path, args: &[&str], messages: &[Value]) -> (Vec<Value>, String, bool) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rors"));
    // A configuração da máquina (RORS_ENV, RORS__AI__…) não pode mudar o resultado.
    for (key, _) in std::env::vars() {
        if key.starts_with("RORS_") {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .arg("mcp")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("rors mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        for m in messages {
            writeln!(stdin, "{m}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines = stdout.lines().map(|l| serde_json::from_str(l).expect("stdout só tem JSON-RPC")).collect();
    (lines, String::from_utf8_lossy(&out.stderr).into_owned(), out.status.success())
}

fn project(rors_toml: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("rors.toml"), rors_toml).unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\n").unwrap();
    std::fs::write(dir.path().join("AGENTS.md"), "# loja: guia para agentes\n").unwrap();
    std::fs::create_dir_all(dir.path().join("db/migrations")).unwrap();
    std::fs::write(dir.path().join("db/migrations/mod.rs"), "").unwrap();
    dir
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

#[test]
fn a_session_in_the_read_profile_simulates_and_audits() {
    let dir = project("[app]\nname = \"loja\"\n");
    let (replies, _, ok) = session(
        dir.path(),
        &[],
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "teste", "version": "1" } } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            call(3, "conventions_get", json!({})),
            call(4, "generate", json!({ "kind": "migration", "name": "CreateWidgets", "fields": ["name:string"] })),
            call(5, "generate", json!({ "kind": "migration", "name": "CreateWidgets", "apply": true })),
        ],
    );
    assert!(ok);
    assert_eq!(replies.len(), 5, "a notificação não tem resposta: {replies:?}");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(replies[1]["result"]["tools"].as_array().unwrap().len() >= 10);
    let conventions = &replies[2]["result"]["structuredContent"];
    assert!(conventions["agents_md"].as_str().unwrap().contains("loja"));
    assert_eq!(conventions["profile"], "read");
    assert_eq!(replies[3]["result"]["structuredContent"]["dry_run"], true);
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[4]["result"]["structuredContent"]["code"], "RORS-AI-002");
    assert_eq!(std::fs::read_to_string(dir.path().join("db/migrations/mod.rs")).unwrap(), "", "nada gravado em read");

    let audit = std::fs::read_to_string(dir.path().join(".rors/ai/audit.jsonl")).unwrap();
    let statuses: Vec<String> = audit
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["status"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(statuses, ["ok", "started", "ok", "started", "denied"], "generate registra a tentativa antes de rodar");
    assert!(audit.contains("\"client\":\"teste\""));
}

#[test]
fn the_develop_profile_writes_and_the_flag_only_restricts() {
    let dir = project("[ai.permissions]\ndefault = \"develop\"\n[ai.mcp]\naudit = false\n");
    let apply = call(1, "generate", json!({ "kind": "migration", "name": "CreateWidgets", "apply": true }));
    let (restricted, _, _) = session(dir.path(), &["--profile", "read"], std::slice::from_ref(&apply));
    assert_eq!(restricted[0]["result"]["structuredContent"]["code"], "RORS-AI-002");

    let (replies, _, ok) = session(dir.path(), &[], &[apply]);
    assert!(ok);
    assert_eq!(replies[0]["result"]["structuredContent"]["dry_run"], false, "{replies:?}");
    assert!(std::fs::read_to_string(dir.path().join("db/migrations/mod.rs")).unwrap().contains("create_widgets"));
    assert!(!dir.path().join(".rors/ai/audit.jsonl").exists(), "auditoria desligada");
}

#[test]
fn the_profile_flag_cannot_escalate_and_bad_config_falls_back_to_read() {
    let dir = project("[ai.permissions]\ndefault = \"read\"\n");
    let (replies, stderr, ok) = session(dir.path(), &["--profile", "develop"], &[]);
    assert!(!ok && replies.is_empty());
    assert!(stderr.contains("RORS-AI-004"), "{stderr}");

    let dir = project("[ai.permissions]\ndefault = \"tudo\"\n");
    let (replies, stderr, ok) = session(dir.path(), &[], &[call(1, "db_migrate", json!({}))]);
    assert!(ok);
    assert!(stderr.contains("RORS-AI-003"), "{stderr}");
    assert_eq!(replies[0]["result"]["structuredContent"]["code"], "RORS-AI-002");
}

#[test]
fn outside_a_project_only_knowledge_tools_work() {
    let dir = tempfile::tempdir().unwrap();
    let (replies, stderr, ok) = session(
        dir.path(),
        &[],
        &[call(1, "explain", json!({ "code": "RORS-DB-012" })), call(2, "schema_get", json!({}))],
    );
    assert!(ok, "{stderr}");
    assert_eq!(replies[0]["result"]["structuredContent"]["code"], "RORS-DB-012");
    assert_eq!(replies[1]["result"]["structuredContent"]["code"], "RORS-AI-007");
    assert!(!dir.path().join(".rors").exists(), "sem projeto, sem auditoria");
}

#[test]
fn explain_command_prints_the_fix() {
    let out = Command::new(env!("CARGO_BIN_EXE_rors")).args(["explain", "rors-sql-004", "--json"]).output().unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["code"], "RORS-SQL-004");
    assert!(v["fix"].as_str().unwrap().contains("db migrate"));
    let out = Command::new(env!("CARGO_BIN_EXE_rors")).args(["explain", "nada"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RORS-AI-006"));
}
