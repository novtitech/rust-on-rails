//! Porta de administração do banco de dados usada pela linha de comando da aplicação.
//!
//! O `rors-web` executa `db migrate`, `db rollback` e `db status` sem depender da camada de
//! dados: ele busca um `Arc<dyn DatabaseAdmin>` nos serviços, registrado pelo `rors-record`
//! quando a aplicação chama `.database()`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::Serialize;

/// Future devolvido pelos métodos de [`DatabaseAdmin`].
pub type AdminFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AdminError>> + Send + 'a>>;

/// Erro de uma operação administrativa; a mensagem já traz o código `RORS-DB-*`.
pub type AdminError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Operações de banco expostas na linha de comando da aplicação.
pub trait DatabaseAdmin: Send + Sync {
    /// Dialeto e URL mascarada, para mensagens (`postgres · postgres://app:****@db/loja`).
    fn describe(&self) -> String;

    /// Abre uma conexão e executa uma consulta trivial.
    fn check(&self) -> AdminFuture<'_, ()>;

    /// Aplica as migrations pendentes, em ordem; devolve as aplicadas agora.
    fn migrate(&self) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Desfaz as `steps` últimas migrations aplicadas; devolve as desfeitas.
    fn rollback(&self, steps: u32) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Estado de todas as migrations conhecidas pelo código ou pelo banco.
    fn status(&self) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Conteúdo de `db/schema.rs` lido do banco atual (ADR 0008).
    ///
    /// A implementação padrão responde que a operação não é suportada.
    fn schema(&self) -> AdminFuture<'_, String> {
        Box::pin(async { Err("esta camada de dados não gera `db/schema.rs`".into()) })
    }
}

impl fmt::Debug for dyn DatabaseAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseAdmin").field("db", &self.describe()).finish()
    }
}

/// Uma migration e seu estado no banco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MigrationInfo {
    /// Versão `AAAAMMDDhhmmss`.
    pub version: i64,
    pub name: String,
    pub state: MigrationState,
    /// Quando foi aplicada, no formato do banco (ausente se pendente).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<String>,
}

impl MigrationInfo {
    /// Cria a informação de uma migration (`applied_at` ausente).
    pub fn new(version: i64, name: impl Into<String>, state: MigrationState) -> Self {
        Self { version, name: name.into(), state, applied_at: None }
    }

    /// Define quando a migration foi aplicada.
    #[must_use]
    pub fn with_applied_at(mut self, applied_at: impl Into<String>) -> Self {
        self.applied_at = Some(applied_at.into());
        self
    }
}

/// Estado de uma migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    /// Registrada no banco e presente no código.
    Applied,
    /// Presente no código e ainda não aplicada.
    Pending,
    /// Registrada no banco, mas ausente do código (binário antigo ou migration apagada).
    MissingFromCode,
}

impl fmt::Display for MigrationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MigrationState::Applied => "aplicada",
            MigrationState::Pending => "pendente",
            MigrationState::MissingFromCode => "ausente do código",
        })
    }
}
