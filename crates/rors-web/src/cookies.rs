//! Cookies da aplicação com padrões seguros (ADR 0173): o extrator [`Cookies`] lê, e
//! [`Cookie`] grava com `__Host-`, `Secure`, `HttpOnly` e `SameSite=Lax`.

use std::time::Duration;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponseParts, ResponseParts};

use crate::error::AppError;

/// Prefixo dos cookies da aplicação: exige `Secure` e `Path=/`, sem `Domain`, e assim um
/// subdomínio ou uma página sem HTTPS não consegue gravar um cookie com o mesmo nome.
const PREFIX: &str = "__Host-";
/// Maior nome aceito, sem o prefixo.
const MAX_NAME: usize = 64;
/// Maior valor aceito, já codificado.
const MAX_VALUE: usize = 3072;
/// Mais cookies lidos de uma requisição.
const MAX_COOKIES: usize = 64;

/// Os cookies da requisição.
///
/// [`Cookies::get`] lê os cookies da aplicação, gravados por [`Cookie`] com o prefixo `__Host-`:
/// `get("tema")` lê `__Host-tema` e nunca um `tema` sem prefixo, que qualquer subdomínio poderia
/// ter gravado. O valor volta decodificado. Para um cookie de terceiros, sem o prefixo, use
/// [`Cookies::get_unprefixed`].
///
/// ```ignore
/// #[action(GET "/tema", name = "theme.show")]
/// pub async fn show(cookies: Cookies) -> Json<Value> {
///     Json(json!({ "tema": cookies.get("tema").unwrap_or("claro") }))
/// }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cookies(Vec<(String, String)>);

impl Cookies {
    /// O valor do cookie da aplicação `name` (gravado como `__Host-<name>`), decodificado.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k.strip_prefix(PREFIX) == Some(name)).map(|(_, v)| v.as_str())
    }

    /// O valor do cookie `name` exatamente com esse nome, sem o prefixo `__Host-`: um cookie de
    /// terceiros, que qualquer subdomínio pode ter gravado. Não confie nele para decisões de
    /// segurança.
    pub fn get_unprefixed(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn parse<'a>(headers: impl Iterator<Item = &'a HeaderValue>) -> Self {
        let pairs = headers
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .map(|(k, v)| (k.to_owned(), decode(v.trim_matches('"'))))
            .take(MAX_COOKIES)
            .collect();
        Self(pairs)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Cookies {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::parse(parts.headers.get_all(header::COOKIE).iter()))
    }
}

/// `SameSite` do cookie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SameSite {
    Lax,
    Strict,
}

/// Um cookie da aplicação para a resposta, com padrões seguros.
///
/// `Cookie::new("tema", "escuro")?` grava `__Host-tema=escuro; Path=/; Secure; HttpOnly;
/// SameSite=Lax`, um cookie de sessão do navegador (some ao fechá-lo). O valor é codificado
/// (`%XX`) quando tem caracteres que um cookie não aceita, e [`Cookies::get`] o decodifica.
/// Na resposta, entra como parte: `Ok((Cookie::new("tema", tema)?, Json(..)))`.
///
/// O `Secure` vale também em desenvolvimento: os navegadores aceitam cookies `Secure` em
/// `http://localhost`.
///
/// ```ignore
/// #[action(POST "/tema/{nome}", name = "theme.update")]
/// pub async fn update(Path(nome): Path<String>) -> Result<(Cookie, NoContent)> {
///     Ok((Cookie::new("tema", &nome)?.max_age(Duration::from_secs(365 * 86_400)), NoContent))
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    name: String,
    value: String,
    max_age: Option<Duration>,
    http_only: bool,
    same_site: SameSite,
}

impl Cookie {
    /// O cookie `__Host-<name>` com `value`.
    ///
    /// # Errors
    ///
    /// `500` (`RORS-WEB-500`) se `name` não tiver de 1 a 64 letras ASCII, dígitos, `_` ou `-`,
    /// ou se o valor codificado passar de 3 KiB: é um erro do código da action, não do cliente.
    pub fn new(name: &str, value: &str) -> Result<Self, AppError> {
        let valid_name = !name.is_empty()
            && name.len() <= MAX_NAME
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !valid_name {
            return Err(AppError::internal(format!(
                "nome de cookie inválido `{name}`: use de 1 a {MAX_NAME} letras ASCII, dígitos, `_` ou `-`"
            )));
        }
        let value = encode(value);
        if value.len() > MAX_VALUE {
            return Err(AppError::internal(format!(
                "o valor do cookie `{name}` passa de {MAX_VALUE} bytes; guarde dados grandes na sessão ou no banco"
            )));
        }
        Ok(Self { name: format!("{PREFIX}{name}"), value, max_age: None, http_only: true, same_site: SameSite::Lax })
    }

    /// Apaga o cookie da aplicação `name` no navegador (`Max-Age=0`).
    ///
    /// # Errors
    ///
    /// Os mesmos de [`Cookie::new`].
    pub fn removal(name: &str) -> Result<Self, AppError> {
        Ok(Self::new(name, "")?.max_age(Duration::ZERO))
    }

    /// Por quanto tempo o navegador guarda o cookie (`Max-Age`); sem isto, até fechar.
    #[must_use]
    pub fn max_age(mut self, max_age: Duration) -> Self {
        self.max_age = Some(max_age);
        self
    }

    /// `SameSite=Strict`: o cookie não vai nem na navegação que chega de outro site.
    #[must_use]
    pub fn same_site_strict(mut self) -> Self {
        self.same_site = SameSite::Strict;
        self
    }

    /// Tira o `HttpOnly`: scripts da página passam a ler o cookie. Só para dados que um script
    /// injetado pode ver sem dano (uma preferência de tema), nunca para credenciais.
    #[must_use]
    pub fn readable_by_scripts(mut self) -> Self {
        self.http_only = false;
        self
    }

    /// O cabeçalho `Set-Cookie`.
    fn header(&self) -> String {
        let mut out = format!("{}={}; Path=/; Secure", self.name, self.value);
        if self.http_only {
            out.push_str("; HttpOnly");
        }
        out.push_str(match self.same_site {
            SameSite::Lax => "; SameSite=Lax",
            SameSite::Strict => "; SameSite=Strict",
        });
        if let Some(max_age) = self.max_age {
            out.push_str(&format!("; Max-Age={}", max_age.as_secs()));
        }
        out
    }
}

impl IntoResponseParts for Cookie {
    type Error = AppError;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        // Nome e valor já foram conferidos em `new`: só caracteres visíveis.
        let value =
            HeaderValue::try_from(self.header()).map_err(|_| AppError::internal("cabeçalho `Set-Cookie` inválido"))?;
        res.headers_mut().append(header::SET_COOKIE, value);
        Ok(res)
    }
}

/// Os bytes que um valor de cookie aceita (RFC 6265, `cookie-octet`), menos o `%` do escape.
fn plain(b: u8) -> bool {
    matches!(b, 0x21 | 0x23..=0x24 | 0x26..=0x2B | 0x2D..=0x3A | 0x3C..=0x5B | 0x5D..=0x7E)
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if plain(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Desfaz o `%XX`; um escape inválido fica como está.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_host_prefixed_secure_http_only_and_lax() {
        let c = Cookie::new("tema", "escuro").unwrap();
        assert_eq!(c.header(), "__Host-tema=escuro; Path=/; Secure; HttpOnly; SameSite=Lax");
        let c = Cookie::new("tema", "escuro")
            .unwrap()
            .max_age(Duration::from_secs(60))
            .same_site_strict()
            .readable_by_scripts();
        assert_eq!(c.header(), "__Host-tema=escuro; Path=/; Secure; SameSite=Strict; Max-Age=60");
        assert_eq!(
            Cookie::removal("tema").unwrap().header(),
            "__Host-tema=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"
        );
    }

    #[test]
    fn values_are_encoded_and_names_validated() {
        let c = Cookie::new("nome", "José; HttpOnly=0\r\nX: y").unwrap();
        assert!(
            !c.header().contains(';') || c.header().starts_with("__Host-nome=Jos%C3%A9%3B%20HttpOnly=0%0D%0AX:%20y;"),
            "{}",
            c.header()
        );
        let read = Cookies::parse([HeaderValue::try_from(c.header().split(';').next().unwrap()).unwrap()].iter());
        assert_eq!(read.get("nome"), Some("José; HttpOnly=0\r\nX: y"));
        for bad in ["", "com espaço", "a=b", "ç", &"x".repeat(65)] {
            assert!(Cookie::new(bad, "v").is_err(), "{bad}");
        }
        assert!(Cookie::new("grande", &"x".repeat(MAX_VALUE + 1)).is_err());
    }

    #[test]
    fn get_reads_only_the_prefixed_cookie() {
        let header = HeaderValue::from_static("tema=forjado; __Host-tema=escuro; _ga=GA1.2");
        let cookies = Cookies::parse([header].iter());
        assert_eq!(cookies.get("tema"), Some("escuro"));
        assert_eq!(cookies.get_unprefixed("tema"), Some("forjado"));
        assert_eq!(cookies.get_unprefixed("_ga"), Some("GA1.2"));
        assert_eq!(cookies.get("_ga"), None);
        let many = (0..100).map(|i| format!("c{i}=1")).collect::<Vec<_>>().join("; ");
        let cookies = Cookies::parse([HeaderValue::try_from(many).unwrap()].iter());
        assert_eq!(cookies.0.len(), MAX_COOKIES);
    }
}
