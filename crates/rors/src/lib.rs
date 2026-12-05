//! # Rust on Rails (RoRs)
//!
//! Crate fachada: é a única dependência que uma aplicação RoRs precisa declarar.
//!
//! ```ignore
//! use rors::prelude::*;
//!
//! #[action(GET "/", name = "home.index")]
//! pub async fn index(ctx: Ctx) -> Html<String> {
//!     Html(format!("<h1>{}</h1>", ctx.config().framework().app.name))
//! }
//!
//! #[tokio::main]
//! async fn main() -> std::process::ExitCode {
//!     rors::run(rors::App::builder().root(rors::project_root!())).await
//! }
//! ```

pub use rors_core::{Config, ConfigError, ConfigLoader, Ctx, HumanDuration, Services, config};
pub use rors_macros::action;
pub use rors_web::{
    ActionKind, App, AppBuilder, AppError, BootError, FieldErrors, HttpMethod, Json, Path, Query, RequestId, Result,
    RouteInfo, RouteTable, Validation, run, testing,
};

pub use axum;
pub use serde;
pub use serde_json;
pub use tokio;

/// Raiz do crate que chama a macro (onde fica o `rors.toml` em desenvolvimento).
#[macro_export]
macro_rules! project_root {
    () => {
        env!("CARGO_MANIFEST_DIR")
    };
}

/// Importações do dia a dia.
pub mod prelude {
    pub use crate::{App, AppError, Ctx, Json, Path, Query, RequestId, Result, Validation, action};
    pub use axum::http::StatusCode;
    pub use axum::response::{Html, IntoResponse, Redirect};
    pub use std::sync::Arc;
}

#[doc(hidden)]
pub mod __private {
    pub use axum;
    pub use linkme;
    pub use rors_web::action::{ACTIONS, ActionDef, ActionRoute, HttpMethod};
}
