//! Organizações e o tenant da requisição (gerados por `rors generate tenant`, ADR 0404).
//!
//! - Cada organização tem um `slug` único, o subdomínio dela: `acme.loja.com` com
//!   `app.url = "https://loja.com"` (`acme.localhost:3000` em desenvolvimento).
//! - Uma conta participa de uma organização por um vínculo em `memberships`.
//!   [`create_organization`] cria a organização com quem a criou como membro;
//!   [`add_member`] e [`remove_member`] mudam os membros.
//! - [`OrganizationTenant`] resolve o tenant de cada requisição pelo subdomínio
//!   (`rors::tenant_subdomain`):
//!   - sem subdomínio ou sem login, a requisição não tem tenant, e as páginas públicas e o login
//!     funcionam;
//!   - com login, só um membro entra no tenant;
//!   - quem não é membro e o subdomínio que não existe recebem o mesmo `404`, sem revelar quais
//!     organizações existem.
//! - Um Record com `#[record(tenant = "organization_id")]` só é lido e gravado no tenant da
//!   requisição. Fora dele (sem tenant), a operação falha (`RORS-DB-044`), em vez de vazar dados
//!   de outra organização.
//! - O cookie de sessão (`__Host-`) fica preso ao host: o login vale no subdomínio em que foi
//!   feito.

use rors::axum::extract::FromRequestParts;
use rors::axum::http::request::Parts;
use rors::prelude::*;
use rors::record::{DbError, Executor, Tx};
use serde::Serialize;

use super::records::{User, UserId};

/// Uma organização: o tenant dos Records com `#[record(tenant = "organization_id")]`.
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "organizations", timestamps)]
pub struct Organization {
    pub id: OrganizationId,
    pub name: String,
    /// O subdomínio: de 1 a 63 letras minúsculas, dígitos e `-`, sem `-` nas pontas.
    pub slug: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Organização nova, gravada por [`create_organization`].
#[derive(Changeset)]
#[changeset(for = Organization)]
pub struct NewOrganization {
    #[validate(not_blank, length(max = 100))]
    pub name: String,
    #[validate(length(min = 1, max = 63), custom = valid_slug)]
    pub slug: String,
}

/// O slug vira o subdomínio: só o que `rors::tenant_subdomain` aceita.
fn valid_slug(slug: &str) -> Result<(), String> {
    let allowed = slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if allowed && !slug.starts_with('-') && !slug.ends_with('-') {
        Ok(())
    } else {
        Err("use letras minúsculas, dígitos e `-`, sem `-` no começo nem no fim".into())
    }
}

/// O vínculo de uma conta com uma organização.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "memberships")]
pub struct Membership {
    pub id: MembershipId,
    pub user_id: UserId,
    pub organization_id: OrganizationId,
}

#[derive(Changeset)]
#[changeset(for = Membership)]
pub struct NewMembership {
    pub user_id: UserId,
    pub organization_id: OrganizationId,
}

/// Cria a organização com `owner` como o primeiro membro, na transação.
///
/// # Errors
///
/// Os do banco; um slug repetido ou inválido é `422` no campo `slug`.
pub async fn create_organization(name: &str, slug: &str, owner: UserId, tx: &mut Tx) -> Result<Organization, DbError> {
    let organization =
        Organization::create(NewOrganization { name: name.to_owned(), slug: slug.to_owned() }, &mut *tx).await?;
    add_member(organization.id, owner, &mut *tx).await?;
    Ok(organization)
}

/// Põe uma conta na organização.
///
/// # Errors
///
/// Os do banco; a conta que já é membro é `422`.
pub async fn add_member<'e>(
    organization_id: OrganizationId,
    user_id: UserId,
    exec: impl Executor<'e>,
) -> Result<(), DbError> {
    Membership::create(NewMembership { user_id, organization_id }, exec).await?;
    Ok(())
}

/// Tira uma conta da organização. Vale na próxima requisição. Devolve `false` se ela não era
/// membro.
///
/// # Errors
///
/// Os do banco.
pub async fn remove_member<'e>(
    organization_id: OrganizationId,
    user_id: UserId,
    exec: impl Executor<'e>,
) -> Result<bool, DbError> {
    let removed = Membership::query()
        .filter(memberships::organization_id.eq(organization_id))
        .filter(memberships::user_id.eq(user_id))
        .delete_all(exec)
        .await?;
    Ok(removed > 0)
}

/// O tenant da requisição pelo subdomínio, só para os membros. Ligado em `App::builder()` com
/// `.tenant::<features::accounts::OrganizationTenant>()`.
#[derive(Debug)]
pub struct OrganizationTenant;

impl ResolveTenant for OrganizationTenant {
    async fn resolve(ctx: &Ctx, parts: &mut Parts) -> Result<Option<i64>> {
        let Some(slug) = rors::tenant_subdomain(ctx, parts)? else {
            return Ok(None);
        };
        // O mesmo usuário que a action recebe em `Current<User>`, lido uma vez por requisição.
        let MaybeCurrent(user) = MaybeCurrent::<User>::from_request_parts(parts, ctx).await?;
        let Some(user) = user else {
            return Ok(None);
        };
        let db = ctx.db();
        let organization = Organization::query().filter(organizations::slug.eq(slug)).first(&db).await?;
        let not_found = || AppError::not_found("Organização não encontrada.");
        let organization = organization.ok_or_else(not_found)?;
        let member = Membership::query()
            .filter(memberships::organization_id.eq(organization.id))
            .filter(memberships::user_id.eq(user.id))
            .count(&db)
            .await?;
        if member == 0 {
            return Err(not_found());
        }
        Ok(Some(organization.id.get()))
    }
}

/// A organização da requisição: a do subdomínio, para quem é membro dela.
#[action(GET "/organization", name = "accounts.organization")]
pub async fn current_organization(ctx: Ctx, Current(_user): Current<User>) -> Result<Json<Organization>> {
    let rors::record::tenant::TenantScope::One(id) = rors::record::tenant::current() else {
        return Err(AppError::not_found("Nenhuma organização neste endereço."));
    };
    let organization =
        Organization::query().filter(organizations::id.eq(OrganizationId::new(id))).first(&ctx.db()).await?;
    organization.map(Json).ok_or_else(|| AppError::not_found("Organização não encontrada."))
}
