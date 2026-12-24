//! Auditoria dos Records com `#[record(audited)]` (ADR 0348): cada `create`, `update`,
//! `delete`, `hard_delete` e `restore` grava uma linha em `rors_audits`, na mesma transação da
//! mudança, com a tabela, a chave, a ação, as colunas alteradas e o ator.
//!
//! Só os nomes das colunas são gravados, nunca os valores: a trilha não guarda senhas, tokens
//! nem dados pessoais, e não precisa ser apagada quando o titular pede a exclusão dos dados.

use std::future::Future;

use crate::error::DbError;
use crate::migration::Migration;
use crate::record::exec::{Conn, Executor};
use crate::record::{Param, Record, Timestamp};

/// Tabela da trilha de auditoria.
pub const AUDITS_TABLE: &str = "rors_audits";

/// Maior ator aceito, em bytes.
pub const MAX_ACTOR_BYTES: usize = 256;

tokio::task_local! {
    static ACTOR: String;
}

/// Cria a tabela `rors_audits`, numa migration da aplicação:
///
/// ```ignore
/// #[migration("20261211120000_create_rors_audits")]
/// fn create_rors_audits(m: &mut Migration) {
///     rors::record::create_audits_table(m);
/// }
/// ```
pub fn create_audits_table(m: &mut Migration) {
    m.create_table(AUDITS_TABLE, |t| {
        t.string("table_name");
        t.big_integer("record_id");
        t.string("action");
        // Nomes das colunas gravadas, separados por vírgula; nunca os valores.
        t.text("columns");
        t.string("actor").limit(256).nullable();
        t.timestamp("created_at");
    });
    m.add_index(AUDITS_TABLE, &["table_name", "record_id"]);
}

/// Roda `work` com `actor` como autor das mudanças auditadas (ex.: `"user:42"`). Fora de um
/// `with_actor`, o ator fica nulo. Não ponha dados pessoais no ator: a trilha não é apagada.
pub async fn with_actor<F: Future>(actor: impl Into<String>, work: F) -> F::Output {
    ACTOR.scope(actor.into(), work).await
}

/// O ator do `with_actor` em volta; sem ele, quem está logado na sessão da requisição
/// (ADR 0352); fora dos dois, nenhum.
pub fn current_actor() -> Option<String> {
    ACTOR.try_with(Clone::clone).ok().or_else(rors_core::actor::current)
}

/// O que aconteceu com a linha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditAction {
    Create,
    Update,
    /// `delete`: com `#[record(soft_delete)]`, a linha só foi marcada.
    Delete,
    /// `hard_delete`: a linha saiu da tabela, mesmo com soft delete.
    HardDelete,
    Restore,
}

impl AuditAction {
    /// O texto gravado na coluna `action`.
    pub const fn as_str(self) -> &'static str {
        match self {
            AuditAction::Create => "create",
            AuditAction::Update => "update",
            AuditAction::Delete => "delete",
            AuditAction::HardDelete => "hard_delete",
            AuditAction::Restore => "restore",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Create, Self::Update, Self::Delete, Self::HardDelete, Self::Restore]
            .into_iter()
            .find(|a| a.as_str() == text)
    }
}

/// Uma linha da trilha de auditoria.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuditEntry {
    pub action: AuditAction,
    /// Colunas gravadas pela mudança (vazio em `delete`, `hard_delete` e `restore`).
    pub columns: Vec<String>,
    pub actor: Option<String>,
    pub at: Timestamp,
}

/// A trilha de auditoria da linha `id` de `R`, da mais antiga à mais recente.
///
/// # Errors
///
/// Falha do banco (a tabela `rors_audits` existe?).
pub async fn trail<'e, R: Record>(
    id: crate::record::Id<R>,
    exec: impl Executor<'e>,
) -> Result<Vec<AuditEntry>, DbError> {
    let conn = exec.conn();
    let sql = match conn.dialect() {
        crate::Dialect::Sqlite => {
            "SELECT action, columns, actor, created_at FROM rors_audits WHERE table_name = ? AND record_id = ? ORDER BY id"
        }
        crate::Dialect::Postgres => {
            "SELECT action, columns, actor, created_at FROM rors_audits WHERE table_name = $1 AND record_id = $2 ORDER BY id"
        }
    };
    let rows = conn
        .fetch_all(sql.to_owned(), vec![Param::Text(R::TABLE.to_owned()), Param::I64(id.get())])
        .await
        .map_err(|e| DbError::driver(format!("leitura da auditoria de `{}`", R::TABLE), e))?;
    rows.iter()
        .map(|row| {
            let action: String = row.get(AUDITS_TABLE, "action")?;
            let columns: String = row.get(AUDITS_TABLE, "columns")?;
            Ok(AuditEntry {
                action: AuditAction::parse(&action).ok_or_else(|| {
                    DbError::driver(format!("leitura da auditoria de `{}`", R::TABLE), "ação desconhecida")
                })?,
                columns: columns.split(',').filter(|c| !c.is_empty()).map(str::to_owned).collect(),
                actor: row.get(AUDITS_TABLE, "actor")?,
                at: row.get(AUDITS_TABLE, "created_at")?,
            })
        })
        .collect()
}

/// Grava a linha da auditoria, na conexão ou transação da mudança.
pub(crate) async fn write(
    conn: Conn<'_>,
    table: &'static str,
    id: i64,
    action: AuditAction,
    columns: &[&str],
) -> Result<(), DbError> {
    let actor = current_actor();
    if actor.as_ref().is_some_and(|a| a.len() > MAX_ACTOR_BYTES) {
        return Err(DbError::AuditActor { max: MAX_ACTOR_BYTES });
    }
    let sql = match conn.dialect() {
        crate::Dialect::Sqlite => {
            "INSERT INTO rors_audits (table_name, record_id, action, columns, actor, created_at) VALUES (?, ?, ?, ?, ?, ?)"
        }
        crate::Dialect::Postgres => {
            "INSERT INTO rors_audits (table_name, record_id, action, columns, actor, created_at) VALUES ($1, $2, $3, $4, $5, $6)"
        }
    };
    let actor = actor.map_or(Param::Null(crate::record::value::Kind::Text), Param::Text);
    let params = vec![
        Param::Text(table.to_owned()),
        Param::I64(id),
        Param::Text(action.as_str().to_owned()),
        Param::Text(columns.join(",")),
        actor,
        Param::Timestamp(Timestamp::now()),
    ];
    conn.execute(sql.to_owned(), params).await.map_err(|e| DbError::AuditWrite { table, source: e.into() })?;
    Ok(())
}

/// Linhas da auditoria por comando nas operações em massa (6 parâmetros cada, abaixo do limite
/// de parâmetros dos dois bancos).
const ROWS_PER_INSERT: usize = 100;

/// Grava uma linha da auditoria para cada chave em `ids`, em comandos de até
/// [`ROWS_PER_INSERT`] linhas, na conexão ou transação da mudança (ADR 0349).
pub(crate) async fn write_many(
    mut conn: Conn<'_>,
    table: &'static str,
    ids: &[i64],
    action: AuditAction,
    columns: &[&str],
) -> Result<(), DbError> {
    let actor = current_actor();
    if actor.as_ref().is_some_and(|a| a.len() > MAX_ACTOR_BYTES) {
        return Err(DbError::AuditActor { max: MAX_ACTOR_BYTES });
    }
    let columns = columns.join(",");
    let at = Timestamp::now();
    for chunk in ids.chunks(ROWS_PER_INSERT) {
        let dialect = conn.dialect();
        let mut sql =
            String::from("INSERT INTO rors_audits (table_name, record_id, action, columns, actor, created_at) VALUES ");
        let mut params = Vec::with_capacity(chunk.len() * 6);
        for (row, id) in chunk.iter().enumerate() {
            if row > 0 {
                sql.push_str(", ");
            }
            sql.push('(');
            for column in 0..6 {
                if column > 0 {
                    sql.push_str(", ");
                }
                match dialect {
                    crate::Dialect::Sqlite => sql.push('?'),
                    crate::Dialect::Postgres => sql.push_str(&format!("${}", row * 6 + column + 1)),
                }
            }
            sql.push(')');
            params.extend([
                Param::Text(table.to_owned()),
                Param::I64(*id),
                Param::Text(action.as_str().to_owned()),
                Param::Text(columns.clone()),
                actor.clone().map_or(Param::Null(crate::record::value::Kind::Text), Param::Text),
                Param::Timestamp(at),
            ]);
        }
        conn.reborrow().execute(sql, params).await.map_err(|e| DbError::AuditWrite { table, source: e.into() })?;
    }
    Ok(())
}

/// A conexão de uma mudança auditada: com o pool, uma transação própria, para que a mudança e
/// a linha da auditoria saiam juntas; com uma conexão ou transação emprestada, ela mesma.
pub(crate) enum Scoped<'c> {
    #[cfg(feature = "sqlite")]
    Sqlite(sqlx::Transaction<'static, sqlx::Sqlite>),
    #[cfg(feature = "postgres")]
    Postgres(sqlx::Transaction<'static, sqlx::Postgres>),
    Borrowed(Conn<'c>),
}

impl<'c> Scoped<'c> {
    pub(crate) async fn begin(conn: Conn<'c>) -> Result<Self, DbError> {
        let failed = |e| DbError::driver("início da transação da auditoria", e);
        match conn {
            #[cfg(feature = "sqlite")]
            Conn::SqlitePool(pool) => Ok(Self::Sqlite(pool.begin().await.map_err(failed)?)),
            #[cfg(feature = "postgres")]
            Conn::PgPool(pool) => Ok(Self::Postgres(pool.begin().await.map_err(failed)?)),
            other => Ok(Self::Borrowed(other)),
        }
    }

    pub(crate) fn conn(&mut self) -> Conn<'_> {
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite(tx) => Conn::Sqlite(tx),
            #[cfg(feature = "postgres")]
            Self::Postgres(tx) => Conn::Postgres(tx),
            Self::Borrowed(conn) => conn.reborrow(),
        }
    }

    /// Com `Ok`, confirma a transação própria; com `Err`, desfaz e espera o rollback terminar
    /// antes de devolver o erro. Descartar a transação também a desfaz, mas o `sqlx` deixa o
    /// rollback para depois, e até lá ela segura as travas: no SQLite em memória (cache
    /// compartilhado), a requisição seguinte, em outra conexão, recebia `database table is
    /// locked`. A emprestada fica com quem a abriu.
    pub(crate) async fn finish<T>(self, result: Result<T, DbError>) -> Result<T, DbError> {
        match result {
            Ok(value) => self.commit().await.map(|()| value),
            Err(e) => {
                match self {
                    #[cfg(feature = "sqlite")]
                    Self::Sqlite(tx) => rollback(tx).await,
                    #[cfg(feature = "postgres")]
                    Self::Postgres(tx) => rollback(tx).await,
                    Self::Borrowed(_) => {}
                }
                Err(e)
            }
        }
    }

    /// Confirma a transação própria; a emprestada fica com quem a abriu. Descartado sem
    /// `commit` (por um erro com `?`), a transação própria é desfeita.
    pub(crate) async fn commit(self) -> Result<(), DbError> {
        let failed = |e| DbError::driver("confirmação da transação da auditoria", e);
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite(tx) => tx.commit().await.map_err(failed),
            #[cfg(feature = "postgres")]
            Self::Postgres(tx) => tx.commit().await.map_err(failed),
            Self::Borrowed(_) => Ok(()),
        }
    }
}

/// Desfaz `tx` e espera o rollback terminar. Se ele falhar, a conexão está com problema e o
/// `sqlx` a fecha ao devolvê-la ao pool; o erro original da escrita é o que importa a quem chamou.
pub(crate) async fn rollback<DB: sqlx::Database>(tx: sqlx::Transaction<'static, DB>) {
    if let Err(e) = tx.rollback().await {
        tracing::warn!(error = %e, "rollback da transação falhou; a conexão é descartada");
    }
}

/// Com `Ok`, confirma `tx`; com `Err`, desfaz e espera o rollback terminar (como
/// [`Scoped::finish`], para as transações próprias fora da auditoria).
pub(crate) async fn finish_tx<DB: sqlx::Database, T>(
    tx: sqlx::Transaction<'static, DB>,
    result: Result<T, DbError>,
) -> Result<T, DbError> {
    match result {
        Ok(value) => {
            tx.commit().await.map_err(|e| DbError::driver("confirmação da transação", e))?;
            Ok(value)
        }
        Err(e) => {
            rollback(tx).await;
            Err(e)
        }
    }
}
