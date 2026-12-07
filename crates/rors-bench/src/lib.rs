//! Pilhas e requisições medidas pelo `rors-bench` (ADR 0056), compartilhadas pelo binário
//! `rors-bench` (tempo) e pelo `rors-bench-allocs` (alocações por requisição, ADR 0062).
//!
//! As mesmas duas rotas (`GET /ping` com texto e `GET /json` com um objeto pequeno) rodam em
//! três roteadores, chamados em processo, sem rede:
//!
//! - `axum`: `Router` do Axum com os handlers, sem middleware;
//! - `rors`: a aplicação RoRs em `production`, com a pilha padrão inteira;
//! - `rors-minimo`: a mesma aplicação sem o limite de requisições e sem os cabeçalhos de segurança.

use std::net::SocketAddr;

use rors::axum::Router;
use rors::axum::body::Body;
use rors::axum::extract::ConnectInfo;
use rors::axum::http::Request;
use rors::prelude::*;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Payload {
    pub id: u64,
    pub name: &'static str,
    pub tags: [&'static str; 2],
}

/// O objeto devolvido por `GET /json`.
pub const PAYLOAD: Payload = Payload { id: 42, name: "rors", tags: ["rust", "rails"] };

#[action(GET "/ping", name = "bench.ping")]
async fn ping() -> &'static str {
    "ok"
}

#[action(GET "/json", name = "bench.json")]
async fn json() -> Json<Payload> {
    Json(PAYLOAD)
}

/// O Axum puro, sem middleware.
pub fn axum_router() -> Router {
    Router::new()
        .route("/ping", rors::axum::routing::get(|| async { "ok" }))
        .route("/json", rors::axum::routing::get(|| async { rors::axum::Json(PAYLOAD) }))
}

/// Pilha do RoRs medida.
#[derive(Debug, Clone, Copy)]
pub enum Stack {
    /// Padrões de produção, sem nada desligado.
    Default,
    /// Sem o limite de requisições nem os cabeçalhos de segurança.
    Minimal,
}

/// A aplicação em `production`, sem arquivos de configuração (`root` vazio) e sem variáveis
/// `RORS_*` do ambiente: só os padrões do framework e o que o código define aqui.
///
/// # Errors
///
/// Se a pasta temporária não puder ser criada ou a aplicação não subir.
pub fn rors_router(stack: Stack) -> Result<Router, String> {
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

/// Clientes simulados: o limite padrão é `300/min` por IP, e um único cliente com milhares de
/// requisições receberia `429`, como em produção. Com `CLIENTS` endereços em rodízio, cada um
/// fica abaixo da cota até `MAX_REQUESTS` requisições por caso, e o limitador faz o trabalho
/// real (procurar e atualizar a chave) em toda requisição.
pub const CLIENTS: u32 = 4096;
pub const MAX_REQUESTS: u32 = CLIENTS * 250;

/// `net` separa os clientes de cada rota: as rotas de uma pilha dividem o mesmo limitador.
pub fn client(net: u8, i: u32) -> SocketAddr {
    let n = i % CLIENTS;
    let [_, _, hi, lo] = n.to_be_bytes();
    SocketAddr::from(([10, net, hi, lo], 40_000))
}

/// `GET <route>` como o servidor o entrega, com o endereço do cliente `client(net, i)`.
///
/// # Errors
///
/// Se a rota não formar uma URI válida.
pub fn request(route: &str, net: u8, i: u32) -> Result<Request<Body>, String> {
    let mut req = Request::get(route)
        .header("host", "bench.example.com")
        .header("user-agent", "rors-bench")
        .body(Body::empty())
        .map_err(|e| e.to_string())?;
    // O endereço do cliente, como o servidor o entrega; também no Axum puro, pelo mesmo custo.
    req.extensions_mut().insert(ConnectInfo(client(net, i)));
    Ok(req)
}
