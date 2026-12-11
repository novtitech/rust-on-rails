//! Papéis e permissões (gerados por `rors generate rbac`, ADR 0380).
//!
//! - [`Perm`] lista as permissões do código. A chave de cada uma (`#[perm("roles.manage")]`) é o
//!   que fica gravado nos papéis: renomeie a variante à vontade, mas não mude a chave.
//! - Um papel (`roles`) tem permissões (`role_permissions`, pela chave), e uma conta tem papéis
//!   (`user_roles`). [`create_role`], [`set_role_permissions`] e [`assign_role`] gravam, [`revoke_role`] tira o papel;
//!   [`permissions_of`] lê o conjunto de uma conta numa consulta só.
//! - Sem cache: cada chamada de [`permissions_of`] vai ao banco, então um papel tirado deixa de
//!   valer na próxima requisição, em todas as instâncias. Leia uma vez por requisição.
//! - Numa action: `authorize!(permissions_of(user.id, &db).await?.require(Perm::RolesManage))?;`
//!   responde `403` sem dizer qual permissão faltou; o log diz.
//! - `GET /permissions` lista as permissões da conta logada, para a interface esconder o que ela
//!   não pode fazer. Esconder não protege: a action continua exigindo a permissão.
//! - Uma chave gravada que o `Perm` não tem mais não concede nada (aviso no log `rors.policy`).

use rors::prelude::*;
use rors::record::{Db, DbError, Executor, Tx};
use serde::Serialize;

use super::actions::current_user;
use super::records::UserId;

/// As permissões da aplicação. Acrescente uma variante por ação que precisa de permissão.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Permission)]
pub enum Perm {
    /// Criar papéis e atribuí-los às contas.
    #[perm("roles.manage")]
    RolesManage,
}

/// Um papel: um nome e as permissões dele.
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "roles", timestamps)]
pub struct Role {
    pub id: RoleId,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Papel novo, gravado por [`create_role`].
#[derive(Changeset)]
#[changeset(for = Role)]
pub struct NewRole {
    #[validate(not_blank, length(max = 100))]
    pub name: String,
}

/// Uma permissão de um papel, pela chave de [`Perm`].
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "role_permissions")]
pub struct RolePermission {
    pub id: RolePermissionId,
    pub role_id: RoleId,
    pub permission: String,
}

#[derive(Changeset)]
#[changeset(for = RolePermission)]
pub struct NewRolePermission {
    pub role_id: RoleId,
    pub permission: String,
}

/// Um papel de uma conta.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "user_roles")]
pub struct UserRole {
    pub id: UserRoleId,
    pub user_id: UserId,
    pub role_id: RoleId,
}

#[derive(Changeset)]
#[changeset(for = UserRole)]
pub struct NewUserRole {
    pub user_id: UserId,
    pub role_id: RoleId,
}

/// As permissões de uma conta: as de todos os papéis dela, numa consulta só.
///
/// # Errors
///
/// Os do banco.
pub async fn permissions_of(user_id: UserId, db: &Db) -> Result<Permissions<Perm>, DbError> {
    let roles = UserRole::query().filter(user_roles::user_id.eq(user_id));
    let granted =
        RolePermission::query().filter(role_permissions::role_id.in_query(roles, user_roles::role_id)).all(db).await?;
    Ok(Permissions::from_keys(granted.iter().map(|g| g.permission.as_str())))
}

/// Cria um papel com as permissões dadas, na transação.
///
/// # Errors
///
/// Os do banco; um nome repetido é `422` no campo `name`.
pub async fn create_role(name: &str, permissions: &[Perm], tx: &mut Tx) -> Result<Role, DbError> {
    let role = Role::create(NewRole { name: name.to_owned() }, &mut *tx).await?;
    for permission in permissions {
        let granted = NewRolePermission { role_id: role.id, permission: permission.key().to_owned() };
        RolePermission::create(granted, &mut *tx).await?;
    }
    Ok(role)
}

/// Troca as permissões de um papel pelas dadas, na transação: as que não estão na lista saem,
/// para todas as contas com o papel, a partir da próxima requisição. Uma permissão repetida na
/// lista conta uma vez.
///
/// # Errors
///
/// Os do banco.
pub async fn set_role_permissions(role_id: RoleId, permissions: &[Perm], tx: &mut Tx) -> Result<(), DbError> {
    RolePermission::query().filter(role_permissions::role_id.eq(role_id)).delete_all(&mut *tx).await?;
    let unique: Permissions<Perm> = permissions.iter().copied().collect();
    for permission in unique.iter() {
        let granted = NewRolePermission { role_id, permission: permission.key().to_owned() };
        RolePermission::create(granted, &mut *tx).await?;
    }
    Ok(())
}

/// Dá um papel a uma conta.
///
/// # Errors
///
/// Os do banco; a conta já com o papel é `422`.
pub async fn assign_role<'e>(user_id: UserId, role_id: RoleId, exec: impl Executor<'e>) -> Result<(), DbError> {
    UserRole::create(NewUserRole { user_id, role_id }, exec).await?;
    Ok(())
}

/// Tira um papel de uma conta. Vale na próxima requisição: as permissões não ficam em cache.
/// Devolve `false` se a conta não tinha o papel.
///
/// # Errors
///
/// Os do banco.
pub async fn revoke_role<'e>(user_id: UserId, role_id: RoleId, exec: impl Executor<'e>) -> Result<bool, DbError> {
    let removed = UserRole::query()
        .filter(user_roles::user_id.eq(user_id))
        .filter(user_roles::role_id.eq(role_id))
        .delete_all(exec)
        .await?;
    Ok(removed > 0)
}

/// As chaves das permissões da conta logada.
#[action(GET "/permissions", name = "accounts.permissions")]
pub async fn my_permissions(ctx: Ctx, session: Session) -> Result<Json<Vec<&'static str>>> {
    let user = current_user(&ctx, &session).await?;
    let permissions = permissions_of(user.id, &ctx.db()).await?;
    Ok(Json(permissions.iter().map(Permission::key).collect()))
}
