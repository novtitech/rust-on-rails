//! `rors-bench-allocs`: alocações de memória por requisição em cada pilha (ADR 0062).
//!
//! Mede a meta O4 do docs/01 ("sem alocação por requisição nos caminhos internos do framework")
//! com as mesmas pilhas e rotas do `rors-bench` (ADR 0056). O alocador global é o do `dhat`, que
//! conta cada alocação sem `unsafe` neste crate. Ele trava um mutex a cada alocação, por isso
//! fica num binário separado: o `rors-bench` de tempo continua com o alocador do sistema.
//!
//! ```text
//! cargo run --release -p rors-bench --bin rors-bench-allocs -- [--requests N] [--profile ARQUIVO] [--json]
//! ```
//!
//! Cada caso mede o regime estável: os clientes já passaram pelo limitador no aquecimento, e as
//! requisições são montadas antes da contagem. O corpo da resposta é lido inteiro, e as alocações
//! dessa leitura entram nas duas pilhas, como as do próprio Axum.

use std::process::ExitCode;

use rors::axum::Router;
use rors::axum::http::StatusCode;
use rors_bench::{Stack, axum_router, request, rors_router};
use serde::Serialize;
use tower::ServiceExt as _;

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// Clientes em rodízio: poucos, para o limitador só atualizar chaves que já existem.
const STEADY_CLIENTS: u32 = 64;
const MIN_REQUESTS: u32 = 100;
/// Com 64 clientes, cada um fica abaixo dos `300/min` do limite padrão.
const MAX_REQUESTS: u32 = 10_000;

struct Options {
    requests: u32,
    profile: Option<String>,
    json: bool,
}

const USAGE: &str = "uso: rors-bench-allocs [--requests N] [--profile ARQUIVO] [--json]";

fn parse_args(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut opts = Options { requests: 1_000, profile: None, json: false };
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => opts.json = true,
            "--requests" => {
                opts.requests = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (MIN_REQUESTS..=MAX_REQUESTS).contains(n))
                    .ok_or(format!("--requests exige um número entre {MIN_REQUESTS} e {MAX_REQUESTS}"))?;
            }
            "--profile" => {
                let file = args.next().filter(|f| !f.is_empty() && !f.starts_with('-'));
                opts.profile = Some(file.ok_or("--profile exige o arquivo do perfil do dhat")?);
            }
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("opção desconhecida `{other}`; {USAGE}")),
        }
    }
    Ok(opts)
}

#[derive(Debug, Serialize)]
struct Measure {
    stack: &'static str,
    route: &'static str,
    requests: u32,
    allocs_per_request: f64,
    bytes_per_request: f64,
}

#[derive(Serialize)]
struct Report {
    tool: &'static str,
    profile: &'static str,
    rors_version: &'static str,
    measures: Vec<Measure>,
    /// Alocações por requisição da pilha padrão (`rors`) menos as do Axum puro, por rota.
    overhead_allocs: Vec<(String, f64)>,
}

/// Conta as alocações de `requests` requisições a `route` em `router`.
async fn measure(
    stack: &'static str,
    router: &Router,
    net: u8,
    route: &'static str,
    requests: u32,
) -> Result<Measure, String> {
    // Aquecimento: cada cliente passa pelo limitador e as inicializações preguiçosas acontecem.
    for i in 0..STEADY_CLIENTS.saturating_mul(2) {
        send(stack, router, request(route, net, i % STEADY_CLIENTS)?).await?;
    }
    let reqs = (0..requests).map(|i| request(route, net, i % STEADY_CLIENTS)).collect::<Result<Vec<_>, _>>()?;
    let before = dhat::HeapStats::get();
    for req in reqs {
        send(stack, router, req).await?;
    }
    let after = dhat::HeapStats::get();
    let per = |total: u64| total as f64 / f64::from(requests);
    Ok(Measure {
        stack,
        route,
        requests,
        allocs_per_request: per(after.total_blocks.saturating_sub(before.total_blocks)),
        bytes_per_request: per(after.total_bytes.saturating_sub(before.total_bytes)),
    })
}

async fn send(
    stack: &'static str,
    router: &Router,
    req: rors::axum::http::Request<rors::axum::body::Body>,
) -> Result<(), String> {
    // O erro do `Router` é `Infallible`.
    let Ok(res) = router.clone().oneshot(req).await;
    let status = res.status();
    let body = rors::axum::body::to_bytes(res.into_body(), 64 * 1024).await;
    // Uma medição de respostas de erro não mede nada.
    if status != StatusCode::OK || body.is_err() {
        return Err(format!("{stack}: status {status}, esperado 200 com corpo legível"));
    }
    Ok(())
}

async fn run(requests: u32) -> Result<Report, String> {
    let stacks: Vec<(&'static str, Router)> = vec![
        ("axum", axum_router()),
        ("rors", rors_router(Stack::Default)?),
        ("rors-minimo", rors_router(Stack::Minimal)?),
    ];
    let mut measures = Vec::new();
    for (net, route) in [(1, "/ping"), (2, "/json")] {
        for (stack, router) in &stacks {
            measures.push(measure(stack, router, net, route, requests).await?);
        }
    }
    let overhead_allocs = ["/ping", "/json"]
        .iter()
        .filter_map(|route| {
            let per = |stack: &str| {
                measures.iter().find(|m| m.stack == stack && m.route == *route).map(|m| m.allocs_per_request)
            };
            Some(((*route).to_owned(), per("rors")? - per("axum")?))
        })
        .collect();
    Ok(Report {
        tool: "rors-bench-allocs",
        profile: if cfg!(debug_assertions) { "debug" } else { "release" },
        rors_version: env!("CARGO_PKG_VERSION"),
        measures,
        overhead_allocs,
    })
}

fn print(report: &Report) {
    if report.profile == "debug" {
        eprintln!("⚠ build de depuração: use `--release` para números comparáveis");
    }
    let requests = report.measures.first().map_or(0, |m| m.requests);
    println!(
        "rors-bench-allocs {} · {} · {requests} requisições por caso, regime estável\n",
        report.rors_version, report.profile
    );
    println!("{:<12} {:<6} {:>14} {:>14}", "PILHA", "ROTA", "ALOCAÇÕES/REQ", "BYTES/REQ");
    for m in &report.measures {
        println!("{:<12} {:<6} {:>14.2} {:>14.0}", m.stack, m.route, m.allocs_per_request, m.bytes_per_request);
    }
    println!();
    for (route, diff) in &report.overhead_allocs {
        println!("alocações da pilha padrão em {route}: {diff:+.2} por requisição em relação ao Axum puro");
    }
}

fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    // Sem `--profile`, o modo de teste do dhat só conta, sem gravar arquivo.
    let builder = dhat::Profiler::builder();
    let _profiler = match &opts.profile {
        Some(file) => builder.file_name(file).build(),
        None => builder.testing().build(),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("✗ runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(opts.requests)) {
        Ok(report) if opts.json => {
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Ok(report) => {
            print(&report);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        parse_args(args.iter().map(|a| (*a).to_owned()))
    }

    #[test]
    fn requests_are_bounded() {
        assert_eq!(parse(&[]).map(|o| o.requests), Ok(1_000));
        assert_eq!(parse(&["--requests", "100"]).map(|o| o.requests), Ok(100));
        assert!(parse(&["--requests", "99"]).is_err());
        assert!(parse(&["--requests", "10001"]).is_err());
        assert!(parse(&["--requests"]).is_err());
    }

    #[test]
    fn profile_needs_a_file_and_unknown_options_are_refused() {
        assert_eq!(parse(&["--profile", "heap.json"]).map(|o| o.profile), Ok(Some("heap.json".to_owned())));
        assert!(parse(&["--profile"]).is_err());
        assert!(parse(&["--profile", "--json"]).is_err());
        assert!(parse(&["--iterations", "5"]).is_err());
        assert!(parse(&["--json"]).is_ok_and(|o| o.json));
    }
}
