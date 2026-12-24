//! Camada web do Rust on Rails: actions registradas em tempo de link, roteamento validado,
//! erros em problem+json, middleware padrão, servidor e utilitários de teste.

pub mod action;
mod app;
mod bridge;
mod byte_range;
mod client_ip;
mod compression;
mod contracts;
mod cookies;
mod csp_report;
mod current;
mod db_console;
mod db_lifecycle;
mod db_query;
mod decompression;
mod deprecation;
mod download;
mod error;
mod etag;
mod explain;
mod extract;
mod fields;
mod filter;
mod flash;
mod headers;
mod health;
pub mod html;
mod http_date;
mod idempotency;
mod idempotency_store;
mod jobs;
mod log_capture;
mod log_limit;
mod log_redaction;
mod metrics;
mod middleware;
mod negotiate;
mod openapi_docs;
mod page_links;
mod panel;
pub mod policy;
mod queries;
mod rate_limit;
mod ready;
mod respond;
mod runtime_metrics;
mod security;
mod seeds;
mod session;
mod sorting;
mod sse;
mod sticky_reads;
mod stream_body;
mod tenant;
pub mod testing;
mod tls;
mod trace_context;
mod upload;
mod vary;
pub mod webhook;

pub use action::{ActionDef, ActionKind, HttpMethod, RouteDeprecation, RouteInfo, RouteTable};
pub use app::{App, AppBuilder, BootError, BootHookError, init_tracing, run};
pub use bridge::{Page, PartialReload};
pub use byte_range::{ByteRange, RangeResolution};
pub use client_ip::ClientIp;
pub use contracts::TypeScriptFile;
pub use cookies::{Cookie, Cookies};
pub use current::{Authenticated, Current, MaybeCurrent};
pub use download::Download;
pub use error::{AppError, FieldErrors, Problem, Result, Validation};
pub use etag::{ETag, IfMatch, IfUnmodifiedSince, LastModified};
pub use extract::{BearerToken, Body, Json, MAX_BEARER_TOKEN_BYTES, Path, Query, RequestId};
pub use fields::{Fields, Sparse};
pub use filter::{Filter, FilterList, MAX_FILTER_LIST};
pub use flash::{Flash, FlashMessages};
pub use headers::Headers;
pub use idempotency::IdempotencyKey;
pub use idempotency_store::{Claim, IdempotencyFuture, IdempotencyStore, IdempotencyStoreError, StoredResponse};
pub use negotiate::{Accept, Negotiate};
pub use page_links::PageLinks;
pub use respond::{Accepted, Created, NoContent};
pub use security::CspNonce;
pub use seeds::SeedError;
pub use session::{CsrfField, MemoryStore, Session, SessionData, SessionStore, SessionStoreError, StoreFuture};
pub use sorting::Sorting;
pub use sse::{
    DEFAULT_KEEP_ALIVE, Disconnected, EventReceiver, EventSender, EventStream, LastEventId, MAX_CHANNEL_CAPACITY,
    MAX_LAST_EVENT_ID_BYTES, SseEvent, Stream,
};
pub use stream_body::{
    ChunkReceiver, ChunkSender, ClientGone, MAX_STREAM_CHANNEL_CAPACITY, Ndjson, StreamAborted, StreamBody,
};
pub use tenant::{ResolveTenant, tenant_subdomain};
pub use trace_context::TraceContext;
pub use upload::{MAX_PARTS, MAX_TEXT_PART_BYTES, Multipart, Part};
pub use webhook::{Webhook, WebhookDeliveries, WebhookSource};
