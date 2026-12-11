//! `Record::upsert(changeset)`: inclui ou, se a chave já existe, altera num só comando
//! (`INSERT … ON CONFLICT … DO UPDATE`, ADR 0088).

use std::fmt;

use crate::error::DbError;
use crate::record::exec::Executor;
use crate::record::query::TypedColumn;
use crate::record::value::Param;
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
        crate::record::ops::dual_params::<C::Record>(&mut params);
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
        let (columns, values): (Vec<&str>, Vec<Param>) = params.into_iter().unzip();
        let conn = exec.conn();
        let insert = sql::insert_values(conn.dialect(), table, &columns);
        let quoted = |list: &[&str]| list.iter().map(|c| sql::quote(c)).collect::<Vec<_>>().join(", ");
        let assignments: Vec<String> =
            set.iter().map(|c| format!("{} = excluded.{}", sql::quote(c), sql::quote(c))).collect();
        let text = format!(
            "{insert} ON CONFLICT ({}) DO UPDATE SET {} RETURNING {}",
            quoted(&conflict),
            assignments.join(", "),
            quoted(C::Record::COLUMNS)
        );
        let row = conn
            .fetch_optional(text, values)
            .await
            .map_err(|e| write_error(Write::Insert, table, C::__FIELDS, C::__ERRORS_ON, e))?;
        let row = row.ok_or_else(|| DbError::driver(format!("upsert em `{table}`"), "o banco não devolveu a linha"))?;
        C::Record::__decode(&row)
    }
}
