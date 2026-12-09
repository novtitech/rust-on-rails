//! Gravação de um changeset com os changesets de dentro num passo só (ADR 0162).

use std::future::Future;
use std::pin::Pin;

use super::exec::{Conn, Executor};
use super::validate::{self, Nested};
use super::{Changeset, Param, ops};
use crate::error::DbError;

/// Futuro da gravação dos changesets de um campo `nested`, preso à conexão emprestada.
#[doc(hidden)]
pub type WriteFuture<'c> = Pin<Box<dyn Future<Output = Result<(), DbError>> + Send + 'c>>;

/// As colunas do changeset de fora e os campos de dentro, à espera da chave dele.
#[doc(hidden)]
pub type NestedParts = (Vec<(&'static str, Param)>, Vec<Box<dyn WriteNested>>);

/// Um campo `#[changeset(nested(foreign_key = ..))]` pronto para gravar: os changesets de dentro,
/// já preparados e validados, à espera da chave do de fora.
#[doc(hidden)]
pub trait WriteNested: Send {
    /// Preenche a chave com `parent` e inclui as linhas na conexão dada.
    fn write<'c>(self: Box<Self>, parent: i64, conn: Conn<'c>) -> WriteFuture<'c>;
}

/// Os changesets de um campo e como preencher a chave estrangeira em cada um.
struct Rows<C> {
    field: &'static str,
    items: Vec<C>,
    set_parent: fn(&mut C, i64),
}

/// O campo `field` de um changeset, com o valor dele (um changeset, `Option` ou `Vec`), para o
/// `__into_nested` gerado pelo `#[derive(Changeset)]`.
#[doc(hidden)]
pub fn nested_rows<N>(field: &'static str, value: N, set_parent: fn(&mut N::Item, i64)) -> Box<dyn WriteNested>
where
    N: Nested,
    N::Item: 'static,
{
    Box::new(Rows { field, items: value.__into_items(), set_parent })
}

impl<C: Changeset + 'static> WriteNested for Rows<C> {
    fn write<'c>(self: Box<Self>, parent: i64, conn: Conn<'c>) -> WriteFuture<'c> {
        Box::pin(async move {
            let Rows { field, mut items, set_parent } = *self;
            for item in &mut items {
                set_parent(item, parent);
            }
            // Já preparados com o de fora: o `prepare` não roda de novo.
            ops::insert_prepared(items, conn).await.map(drop).map_err(|e| prefixed(e, field))
        })
    }
}

/// Erros de validação dos de dentro (ex.: coluna única) com o nome do campo na frente.
fn prefixed(error: DbError, field: &str) -> DbError {
    match error {
        DbError::Validation(class) => {
            let mut errors = rors_core::FieldErrors::new();
            for (key, messages) in class.fields {
                errors.insert(format!("{field}.{key}"), messages);
            }
            validate::validation_error(errors)
        }
        other => other,
    }
}

/// Changeset que grava os changesets de dentro no mesmo passo (`Record::create_nested`).
///
/// Implementado pelo `#[derive(Changeset)]` quando todo campo `#[changeset(nested(..))]`
/// declara a `foreign_key` que liga os de dentro ao de fora.
#[diagnostic::on_unimplemented(
    message = "`{Self}` não grava os changesets de dentro num passo só",
    label = "declare `#[changeset(nested(foreign_key = <coluna>))]` em cada campo `nested` de `{Self}`"
)]
pub trait WritesNested: Changeset {
    /// As colunas do de fora e os campos de dentro, separados.
    #[doc(hidden)]
    fn __into_nested(self) -> NestedParts;
}

/// `prepare` e `validate` no conjunto; depois o de fora e os de dentro, com a chave dele, numa
/// transação (aberta aqui quando `exec` é o pool).
pub(crate) async fn create_nested<'e, C: WritesNested>(
    mut changeset: C,
    exec: impl Executor<'e>,
) -> Result<C::Record, DbError> {
    changeset.__prepare();
    changeset.validate()?;
    let (params, nested) = changeset.__into_nested();
    match exec.conn() {
        #[cfg(feature = "sqlite")]
        Conn::SqlitePool(pool) => {
            let mut tx = pool.begin().await.map_err(|e| DbError::driver("início da transação", e))?;
            let out = write_all::<C>(params, nested, Conn::Sqlite(&mut tx)).await?;
            tx.commit().await.map_err(|e| DbError::driver("confirmação da transação", e))?;
            Ok(out)
        }
        #[cfg(feature = "postgres")]
        Conn::PgPool(pool) => {
            let mut tx = pool.begin().await.map_err(|e| DbError::driver("início da transação", e))?;
            let out = write_all::<C>(params, nested, Conn::Postgres(&mut tx)).await?;
            tx.commit().await.map_err(|e| DbError::driver("confirmação da transação", e))?;
            Ok(out)
        }
        conn => write_all::<C>(params, nested, conn).await,
    }
}

async fn write_all<C: Changeset>(
    params: Vec<(&'static str, Param)>,
    nested: Vec<Box<dyn WriteNested>>,
    mut conn: Conn<'_>,
) -> Result<C::Record, DbError> {
    use super::Record as _;
    let record = ops::insert_params::<C>(params, conn.reborrow()).await?;
    let parent = record.id().get();
    for field in nested {
        field.write(parent, conn.reborrow()).await?;
    }
    Ok(record)
}
