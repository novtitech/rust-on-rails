//! Contrato da linha de comando do binário da aplicação (`hello db ...`, `hello config ...`),
//! executando o binário de verdade.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "auxiliares de teste: falhar cedo é a asserção"
)]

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

/// Executa com variáveis extras (além das de [`hello`]).
fn hello_with(url: &str, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    cmd.env("RORS__DATABASE__URL", url)
        .env("RORS__DATABASE__POOL__ACQUIRE_TIMEOUT", "2s")
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        // Fora de development/test, o mailer exige SMTP (nada é enviado aqui).
        .env("RORS__MAILER__DELIVERY", "smtp")
        .env("RORS__MAILER__SMTP__HOST", "smtp.example.com")
        .envs(env.iter().copied())
        .args(args)
        .output()
        .expect("o binário do exemplo executa")
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", stdout(out), stderr(out)))
}

/// `step` de cada passo do relatório `--json`, com o valor que ele informa.
fn steps(report: &Value) -> Vec<String> {
    report["steps"]
        .as_array()
        .expect("steps é uma lista")
        .iter()
        .map(|s| {
            let detail = match s["step"].as_str() {
                Some("create") => s["created"].to_string(),
                Some("drop") => s["dropped"].to_string(),
                Some("seed") => s["seeded"].to_string(),
                _ => s["migrations"].as_array().map_or(0, Vec::len).to_string(),
            };
            format!("{}={detail}", s["step"].as_str().unwrap_or_default())
        })
        .collect()
}

#[test]
fn db_setup_creates_migrates_and_seeds_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("nested/app.sqlite3").display());
    let file = dir.path().join("nested/app.sqlite3");

    let out = hello(&url, &["db", "setup", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report = json(&out);
    assert_eq!(report["command"], "setup");
    assert_eq!(steps(&report), ["create=true", "migrate=8", "seed=true"], "{report}");
    assert!(file.is_file(), "o arquivo do banco foi criado");

    let out = hello(&url, &["db", "setup", "--json"]);
    assert_eq!(steps(&json(&out)), ["create=false", "migrate=0", "seed=true"]);

    let out = hello(&url, &["db", "seed"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("▸ seeds gravados"), "{}", stdout(&out));
    assert_eq!(categories(&url), ["jogos", "livros", "musica"], "seeds idempotentes: nada duplicado");
}

/// Slugs das categorias gravadas no banco `url`, em ordem.
fn categories(url: &str) -> Vec<String> {
    let runtime = rors::tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let app = rors::testing::TestApp::new(hello::app().set("database.url", url));
        let page: Value = app.get("/categories").await.json();
        let mut slugs: Vec<String> = page["items"]
            .as_array()
            .expect("lista paginada")
            .iter()
            .map(|c| c["slug"].as_str().unwrap().to_owned())
            .collect();
        slugs.sort();
        slugs
    })
}

#[test]
fn db_reset_drops_and_recreates_and_redo_reapplies_the_last_migration() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "setup"]).status.success());

    let out = hello(&url, &["db", "reset"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    for line in
        ["▸ banco apagado", "▸ banco criado", "▸ aplicada 20261205120000_create_products", "✔ db reset concluído"]
    {
        assert!(text.contains(line), "falta `{line}`: {text}");
    }

    let out = hello(&url, &["db", "redo", "--steps", "2", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(steps(&json(&out)), ["rollback=2", "migrate=2"]);

    let out = hello(&url, &["db", "drop", "--json"]);
    assert_eq!(steps(&json(&out)), ["drop=true"]);
    assert!(!dir.path().join("cli.sqlite3").exists());
    assert_eq!(steps(&json(&hello(&url, &["db", "drop", "--json"]))), ["drop=false"]);
}

#[test]
fn db_drop_and_reset_are_refused_outside_development_and_test() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "create"]).status.success());
    let file = dir.path().join("cli.sqlite3");
    assert!(file.is_file());

    for action in ["drop", "reset"] {
        let out = hello_with(&url, &[], &["--env", "staging", "db", action]);
        assert_eq!(out.status.code(), Some(1), "{action}: {}", stdout(&out));
        assert!(stderr(&out).contains("RORS-DB-022"), "{}", stderr(&out));
        assert!(file.is_file(), "`db {action}` recusado não apaga nada");
    }

    let out = hello_with(&url, &[("RORS__DATABASE__ALLOW_DROP", "true")], &["--env", "staging", "db", "drop"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!file.exists(), "com `database.allow_drop`, apaga");
}

#[test]
fn db_create_refuses_an_in_memory_database() {
    let out = hello("sqlite::memory:", &["db", "create"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("RORS-DB-023"), "{}", stderr(&out));
}

/// Com `RORS_TEST_POSTGRES_URL`, cria e apaga um banco de verdade no PostgreSQL.
#[test]
fn db_lifecycle_on_postgres() {
    let Some(base) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
        return;
    };
    let (server, _) = base.rsplit_once('/').expect("URL com o nome do banco");
    let url = format!("{server}/rors_lifecycle_{}", std::process::id());

    let out = hello(&url, &["db", "setup", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(steps(&json(&out)), ["create=true", "migrate=8", "seed=true"]);
    assert_eq!(steps(&json(&hello(&url, &["db", "create", "--json"]))), ["create=false"]);
    assert_eq!(categories(&url), ["jogos", "livros", "musica"]);

    let out = hello(&url, &["db", "reset", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(steps(&json(&out)), ["drop=true", "create=true", "migrate=8", "seed=true"]);
    assert_eq!(steps(&json(&hello(&url, &["db", "drop", "--json"]))), ["drop=true"]);
    assert_eq!(steps(&json(&hello(&url, &["db", "drop", "--json"]))), ["drop=false"]);
}

#[test]
fn db_drop_refuses_a_remote_database_even_in_test() {
    let out = hello("postgres://app:s3nh4@db.example.com/loja", &["db", "reset"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("RORS-DB-022") && err.contains("não está nesta máquina"), "{err}");
    assert!(!err.contains("s3nh4") && !stdout(&out).contains("s3nh4"), "a senha nunca aparece");
}
