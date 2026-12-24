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

pub use rors_core::{
    Config, ConfigError, ConfigLoader, Ctx, ErrorClass, ErrorCode, ErrorKind, HumanDuration, Services, config,
};
pub use rors_macros::{Contract, RedactedDebug, action, locales, t};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub use rors_macros::{data_migration, migration, schema, sql};
pub use rors_web::{
    Accept, Accepted, ActionKind, App, AppBuilder, AppError, Authenticated, BearerToken, Body, BootError,
    BootHookError, ByteRange, ClientIp, Cookie, Cookies, Created, CspNonce, CsrfField, Current, Download, ETag,
    EventReceiver, EventSender, EventStream, FieldErrors, Fields, Filter, FilterList, Flash, FlashMessages, Headers,
    HttpMethod, IdempotencyKey, IfMatch, IfUnmodifiedSince, Json, LastEventId, LastModified, MAX_BEARER_TOKEN_BYTES,
    MAX_LAST_EVENT_ID_BYTES, MAX_PARTS, MAX_TEXT_PART_BYTES, MaybeCurrent, Multipart, Negotiate, NoContent, Page,
    PageLinks, Part, PartialReload, Path, Query, RangeResolution, RequestId, ResolveTenant, Result, RouteDeprecation,
    RouteInfo, RouteTable, SeedError, Session, Sorting, Sparse, SseEvent, TraceContext, TypeScriptFile, Validation,
    Webhook, WebhookSource, run, tenant_subdomain, testing,
};
pub use rors_web::{ChunkReceiver, ChunkSender, StreamBody};

/// Respostas com o corpo gerado aos poucos (ADR 0363): os tipos auxiliares de [`StreamBody`].
pub mod stream {
    pub use rors_web::{ClientGone, MAX_STREAM_CHANNEL_CAPACITY, Ndjson, StreamAborted};
}

/// Server-Sent Events (ADRs 0293 e 0360): os limites e a trait [`Stream`](sse::Stream) aceita
/// por [`EventStream::new`]. Os tipos principais ([`SseEvent`], [`EventStream`]) ficam na raiz.
pub mod sse {
    pub use rors_web::{DEFAULT_KEEP_ALIVE, Disconnected, MAX_CHANNEL_CAPACITY, Stream};
}

/// Armazenamento das sessões de navegador (ADR 0018): o padrão é [`session::MemoryStore`];
/// registre outro com `.provide::<dyn rors::session::SessionStore>(..)`.
pub mod session {
    pub use rors_web::{MemoryStore, SessionData, SessionStore, SessionStoreError, StoreFuture};
}

/// `Idempotency-Key` compartilhada entre instâncias (ADR 0202): com `.database()` e
/// `web.idempotency.store = "database"`, as chaves ficam na tabela `rors_idempotency`; registre
/// outro armazenamento com `.provide::<dyn rors::idempotency::IdempotencyStore>(..)`.
pub mod idempotency {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_auth::{DbIdempotencyStore, IDEMPOTENCY_TABLE, create_idempotency_table};
    pub use rors_web::{Claim, IdempotencyFuture, IdempotencyStore, IdempotencyStoreError, StoredResponse};
}

/// Webhooks recebidos (ADRs 0361 e 0362): [`sign`](webhook::sign) monta o cabeçalho de
/// assinatura, e os ids das entregas ficam num [`WebhookDeliveries`](webhook::WebhookDeliveries):
/// em memória por padrão, ou na tabela `rors_webhook_deliveries` com `.database()` e
/// `web.webhook_deliveries = "database"`.
///
/// Webhooks enviados (ADR 0426): [`OutgoingWebhook`](webhook::OutgoingWebhook) com
/// `deliver_later` enfileira um `POST` assinado para um destino de `[outgoing_webhooks.<nome>]`,
/// entregue pelo job [`DeliverWebhook`](webhook::DeliverWebhook) com novas tentativas e recusa de
/// endereços que não são públicos.
pub mod webhook {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_auth::{DbWebhookDeliveries, WEBHOOK_DELIVERIES_TABLE, WebhookTxExt, create_webhook_deliveries_table};
    pub use rors_web::webhook::{
        DeliveriesFuture, MAX_EVENT_ID_BYTES, MAX_REMEMBERED_DELIVERIES, MAX_SIGNATURE_HEADER_BYTES, MAX_SIGNATURES,
        MemoryDeliveries, WebhookDeliveries, WebhookDeliveriesError, check_event_id, sign,
    };
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_webhooks::{DeliverWebhook, MAX_BODY_BYTES as MAX_OUTGOING_BODY_BYTES, OutgoingWebhook, WebhookError};
}

pub use axum;
pub use serde;
pub use serde_json;
pub use tokio;

/// Senhas com Argon2id (ADR 0014): `.passwords()` no boot, `ctx.passwords()` na action,
/// `hash_async` para gravar e `verify_async` para conferir.
///
/// ```ignore
/// use rors::prelude::*;
/// use rors::auth::{Password, PasswordHash, Verification};
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).passwords()
/// }
///
/// async fn entrar(ctx: Ctx, senha: Password, guardado: Option<PasswordHash>) -> bool {
///     let passwords = ctx.passwords();
///     match guardado {
///         Some(hash) => passwords.verify_async(senha, hash).await.is_valid(),
///         // Mesmo tempo de uma verificação: não revela quais contas existem.
///         None => passwords.verify_unknown_user_async(senha).await.is_valid(),
///     }
/// }
/// ```
pub mod auth {
    pub use rors_auth::{
        AuthError, CtxPasswordsExt, MAX_PASSWORD_BYTES, OneTimeToken, Password, PasswordHash, Passwords, Verification,
    };
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_auth::{DbSessionStore, SESSIONS_TABLE, create_sessions_table};

    /// `.passwords()` em [`AppBuilder`](crate::AppBuilder): registra o serviço de senhas.
    pub trait PasswordsExt: Sized {
        /// Monta o [`Passwords`] de `[security.password]` no boot (com o hash de referência de
        /// `verify_unknown_user` e o limite `max_concurrent`) e o registra para
        /// `ctx.passwords()`. Parâmetros fora da faixa impedem o boot (`RORS-AUTH-001`).
        fn passwords(self) -> Self;
    }

    impl PasswordsExt for crate::AppBuilder {
        fn passwords(self) -> Self {
            self.on_boot(rors_auth::install)
        }
    }
}

/// Contratos TypeScript (ADR 0016): `#[derive(Contract)]` (em [`crate::Contract`]) declara o
/// tipo em `contracts.ts`; `rors contracts` grava esse arquivo e o `routes.ts`.
///
/// ```ignore
/// use rors::prelude::*;
///
/// #[derive(serde::Serialize, Contract)]
/// pub struct ProductCard {
///     pub id: rors::record::Id<Product>,
///     pub name: String,
/// }
/// ```
pub mod contract {
    pub use rors_contract::{Contract, ContractDef, ContractError, TsType, schema, serde_json};
}

/// Autorização (ADR 0025): policies são funções que devolvem [`Decision`](policy::Decision) (ou
/// `bool`), aplicadas na action com [`authorize!`].
///
/// ```ignore
/// use rors::prelude::*;
///
/// // features/catalog/policy.rs
/// pub fn delete(subject: Option<&str>) -> Decision {
///     Decision::from(subject == Some("admin")).with_reason("admins_only")
/// }
///
/// #[action(DELETE "/products/{id}", name = "products.delete")]
/// pub async fn delete_product(session: Session, Path(id): Path<u64>) -> Result<StatusCode> {
///     authorize!(policy::delete(session.subject().as_deref()))?;
///     // …
/// }
/// ```
pub mod policy {
    pub use rors_macros::Permission;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_record::policy::Policy;
    pub use rors_web::policy::{Authz, Decision, Permission, Permissions};

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::load::Load;
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod load;

/// Aplica a decisão de uma policy: `authorize!(policy::update(&user, &post))?;`.
///
/// Devolve `Result<(), AppError>`: negado é `403` (`RORS-SEC-021`) com mensagem genérica, e um
/// evento `rors.policy` no log com a expressão da policy e o motivo. A instrução
/// `authorize!(..)?;` no corpo de uma `#[action]` marca a action como autorizada para o
/// `rors check authz`; outros usos dentro da action são erro de compilação.
///
/// ```
/// fn apagar(e_admin: bool) -> rors::Result<()> {
///     rors::authorize!(rors::policy::Decision::from(e_admin).with_reason("admins_only"))?;
///     Ok(())
/// }
/// assert!(apagar(true).is_ok());
/// assert_eq!(apagar(false).unwrap_err().code(), "RORS-SEC-021");
/// ```
///
/// A forma com vírgulas não existe: a policy é uma expressão.
///
/// ```compile_fail
/// fn apagar(usuario: &str) -> rors::Result<()> {
///     rors::authorize!(usuario, true)?;
///     Ok(())
/// }
/// ```
#[macro_export]
macro_rules! authorize {
    ($decision:expr $(,)?) => {
        $crate::__private::authorize($decision, ::core::stringify!($decision))
    };
    ($($other:tt)*) => {
        ::core::compile_error!(
            "`authorize!` recebe uma expressão que devolve `Decision` ou `bool`: authorize!(policy::acao(&usuario, &recurso))?;"
        )
    };
}

/// O `authorize!` de uma action `#[action(.., sensitive)]`, posto pela macro no lugar dele
/// (ADR 0383): registra também a decisão que permite. Detalhe de implementação.
#[doc(hidden)]
#[macro_export]
macro_rules! __authorize_sensitive {
    ($action:literal, $decision:expr $(,)?) => {
        $crate::__private::authorize_sensitive($decision, ::core::stringify!($decision), $action)
    };
    ($action:literal, $($other:tt)*) => {
        ::core::compile_error!(
            "`authorize!` recebe uma expressão que devolve `Decision` ou `bool`: authorize!(policy::acao(&usuario, &recurso))?;"
        )
    };
}

/// Raiz do crate que chama a macro (onde fica o `rors.toml` em desenvolvimento).
#[macro_export]
macro_rules! project_root {
    () => {
        env!("CARGO_MANIFEST_DIR")
    };
}

/// Camada de dados: banco (`Db`), transações, migrations, Records e changesets. Ative a
/// feature `sqlite` e/ou `postgres` do crate `rors`.
///
/// ```ignore
/// use rors::prelude::*;
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).database()
/// }
///
/// #[migration("20261205120000_create_products")]
/// fn create_products(m: &mut Migration) {
///     m.create_table("products", |t| {
///         t.string("name");
///         t.timestamps();
///     });
/// }
/// ```
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub mod record {
    pub use rors_core::admin::{
        DatabaseAdmin, LintSeverity, MigrationInfo, MigrationLint, MigrationState, RecordAssociation, RecordColumn,
        RecordInfo, RecordQuery,
    };
    pub use rors_macros::{Changeset, DbEnum, Record, Row, scopes};
    pub use rors_record::{
        AUDITS_TABLE, Aggregate, AggregateOrder, Assign, Batches, BelongsTo, BelongsToPoly, Changeset, Column,
        ColumnDef, ColumnType, Columns, CtxDbExt, CursorKey, CursorPage, DataMigrationInfo, DataMigrator, DataStep,
        Date, Db, DbEnum, DbError, DefaultValue, Dialect, Executor, Expr, FieldType, Filtered, FromRow, HasMany,
        HasManyThrough, HasOne, Having, Id, Isolation, Item, Join2Column, Join2Filter, Join2Order, Join2Projection,
        JoinColumn, JoinFilter, JoinGroup, JoinHaving, JoinItem, JoinLoad, JoinOrder, JoinProjection, JoinQuery,
        JoinSelectOrder, JoinVia, JoinWithQuery, Joined, Joined2, Joined2Select, JoinedSelect, Json, LimitPer, Lint,
        Load, MAX_PAGE_SIZE, ManyToMany, Migration, Migrator, Nest, OnBase, OnDelete, OnJoined, OnSecond, Operand,
        Order, Over, Paginated, ParseError, PolyTarget, Projection, QueryOf, QueryOrder, Ranking, Record, References,
        Schema, SelectOrder, Selected, Sort, Sql, SqlType, TableBuilder, TableDef, Then, Timestamp, ToParam, Tx,
        TypedColumn, Upsert, Uuid, Window, With, WithQuery, WritesNested, audit, avg, count, count_distinct,
        count_star, create_audits_table, dense_rank, max, min, order_by, partition_by, preload, rank, row_number, sqlx,
        sum, tenant,
    };

    /// `.database()` em [`AppBuilder`](crate::AppBuilder): conecta o banco da seção `[database]`.
    pub trait DatabaseExt: Sized {
        /// Cria o pool (preguiçoso) a partir de `[database]`, registra o [`Db`] (`ctx.db()`) e
        /// habilita `db migrate | rollback | status`. Sem `database.url`, o boot falha
        /// (`RORS-DB-001`).
        fn database(self) -> Self;
    }

    impl DatabaseExt for crate::AppBuilder {
        fn database(self) -> Self {
            self.on_boot(rors_record::install)
                .on_boot(install_session_store)
                .on_boot(install_idempotency_store)
                .on_boot(install_webhook_deliveries)
        }
    }

    /// Com `security.session.store = "database"`, registra as sessões na tabela
    /// `rors_sessions` (sem trocar um `dyn SessionStore` que a aplicação já registrou).
    fn install_session_store(config: &rors_core::Config, services: &mut rors_core::Services) -> Result<(), DbError> {
        let session = &config.framework().security.session;
        if session.store != "database" {
            return Ok(());
        }
        if services.contains::<dyn rors_web::SessionStore>() {
            tracing::warn!(
                "`security.session.store = \"database\"` ignorado: a aplicação registrou outro `dyn SessionStore`"
            );
            return Ok(());
        }
        if let Some(db) = services.get::<Db>() {
            let store = rors_auth::DbSessionStore::new(
                (*db).clone(),
                session.idle_timeout.as_duration(),
                session.max_age.as_duration(),
            );
            services.insert::<dyn rors_web::SessionStore>(std::sync::Arc::new(store));
        }
        Ok(())
    }

    /// Com `web.idempotency.store = "database"`, registra as chaves na tabela
    /// `rors_idempotency` (sem trocar um `dyn IdempotencyStore` que a aplicação já registrou).
    /// `web.webhook_deliveries = "database"` (ADR 0362): os ids na tabela
    /// `rors_webhook_deliveries`, se outro armazenamento não foi registrado.
    fn install_webhook_deliveries(
        config: &rors_core::Config,
        services: &mut rors_core::Services,
    ) -> Result<(), DbError> {
        if config.framework().web.webhook_deliveries != "database"
            || services.contains::<dyn rors_web::WebhookDeliveries>()
        {
            return Ok(());
        }
        if let Some(db) = services.get::<Db>() {
            let store = rors_auth::DbWebhookDeliveries::new((*db).clone());
            services.insert::<dyn rors_web::WebhookDeliveries>(std::sync::Arc::new(store));
        }
        Ok(())
    }

    fn install_idempotency_store(
        config: &rors_core::Config,
        services: &mut rors_core::Services,
    ) -> Result<(), DbError> {
        if config.framework().web.idempotency.store != "database"
            || services.contains::<dyn rors_web::IdempotencyStore>()
        {
            return Ok(());
        }
        if let Some(db) = services.get::<Db>() {
            let store = rors_auth::DbIdempotencyStore::new((*db).clone());
            services.insert::<dyn rors_web::IdempotencyStore>(std::sync::Arc::new(store));
        }
        Ok(())
    }
}

/// Jobs em segundo plano (ADR 0022): fila na tabela `rors_jobs` do próprio banco.
///
/// ```ignore
/// use rors::prelude::*;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Job, Serialize, Deserialize)]
/// #[job(queue = "mailers")]
/// pub struct SendWelcome {
///     pub user_id: i64,
/// }
///
/// impl Perform for SendWelcome {
///     async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
///         Ok(())
///     }
/// }
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).database().jobs()
/// }
///
/// // Numa action: `SendWelcome { user_id: 1 }.enqueue(&ctx.db()).await?;`
/// ```
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub mod jobs {
    pub use rors_core::admin::{FailedJob, JobSchedule, JobsAdmin, JobsRun, QueueStatus};
    pub use rors_jobs::{
        DeliverEvent, DiscardTenantError, EnqueueError, Event, JOBS_TABLE, Job, JobError, JobsConfigError,
        MAX_PAYLOAD_BYTES, Perform, SCHEDULES_TABLE, add_job_priority, add_job_tenant, add_job_uniqueness,
        create_job_schedules_table, create_jobs_table, discard_tenant_jobs, emit,
    };
    pub use rors_macros::{Job, subscriber};

    /// O job embutido `rors.DeliverEvent` (ADR 0346), registrado aqui e não no `rors-jobs`:
    /// lá o `linkme` exigiria `unsafe_code`, que o workspace proíbe.
    #[linkme::distributed_slice(rors_jobs::JOBS)]
    static DELIVER_EVENT: rors_jobs::JobDef = rors_jobs::__DELIVER_EVENT;

    /// `.jobs()` em [`AppBuilder`](crate::AppBuilder): habilita os jobs.
    pub trait JobsExt: Sized {
        /// Valida `[jobs]` e os nomes dos jobs e habilita `worker` e `jobs …` (e o worker no
        /// `serve`, com `jobs.worker_in_server`). Chame depois de `.database()`.
        fn jobs(self) -> Self;
    }

    impl JobsExt for crate::AppBuilder {
        fn jobs(self) -> Self {
            self.on_boot(rors_jobs::install)
        }
    }
}

/// E-mail (ADR 0023): mensagens validadas, SMTP com TLS obrigatório e envio por job.
///
/// ```ignore
/// use rors::prelude::*;
///
/// // `rors.toml`: [mailer] from = "Loja <nao-responda@loja.com>"
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).database().jobs().mailer()
/// }
///
/// let mail = Mail::new("ana@exemplo.com", "Bem-vinda").with_text("Olá, Ana!");
/// mail.deliver_later(&mut tx).await?; // com `.jobs()`: sai depois do commit
/// ```
///
/// Corpos em templates Askama conferidos na compilação (ADR 0048), ao lado do arquivo `.rs`:
///
/// ```ignore
/// #[derive(MailTemplate)]
/// #[mail(text = "templates/welcome.txt", html = "templates/welcome.html")]
/// pub struct Welcome<'a> {
///     pub name: &'a str,
/// }
///
/// let mail = Mail::new("ana@exemplo.com", "Bem-vinda").with_template(&Welcome { name: "Ana" })?;
/// ```
pub mod mailer {
    pub use rors_macros::MailTemplate;
    /// Registra um preview de e-mail para o painel `/_rors/mail` (ADR 0145).
    pub use rors_macros::mail_preview;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_mailer::DeliverMail;
    pub use rors_mailer::{CtxMailerExt, MAX_BODY_BYTES, MAX_RECIPIENTS, Mail, MailError, MailTemplate, Mailer};

    /// `.mailer()` em [`AppBuilder`](crate::AppBuilder): registra o serviço de e-mail.
    pub trait MailerExt: Sized {
        /// Valida `[mailer]` no boot e registra o [`Mailer`] para `ctx.mailer()` e para o job
        /// de `deliver_later`. Configuração inválida impede o boot (`RORS-MAIL-001`).
        fn mailer(self) -> Self;
    }

    impl MailerExt for crate::AppBuilder {
        fn mailer(self) -> Self {
            self.on_boot(rors_mailer::install)
        }
    }
}

/// Arquivos guardados pela aplicação (ADR 0431): `.storage()` no boot, `ctx.storage()` nas
/// actions e nos jobs, chaves validadas e os serviços `disk` e `memory`.
///
/// ```ignore
/// use rors::storage::{CtxStorageExt as _, StorageKey};
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).storage()
/// }
///
/// let key = StorageKey::generate("relatorios")?;
/// ctx.storage().put(&key, csv.into_bytes()).await?;
/// ```
pub mod storage {
    pub use rors_storage::{
        CtxStorageExt, DirectUpload, FileKind, Listing, MAX_KEY_BYTES, MAX_LIST_PAGE, MAX_LIST_SCAN,
        MAX_OBJECT_BYTES_LIMIT, ObjectStream, Storage, StorageError, StorageKey, StoredEntry, StoredFile, Upload,
        UploadConfirmation, UploadRequest,
    };

    /// `.storage()` em [`AppBuilder`](crate::AppBuilder): registra o serviço de arquivos.
    pub trait StorageExt: Sized {
        /// Confere `[storage]` no boot, cria a pasta do `disk` e registra o [`Storage`] para
        /// `ctx.storage()`. Configuração inválida impede o boot (`RORS-STOR-001`).
        fn storage(self) -> Self;
    }

    impl StorageExt for crate::AppBuilder {
        fn storage(self) -> Self {
            self.on_boot(rors_storage::install)
        }
    }
}

/// Cache de valores da aplicação (ADR 0462): `.cache()` no `App::builder()` e `ctx.cache()`
/// nas actions e nos jobs, com valores em JSON e prazo, no serviço `memory` ou `null`.
///
/// ```ignore
/// use rors::prelude::*;
///
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).cache()
/// }
///
/// let total: u64 = ctx
///     .cache()
///     .fetch("produtos:total", std::time::Duration::from_secs(60), || async {
///         Ok::<_, AppError>(Product::query().count(&ctx.db()).await?)
///     })
///     .await?;
/// ```
pub mod cache {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_cache::{CACHE_TABLE, create_cache_table};
    pub use rors_cache::{Cache, CacheError, CtxCacheExt, MAX_KEY_BYTES, MAX_TTL};

    /// `.cache()` em [`AppBuilder`](crate::AppBuilder): registra o cache.
    pub trait CacheExt: Sized {
        /// Confere `[cache]` no boot e registra o [`Cache`] para `ctx.cache()`. Configuração
        /// inválida impede o boot (`RORS-CACHE-001`).
        fn cache(self) -> Self;
    }

    impl CacheExt for crate::AppBuilder {
        fn cache(self) -> Self {
            self.on_boot(rors_cache::install)
        }
    }
}

/// I18n com [Project Fluent](https://projectfluent.org) (ADR 0026): mensagens em
/// `config/locales/<idioma>/*.ftl`, embutidas no binário e conferidas na compilação.
///
/// ```ignore
/// use rors::prelude::*;
///
/// // config/locales/pt-BR/app.ftl: greeting = Olá, { $name }!
/// // config/locales/en/app.ftl:    greeting = Hello, { $name }!
/// pub fn app() -> rors::AppBuilder {
///     rors::App::builder().root(rors::project_root!()).i18n(rors::locales!())
/// }
///
/// #[action(GET "/hello/{name}")]
/// pub async fn hello(locale: Locale, Path(name): Path<String>) -> Result<String> {
///     Ok(t!(locale, "greeting", name = name)) // pelo `Accept-Language`
/// }
/// ```
pub mod i18n {
    pub use rors_i18n::{Arg, CtxI18nExt, I18n, I18nError, LOCALES_DIR, Locale, LocaleFile};

    /// `.i18n(..)` em [`AppBuilder`](crate::AppBuilder): registra as mensagens.
    pub trait I18nExt: Sized {
        /// Monta os idiomas de `rors::locales!()` no boot e registra o [`I18n`] para o extrator
        /// [`Locale`] e `ctx.i18n()`. Sem o idioma `i18n.default_locale`, o boot falha
        /// (`RORS-I18N-001`).
        fn i18n(self, files: &'static [LocaleFile]) -> Self;
    }

    impl I18nExt for crate::AppBuilder {
        fn i18n(self, files: &'static [LocaleFile]) -> Self {
            self.on_boot(rors_i18n::install(files))
        }
    }
}

/// Métricas da aplicação no `/metrics` (ADR 0212 e ADR 0213): contadores, gauges e
/// histogramas declarados como `static`.
///
/// ```
/// use rors::metrics::{Counter, DURATION_BUCKETS, Gauge, Histogram};
///
/// /// Pedidos feitos, por forma de pagamento.
/// static ORDERS_PLACED: Counter<1> = Counter::new("orders_placed_total", "Pedidos feitos.", ["payment_method"]);
/// /// Carrinhos abertos agora.
/// static OPEN_CARTS: Gauge<0> = Gauge::new("open_carts", "Carrinhos abertos.", []);
/// /// Duração do checkout.
/// static CHECKOUT: Histogram<0> =
///     Histogram::new("checkout_duration_seconds", "Duração do checkout.", [], &DURATION_BUCKETS);
///
/// ORDERS_PLACED.inc(["pix"]);
/// OPEN_CARTS.set([], 3);
/// CHECKOUT.observe([], 0.042);
/// assert_eq!(ORDERS_PLACED.get(["pix"]), 1);
/// ```
pub mod metrics {
    pub use rors_core::app_metrics::{
        Counter, DURATION_BUCKETS, Gauge, Histogram, MAX_BUCKETS, MAX_LABEL_VALUE, MAX_LABELS, MAX_SERIES, OTHER,
    };
}

/// Escape de HTML para `Html(format!(..))`: `rors::html::escape(&valor)`.
pub mod html {
    pub use rors_web::html::escape;
}

/// Importações do dia a dia.
pub mod prelude {
    pub use crate::auth::{CtxPasswordsExt as _, PasswordsExt as _};
    pub use crate::cache::{CacheExt as _, CtxCacheExt as _};
    pub use crate::i18n::{CtxI18nExt as _, I18nExt as _, Locale};
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::jobs::{Job, JobError, JobsExt as _, Perform, subscriber};
    pub use crate::mailer::{CtxMailerExt as _, Mail, MailTemplate, MailerExt as _};
    pub use crate::policy::{Decision, Permission, Permissions};
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::policy::{Load, Policy};
    pub use crate::storage::{CtxStorageExt as _, StorageExt as _, StorageKey};
    pub use crate::t;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::webhook::WebhookTxExt as _;
    pub use crate::{
        Accept, Accepted, App, AppError, Authenticated, BearerToken, Body, ByteRange, ClientIp, Contract, Cookie,
        Cookies, Created, Ctx, Current, Download, ETag, EventStream, Fields, Filter, FilterList, Flash, FlashMessages,
        Headers, IdempotencyKey, IfMatch, IfUnmodifiedSince, Json, LastEventId, LastModified, MaybeCurrent, Multipart,
        Negotiate, NoContent, Page, PageLinks, PartialReload, Path, Query, RedactedDebug, RequestId, ResolveTenant,
        Result, Session, Sorting, Sparse, SseEvent, StreamBody, TraceContext, Validation, action, authorize,
    };
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use crate::{
        data_migration, migration,
        record::{
            Changeset, CtxDbExt as _, CursorPage, DatabaseExt as _, DbEnum, Id, Migration, Paginated, QueryOf, Record,
            Row, Timestamp, scopes,
        },
        sql,
    };
    pub use axum::http::StatusCode;
    pub use axum::response::{Html, IntoResponse, Redirect, Response};
    pub use std::sync::Arc;
}

#[doc(hidden)]
pub mod __private {
    /// Runtime do Askama, usado pelo código de `#[derive(MailTemplate)]`.
    pub use askama;
    pub use axum;
    pub use linkme;
    /// Itens usados por `#[derive(Contract)]`.
    pub use rors_contract as contract;
    /// Itens usados por `#[derive(Record)]` e `#[derive(Changeset)]`.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_record::__private as record;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub use rors_record::{
        DATA_MIGRATIONS, DataMigrationDef, MIGRATIONS, MigrationDef, RECORDS, RecordDef, SQL_QUERIES, SqlDef,
        StepFuture,
    };
    /// Itens usados por `#[derive(Job)]`.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub mod jobs {
        pub use linkme;
        pub use rors_jobs::{
            __deliver, __enqueue_default, __perform, DeliverFuture, Event, JOBS, Job, JobDef, Recurring, SUBSCRIBERS,
            SubscriberDef,
        };
    }
    pub use rors_web::action::{
        ACTIONS, ActionDef, ActionDeprecation, ActionFuture, ActionRoute, HttpMethod, erased_route,
    };
    pub use rors_web::policy::{Authz, authorize, authorize_sensitive};
    /// Itens usados por `#[mail_preview]`.
    pub mod mailer {
        pub use linkme;
        pub use rors_mailer::{MAIL_PREVIEWS, MailPreviewDef};
    }
    /// Itens usados por `locales!()` e `t!`.
    pub mod i18n {
        pub use rors_i18n::{Arg, Locale, LocaleFile};
    }
}
