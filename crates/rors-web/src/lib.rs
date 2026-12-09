//! Camada web do Rust on Rails: actions registradas em tempo de link, roteamento validado,
//! erros em problem+json, middleware padrão, servidor e utilitários de teste.

pub mod action;
mod app;
mod bridge;
mod client_ip;
mod contracts;
mod csp_report;
mod db_console;
mod db_lifecycle;
mod db_query;
mod deprecation;
mod error;
mod etag;
mod explain;
mod extract;
mod fields;
pub mod html;
mod idempotency;
mod jobs;
mod log_capture;
mod metrics;
mod middleware;
mod panel;
pub mod policy;
mod queries;
mod rate_limit;
mod ready;
mod runtime_metrics;
mod security;
mod seeds;
mod session;
pub mod testing;
mod tls;
mod vary;

pub use action::{ActionDef, ActionKind, HttpMethod, RouteInfo, RouteTable};
pub use app::{App, AppBuilder, BootError, BootHookError, init_tracing, run};
pub use bridge::Page;
pub use client_ip::ClientIp;
pub use contracts::TypeScriptFile;
pub use error::{AppError, FieldErrors, Problem, Result, Validation};
pub use etag::{ETag, IfMatch};
pub use extract::{BearerToken, Body, Json, MAX_BEARER_TOKEN_BYTES, Path, Query, RequestId};
pub use fields::{Fields, Sparse};
pub use security::CspNonce;
pub use seeds::SeedError;
pub use session::{CsrfField, MemoryStore, Session, SessionData, SessionStore, SessionStoreError, StoreFuture};
