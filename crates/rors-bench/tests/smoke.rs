//! O benchmark roda de ponta a ponta e o relatório JSON tem o formato documentado (ADR 0056).
#![expect(clippy::expect_used, reason = "testes: falhar cedo é o comportamento desejado")]

use std::process::Command;

fn bench(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rors-bench"))
        .args(args)
        // As variáveis `RORS_*` do processo não podem mudar a pilha medida.
        .env("RORS_ENV", "development")
        .env("RORS__SECURITY__RATE_LIMIT__ENABLED", "false")
        .output()
        .expect("executa o rors-bench")
}

#[test]
fn json_report_measures_every_stack_and_route_with_ok_responses() {
    let out = bench(&["--iterations", "100", "--json"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON válido");
    assert_eq!(report["tool"], "rors-bench");
    let measures = report["measures"].as_array().expect("measures");
    let cases: Vec<(String, String)> = measures
        .iter()
        .map(|m| (m["stack"].as_str().expect("stack").to_owned(), m["route"].as_str().expect("route").to_owned()))
        .collect();
    for route in ["/ping", "/json"] {
        for stack in ["axum", "rors", "rors-minimo"] {
            assert!(cases.contains(&(stack.to_owned(), route.to_owned())), "falta {stack} {route}");
        }
    }
    for m in measures {
        assert_eq!(m["iterations"], 100);
        assert!(m["mean_ns"].as_u64().expect("mean_ns") > 0);
        assert!(m["p50_ns"].as_u64() <= m["p99_ns"].as_u64());
    }
    let overhead = report["overhead_ns"].as_array().expect("overhead_ns");
    assert_eq!(overhead.len(), 2);
}

#[test]
fn text_report_shows_the_overhead_per_route() {
    let out = bench(&["--iterations", "100"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("overhead da pilha padrão em /ping"), "{text}");
    assert!(text.contains("overhead da pilha padrão em /json"), "{text}");
}

#[test]
fn invalid_arguments_exit_with_2_and_explain_the_usage() {
    for args in [&["--iterations", "10"][..], &["--iterations", "x"], &["--nada"]] {
        let out = bench(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("--iterations"), "{args:?}");
    }
}

/// `rors-bench dx` (ADR 0059) confere os argumentos antes de criar qualquer projeto.
#[test]
fn dx_without_the_rors_binary_exits_with_2_and_explains_the_usage() {
    for args in [&["dx"][..], &["dx", "--rors-path", "crates/rors"], &["dx", "--records", "0"], &["dx", "--nada"]] {
        let out = bench(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("uso: rors-bench dx"), "{args:?}");
    }
}

/// `rors-bench ai` (ADR 0061) exige o modo e confere os argumentos antes de criar qualquer projeto.
#[test]
fn ai_without_a_mode_exits_with_2_and_explains_the_usage() {
    let base = ["ai", "--rors", "target/debug/rors", "--rors-path", "crates/rors"];
    for args in [&base[..], &["ai", "--validate"], &[&base[..], &["--validate", "--timeout", "1"]].concat()[..]] {
        let out = bench(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("uso: rors-bench ai"), "{args:?}");
    }
}
