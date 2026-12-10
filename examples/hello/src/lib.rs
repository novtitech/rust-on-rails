//! Aplicação de exemplo: um catálogo de produtos com o RoRs.
//!
//! Mostra fatias verticais (`features/`), uma porta com adaptador em memória (`infra/`),
//! configuração tipada em `[settings]`, banco SQLite com migrations em `db/migrations/` e
//! testes de integração com `TestApp`.

#[path = "../db/migrations/mod.rs"]
mod migrations;

/// Schema do banco (`SCHEMA`), regenerado por `hello db migrate`; lido também por `sql!`.
#[path = "../db/schema.rs"]
pub mod schema;

/// Dados iniciais (`hello db seed`, `db setup`, `db reset`).
#[path = "../db/seeds/mod.rs"]
pub mod seeds;

pub mod features;
pub mod infra;
pub mod shared;

use std::sync::Arc;

use features::catalog::ProductRepo;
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
    pub store_name: String,
    #[serde(default = "default_page_size")]
    pub page_size: usize,
}

fn default_page_size() -> usize {
    20
}

/// Composição da aplicação: fatias são descobertas pelas actions; serviços são ligados aqui.
pub fn app() -> rors::AppBuilder {
    rors::App::builder()
        .root(rors::project_root!())
        .version(env!("CARGO_PKG_VERSION"))
        .settings::<Settings>()
        .database()
        .seeds(seeds::run)
        .passwords()
        .jobs()
        .mailer()
        .i18n(rors::locales!())
        .provide::<dyn ProductRepo>(Arc::new(infra::InMemoryProducts::seeded()))
        .require::<dyn ProductRepo>()
}
