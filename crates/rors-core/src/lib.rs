//! Núcleo do Rust on Rails: configuração em camadas com origem rastreável, contexto da
//! aplicação e registro de serviços.

pub mod actor;
pub mod admin;
pub mod app_metrics;
pub mod cache_metrics;
pub mod config;
mod ctx;
pub mod db_metrics;
pub mod duration;
pub mod error_class;
pub mod errors;
pub mod event_metrics;
pub mod job_metrics;
pub mod net;
pub mod query_log;
pub mod read_routing;
mod sort;
pub mod tenant;
pub mod webhook_metrics;

pub use admin::{
    CapturedMail, DatabaseAdmin, FailedJob, I18nTypeScript, JobSchedule, JobsAdmin, JobsRun, LintSeverity, MailOutbox,
    MailPreview, MigrationInfo, MigrationLint, MigrationState, PoolStats, QueueStatus,
};
pub use config::{
    Config, ConfigError, ConfigLoader, DatabaseSection, ForwardedHeader, FrameworkConfig, JobsSection, LogFormat,
    MailerSection, NPlusOneMode, PanelSection, PoolSection, SmtpSection, Source,
};
pub use ctx::{Ctx, Services};
pub use duration::HumanDuration;
pub use error_class::{ErrorClass, ErrorCode, ErrorKind, FieldErrors};
pub use sort::Sort;

/// Versão dos padrões do framework definidos por esta versão do crate.
pub const DEFAULTS_VERSION: &str = "0.3";
