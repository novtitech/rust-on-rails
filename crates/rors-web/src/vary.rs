//! Cabeçalhos que um extrator leu e que, por isso, entram no `Vary` da resposta.

use axum::http::{HeaderMap, HeaderName, HeaderValue, header};

/// Mais nomes guardados por requisição: só extratores do framework os registram, então o
/// limite só protege contra um laço do próprio app.
pub(crate) const MAX_NAMES: usize = 16;

/// Acrescenta ao `Vary` os nomes que ainda não estão lá, sem repetir um `Vary` da action ou do
/// Bridge e sem mexer num `Vary: *`.
pub(crate) fn append_vary(headers: &mut HeaderMap, names: Vec<HeaderName>) {
    for name in names {
        let present = headers.get_all(header::VARY).iter().filter_map(|v| v.to_str().ok()).any(|v| {
            v.split(',').map(str::trim).any(|token| token == "*" || token.eq_ignore_ascii_case(name.as_str()))
        });
        if !present && let Ok(value) = HeaderValue::from_str(name.as_str()) {
            headers.append(header::VARY, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vary(headers: &HeaderMap) -> Vec<&str> {
        headers.get_all(header::VARY).iter().filter_map(|v| v.to_str().ok()).collect()
    }

    fn with_vary(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.append(header::VARY, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn appends_missing_names_and_respects_an_existing_vary() {
        let mut headers = with_vary("Cookie");
        append_vary(&mut headers, vec![header::ACCEPT_LANGUAGE]);
        assert_eq!(vary(&headers), ["Cookie", "accept-language"]);

        let mut already = with_vary("X-Inertia, Accept-Language");
        append_vary(&mut already, vec![header::ACCEPT_LANGUAGE]);
        assert_eq!(vary(&already), ["X-Inertia, Accept-Language"]);

        let mut star = with_vary("*");
        append_vary(&mut star, vec![header::ACCEPT_LANGUAGE]);
        assert_eq!(vary(&star), ["*"]);
    }
}
