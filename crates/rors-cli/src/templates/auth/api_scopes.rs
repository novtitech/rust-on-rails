//! Escopos dos tokens de API (gerados por `rors generate api-tokens`, ADRs 0189, 0208 e 0386).
//!
//! - [`ApiScope`]: `read` só passa nas actions que pedem `ApiScope::Read`; `write` passa nas duas.
//! - [`ApiScope::on`]: a action diz o seu recurso (`ApiScope::Read.on("products")`), e um token
//!   restrito a recursos só passa se o recurso estiver na lista dele. Um token restrito não passa
//!   numa action que não diz o recurso: falha fechada.
//! - [`ApiAccess::action`]: a action diz o nome da rota (`.action("api.v1.products.index")`), e um
//!   token restrito a actions só passa nas que estão na lista dele. Também falha fechada.

use rors::prelude::*;
use serde::{Deserialize, Serialize};

/// O que um token pode fazer (ADR 0189). `Write` inclui a leitura.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, DbEnum)]
#[serde(rename_all = "snake_case")]
pub enum ApiScope {
    /// Só as actions de leitura (`GET`).
    Read,
    /// Leitura e escrita.
    Write,
}

/// O que uma action exige do token: o escopo e, com [`ApiScope::on`], o recurso (ADR 0208).
/// `ApiScope::Read` sozinho vale como um `ApiAccess` sem recurso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiAccess {
    pub(super) scope: ApiScope,
    pub(super) resource: Option<&'static str>,
    pub(super) action: Option<&'static str>,
}

impl ApiAccess {
    /// O nome da rota da action (`"api.v1.products.index"`, ADR 0386): um token restrito a
    /// actions só passa se o nome estiver na lista dele.
    pub const fn action(mut self, name: &'static str) -> Self {
        self.action = Some(name);
        self
    }
}

impl ApiScope {
    /// O escopo sobre o recurso `resource` (o nome da tabela, como `"products"`): um token
    /// restrito a recursos só passa se `resource` estiver na lista dele.
    pub const fn on(self, resource: &'static str) -> ApiAccess {
        ApiAccess { scope: self, resource: Some(resource), action: None }
    }
}

impl From<ApiScope> for ApiAccess {
    fn from(scope: ApiScope) -> Self {
        Self { scope, resource: None, action: None }
    }
}

/// Recursos por token, e o tamanho de cada nome.
const MAX_RESOURCES: usize = 20;
const MAX_RESOURCE_LEN: usize = 64;

/// Se um token com os recursos `allowed` (`None`: todos) passa numa action do recurso `needs`.
/// Falha fechada: um token restrito não passa numa action que não diz o seu recurso.
pub(super) fn reaches(allowed: Option<&str>, needs: Option<&str>) -> Result<()> {
    let Some(allowed) = allowed else { return Ok(()) };
    let Some(resource) = needs else {
        return Err(AppError::forbidden(
            "O token é restrito a alguns recursos, e esta action não declara o dela; use um token sem `resources`.",
        ));
    };
    if allowed.split(',').any(|a| a == resource) {
        Ok(())
    } else {
        Err(AppError::forbidden(format!(
            "O token não alcança `{resource}`; crie um token com `\"resources\"` incluindo `{resource}`."
        )))
    }
}

/// Os nomes de `resources`, conferidos, sem repetição e em ordem; `None` é todos os recursos.
pub(super) fn resources(list: Option<Vec<String>>) -> Result<Option<String>> {
    let Some(list) = list else { return Ok(None) };
    let valid = |r: &String| {
        (1..=MAX_RESOURCE_LEN).contains(&r.len())
            && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    Validation::new()
        .check("resources", !list.is_empty(), "use pelo menos um recurso, ou tire o campo para alcançar todos")
        .check("resources", list.len() <= MAX_RESOURCES, "use até 20 recursos")
        .check("resources", list.iter().all(valid), "use nomes de tabela: letras minúsculas, dígitos e `_`, até 64")
        .finish()?;
    let mut list = list;
    list.sort();
    list.dedup();
    Ok(Some(list.join(",")))
}

/// Actions por token, e o tamanho de cada nome de rota.
const MAX_ACTIONS: usize = 50;
const MAX_ACTION_LEN: usize = 100;

/// Se um token com as actions `allowed` (`None`: todas) passa na action de nome `needs`.
/// Falha fechada: um token restrito não passa numa action que não diz o seu nome.
pub(super) fn performs(allowed: Option<&str>, needs: Option<&str>) -> Result<()> {
    let Some(allowed) = allowed else { return Ok(()) };
    let Some(action) = needs else {
        return Err(AppError::forbidden(
            "O token é restrito a algumas actions, e esta não declara o seu nome; use um token sem `actions`.",
        ));
    };
    if allowed.split(',').any(|a| a == action) {
        Ok(())
    } else {
        Err(AppError::forbidden(format!(
            "O token não alcança a action `{action}`; crie um token com `\"actions\"` incluindo `{action}`."
        )))
    }
}

/// Os nomes de rota de `actions`, conferidos, sem repetição e em ordem; `None` é todas.
pub(super) fn actions(list: Option<Vec<String>>) -> Result<Option<String>> {
    let Some(list) = list else { return Ok(None) };
    // `api.v1.products.index`: dois ou mais segmentos de minúsculas, dígitos e `_`.
    let valid = |a: &String| {
        a.len() <= MAX_ACTION_LEN
            && a.split('.').count() >= 2
            && a.split('.').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    };
    Validation::new()
        .check("actions", !list.is_empty(), "use pelo menos uma action, ou tire o campo para alcançar todas")
        .check("actions", list.len() <= MAX_ACTIONS, "use até 50 actions")
        .check("actions", list.iter().all(valid), "use nomes de rota como `api.v1.products.index`, até 100 caracteres")
        .finish()?;
    let mut list = list;
    list.sort();
    list.dedup();
    Ok(Some(list.join(",")))
}

/// `resources` (e `actions`) como lista no JSON (`["orders", "products"]`), ou `null` para todos.
pub(super) fn resources_list<S: serde::Serializer>(value: &Option<String>, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    match value {
        Some(list) => serializer.collect_seq(list.split(',')),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::{actions, performs, reaches};

    #[test]
    fn a_restricted_token_reaches_only_the_resources_it_lists() {
        assert!(reaches(None, None).is_ok(), "sem restrição, toda action");
        assert!(reaches(None, Some("products")).is_ok());
        assert!(reaches(Some("orders,products"), Some("products")).is_ok());
        assert!(reaches(Some("orders,products"), Some("users")).is_err());
        assert!(reaches(Some("orders"), Some("order")).is_err(), "nome inteiro, não prefixo");
        assert!(reaches(Some("products"), None).is_err(), "action sem recurso: falha fechada");
    }

    #[test]
    fn a_token_restricted_to_actions_reaches_only_those_it_lists() {
        assert!(performs(None, None).is_ok(), "sem restrição, toda action");
        assert!(performs(Some("api.v1.products.index"), Some("api.v1.products.index")).is_ok());
        assert!(performs(Some("api.v1.products.index"), Some("api.v1.products.delete")).is_err());
        assert!(performs(Some("api.v1.products.index"), Some("api.v1.products")).is_err(), "nome inteiro");
        assert!(performs(Some("api.v1.products.index"), None).is_err(), "action sem nome: falha fechada");

        let names = |list: &[&str]| actions(Some(list.iter().map(|s| (*s).to_owned()).collect()));
        assert_eq!(names(&["b.x", "a.y", "b.x"]).ok().flatten().as_deref(), Some("a.y,b.x"));
        assert_eq!(actions(None).ok().flatten(), None);
        for bad in [&[][..], &["products"], &["a..b"], &["A.b"], &["a.b,c.d"], &[".a"]] {
            assert!(names(bad).is_err(), "{bad:?}");
        }
        assert!(names(&[&"a.".repeat(60)]).is_err(), "longo demais");
    }
}
