//! Escopo de leitura por policy (ADR 0373): os registros que alguém pode ver, como filtro no SQL.

use crate::record::{QueryOf, Record};

/// A policy de um Record: diz, como filtro no SQL, quais registros de `R` um sujeito pode ler.
///
/// A decisão sobre uma ação continua sendo uma função que devolve `Decision`, aplicada com
/// `authorize!(..)?` (ADR 0025). O `scope` cobre o que uma função não cobre bem: listas e a
/// leitura de um registro pelo id, sem trazer do banco o que o sujeito não pode ver.
///
/// ```ignore
/// pub struct PostPolicy;
///
/// impl Policy<Post> for PostPolicy {
///     type Subject = User;
///
///     fn scope(user: &User, query: QueryOf<Post>) -> QueryOf<Post> {
///         if user.admin { query } else { query.filter(posts::author_id.eq(user.id.get())) }
///     }
/// }
///
/// // Na action: a lista e a leitura por id já filtradas.
/// let posts = Post::query().scoped::<PostPolicy>(&user).all(&db).await?;
/// let post = Post::query().scoped::<PostPolicy>(&user).find(id, &db).await?; // 404 se não pode ver
/// ```
///
/// O `scope` recebe uma consulta vazia e acrescenta o que restringe: filtros, o escopo de outra
/// policy (`query.scoped::<TenantPolicy>(&user.tenant)`) e `only_deleted()`. Ordem, limite,
/// trava e `with_deleted()` são ignorados: [`QueryOf::scoped`] guarda só a condição.
///
/// O escopo vale só para o Record `R`: o lado ligado de um `join`, o `with` e a navegação por
/// associação não passam pela policy do outro Record. Escritas em massa com escopo limitam as
/// linhas, não os valores novos: um `set` na coluna do escopo tira a linha dele.
pub trait Policy<R: Record> {
    /// Quem consulta: o usuário da sessão, o dono de um token de API, um tenant.
    type Subject: ?Sized;

    /// A consulta com os filtros que limitam o que `subject` pode ver.
    fn scope(subject: &Self::Subject, query: QueryOf<R>) -> QueryOf<R>;
}
