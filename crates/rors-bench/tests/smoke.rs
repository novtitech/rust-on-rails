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

/// Teto de alocações por requisição da pilha padrão acima do Axum puro (ADR 0062). Uma mudança
/// que alocar mais em toda requisição falha aqui; uma que alocar menos deve baixar o teto.
/// O `ETag` ligado por padrão custa 3 nas respostas `200` de `GET` (ADR 0163). O limitador fica
/// ligado, como no padrão: a chave dele é montada na pilha e não aloca (ADR 0371). O nonce da
/// CSP vive no próprio valor, sem `Arc` (ADR 0372). O `ETag` lê um corpo de um pedaço só sem a
/// fila do `to_bytes` do Axum (ADR 0062).
const MAX_OVERHEAD_ALLOCS: f64 = 32.0;

#[test]
fn allocations_per_request_stay_under_the_ceiling() {
    let out = Command::new(env!("CARGO_BIN_EXE_rors-bench-allocs"))
        .args(["--requests", "100", "--json"])
        .env("RORS_ENV", "development")
        .output()
        .expect("executa o rors-bench-allocs");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON válido");
    assert_eq!(report["tool"], "rors-bench-allocs");
    let measures = report["measures"].as_array().expect("measures");
    assert_eq!(measures.len(), 6);
    for m in measures {
        assert!(m["allocs_per_request"].as_f64().expect("allocs_per_request") > 0.0);
    }
    for pair in report["overhead_allocs"].as_array().expect("overhead_allocs") {
        let route = pair[0].as_str().expect("rota");
        let allocs = pair[1].as_f64().expect("alocações");
        assert!(
            allocs <= MAX_OVERHEAD_ALLOCS,
            "{route}: {allocs:.2} alocações por requisição acima do Axum puro (teto {MAX_OVERHEAD_ALLOCS})"
        );
    }
}

#[test]
fn allocs_argument_errors_exit_with_2() {
    let out =
        Command::new(env!("CARGO_BIN_EXE_rors-bench-allocs")).args(["--requests", "5"]).output().expect("executa");
    assert_eq!(out.status.code(), Some(2));
}
