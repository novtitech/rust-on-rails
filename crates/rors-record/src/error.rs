//! Erros da camada de dados, com códigos estáveis `RORS-DB-*`.

/// Erro de origem (driver), sem expor o tipo do `sqlx` na API pública.
pub type Source = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Erro da camada de dados. A mensagem diz o que aconteceu e como corrigir.
///
/// Mensagens nunca contêm a senha do banco: URLs aparecem mascaradas.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DbError {
    /// `database.url` ausente ou inválida.
    #[error("[RORS-DB-001] {0}")]
    Url(String),

    /// O dialeto da URL não foi compilado (feature desligada) ou não é suportado.
    #[error("[RORS-DB-002] {0}")]
    Dialect(String),

    /// Falha de conexão ou de consulta no driver.
    #[error("[RORS-DB-003] falha ao acessar o banco ({context}): {source}")]
    Driver {
        context: String,
        #[source]
        source: Source,
    },

    /// Duas migrations com a mesma versão.
    #[error(
        "[RORS-DB-004] versão de migration duplicada {version}: `{first}` e `{second}`. \
         Gere uma nova versão para uma delas (`AAAAMMDDhhmmss_nome`)"
    )]
    DuplicateMigration { version: i64, first: String, second: String },

    /// Versão fora do formato `AAAAMMDDhhmmss_nome`.
    #[error(
        "[RORS-DB-005] identificador de migration inválido `{id}`: {reason}. Use `AAAAMMDDhhmmss_nome_em_snake_case`"
    )]
    InvalidVersion { id: String, reason: String },

    /// Rollback pedido para uma migration que não pode ser desfeita.
    #[error(
        "[RORS-DB-006] a migration {version}_{name} não pode ser desfeita: {operation}. \
         Use operações reversíveis ou `m.sql(up, down)` com o SQL de volta; nada foi alterado"
    )]
    Irreversible { version: i64, name: String, operation: String },

    /// Uma migration falhou; a transação dela foi desfeita.
    #[error("[RORS-DB-007] a migration {version}_{name} falhou e foi desfeita: {source}")]
    MigrationFailed {
        version: i64,
        name: String,
        #[source]
        source: Source,
    },

    /// O banco registra migrations que o código atual não conhece.
    #[error(
        "[RORS-DB-008] o banco tem migrations aplicadas que não existem neste código: {versions:?}. \
         Use o binário que as contém (ou restaure os arquivos) antes de migrar ou desfazer"
    )]
    MissingMigrations { versions: Vec<i64> },

    /// Conexão PostgreSQL remota sem TLS verificado fora de `development`/`test`.
    #[error(
        "[RORS-DB-011] {0}. Use `sslmode=verify-full` (ou `verify-ca`) na URL; para aceitar o risco explicitamente, defina `database.allow_insecure_tls = true`"
    )]
    InsecureTransport(String),

    /// Definição inválida na DSL de migrations (identificador, coluna, índice…).
    #[error("[RORS-DB-009] migration {version}_{name} inválida: {message}")]
    InvalidDefinition { version: i64, name: String, message: String },
}

impl DbError {
    pub(crate) fn driver(context: impl Into<String>, source: impl Into<Source>) -> Self {
        DbError::Driver { context: context.into(), source: source.into() }
    }
}
