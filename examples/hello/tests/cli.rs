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
    assert_eq!(report["migrations"][8]["version"], 20261208110000_i64);
    assert_eq!(report["migrations"][9]["version"], 20261209120000_i64);
    assert_eq!(report["migrations"][10]["version"], 20261211120000_i64);
    assert_eq!(report["migrations"][11]["version"], 20261212090000_i64);
    assert_eq!(report["migrations"][12]["version"], 20261224120000_i64);

    let out = hello(&url, &["db", "rollback", "--steps", "13"]);
    for id in [
        "20261224120000_create_rors_cache",
        "20261212090000_add_job_tenant",
        "20261211120000_create_rors_audits",
        "20261209120000_create_rors_idempotency",
        "20261208110000_add_job_priority",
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
    for cmd in [
        "worker",
        "jobs status [--json]",
        "jobs retry <id>",
        "jobs discard <id>",
        "jobs discard --tenant <id>",
        "jobs retry --tenant <id>",
        "jobs status --tenant <id> [--json]",
    ] {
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
    // O exemplo deixa de propósito o CRUD sem login; `products.delete` e `products.restock` usam `authorize!`.
    assert_eq!(names, ["categories.create", "categories.delete", "categories.update", "products.create"]);
    assert_eq!(report["authorized"], 2);
    let skipped = report["skipped"].as_array().expect("lista");
    let contact = skipped.iter().find(|r| r["name"] == "contact.create").expect("contato");
    assert_eq!(contact["reason"], "formulário de contato");
    assert_eq!(contact["method"], "POST");
    assert!(report["queries_not_checked"].as_u64().expect("número") > 0, "{report}");
    // as leituras por `{id}` sem `Load` nem `authorize!` são aviso (ADR 0376): o catálogo do exemplo é público
    let mut reads: Vec<&str> =
        report["reads_unchecked"].as_array().expect("lista").iter().filter_map(|r| r["name"].as_str()).collect();
    reads.sort_unstable();
    assert_eq!(reads, ["categories.children", "categories.show", "products.show"], "{report}");
    assert_eq!(report["reads_scoped"], 0);
    assert_eq!(report["reads_by_id"], "warn", "padrão (ADR 0416)");
    // as actions `sensitive`, para a revisão do que vai para a auditoria (ADR 0384)
    let sensitive: Vec<&str> =
        report["sensitive"].as_array().expect("lista").iter().filter_map(|r| r["name"].as_str()).collect();
    assert_eq!(sensitive, ["products.delete"], "{report}");

    let text = hello(&url, &["check", "authz"]);
    assert!(!text.status.success());
    let err = stderr(&text);
    assert!(err.contains("[RORS-SEC-020]") && err.contains("POST /categories") && err.contains("skip_authz"), "{err}");
    let out = stdout(&text);
    assert!(out.contains("formulário de contato") && out.contains("leitura"), "{out}");
    assert!(out.contains("⚠ 3 leitura(s) por `{id}`") && out.contains("GET /products/{id}  products.show"), "{out}");
    assert!(out.contains("Sensíveis") && out.contains("DELETE /products/{id}  products.delete"), "{out}");
    assert!(out.contains("`security.authz.reads_by_id = \"deny\"`"), "o aviso diz como falhar: {out}");
    assert!(!err.contains("RORS-SEC-022"), "{err}");

    // `security.authz.reads_by_id = "deny"` (ADR 0416): as leituras também falham, listadas no stderr
    let deny = [("RORS__SECURITY__AUTHZ__READS_BY_ID", "deny")];
    let json = hello_with(&url, &deny, &["check", "authz", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&json)).expect("JSON");
    assert_eq!((report["reads_by_id"].as_str(), report["code"].as_str()), (Some("deny"), Some("RORS-SEC-020")));
    let text = hello_with(&url, &deny, &["check", "authz"]);
    assert!(!text.status.success());
    let err = stderr(&text);
    assert!(err.contains("[RORS-SEC-020]"), "os comandos continuam: {err}");
    assert!(
        err.contains("✗ [RORS-SEC-022] 3 leitura(s) por `{id}`") && err.contains("GET /products/{id}  products.show"),
        "{err}"
    );
    assert!(!stdout(&text).contains("⚠ 3 leitura(s)"), "não repete como aviso: {}", stdout(&text));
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

#[test]
fn queues_overrides_jobs_queues_for_this_process_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());
    let out = hello(&url, &["config", "show", "jobs.queues", "--queues", "audit, default"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("jobs.queues = [\"audit\", \"default\"]"), "{}", stdout(&out));
    let plain = stdout(&hello(&url, &["config", "show", "jobs.queues"]));
    assert!(plain.contains("[\"default\", \"mailers\", \"audit\"]"), "sem --queues, a do rors.toml: {plain}");

    // Os nomes passam pela validação de `jobs.queues`: o worker nem sobe.
    for bad in ["Audit", "audit,,default", ""] {
        let out = hello(&url, &["worker", "--queues", bad]);
        assert!(!out.status.success(), "{bad:?}");
        assert!(stderr(&out).contains("jobs.queues"), "{bad:?}: {}", stderr(&out));
    }
    let out = hello(&url, &["worker", "--queues"]);
    assert!(!out.status.success() && stderr(&out).contains("--queues exige"), "{}", stderr(&out));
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
    assert_eq!(steps(&report), ["create=true", "migrate=13", "seed=true"], "{report}");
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
    assert_eq!(steps(&json(&out)), ["create=true", "migrate=13", "seed=true"]);
    assert_eq!(steps(&json(&hello(&url, &["db", "create", "--json"]))), ["create=false"]);
    assert_eq!(categories(&url), ["jogos", "livros", "musica"]);

    let out = hello(&url, &["db", "reset", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(steps(&json(&out)), ["drop=true", "create=true", "migrate=13", "seed=true"]);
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

#[test]
fn explain_action_shows_route_access_and_the_effective_stack() {
    let out = hello("sqlite::memory:", &["explain", "action", "audit.create", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report = json(&out);
    assert_eq!(report["method"], "POST");
    assert_eq!(report["path"], "/auditoria");
    assert_eq!(report["authz"], "skipped");
    assert_eq!(report["file"], "examples/hello/src/features/audit.rs");
    let layers: Vec<&str> = report["stack"].as_array().unwrap().iter().map(|l| l["layer"].as_str().unwrap()).collect();
    assert_eq!(
        layers,
        [
            "panel",
            "queries",
            "metrics",
            "request_id",
            "trace",
            "security",
            "rate_limit",
            "concurrency",
            "timeout",
            "etag",
            "idempotency",
            "session",
            "catch_panic",
            "bridge"
        ],
        "a ordem é a da montagem no boot, de fora para dentro"
    );
    let security = report["stack"][5]["detail"].as_str().unwrap();
    assert!(security.contains("CSRF conferido"), "{security}");
    let etag = report["stack"][9]["detail"].as_str().unwrap();
    assert!(etag.contains("não se aplica a POST"), "{etag}");
    let trace = report["stack"][4]["detail"].as_str().unwrap();
    assert!(trace.contains("`trace_id` do `traceparent`"), "{trace}");
    let idempotency = report["stack"][10]["detail"].as_str().unwrap();
    assert!(idempotency.contains("`Idempotency-Key`") && idempotency.contains("1d"), "{idempotency}");

    // Pelo caminho do handler; GET não passa pelo CSRF.
    let text = stdout(&hello("sqlite::memory:", &["explain", "action", "categories::actions::list_categories"]));
    assert!(text.contains("GET /categories"), "{text}");
    assert!(text.contains("CSRF não se aplica a GET"), "{text}");
    assert!(text.contains("`ETag` na resposta `200`"), "{text}");
    assert!(text.contains("`Idempotency-Key` não se aplica a GET"), "{text}");
    assert!(text.contains("15. action"), "{text}");

    // Sem o painel (só em development e test) e sem o limite, a pilha encolhe.
    let out = hello_with(
        "sqlite::memory:",
        &[
            ("RORS__PANEL__ENABLED", "false"),
            ("RORS__SECURITY__RATE_LIMIT__ENABLED", "false"),
            ("RORS__METRICS__ENABLED", "false"),
            ("RORS__WEB__ETAG", "false"),
            ("RORS__WEB__IDEMPOTENCY__ENABLED", "false"),
        ],
        &["--env", "test", "explain", "action", "audit.create", "--json"],
    );
    let layers: Vec<String> = json(&out)["stack"].as_array().unwrap().iter().map(|l| l["layer"].to_string()).collect();
    assert!(
        !layers.iter().any(|l| {
            l.contains("panel")
                || l.contains("rate_limit")
                || l.contains("metrics")
                || l.contains("etag")
                || l.contains("idempotency")
        }),
        "{layers:?}"
    );
}

#[test]
fn explain_unknown_action_or_model_is_ai_006() {
    for args in [&["explain", "action", "nada.aqui"][..], &["explain", "model", "Nada"]] {
        let out = hello("sqlite::memory:", args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(stderr(&out).contains("RORS-AI-006"), "{}", stderr(&out));
    }
    assert!(stderr(&hello("sqlite::memory:", &["explain", "model", "Nada"])).contains("Category"), "lista os Records");
}

#[test]
fn explain_model_shows_columns_associations_schema_and_sql_in_the_dialect() {
    let out = hello("sqlite::memory:", &["explain", "model", "Category", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report = json(&out);
    assert_eq!(report["table"], "categories");
    assert_eq!(report["timestamps"], true);
    assert_eq!(report["columns"][4], serde_json::json!({ "name": "parent_id", "rust_type": "Option<CategoryId>" }));
    assert_eq!(
        report["associations"][0],
        serde_json::json!({ "kind": "belongs_to", "name": "parent", "target": "Category", "foreign_key": "parent_id" })
    );
    assert!(report["schema"].as_array().unwrap().iter().any(|l| l == "slug -> Text [unique],"), "{report}");
    let find = &report["queries"][0];
    assert_eq!(find["operation"], "find");
    assert!(find["sql"].as_str().unwrap().ends_with("FROM \"categories\" WHERE \"id\" = ?"), "{find}");

    // Pela tabela, no dialeto do PostgreSQL (nenhuma conexão é aberta).
    let out = hello(SECRET_URL, &["explain", "model", "categories", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let delete = json(&out)["queries"][5]["sql"].as_str().unwrap().to_owned();
    assert_eq!(delete, r#"DELETE FROM "categories" WHERE "id" = $1"#);
}

/// Sobe `hello serve` numa porta livre com a entrada padrão num pipe e espera aceitar conexões.
fn serve_with_stdin_pipe(supervised: bool) -> std::process::Child {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    if supervised {
        cmd.env("RORS_DEV_SUPERVISOR", "stdin");
    }
    let mut child = cmd
        .env("RORS__DATABASE__URL", "sqlite::memory:")
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        .env("RORS__SERVER__PORT", port.to_string())
        .args(["--env", "test", "serve"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("o binário do exemplo executa");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(child.try_wait().unwrap().is_none(), "o serve encerrou antes de escutar");
        assert!(std::time::Instant::now() < deadline, "o serve não escutou em 30 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child
}

fn exited_within(child: &mut std::process::Child, limit: std::time::Duration) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + limit;
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    None
}

/// ADR 0051: sob o `rors server` (`RORS_DEV_SUPERVISOR=stdin`), a aplicação encerra com o
/// desligamento gracioso quando a CLI some, mesmo se só a CLI recebeu o sinal.
#[test]
fn serve_stops_gracefully_when_the_supervising_cli_goes_away() {
    let mut child = serve_with_stdin_pipe(true);
    drop(child.stdin.take());
    let status = exited_within(&mut child, std::time::Duration::from_secs(15));
    if status.is_none() {
        let _ = child.kill();
    }
    assert!(status.is_some_and(|s| s.success()), "encerra com sucesso ao fechar a entrada: {status:?}");
}

/// Sem a variável, a entrada padrão não importa: um serviço do systemd tem `/dev/null` nela.
#[test]
fn serve_ignores_stdin_without_the_supervisor_variable() {
    let mut child = serve_with_stdin_pipe(false);
    drop(child.stdin.take());
    let status = exited_within(&mut child, std::time::Duration::from_secs(1));
    let _ = child.kill();
    let _ = child.wait();
    assert!(status.is_none(), "sem RORS_DEV_SUPERVISOR o serve continua no ar: {status:?}");
}

#[test]
fn check_sql_prepares_every_sql_query_against_the_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());

    // Sem as migrations, o banco não conhece as tabelas: as consultas são recusadas.
    let out = hello(&url, &["check", "sql", "--json"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    let report = json(&out);
    assert_eq!(report["command"], "check sql");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["code"], "RORS-SQL-008");
    let rejected = report["queries"]
        .as_array()
        .expect("queries")
        .iter()
        .find(|q| q["file"].as_str().is_some_and(|f| f.ends_with("features/audit.rs")));
    let rejected = rejected.expect("a consulta de audit.rs é listada");
    assert!(rejected["error"].as_str().expect("erro do banco").contains("audit_entries"), "{report}");
    let text = stderr(&out) + &stdout(&hello(&url, &["check", "sql"]));
    assert!(text.contains("[RORS-SQL-008]"), "{text}");

    assert!(hello(&url, &["db", "migrate"]).status.success());
    let out = hello(&url, &["check", "sql", "--json"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json(&out);
    assert_eq!(report["status"], "ok");
    assert_eq!(report["failed"], 0);
    assert!(report["total"].as_u64().expect("total") >= 2, "{report}");
}

#[test]
fn check_sql_reports_an_unreachable_database_as_such_not_as_rejected_queries() {
    let out = hello(SECRET_URL, &["check", "sql"]);
    assert!(!out.status.success());
    let text = stdout(&out) + &stderr(&out);
    assert!(text.contains("[RORS-DB-003]"), "{text}");
    assert!(!text.contains("RORS-SQL-008"), "{text}");
    assert!(!text.contains("s3nh4"), "a senha não aparece: {text}");
}

/// `psql` falso: imprime os argumentos e as variáveis que o console passa.
#[cfg(unix)]
fn fake_psql(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = dir.join("psql");
    std::fs::write(&bin, "#!/bin/sh\necho \"args=$*\"\necho \"pass=$PGPASSWORD\"\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:/bin:/usr/bin", dir.display())
}

#[cfg(unix)]
#[test]
fn db_console_opens_psql_with_the_password_in_the_environment_and_read_only_outside_development() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = fake_psql(dir.path());

    let out = hello_with(SECRET_URL, &[("PATH", &path)], &["--env", "test", "db", "console"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("args=postgres://app@127.0.0.1:1/loja\n"), "{text}");
    assert!(text.contains("pass=s3nh4\n"), "a senha vai pelo ambiente: {text}");
    assert!(!text.contains("read_only"), "em test o console grava: {text}");
    assert!(!stderr(&out).contains("s3nh4"), "{}", stderr(&out));
    assert!(stderr(&out).contains("leitura e escrita"), "{}", stderr(&out));

    let out = hello_with(SECRET_URL, &[("PATH", &path)], &["--env", "staging", "db", "console"]);
    assert!(
        stdout(&out).contains("args=postgres://app@127.0.0.1:1/loja?options=-c%20default_transaction_read_only%3Don\n"),
        "{}",
        stdout(&out)
    );
    assert!(stderr(&out).contains("somente leitura"), "{}", stderr(&out));

    let out = hello_with(SECRET_URL, &[("PATH", &path)], &["--env", "staging", "db", "console", "--write"]);
    assert!(!stdout(&out).contains("read_only"), "{}", stdout(&out));
}

#[test]
fn db_console_explains_a_missing_client() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = dir.path().join("vazio");
    std::fs::create_dir(&empty).unwrap();
    let path = empty.display().to_string();
    let out = hello_with(&sqlite_url(dir.path()), &[("PATH", &path)], &["--env", "test", "db", "console"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("[RORS-DB-025] `sqlite3` não está no PATH"), "{}", stderr(&out));
}

#[test]
fn db_query_reads_with_a_row_limit_masks_sensitive_columns_and_refuses_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "migrate"]).status.success());

    let sql =
        "SELECT 1 AS id, 'ana@example.test' AS email UNION ALL SELECT 2, NULL UNION ALL SELECT 3, 'b@example.test'";
    let report = json(&hello(&url, &["db", "query", sql, "--limit", "2", "--json"]));
    assert_eq!(report["command"], "query");
    assert_eq!(report["columns"], serde_json::json!(["id", "email"]));
    assert_eq!(report["rows"], serde_json::json!([[1, "[FILTERED]"], [2, null]]));
    assert_eq!(report["truncated"], true);
    assert_eq!(report["masked"], serde_json::json!(["email"]));
    assert!(!report.to_string().contains("example.test"), "{report}");

    let text = stdout(&hello(&url, &["db", "query", "select count(*) as n from products"]));
    assert_eq!(text, "n\n0\n(1 linha)\n");

    // Escrita: recusada antes do banco, e a tabela continua lá.
    let out = hello(&url, &["db", "query", "delete from products"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("RORS-DB-037"), "{}", stderr(&out));
    let out = hello(&url, &["db", "query", "select 1; delete from products"]);
    assert!(stderr(&out).contains("RORS-DB-037"), "{}", stderr(&out));
    assert!(hello(&url, &["db", "query", "select * from products"]).status.success());

    // Limite fora da faixa e ambiente fora de development/test.
    let out = hello(&url, &["db", "query", "select 1", "--limit", "1001"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let out = hello_with(&url, &[], &["--env", "staging", "db", "query", "select 1"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("RORS-DB-038"), "{}", stderr(&out));
}

/// O papel `all` (ADR 0190): aplica as migrations e sobe o servidor com o worker, e o agendador
/// dele, no mesmo processo, mesmo com `jobs.worker_in_server = false`.
#[test]
fn the_all_role_migrates_and_serves_with_the_worker_in_one_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = sqlite_url(dir.path());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .env("RORS__DATABASE__URL", &url)
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        .env("RORS__JOBS__WORKER_IN_SERVER", "false")
        .env("RORS__SERVER__PORT", port.to_string())
        .args(["--env", "test", "all"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("o binário do exemplo executa");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(child.try_wait().unwrap().is_none(), "o `all` encerrou antes de escutar");
        assert!(std::time::Instant::now() < deadline, "o `all` não escutou em 30 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let report: Value =
        serde_json::from_slice(&hello(&url, &["db", "status", "--json"]).stdout).expect("status --json é JSON");
    let migrations = report["migrations"].as_array().expect("lista");
    assert!(!migrations.is_empty() && migrations.iter().all(|m| m["state"] == "applied"), "{report}");

    // O agendador do worker embutido registra a primeira passada.
    let ran = loop {
        let out = hello(&url, &["jobs", "schedules", "--json"]);
        let schedules: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        let ran = schedules.as_array().is_some_and(|s| s.iter().any(|j| j["last_run_at_ms"].is_i64()));
        if ran || std::time::Instant::now() > deadline {
            break ran;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    // O processo pode já ter saído; o que importa é não deixá-lo rodando.
    let _ = child.kill();
    let _ = child.wait();
    assert!(ran, "o worker (com o agendador) roda no mesmo processo");
}

#[test]
fn check_tenant_reports_no_tenant_records_in_hello() {
    let out = hello("sqlite::memory:", &["check", "tenant"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "✔ nenhum Record com `#[record(tenant = \"..\")]`\n");
    let out = hello("sqlite::memory:", &["check", "tenant", "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("check tenant --json é JSON");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["records"], serde_json::json!([]));
    assert!(report["resolver"].is_null(), "o hello não liga `.tenant::<T>()`");
}

#[test]
fn jobs_failed_retry_and_discard_take_a_tenant() {
    use hello::features::audit::RecordTenant;
    use rors::jobs::Job as _;
    use rors::record::CtxDbExt as _;
    use rors::record::tenant::with_tenant;

    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    assert!(hello(&url, &["db", "migrate"]).status.success());
    // Dois jobs do tenant 4 e um do 5, gravados no arquivo que o binário vai ler.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let app = rors::testing::TestApp::new(hello::app().set("database.url", url.as_str()));
        let db = app.ctx().db();
        for (tenant, label) in [(4_i64, "a"), (4, "b"), (5, "c")] {
            with_tenant(tenant, RecordTenant { label: label.into() }.enqueue(&db)).await.expect("enfileira");
        }
    });

    let out = hello(&url, &["jobs", "discard", "--tenant", "4"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "✔ 2 jobs do tenant 4 apagados\n");
    let out = hello(&url, &["jobs", "discard", "--tenant", "4"]);
    assert_eq!(stdout(&out), "✔ nenhum job do tenant 4 na fila\n");
    let status: Value = serde_json::from_slice(&hello(&url, &["jobs", "status", "--json"]).stdout).unwrap();
    assert_eq!(status[0]["ready"], 1, "o job do tenant 5 fica: {status}");
    let status: Value =
        serde_json::from_slice(&hello(&url, &["jobs", "status", "--tenant", "5", "--json"]).stdout).unwrap();
    assert_eq!((status[0]["queue"].as_str(), status[0]["ready"].as_i64()), (Some("audit"), Some(1)), "{status}");
    assert_eq!(stdout(&hello(&url, &["jobs", "status", "--tenant", "4"])), "nenhum job do tenant 4 na fila\n");
    // Nenhum falhou: o `jobs failed` de um tenant diz isso, e o JSON é a lista vazia.
    assert_eq!(stdout(&hello(&url, &["jobs", "failed", "--tenant", "5"])), "nenhum job falho do tenant 5\n");
    let failed = hello(&url, &["jobs", "failed", "--tenant", "5", "--json"]);
    assert_eq!(serde_json::from_slice::<Value>(&failed.stdout).unwrap(), serde_json::json!([]));
    let out = hello(&url, &["jobs", "retry", "--tenant", "5"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "✔ nenhum job falho do tenant 5\n");

    // O `--tenant` não sobra num comando que o ignoraria.
    for args in [
        &["jobs", "discard", "5", "--tenant", "4"][..],
        &["jobs", "schedules", "--tenant", "4"],
        &["jobs", "failed", "3", "--tenant", "4"],
        &["jobs", "retry", "3", "--tenant", "4"],
    ] {
        let out = hello(&url, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let e = stderr(&out);
        assert!(e.contains("`--tenant` só vale em `jobs status`, `jobs failed`, `jobs retry` e `jobs discard`"), "{e}");
    }
    for bad in ["0", "abc", "-3"] {
        let out = hello(&url, &["jobs", "discard", "--tenant", bad]);
        assert_eq!(out.status.code(), Some(2), "{bad}");
        assert!(stderr(&out).contains("--tenant precisa ser o id do tenant"), "{bad}: {}", stderr(&out));
    }
    let out = hello(&url, &["jobs", "discard"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("ou `--tenant <id>`"), "{}", stderr(&out));
}

/// ADR 0466: `health` confere a instância desta máquina pelo `/ready`, sem curl na imagem, e só
/// sai com 0 quando ela está pronta.
#[test]
fn health_reports_whether_the_instance_on_this_machine_is_ready() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(dir.path());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let health = || hello_with(&url, &[("RORS__SERVER__PORT", &port)], &["--env", "test", "health"]);

    let out = health();
    assert!(!out.status.success(), "sem servidor no ar: {}", stdout(&out));
    assert!(stderr(&out).contains("não respondeu"), "{}", stderr(&out));
    // Só a configuração é lida: um banco que o boot recusaria não impede a sonda.
    let out =
        hello_with("mysql://ninguem@127.0.0.1/loja", &[("RORS__SERVER__PORT", &port)], &["--env", "test", "health"]);
    assert!(stderr(&out).contains("não respondeu"), "o `health` não sobe o app: {}", stderr(&out));

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    let mut server = cmd
        .env("RORS__DATABASE__URL", &url)
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        .env("RORS__SERVER__PORT", &port)
        .args(["--env", "test", "serve"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("o binário do exemplo executa");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).is_err() {
        assert!(server.try_wait().unwrap().is_none(), "o serve encerrou antes de escutar");
        assert!(std::time::Instant::now() < deadline, "o serve não escutou em 30 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // No ar, mas com migrations pendentes: o `/ready` responde 503, e o `--live` (ADR 0478), 200.
    let out = health();
    let pending = (!out.status.success(), stderr(&out));
    let live = hello_with(&url, &[("RORS__SERVER__PORT", &port)], &["--env", "test", "health", "--live"]);
    let misplaced = hello_with(&url, &[("RORS__SERVER__PORT", &port)], &["--env", "test", "routes", "--live"]);
    // Migrado, fica pronto (o `/ready` guarda o resultado por 1 s).
    let migrated = hello(&url, &["db", "migrate"]).status.success();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let ready = loop {
        let out = health();
        if out.status.success() || std::time::Instant::now() > deadline {
            break out;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let _ = server.kill();
    let _ = server.wait();
    assert!(pending.0 && pending.1.contains("não está pronta") && pending.1.contains("503"), "{}", pending.1);
    assert!(migrated, "db migrate");
    assert!(ready.status.success(), "{}", stderr(&ready));
    assert!(stdout(&ready).contains("✔ pronta"), "{}", stdout(&ready));
    assert!(live.status.success(), "o processo responde mesmo sem as migrations: {}", stderr(&live));
    assert!(stdout(&live).contains("✔ no ar (GET /up → 200)"), "{}", stdout(&live));
    assert!(!misplaced.status.success(), "o `--live` fora do `health` é recusado");
    assert!(stderr(&misplaced).contains("`--live` só vale em `health`"), "{}", stderr(&misplaced));
}

#[test]
fn boot_warnings_reach_the_process_log() {
    // O aviso sai no `build`, antes do servidor: o log do processo precisa estar ligado antes.
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hello"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    let mut server = cmd
        .env("RORS__DATABASE__URL", sqlite_url(dir.path()))
        .env("RORS__DATABASE__DUMP_SCHEMA", "false")
        .env("RORS__SERVER__PORT", port.to_string())
        .env("RORS__LOG__FORMAT", "json")
        .env("RORS__SECURITY__ALLOW_INSECURE__CSRF", "motivo vindo do ambiente")
        .args(["--env", "test", "serve"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("o binário do exemplo executa");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(server.try_wait().unwrap().is_none(), "o serve encerrou antes de escutar");
        assert!(std::time::Instant::now() < deadline, "o serve não escutou em 30 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = server.kill();
    let out = server.wait_with_output().unwrap();
    let log = format!("{}{}", stdout(&out), stderr(&out));
    let line = log
        .lines()
        .find(|l| l.contains("RORS__SECURITY__ALLOW_INSECURE__CSRF"))
        .unwrap_or_else(|| panic!("o aviso do boot (`RORS-SEC-003`) não chegou ao log:\n{log}"));
    assert!(line.contains("RORS-SEC-003") && line.contains("foi ignorado"), "{line}");
    // Ligar o log antes lê a configuração sem consumir o `--env`: o app sobe no ambiente pedido.
    assert!(log.contains("RoRs") && log.contains("· hello · test"), "{log}");
    assert!(
        line.contains("\"role\":\"serve\"") && line.contains("\"service\":\"hello\""),
        "com os campos do processo: {line}"
    );
}
