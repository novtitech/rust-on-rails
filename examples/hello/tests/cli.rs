//! Contrato da linha de comando do binário da aplicação (`hello db ...`, `hello config ...`),
//! executando o binário de verdade.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

/// URL com senha, para provar que ela nunca aparece na saída. Porta 1: conexão recusada.
const SECRET_URL: &str = "postgres://app:s3nh4@127.0.0.1:1/loja";

/// Executa o binário com `RORS__DATABASE__URL = url`, isolado de variáveis `RORS*` do ambiente.
fn hello(url: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    cmd.env("RORS__DATABASE__URL", url)
        .env("RORS__DATABASE__POOL__ACQUIRE_TIMEOUT", "2s")
        // A raiz é a do exemplo: regenerar o `db/schema.rs` versionado a partir de um banco
        // temporário o alteraria no meio dos testes.
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        .args(["--env", "test"])
        .args(args)
        .output()
        .expect("o binário do exemplo executa")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn sqlite_url(dir: &Path) -> String {
    format!("sqlite://{}", dir.join("cli.sqlite3").display())
}

#[test]
fn db_commands_migrate_report_and_roll_back() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());

    let out = hello(&url, &["db", "status"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("· 20261205120000_create_products"), "{}", stdout(&out));

    let out = hello(&url, &["db", "migrate"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("▸ aplicada 20261205120000_create_products"), "{}", stdout(&out));
    assert!(stdout(&hello(&url, &["db", "migrate"])).contains("nenhuma migration pendente"));

    let out = hello(&url, &["db", "status", "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("status --json é JSON");
    assert_eq!(report["command"], "status");
    assert_eq!(report["migrations"][0]["state"], "applied");
    assert_eq!(report["migrations"][0]["version"], 20261205120000_i64);

    assert_eq!(report["migrations"][1]["version"], 20261205130000_i64);
    assert_eq!(report["migrations"][2]["version"], 20261205140000_i64);
    assert_eq!(report["migrations"][3]["version"], 20261207120000_i64);
    assert_eq!(report["migrations"][4]["version"], 20261207130000_i64);
    assert_eq!(report["migrations"][5]["version"], 20261207140000_i64);
    assert_eq!(report["migrations"][6]["version"], 20261208090000_i64);
    assert_eq!(report["migrations"][7]["version"], 20261208100000_i64);

    let out = hello(&url, &["db", "rollback", "--steps", "8"]);
    for id in [
        "20261208100000_create_rors_job_schedules",
        "20261208090000_add_job_uniqueness",
        "20261207140000_create_audit_entries",
        "20261207130000_create_rors_jobs",
        "20261207120000_create_rors_sessions",
        "20261205140000_add_parent_to_categories",
        "20261205130000_create_categories",
        "20261205120000_create_products",
    ] {
        assert!(stdout(&out).contains(&format!("▸ desfeita {id}")), "{}", stdout(&out));
    }
    assert!(stdout(&hello(&url, &["db", "rollback"])).contains("nenhuma migration aplicada para desfazer"));
}

#[test]
fn versioned_schema_matches_the_migrated_database() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());

    let out = hello(&url, &["db", "schema", "--check"]);
    assert_eq!(out.status.code(), Some(1), "banco vazio não corresponde ao schema: {}", stdout(&out));
    assert!(stderr(&out).contains("[RORS-DB-019]"), "{}", stderr(&out));

    let out = hello(&url, &["db", "migrate", "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("migrate --json é JSON");
    assert_eq!(report["schema"], Value::Null, "com dump_schema = false nada é gravado");

    let out = hello(&url, &["db", "schema", "--check", "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("schema --json é JSON");
    assert!(out.status.success(), "db/schema.rs desatualizado; rode `cargo run -p hello -- db schema`: {report}");
    assert_eq!(report["status"], "up_to_date");
    assert_eq!(report["path"], "db/schema.rs");
}

#[test]
fn invalid_db_invocations_exit_with_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    for args in [&["db", "bogus"][..], &["db", "rollback", "--steps", "0"], &["db", "rollback", "--steps", "x"]] {
        let out = hello(&url, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
    }
}

#[test]
fn config_output_never_shows_the_database_password() {
    let commands: [&[&str]; 5] = [
        &["config", "show"],
        &["config", "show", "--json"],
        &["config", "show", "database.url", "--origin"],
        &["config", "show", "database"],
        &["config", "explain", "database.url"],
    ];
    for args in commands {
        let out = hello(SECRET_URL, args);
        let (o, e) = (stdout(&out), stderr(&out));
        assert!(out.status.success(), "{args:?}: {e}");
        assert!(!o.contains("s3nh4") && !e.contains("s3nh4"), "{args:?} vazou a senha:\n{o}{e}");
        if args != ["config", "explain", "database.url"] {
            assert!(o.contains("app:****@127.0.0.1"), "{args:?}: {o}");
        }
    }
}

#[test]
fn config_check_tests_the_connection() {
    let dir = tempfile::tempdir().unwrap();
    let out = hello(&sqlite_url(dir.path()), &["config", "check"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("✔ banco acessível (sqlite"), "{}", stdout(&out));

    let out = hello(SECRET_URL, &["config", "check"]);
    let e = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{e}");
    assert!(e.contains("[RORS-DB-003]") && !e.contains("s3nh4"), "{e}");
}

#[test]
fn jobs_commands_report_and_manage_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "migrate"]).status.success());

    let out = hello(&url, &["jobs", "status"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("nenhum job na fila"), "{}", stdout(&out));
    let out = hello(&url, &["jobs", "status", "--json"]);
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).expect("status --json é JSON"), serde_json::json!([]));
    let out = hello(&url, &["jobs", "failed", "--json"]);
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).expect("failed --json é JSON"), serde_json::json!([]));

    let out = hello(&url, &["jobs", "retry", "7"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("não há job falho com id 7"), "{}", stderr(&out));
    for args in [&["jobs", "retry", "abc"][..], &["jobs", "discard", "0"], &["jobs", "bogus"], &["jobs"]] {
        assert_eq!(hello(&url, args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn help_lists_the_worker_and_jobs_commands() {
    let out = hello("sqlite::memory:", &["help"]);
    for cmd in ["worker", "jobs status [--json]", "jobs retry <id>", "jobs discard <id>"] {
        assert!(stdout(&out).contains(cmd), "{cmd}: {}", stdout(&out));
    }
}

#[test]
fn config_output_never_shows_the_smtp_password() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    for args in [
        &["config", "show"][..],
        &["config", "show", "--json"],
        &["config", "show", "mailer.smtp.password", "--origin"],
        &["config", "show", "mailer"],
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RORS") {
                cmd.env_remove(key);
            }
        }
        let out = cmd
            .env("RORS__DATABASE__URL", &url)
            .env("RORS__MAILER__SMTP__PASSWORD", "s3nh4-smtp-sem-url")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(!stdout(&out).contains("s3nh4-smtp-sem-url"), "{args:?}: {}", stdout(&out));
        assert!(stdout(&out).contains("****"), "{args:?}: {}", stdout(&out));
    }
}

#[test]
fn check_authz_lists_command_actions_without_authorization() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());
    let out = hello(&url, &["check", "authz", "--json"]);
    assert!(!out.status.success(), "há actions sem autorização no exemplo");
    let report: Value = serde_json::from_str(&stdout(&out)).expect("JSON");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["code"], "RORS-SEC-020");
    let mut names: Vec<&str> =
        report["unchecked"].as_array().expect("lista").iter().filter_map(|r| r["name"].as_str()).collect();
    names.sort_unstable();
    // O exemplo deixa de propósito o CRUD sem login; `products.delete` usa `authorize!`.
    assert_eq!(names, ["categories.create", "categories.delete", "categories.update", "products.create"]);
    assert_eq!(report["authorized"], 1);
    let skipped = report["skipped"].as_array().expect("lista");
    let contact = skipped.iter().find(|r| r["name"] == "contact.create").expect("contato");
    assert_eq!(contact["reason"], "formulário de contato");
    assert_eq!(contact["method"], "POST");
    assert!(report["queries_not_checked"].as_u64().expect("número") > 0, "{report}");

    let text = hello(&url, &["check", "authz"]);
    assert!(!text.status.success());
    let err = stderr(&text);
    assert!(err.contains("[RORS-SEC-020]") && err.contains("POST /categories") && err.contains("skip_authz"), "{err}");
    let out = stdout(&text);
    assert!(out.contains("formulário de contato") && out.contains("leitura"), "{out}");
}

#[test]
fn db_lint_reads_the_declared_migrations_without_the_database() {
    // porta 1 recusa conexão: o lint não precisa do banco
    let out = hello(SECRET_URL, &["db", "lint", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("lint --json é JSON");
    assert_eq!(report["command"], "lint");
    assert_eq!(report["status"], "ok");
    assert_eq!((report["errors"].as_u64(), report["warnings"].as_u64()), (Some(0), Some(0)));
    // o único achado é o índice da unicidade de jobs, aceito pelo próprio `add_job_uniqueness`
    let findings = report["findings"].as_array().expect("lista");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["migration"], "20261208090000_add_job_uniqueness");
    assert_eq!(findings[0]["rule"], "index_on_existing_table");
    assert!(findings[0]["allowed"].as_str().is_some_and(|r| r.contains("rors_jobs")), "{report}");
    assert!(!stdout(&out).contains("s3nh4"));
    let text = stdout(&hello(SECRET_URL, &["db", "lint"]));
    assert!(text.contains("aceito:") && text.contains("✔ nenhum risco nas migrations"), "{text}");
}

#[test]
fn jobs_schedules_lists_the_cron_jobs_and_the_scheduler_keeps_running() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "migrate"]).status.success());

    let out = hello(&url, &["jobs", "schedules", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("schedules --json é JSON");
    let nightly = report.as_array().expect("lista").iter().find(|s| s["name"] == "NightlyAudit").expect("listado");
    assert_eq!(nightly["cron"], "0 3 * * *");
    assert_eq!(nightly["queue"], "audit");
    assert_eq!(nightly["last_run_at_ms"], Value::Null, "o agendador ainda não passou");
    assert!(nightly["next_run_at_ms"].as_i64().expect("próximo") % 86_400_000 == 3 * 3_600_000);

    let text = stdout(&hello(&url, &["jobs", "schedules"]));
    assert!(text.contains("CRON (UTC)") && text.contains("NightlyAudit") && text.contains("T03:00:00Z"), "{text}");

    // o `scheduler` sobe e fica rodando até ser parado
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .env("RORS__DATABASE__URL", &url)
        .args(["--env", "test", "scheduler"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("scheduler sobe");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(child.try_wait().expect("estado").is_none(), "o scheduler não pode sair sozinho");
    child.kill().expect("kill");
    let out = child.wait_with_output().expect("saída");
    assert!(stdout(&out).contains("· scheduler ·"), "{}", stdout(&out));
    // a primeira passada registrou o horário
    let report: Value =
        serde_json::from_slice(&hello(&url, &["jobs", "schedules", "--json"]).stdout).expect("schedules --json");
    assert!(report[0]["last_run_at_ms"].as_i64().is_some(), "{report}");
}
