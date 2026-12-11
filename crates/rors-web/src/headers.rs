//! O extrator `Headers` (ADR 0184): os cabeçalhos da requisição como texto, sem expor
//! credenciais no `Debug`.

use std::convert::Infallible;
use std::fmt;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName};

/// Os cabeçalhos da requisição, lidos como texto.
///
/// [`Headers::get`] dá o primeiro valor de um cabeçalho, sem diferenciar maiúsculas no nome;
/// um valor com bytes fora do ASCII visível conta como ausente, e um nome inválido também.
/// [`Headers::get_all`] dá todos os valores, na ordem em que chegaram. O `Debug` mostra os
/// nomes, mas esconde o valor dos cabeçalhos de credenciais (`Authorization`,
/// `Proxy-Authorization`, `Cookie` e `X-Api-Key`), para que um `{:?}` num log não vaze um
/// token. O extrator nunca recusa a requisição.
///
/// ```ignore
/// #[action(GET "/eco", name = "eco")]
/// pub async fn eco(headers: Headers) -> String {
///     headers.get("user-agent").unwrap_or("desconhecido").to_owned()
/// }
/// ```
#[derive(Clone, Default)]
pub struct Headers(HeaderMap);

impl Headers {
    /// O primeiro valor do cabeçalho `name`, se for texto ASCII visível.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(|value| value.to_str().ok())
    }

    /// Todos os valores do cabeçalho `name` que são texto ASCII visível, na ordem de chegada.
    pub fn get_all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.0.get_all(name).into_iter().filter_map(|value| value.to_str().ok())
    }

    /// Se a requisição trouxe o cabeçalho `name`, com qualquer valor.
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (name, value) in &self.0 {
            if is_secret_header(name) {
                map.entry(&name.as_str(), &"[oculto]");
            } else {
                map.entry(&name.as_str(), &value);
            }
        }
        map.finish()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Headers {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.headers.clone()))
    }
}

/// Cabeçalhos que carregam credenciais: não aparecem no `Debug` de [`Headers`] nem, numa
/// chave `header:` do limitador, em claro.
pub(crate) fn is_secret_header(name: &HeaderName) -> bool {
    matches!(name.as_str(), "authorization" | "proxy-authorization" | "cookie" | "x-api-key")
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &'static [u8])]) -> Headers {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_bytes(value).expect("valor de teste"));
        }
        Headers(map)
    }

    #[test]
    fn values_are_read_as_text_and_names_ignore_case() {
        let h = headers(&[("x-tag", b"a"), ("x-tag", b"b"), ("x-bin", b"caf\xc3\xa9")]);
        assert_eq!(h.get("X-Tag"), Some("a"));
        assert_eq!(h.get_all("x-tag").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(h.get("x-bin"), None, "fora do ASCII visível conta como ausente");
        assert!(h.contains("x-bin"));
        assert_eq!(h.get("nome inválido"), None);
        assert!(!h.contains("nome inválido"));
    }

    #[test]
    fn debug_hides_credentials() {
        let h = headers(&[
            ("authorization", b"Bearer segredo-1"),
            ("cookie", b"__Host-sessao=segredo-2"),
            ("x-api-key", b"segredo-3"),
            ("proxy-authorization", b"Basic segredo-4"),
            ("user-agent", b"teste/1.0"),
        ]);
        let shown = format!("{h:?}");
        assert!(!shown.contains("segredo"), "{shown}");
        assert!(shown.contains("\"authorization\": \"[oculto]\""), "{shown}");
        assert!(shown.contains("teste/1.0"), "{shown}");
    }
}
