//! Composição da aplicação Ecommerce.

#[path = "../db/migrations/mod.rs"]
mod migrations;

/// Schema do banco (`SCHEMA`), regenerado por `rors db migrate`; lido também por `sql!`.
#[path = "../db/schema.rs"]
pub mod schema;

/// Dados iniciais (`rors db seed`, `rors db setup`, `rors db reset`).
#[path = "../db/seeds/mod.rs"]
pub mod seeds;

pub mod features;

use rors::auth::PasswordsExt as _;
use rors::i18n::I18nExt as _;
use rors::jobs::JobsExt as _;
use rors::mailer::MailerExt as _;
use rors::record::DatabaseExt as _;
use serde::Deserialize;

/// Configuração da aplicação, lida de `[settings]` e validada no boot.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub title: String,
}

/// As actions das fatias são descobertas automaticamente, e o banco vem de `[database]`
/// (`ctx.db()`, `rors db migrate`), e as mensagens de `config/locales/<idioma>/*.ftl` (`t!`).
/// Serviços (ports → adapters) são registrados aqui com
/// `.provide::<dyn Porta>(Arc::new(Adaptador))`.
pub fn app() -> rors::AppBuilder {
    rors::App::builder()
        .root(rors::project_root!())
        .version(env!("CARGO_PKG_VERSION"))
        .settings::<Settings>()
        .database()
        .passwords()
        .jobs()
        .mailer()
        .on_boot(features::accounts::require_app_url)
        .seeds(seeds::run)
        .i18n(rors::locales!())
}
