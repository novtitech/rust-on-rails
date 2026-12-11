//! Escopos dos tokens de API (gerados por `rors generate api-tokens`, ADR 0189 e ADR 0208).
//!
//! - [`ApiScope`]: `read` só passa nas actions que pedem `ApiScope::Read`; `write` passa nas duas.
//! - [`ApiScope::on`]: a action diz o seu recurso (`ApiScope::Read.on("products")`), e um token
//!   restrito a recursos só passa se o recurso estiver na lista dele. Um token restrito não passa
//!   numa action que não diz o recurso: falha fechada.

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
}

impl ApiScope {
    /// O escopo sobre o recurso `resource` (o nome da tabela, como `"products"`): um token
    /// restrito a recursos só passa se `resource` estiver na lista dele.
    pub const fn on(self, resource: &'static str) -> ApiAccess {
        ApiAccess { scope: self, resource: Some(resource) }
    }
}

impl From<ApiScope> for ApiAccess {
    fn from(scope: ApiScope) -> Self {
        Self { scope, resource: None }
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

/// `resources` como lista no JSON (`["orders", "products"]`), ou `null` para todos.
pub(super) fn resources_list<S: serde::Serializer>(value: &Option<String>, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    match value {
        Some(list) => serializer.collect_seq(list.split(',')),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::reaches;

    #[test]
    fn a_restricted_token_reaches_only_the_resources_it_lists() {
        assert!(reaches(None, None).is_ok(), "sem restrição, toda action");
        assert!(reaches(None, Some("products")).is_ok());
        assert!(reaches(Some("orders,products"), Some("products")).is_ok());
        assert!(reaches(Some("orders,products"), Some("users")).is_err());
        assert!(reaches(Some("orders"), Some("order")).is_err(), "nome inteiro, não prefixo");
        assert!(reaches(Some("products"), None).is_err(), "action sem recurso: falha fechada");
    }
}
