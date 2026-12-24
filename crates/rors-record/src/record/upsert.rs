//! `Record::upsert(changeset)`: inclui ou, se a chave já existe, altera num só comando
//! (`INSERT … ON CONFLICT … DO UPDATE`, ADR 0088).

use std::fmt;

use crate::error::DbError;
use crate::record::exec::Conn;
use crate::record::exec::Executor;
use crate::record::query::TypedColumn;
use crate::record::value::{Param, Row};
use crate::record::{Changeset, Record, Timestamp, Write, sql, write_error};

mod sealed {
    pub trait Sealed {}
}

/// Uma ou mais colunas do Record `R`: `products::slug` ou uma tupla
/// `(posts::author_id, posts::title)` (até 4).
pub trait Columns<R>: sealed::Sealed {
    #[doc(hidden)]
    fn names(&self) -> Vec<&'static str>;
}

impl<R, T> sealed::Sealed for TypedColumn<R, T> {}

impl<R, T> Columns<R> for TypedColumn<R, T> {
    fn names(&self) -> Vec<&'static str> {
        vec![self.name()]
    }
}

macro_rules! tuples {
    ($(($($t:ident $v:ident),+)),* $(,)?) => {$(
        impl<R, $($t),+> sealed::Sealed for ($(TypedColumn<R, $t>,)+) {}

        impl<R, $($t),+> Columns<R> for ($(TypedColumn<R, $t>,)+) {
            fn names(&self) -> Vec<&'static str> {
                let ($($v,)+) = self;
                vec![$($v.name()),+]
            }
        }
    )*};
}

tuples!((A a, B b), (A a, B b, C c), (A a, B b, C c, D d));

/// Inclusão que vira alteração quando a chave de `on_conflict` já existe, criada por
/// `Record::upsert(changeset)`.
#[must_use = "o upsert só roda com `.save(&db)`"]
pub struct Upsert<C> {
    changeset: C,
    conflict: Vec<&'static str>,
    update: Option<Vec<&'static str>>,
}

impl<C> fmt::Debug for Upsert<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // O changeset fica de fora: tem os dados de quem chamou.
        f.debug_struct("Upsert").field("conflict", &self.conflict).field("update", &self.update).finish()
    }
}

/// Para o `upsert` gerado por `#[derive(Record)]`.
#[doc(hidden)]
pub fn upsert<C: Changeset>(changeset: C) -> Upsert<C> {
    Upsert { changeset, conflict: Vec::new(), update: None }
}

impl<C: Changeset> Upsert<C> {
    /// A chave que decide entre incluir e alterar: as colunas de um índice único (ou da chave
    /// primária), todas gravadas pelo changeset.
    pub fn on_conflict(mut self, columns: impl Columns<C::Record>) -> Self {
        self.conflict = columns.names();
        self
    }

    /// Na alteração, só estas colunas mudam (padrão: todos os campos do changeset fora da
    /// chave). O `updated_at` muda sempre, com `timestamps`; o `created_at`, nunca.
    pub fn update(mut self, columns: impl Columns<C::Record>) -> Self {
        self.update = Some(columns.names());
        self
    }

    /// Normaliza, valida e grava; devolve o registro incluído ou alterado.
    ///
    /// # Errors
    ///
    /// `RORS-VAL-001` (`422`) se o changeset for inválido ou violar outra coluna única;
    /// `RORS-DB-030` sem `on_conflict`, ou com uma coluna que o changeset não grava, ou
    /// `update` com coluna da chave ou fora do changeset; `RORS-DB-003` em falha do banco
    /// (inclusive quando a chave não é um índice único).
    pub async fn save<'e>(self, exec: impl Executor<'e>) -> Result<C::Record, DbError> {
        let table = C::Record::TABLE;
        let invalid = |problem: String| DbError::InvalidUpsert { table, problem };
        let Upsert { mut changeset, conflict, update } = self;
        if conflict.is_empty() {
            return Err(invalid("diga a chave com `.on_conflict(coluna)` ou `.on_conflict((a, b))`".to_owned()));
        }
        changeset.__prepare();
        changeset.validate()?;
        let mut params = changeset.__into_params();
        // Os campos do changeset, para a trilha da auditoria (ADR 0353): sem as colunas novas do
        // `dual_write` e sem os timestamps, como no `create` e no `update`.
        let fields: Vec<&'static str> = params.iter().map(|(c, _)| *c).collect();
        crate::record::ops::dual_params::<C::Record>(&mut params);
        // Com tenant (ADR 0387), a inclusão leva o tenant do escopo, e o `DO UPDATE` só altera a
        // linha do mesmo tenant: a chave de outro tenant não é tocada.
        let tenant_guard = match C::Record::TENANT {
            Some(column) => {
                crate::record::tenant::fill_insert(table, column, &mut params)?;
                matches!(crate::record::tenant::current(), crate::record::tenant::TenantScope::One(_)).then_some(column)
            }
            None => None,
        };
        for column in &conflict {
            if !params.iter().any(|(c, _)| c == column) {
                return Err(invalid(format!("a chave `{column}` não é um campo do changeset")));
            }
        }
        let set: Vec<&'static str> = match update {
            Some(update) => {
                for column in &update {
                    if conflict.contains(column) {
                        return Err(invalid(format!("`{column}` é da chave e não entra em `update`")));
                    }
                    if !params.iter().any(|(c, _)| c == column) {
                        return Err(invalid(format!("`{column}` em `update` não é um campo do changeset")));
                    }
                }
                update
            }
            None => params.iter().map(|(c, _)| *c).filter(|c| !conflict.contains(c) && *c != "created_at").collect(),
        };
        let mut set = set;
        // A coluna nova de um `dual_write` (ADR 0350) acompanha o campo no `update`.
        for (source, target) in C::Record::DUAL_WRITES {
            if set.contains(source) && !set.contains(target) {
                set.push(target);
            }
        }
        if C::Record::TIMESTAMPS {
            let now = Timestamp::now();
            for column in ["created_at", "updated_at"] {
                if !params.iter().any(|(c, _)| *c == column) {
                    params.push((column, Param::Timestamp(now)));
                }
            }
            if !set.contains(&"updated_at") {
                set.push("updated_at");
            }
        }
        // Sem nada a alterar, a chave recebe o próprio valor: o `RETURNING` devolve a linha.
        if set.is_empty() {
            set = conflict.clone();
        }
        // Na alteração, a trilha lista os campos do changeset que o `SET` grava.
        let updated: Vec<&'static str> =
            set.iter().copied().filter(|c| fields.contains(c) && !conflict.contains(c)).collect();
        let key: Vec<Param> =
            conflict.iter().filter_map(|k| params.iter().find(|(c, _)| c == k).map(|(_, v)| v.clone())).collect();
        let (columns, values): (Vec<&str>, Vec<Param>) = params.into_iter().unzip();
        let conn = exec.conn();
        let dialect = conn.dialect();
        let insert = sql::insert_values(dialect, table, &columns);
        let quoted = |list: &[&str]| list.iter().map(|c| sql::quote(c)).collect::<Vec<_>>().join(", ");
        let assignments: Vec<String> =
            set.iter().map(|c| format!("{} = excluded.{}", sql::quote(c), sql::quote(c))).collect();
        let mut returning = quoted(C::Record::COLUMNS);
        let audited = C::Record::AUDITED;
        // No PostgreSQL, a versão da linha que o `INSERT` acabou de criar tem `xmax = 0`; a que
        // o `DO UPDATE` criou tem o `xmax` da trava. Diz qual dos dois aconteceu no mesmo comando.
        if audited && dialect == crate::Dialect::Postgres {
            returning.push_str(&format!(", (\"xmax\" = 0) AS {}", sql::quote(INSERTED)));
        }
        let guard = tenant_guard.map_or_else(String::new, |column| {
            format!(" WHERE {}.{} = excluded.{}", sql::quote(table), sql::quote(column), sql::quote(column))
        });
        let text = format!(
            "{insert} ON CONFLICT ({}) DO UPDATE SET {}{guard} RETURNING {returning}",
            quoted(&conflict),
            assignments.join(", "),
        );
        if !audited {
            return run::<C>(conn, text, values).await;
        }
        let mut scope = crate::record::audit::Scoped::begin(conn).await?;
        let result = async {
            // No SQLite, a chave é procurada antes, na transação da auditoria: o SQLite serializa as
            // escritas, e um escritor que mudasse a linha no meio faz esta transação falhar
            // (`SQLITE_BUSY`) em vez de deixar a trilha errada.
            let existed = match dialect {
                crate::Dialect::Postgres => None,
                _ => Some(key_exists(scope.conn(), table, &conflict, key).await?),
            };
            let row = fetch::<C>(scope.conn(), text, values).await?;
            let record = C::Record::__decode(&row)?;
            let inserted = match existed {
                Some(existed) => !existed,
                None => row.get::<bool>(table, INSERTED)?,
            };
            let (action, columns) = if inserted {
                (crate::record::audit::AuditAction::Create, fields)
            } else {
                (crate::record::audit::AuditAction::Update, updated)
            };
            // Uma alteração que não grava nenhum campo não gera linha, como no `update`.
            if inserted || !columns.is_empty() {
                crate::record::audit::write(scope.conn(), table, record.id().get(), action, &columns).await?;
            }
            Ok(record)
        }
        .await;
        scope.finish(result).await
    }
}

/// Coluna extra do `RETURNING` no PostgreSQL com `#[record(audited)]`: `true` se o `upsert`
/// incluiu a linha.
const INSERTED: &str = "__rors_inserted";

async fn fetch<C: Changeset>(conn: Conn<'_>, text: String, values: Vec<Param>) -> Result<Row, DbError> {
    let table = C::Record::TABLE;
    let row = conn
        .fetch_optional(text, values)
        .await
        .map_err(|e| write_error(Write::Insert, table, C::__FIELDS, C::__ERRORS_ON, e))?;
    match (row, C::Record::TENANT) {
        (Some(row), _) => Ok(row),
        // O `WHERE` do tenant recusou a alteração: a chave é de outro tenant (ADR 0387).
        (None, Some(column)) => Err(DbError::TenantMismatch { table, column }),
        (None, None) => Err(DbError::driver(format!("upsert em `{table}`"), "o banco não devolveu a linha")),
    }
}

async fn run<C: Changeset>(conn: Conn<'_>, text: String, values: Vec<Param>) -> Result<C::Record, DbError> {
    C::Record::__decode(&fetch::<C>(conn, text, values).await?)
}

/// Se já existe a linha com a chave `key` nas colunas `conflict`. Uma chave com `NULL` nunca
/// conflita no `ON CONFLICT`, e `= NULL` nunca é verdadeiro: as duas respostas coincidem.
async fn key_exists(
    conn: Conn<'_>,
    table: &'static str,
    conflict: &[&'static str],
    key: Vec<Param>,
) -> Result<bool, DbError> {
    let filter: Vec<String> = conflict.iter().map(|c| format!("{} = ?", sql::quote(c))).collect();
    let text = format!("SELECT 1 FROM {} WHERE {} LIMIT 1", sql::quote(table), filter.join(" AND "));
    let found = conn.fetch_optional(text, key).await.map_err(|e| DbError::driver(format!("upsert em `{table}`"), e))?;
    Ok(found.is_some())
}
