//! Erros da camada de dados, com códigos estáveis `RORS-DB-*`.

use rors_core::{ErrorClass, FieldErrors};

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

    /// A transação conflitou com outra que rodava ao mesmo tempo e foi desfeita pelo banco
    /// (ADR 0455): no PostgreSQL, `could not serialize access` (`40001`) ou *deadlock*
    /// (`40P01`); no SQLite, o banco ocupado (`SQLITE_BUSY`) depois do `busy_timeout`. Vira `409`;
    /// repetir a transação inteira resolve, e o [`Db::transaction_with_retry`](crate::Db::transaction_with_retry)
    /// repete sozinho.
    #[error(
        "[RORS-DB-047] a transação conflitou com outra simultânea e foi desfeita pelo banco ({context}). \
         Repita a operação inteira; `Db::transaction_with_retry` repete sozinho"
    )]
    SerializationFailure {
        /// O que rodava e a mensagem do banco, num campo só para o `DbError` não crescer.
        context: String,
        /// Classe usada pela camada web (`409`, mensagem pública sem detalhes do banco).
        #[source]
        class: ErrorClass,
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

    /// Nenhuma linha com o id pedido (ou que passe no filtro de `find_by`, com `id: None`).
    /// Vira `404` numa action.
    #[error("[RORS-DB-012] registro não encontrado em `{table}` {}", match id {
        Some(id) => format!("com id {id}"),
        None => "para o filtro".to_owned(),
    })]
    NotFound {
        table: &'static str,
        id: Option<i64>,
        /// Classe usada pela camada web (`404`, mensagem pública sem o nome da tabela).
        #[source]
        class: ErrorClass,
    },

    /// Dados de um changeset inválidos, inclusive valor já usado numa coluna única. Vira
    /// `422` com os erros por campo.
    #[error("[RORS-VAL-001] dados inválidos: {}", describe(&.0.fields))]
    Validation(#[source] ErrorClass),

    /// Conflito com outros registros. Vira `409`: unicidade sem coluna identificável
    /// (`RORS-DB-013`) ou chave estrangeira violada (`RORS-DB-014`).
    #[error("[{}] conflito em `{table}`: {}", class.code, class.detail)]
    Conflict {
        table: &'static str,
        #[source]
        class: ErrorClass,
    },

    /// Consulta com mais parâmetros do que o banco aceita (em geral, uma lista grande em
    /// `eq_any`).
    #[error(
        "[RORS-DB-015] a consulta em `{table}` tem {count} parâmetros, acima do limite de {max} do banco; \
         divida a lista de `eq_any` em partes menores"
    )]
    TooManyParameters { table: &'static str, count: usize, max: usize },

    /// `delete_all` numa consulta sem filtro: apagaria a tabela inteira.
    #[error(
        "[RORS-DB-016] `delete_all` sem filtro em `{table}` apagaria a tabela inteira; acrescente um `filter` \
         ou, se é isso mesmo, use `delete_all_rows`"
    )]
    UnfilteredDelete { table: &'static str },

    /// `update_all` numa consulta sem filtro: alteraria a tabela inteira (ADR 0085).
    #[error(
        "[RORS-DB-028] `update_all` sem filtro em `{table}` alteraria a tabela inteira; acrescente um `filter` \
         ou, se é isso mesmo, use `update_all_rows`"
    )]
    UnfilteredUpdate { table: &'static str },

    /// Um lote de migration de dados falhou; só ele foi desfeito (ADR 0103).
    #[error(
        "[RORS-DB-033] a migration de dados {id} falhou no lote depois do cursor {}: {source}. \
         O lote foi desfeito; corrija e rode `db data` de novo, que ela retoma do mesmo ponto",
        cursor.map_or_else(|| "inicial".to_owned(), |c| c.to_string())
    )]
    DataMigrationFailed {
        id: String,
        cursor: Option<i64>,
        #[source]
        source: Source,
    },

    /// Migration de dados gerada por `rors g data_migration` e ainda não escrita (ADR 0104).
    #[error(
        "[RORS-DB-035] a migration de dados {id} ainda não foi implementada: escreva o lote em {file} e rode \
         `db data` de novo (nada foi gravado)"
    )]
    UnimplementedDataMigration { id: String, file: String },

    /// Uma migration de dados devolveu um cursor que não avança (ADR 0103).
    #[error(
        "[RORS-DB-034] a migration de dados {id} devolveu `DataStep::Next({next})` depois do cursor {}: o cursor \
         precisa crescer a cada lote, senão ela nunca termina. Devolva o maior `id` processado no lote, ou \
         `DataStep::Done` quando não houver mais linhas",
        previous.map_or_else(|| "inicial".to_owned(), |c| c.to_string())
    )]
    CursorNotAdvancing { id: String, previous: Option<i64>, next: i64 },

    /// `for_update` executado no pool, fora de uma transação (ADR 0097).
    #[error(
        "[RORS-DB-032] `for_update` em `{table}` fora de uma transação: a trava acabaria junto com a consulta. \
         Abra uma transação (`let mut tx = db.begin().await?`) e passe `&mut tx`"
    )]
    LockOutsideTransaction { table: &'static str },

    /// Projeção agrupada com coluna solta fora do `group_by` (ADR 0091).
    #[error("[RORS-DB-031] consulta agrupada em `{table}`: {problem}")]
    InvalidGrouping { table: &'static str, problem: String },

    /// `upsert` sem chave, ou com coluna da chave ou de `update` fora do changeset (ADR 0088).
    #[error("[RORS-DB-030] `upsert` em `{table}`: {problem}")]
    InvalidUpsert { table: &'static str, problem: String },

    /// Atribuições de `update_all` vazias, com coluna repetida ou com o `id` (ADR 0085).
    #[error("[RORS-DB-029] `update_all` em `{table}`: {problem}")]
    InvalidAssignments { table: &'static str, problem: String },

    /// Condição com aninhamento acima do limite (em geral, `and`/`or`/`not` alternados num
    /// laço sobre a entrada).
    #[error(
        "[RORS-DB-017] a condição da consulta em `{table}` passa de {max} níveis de aninhamento; \
         simplifique-a (para uma lista de valores, use `eq_any`)"
    )]
    TooDeep { table: &'static str, max: u16 },

    /// Cursor de `cursor_page` que não veio de um `next_cursor` (ADR 0072). Vira `422` com o
    /// erro no campo `cursor`.
    #[error("[RORS-DB-026] cursor de paginação inválido em `{table}`: repasse o `next_cursor` da página anterior")]
    InvalidCursor {
        table: &'static str,
        #[source]
        class: ErrorClass,
    },

    /// `cursor_page` numa consulta com `order`: a ordem do cursor é a do `id`.
    #[error(
        "[RORS-DB-027] `cursor_page` em `{table}` ordena pelo `id` e não aceita `order`; tire o `order` da \
         consulta ou use `paginate`"
    )]
    CursorWithOrder { table: &'static str },

    /// `cursor_page_by` numa consulta com `order` (ADR 0105).
    #[error(
        "[RORS-DB-036] `cursor_page_by` em `{table}` ordena pela coluna e pelo `id` que recebe e não aceita \
         `order`; tire o `order` da consulta e passe a direção em `Sort::Asc` ou `Sort::Desc`"
    )]
    CursorByWithOrder { table: &'static str },

    /// Falha ao gravar `db/schema.rs` depois de `db migrate`, `db rollback` ou `db schema`.
    #[error("[RORS-DB-018] não foi possível gravar `{path}`: {source}; confira as permissões da pasta `db/`")]
    SchemaWrite {
        path: String,
        #[source]
        source: std::io::Error,
    },

    /// `db/schema.rs` diverge do banco ou de um Record.
    #[error("[RORS-DB-019] {0}")]
    SchemaMismatch(String),

    /// `db create` ou `db drop` não conseguiu criar ou apagar o banco (ADR 0053).
    #[error("[RORS-DB-023] {0}")]
    Lifecycle(String),

    /// `db query` recusou a consulta, ou o banco não a executou (ADR 0144).
    #[error("[RORS-DB-037] {0}")]
    ReadOnlyQuery(String),

    /// O plano de uma consulta gravada pelo painel não saiu (ADR 0171).
    #[error("[RORS-DB-039] {0}")]
    Plan(String),

    /// Uma migration esperou mais que `database.migration_lock_timeout` por um lock no
    /// PostgreSQL; a transação dela foi desfeita (ADR 0339).
    #[error(
        "[RORS-DB-040] a migration {version}_{name} esperou mais de {timeout} por um lock de tabela e foi desfeita: outra transação segurava a tabela; rode de novo, de preferência fora do pico, ou aumente `database.migration_lock_timeout`"
    )]
    MigrationLockTimeout { version: i64, name: String, timeout: String },

    /// Um lote de uma migration de dados esperou mais que `database.migration_lock_timeout` por
    /// um lock no PostgreSQL; só ele foi desfeito (ADR 0341).
    #[error(
        "[RORS-DB-041] o lote da migration de dados {id} depois do cursor {} esperou mais de {timeout} por um lock e foi desfeito: outra transação segurava as linhas ou a tabela; rode `db data` de novo, que ela retoma do mesmo ponto (de preferência fora do pico), ou aumente `database.migration_lock_timeout`",
        cursor.map_or_else(|| "inicial".to_owned(), |c| c.to_string())
    )]
    DataMigrationLockTimeout { id: String, cursor: Option<i64>, timeout: String },

    /// O ator de `audit::with_actor` passou do limite (ADR 0348).
    #[error(
        "[RORS-DB-042] o ator da auditoria tem mais de {max} bytes, e a mudança não foi gravada; use um identificador curto, como `user:42`"
    )]
    AuditActor { max: usize },

    /// A linha da auditoria de um Record com `#[record(audited)]` não foi gravada (ADR 0348).
    #[error(
        "[RORS-DB-043] a auditoria de `{table}` não foi gravada, e a mudança não vale sem ela: {source}. Se a tabela `rors_audits` ainda não existe, crie-a numa migration com `rors::record::create_audits_table(m)` e rode `db migrate`"
    )]
    AuditWrite {
        table: &'static str,
        #[source]
        source: Source,
    },

    /// Uma operação num Record com `#[record(tenant = "..")]` fora de um escopo de tenant
    /// (ADR 0387).
    #[error(
        "[RORS-DB-044] `{table}` é separado por tenant (`{column}`), e a operação rodou sem um: abra o escopo com `rors::record::tenant::with_tenant(id, ..)` (na requisição ou no job) ou, para atravessar tenants de propósito, com `tenant::across_tenants(..)`"
    )]
    TenantMissing { table: &'static str, column: &'static str },

    /// Uma escrita num Record com tenant pôs na coluna dele outro tenant que não o do escopo
    /// (ADR 0387).
    #[error(
        "[RORS-DB-045] a escrita em `{table}` põe em `{column}` outro tenant que não o do escopo, e nada foi gravado; tire a coluna do changeset (o tenant do escopo é usado) ou grave em `tenant::with_tenant` do tenant certo"
    )]
    TenantMismatch { table: &'static str, column: &'static str },
}

impl DbError {
    /// Os erros por campo, se for um erro de validação.
    pub fn field_errors(&self) -> Option<&FieldErrors> {
        match self {
            DbError::Validation(class) => Some(&class.fields),
            _ => None,
        }
    }

    /// Erro do driver; o conflito entre transações simultâneas vira
    /// [`DbError::SerializationFailure`], que a camada web responde com `409` (ADR 0455).
    pub(crate) fn driver(context: impl Into<String>, source: impl Into<Source>) -> Self {
        let source = source.into();
        if let Some(message) = serialization_failure(source.as_ref()) {
            return DbError::SerializationFailure {
                context: format!("{}: {message}", context.into()),
                class: ErrorClass::conflict(
                    SERIALIZATION_FAILURE,
                    "A operação conflitou com outra feita ao mesmo tempo. Tente de novo.",
                ),
            };
        }
        DbError::Driver { context: context.into(), source }
    }
}

/// O código de [`DbError::SerializationFailure`].
pub(crate) const SERIALIZATION_FAILURE: &str = "RORS-DB-047";

/// A mensagem do banco, se `source` é um conflito entre transações simultâneas que repetir a
/// transação resolve: `40001` e `40P01` no PostgreSQL, `SQLITE_BUSY` e os códigos estendidos
/// dele (como `SQLITE_BUSY_SNAPSHOT`) no SQLite.
fn serialization_failure(source: &(dyn std::error::Error + 'static)) -> Option<String> {
    let sqlx::Error::Database(db) = source.downcast_ref::<sqlx::Error>()? else {
        return None;
    };
    let code = db.code()?;
    #[cfg(feature = "postgres")]
    if db.try_downcast_ref::<sqlx::postgres::PgDatabaseError>().is_some() && matches!(code.as_ref(), "40001" | "40P01")
    {
        return Some(db.message().to_owned());
    }
    #[cfg(feature = "sqlite")]
    if db.try_downcast_ref::<sqlx::sqlite::SqliteError>().is_some()
        && code.parse::<i32>().is_ok_and(|code| code & 0xff == SQLITE_BUSY)
    {
        return Some(db.message().to_owned());
    }
    let _ = code; // Sem o dialeto compilado, nenhum código é conhecido.
    None
}

/// O código primário `SQLITE_BUSY`; os estendidos têm os mesmos 8 bits baixos.
#[cfg(feature = "sqlite")]
const SQLITE_BUSY: i32 = 5;

fn describe(fields: &FieldErrors) -> String {
    fields.iter().map(|(field, messages)| format!("{field}: {}", messages.join(", "))).collect::<Vec<_>>().join("; ")
}
