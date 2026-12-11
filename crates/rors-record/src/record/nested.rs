//! Gravação de um changeset com os changesets de dentro num passo só: `create_nested` (ADR 0162)
//! e `update_nested` (ADR 0210).

use std::future::Future;
use std::pin::Pin;

use super::exec::{Conn, Executor};
use super::query::{Expr, query};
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

    /// A tabela de dentro e a coluna da chave: dois campos sobre o mesmo par são apagados uma
    /// vez só, antes de qualquer inclusão.
    fn target(&self) -> (&'static str, &'static str);

    /// Apaga as linhas de `parent` (só as dele, pela chave).
    fn clear<'c>(&self, parent: i64, conn: Conn<'c>) -> WriteFuture<'c>;
}

/// Os changesets de um campo, a coluna da chave estrangeira e como preenchê-la em cada um.
struct Rows<C> {
    field: &'static str,
    items: Vec<C>,
    foreign_key: &'static str,
    set_parent: fn(&mut C, i64),
}

/// O campo `field` de um changeset, com o valor dele (um changeset, `Option` ou `Vec`) e a
/// coluna `foreign_key` que o liga ao de fora, para o `__into_nested` do `#[derive(Changeset)]`.
#[doc(hidden)]
pub fn nested_rows<N>(
    field: &'static str,
    value: N,
    foreign_key: &'static str,
    set_parent: fn(&mut N::Item, i64),
) -> Box<dyn WriteNested>
where
    N: Nested,
    N::Item: 'static,
{
    Box::new(Rows { field, items: value.__into_items(), foreign_key, set_parent })
}

impl<C: Changeset + 'static> Rows<C> {
    async fn insert(self, parent: i64, mut conn: Conn<'_>) -> Result<(), DbError> {
        let Rows { field, items, set_parent, .. } = self;
        // Um changeset de dentro com os próprios campos `nested` (ADR 0273) é gravado um a um,
        // para que os dele recebam a chave dele; os demais vão juntos, num `INSERT` só.
        let mut leaves = Vec::new();
        let mut trees = Vec::new();
        for mut item in items {
            set_parent(&mut item, parent);
            match item.__into_nested_parts() {
                Ok(parts) => trees.push(parts),
                Err(item) => leaves.push(item),
            }
        }
        if !leaves.is_empty() {
            // Já preparados com o de fora: o `prepare` não roda de novo.
            ops::insert_prepared(leaves, conn.reborrow()).await.map_err(|e| prefixed(e, field))?;
        }
        for (params, nested) in trees {
            write_all::<C>(params, nested, conn.reborrow()).await.map_err(|e| prefixed(e, field))?;
        }
        Ok(())
    }
}

impl<C: Changeset + 'static> WriteNested for Rows<C> {
    fn write<'c>(self: Box<Self>, parent: i64, conn: Conn<'c>) -> WriteFuture<'c> {
        Box::pin(async move { self.insert(parent, conn).await })
    }

    fn target(&self) -> (&'static str, &'static str) {
        (<C::Record as super::Record>::TABLE, self.foreign_key)
    }

    fn clear<'c>(&self, parent: i64, conn: Conn<'c>) -> WriteFuture<'c> {
        // Só as linhas deste de fora: o filtro pela chave vem daqui, nunca do formulário.
        // Num Record com soft delete, as antigas são marcadas, como no `delete_all`.
        let (field, foreign_key) = (self.field, self.foreign_key);
        Box::pin(async move {
            query::<C::Record>()
                .filter(Expr::key_eq(foreign_key, Param::I64(parent)))
                .delete_all(conn)
                .await
                .map(drop)
                .map_err(|e| prefixed(e, field))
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

/// Como o [`create_nested`], mas altera a linha `id` e troca os de dentro dela pelos do
/// changeset, na mesma transação.
pub(crate) async fn update_nested<'e, C: WritesNested>(
    id: super::Id<C::Record>,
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
            let out = replace_all::<C>(id, params, nested, Conn::Sqlite(&mut tx)).await?;
            tx.commit().await.map_err(|e| DbError::driver("confirmação da transação", e))?;
            Ok(out)
        }
        #[cfg(feature = "postgres")]
        Conn::PgPool(pool) => {
            let mut tx = pool.begin().await.map_err(|e| DbError::driver("início da transação", e))?;
            let out = replace_all::<C>(id, params, nested, Conn::Postgres(&mut tx)).await?;
            tx.commit().await.map_err(|e| DbError::driver("confirmação da transação", e))?;
            Ok(out)
        }
        conn => replace_all::<C>(id, params, nested, conn).await,
    }
}

async fn replace_all<C: Changeset>(
    id: super::Id<C::Record>,
    params: Vec<(&'static str, Param)>,
    nested: Vec<Box<dyn WriteNested>>,
    mut conn: Conn<'_>,
) -> Result<C::Record, DbError> {
    // O de fora primeiro: se a linha não existe mais (`RORS-DB-012`), para aqui.
    let columns: Vec<&'static str> = params.iter().map(|(c, _)| *c).collect();
    let record = ops::update_params::<C>(id, params, conn.reborrow()).await?;
    if <C::Record as super::Record>::AUDITED && !columns.is_empty() {
        let table = <C::Record as super::Record>::TABLE;
        super::audit::write(conn.reborrow(), table, id.get(), super::audit::AuditAction::Update, &columns).await?;
    }
    // Primeiro apaga, depois inclui: dois campos sobre a mesma tabela e chave (como `posts` e
    // `pinned`) não apagam o que o outro acabou de incluir. Cada par é apagado uma vez só.
    let mut cleared = Vec::new();
    for field in &nested {
        let target = field.target();
        if !cleared.contains(&target) {
            field.clear(id.get(), conn.reborrow()).await?;
            cleared.push(target);
        }
    }
    for field in nested {
        field.write(id.get(), conn.reborrow()).await?;
    }
    Ok(record)
}

async fn write_all<C: Changeset>(
    params: Vec<(&'static str, Param)>,
    nested: Vec<Box<dyn WriteNested>>,
    mut conn: Conn<'_>,
) -> Result<C::Record, DbError> {
    use super::Record as _;
    let columns: Vec<&'static str> = params.iter().map(|(c, _)| *c).collect();
    let record = ops::insert_params::<C>(params, conn.reborrow()).await?;
    let parent = record.id().get();
    if C::Record::AUDITED {
        let action = super::audit::AuditAction::Create;
        super::audit::write(conn.reborrow(), C::Record::TABLE, parent, action, &columns).await?;
    }
    for field in nested {
        field.write(parent, conn.reborrow()).await?;
    }
    Ok(record)
}
