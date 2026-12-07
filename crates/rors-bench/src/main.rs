//! `rors-bench`: overhead do RoRs em relação ao Axum puro (ADR 0056).
//!
//! As mesmas duas rotas (`GET /ping` com texto e `GET /json` com um objeto pequeno) rodam em
//! três roteadores, chamados em processo (`tower::ServiceExt::oneshot`, sem rede, para medir
//! só o framework):
//!
//! - `axum`: `Router` do Axum com os handlers, sem middleware;
//! - `rors`: a aplicação RoRs em `production`, com a pilha padrão inteira (request id, trace,
//!   segurança e CSP, limite de requisições, prazo, sessão, catch panic e Bridge);
//! - `rors-minimo`: a mesma aplicação com o limite de requisições e os cabeçalhos de segurança
//!   desligados, para separar o custo das proteções do custo do roteamento.
//!
//! Toda resposta é conferida (`200`): um benchmark que mede erros não mede nada.
//!
//! ```text
//! cargo run --release -p rors-bench -- [--iterations N] [--json]
//! ```
//!
//! `rors-bench dx` mede outra coisa: os tempos do fluxo de desenvolvimento (CRUD e reinício) com o
//! binário `rors` de verdade (ADR 0059, módulo [`dx`]). `rors-bench ai` é o RoRs-Bench de
//! produtividade com agentes (ADR 0061, módulo [`ai`]).

mod ai;
mod dx;

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use rors::axum::Router;
use rors::axum::body::Body;
use rors::axum::extract::ConnectInfo;
use rors::axum::http::{Request, StatusCode};
use rors::prelude::*;
use serde::Serialize;
use tower::ServiceExt as _;

#[derive(Serialize)]
struct Payload {
    id: u64,
    name: &'static str,
    tags: [&'static str; 2],
}

const PAYLOAD: Payload = Payload { id: 42, name: "rors", tags: ["rust", "rails"] };

#[action(GET "/ping", name = "bench.ping")]
async fn ping() -> &'static str {
    "ok"
}

#[action(GET "/json", name = "bench.json")]
async fn json() -> Json<Payload> {
    Json(PAYLOAD)
}

fn axum_router() -> Router {
    Router::new()
        .route("/ping", rors::axum::routing::get(|| async { "ok" }))
        .route("/json", rors::axum::routing::get(|| async { rors::axum::Json(PAYLOAD) }))
}

/// Pilha do RoRs medida.
#[derive(Clone, Copy)]
enum Stack {
    /// Padrões de produção, sem nada desligado.
    Default,
    /// Sem o limite de requisições nem os cabeçalhos de segurança.
    Minimal,
}

/// A aplicação em `production`, sem arquivos de configuração (`root` vazio) e sem variáveis
/// `RORS_*` do ambiente: só os padrões do framework e o que o código define aqui.
fn rors_router(stack: Stack) -> Result<Router, String> {
    let root = std::env::temp_dir().join("rors-bench-root");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let mut builder = rors::App::builder()
        .root(root)
        .env("production")
        .env_vars(Vec::<(String, String)>::new())
        // Produção exige a URL pública (cookies e links); nenhuma requisição sai daqui.
        .set("app.url", "https://bench.example.com");
    if let Stack::Minimal = stack {
        // Desligar proteções em produção exige o motivo registrado no código ou em arquivo
        // (RORS-SEC-003); aqui é só para separar o custo delas do custo do roteamento.
        builder = builder
            .set("security.rate_limit.enabled", false)
            .set("security.allow_insecure.rate_limit", "rors-bench: mede a pilha sem o limite")
            .set("security.headers.enabled", false)
            .set("security.allow_insecure.headers", "rors-bench: mede a pilha sem os cabeçalhos");
    }
    builder.build().map(|app| app.router()).map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
struct Measure {
    stack: &'static str,
    route: &'static str,
    iterations: u32,
    mean_ns: u64,
    p50_ns: u64,
    p99_ns: u64,
    /// Requisições por segundo numa thread, em sequência.
    rps: u64,
}

async fn measure(
    stack: &'static str,
    router: &Router,
    net: u8,
    route: &'static str,
    iterations: u32,
) -> Result<Measure, String> {
    let warmup = (iterations / 10).max(100);
    let mut samples = Vec::with_capacity(usize::try_from(iterations).unwrap_or(0));
    for i in 0..warmup.saturating_add(iterations) {
        let mut req = Request::get(route)
            .header("host", "bench.example.com")
            .header("user-agent", "rors-bench")
            .body(Body::empty())
            .map_err(|e| e.to_string())?;
        // O endereço do cliente, como o servidor o entrega; também no Axum puro, pelo mesmo custo.
        req.extensions_mut().insert(ConnectInfo(client(net, i)));
        let start = Instant::now();
        // O erro do `Router` é `Infallible`.
        let Ok(res) = router.clone().oneshot(req).await;
        let status = res.status();
        let body = rors::axum::body::to_bytes(res.into_body(), 64 * 1024).await;
        let elapsed = start.elapsed();
        // A resposta é conferida fora do tempo medido: um benchmark que mede erros não mede nada.
        if status != StatusCode::OK || body.is_err() {
            return Err(format!("{stack} {route}: status {status}, esperado 200 com corpo legível"));
        }
        if i >= warmup {
            samples.push(elapsed);
        }
    }
    Ok(summarize(stack, route, &mut samples))
}

/// Clientes simulados: o limite padrão é `300/min` por IP, e um único cliente com milhares de
/// requisições receberia `429`, como em produção. Com `CLIENTS` endereços em rodízio, cada um
/// fica abaixo da cota até `MAX_REQUESTS` requisições por caso, e o limitador faz o trabalho
/// real (procurar e atualizar a chave) em toda requisição.
const CLIENTS: u32 = 4096;
const MAX_REQUESTS: u32 = CLIENTS * 250;

/// `net` separa os clientes de cada rota: as rotas de uma pilha dividem o mesmo limitador.
fn client(net: u8, i: u32) -> SocketAddr {
    let n = i % CLIENTS;
    let [_, _, hi, lo] = n.to_be_bytes();
    SocketAddr::from(([10, net, hi, lo], 40_000))
}

fn summarize(stack: &'static str, route: &'static str, samples: &mut [Duration]) -> Measure {
    samples.sort_unstable();
    let nanos = |d: Option<&Duration>| d.map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    let total: u128 = samples.iter().map(Duration::as_nanos).sum();
    let count = u128::try_from(samples.len()).unwrap_or(1).max(1);
    let mean = u64::try_from(total / count).unwrap_or(u64::MAX);
    let at = |q: usize| samples.len().saturating_mul(q) / 100;
    Measure {
        stack,
        route,
        iterations: u32::try_from(samples.len()).unwrap_or(u32::MAX),
        mean_ns: mean,
        p50_ns: nanos(samples.get(at(50))),
        p99_ns: nanos(samples.get(at(99).min(samples.len().saturating_sub(1)))),
        rps: 1_000_000_000_u64.checked_div(mean).unwrap_or(0),
    }
}

#[derive(Serialize)]
struct Report {
    tool: &'static str,
    profile: &'static str,
    rors_version: &'static str,
    measures: Vec<Measure>,
    /// `rors` menos `axum`, na média, por rota.
    overhead_ns: Vec<(String, i64)>,
}

/// Aquecimento (10%) mais medição cabem em `MAX_REQUESTS`.
const MAX_ITERATIONS: u32 = MAX_REQUESTS / 11 * 10;

fn parse_args() -> Result<(u32, bool), String> {
    let mut iterations = 20_000;
    let mut json = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--iterations" => {
                iterations = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (100..=MAX_ITERATIONS).contains(n))
                    .ok_or(format!("--iterations exige um número entre 100 e {MAX_ITERATIONS}"))?;
            }
            "-h" | "--help" => {
                return Err("uso: rors-bench [--iterations N] [--json] | rors-bench dx --help | rors-bench ai --help"
                    .to_owned());
            }
            other => return Err(format!("opção desconhecida `{other}`; uso: rors-bench [--iterations N] [--json]")),
        }
    }
    Ok((iterations, json))
}

async fn run(iterations: u32) -> Result<Report, String> {
    let stacks: Vec<(&'static str, Router)> = vec![
        ("axum", axum_router()),
        ("rors", rors_router(Stack::Default)?),
        ("rors-minimo", rors_router(Stack::Minimal)?),
    ];
    let mut measures = Vec::new();
    for (net, route) in [(1, "/ping"), (2, "/json")] {
        for (stack, router) in &stacks {
            measures.push(measure(stack, router, net, route, iterations).await?);
        }
    }
    let overhead_ns = ["/ping", "/json"]
        .iter()
        .filter_map(|route| {
            let mean = |stack: &str| measures.iter().find(|m| m.stack == stack && m.route == *route).map(|m| m.mean_ns);
            let diff = i64::try_from(mean("rors")?).ok()? - i64::try_from(mean("axum")?).ok()?;
            Some(((*route).to_owned(), diff))
        })
        .collect();
    Ok(Report {
        tool: "rors-bench",
        profile: if cfg!(debug_assertions) { "debug" } else { "release" },
        rors_version: env!("CARGO_PKG_VERSION"),
        measures,
        overhead_ns,
    })
}

fn dx_main(args: impl Iterator<Item = String>) -> ExitCode {
    let opts = match dx::parse_args(args) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match dx::run(&opts) {
        Ok(report) if opts.json => {
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Ok(report) => {
            dx::print(&report);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

fn ai_main(args: impl Iterator<Item = String>) -> ExitCode {
    let opts = match ai::parse_args(args) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match ai::run(&opts) {
        Ok(report) => {
            if opts.json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            } else {
                ai::print(&report);
            }
            if report.ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("dx") => return dx_main(args.skip(1)),
        Some("ai") => return ai_main(args.skip(1)),
        _ => {}
    }
    let (iterations, json) = match parse_args() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("✗ runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let report = match runtime.block_on(run(iterations)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::FAILURE;
        }
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    if report.profile == "debug" {
        eprintln!("⚠ build de depuração: use `cargo run --release -p rors-bench` para números comparáveis");
    }
    println!(
        "rors-bench {} · {} · {iterations} requisições por caso, em processo, uma thread\n",
        report.rors_version, report.profile
    );
    println!("{:<12} {:<6} {:>10} {:>10} {:>10} {:>10}", "PILHA", "ROTA", "MÉDIA µs", "P50 µs", "P99 µs", "REQ/S");
    let us = |ns: u64| format!("{:.2}", ns as f64 / 1000.0);
    for m in &report.measures {
        println!(
            "{:<12} {:<6} {:>10} {:>10} {:>10} {:>10}",
            m.stack,
            m.route,
            us(m.mean_ns),
            us(m.p50_ns),
            us(m.p99_ns),
            m.rps
        );
    }
    println!();
    for (route, diff) in &report.overhead_ns {
        println!("overhead da pilha padrão em {route}: {:+.2} µs por requisição", *diff as f64 / 1000.0);
    }
    ExitCode::SUCCESS
}
