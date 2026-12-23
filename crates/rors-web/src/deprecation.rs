//! Cabeçalhos `Deprecation`, `Sunset` e `Link` nos prefixos de `[[web.deprecations]]` (ADR 0164)
//! e nas actions de `#[action(.., deprecated = "…")]` (ADR 0334).

use axum::http::{HeaderMap, HeaderValue, header};
use rors_core::config::Deprecation;

use crate::action::{RouteDeprecation, RouteInfo};

/// Os prefixos depreciados, com os cabeçalhos já montados no boot.
#[derive(Debug, Clone, Default)]
pub(crate) struct Deprecations {
    /// Do prefixo mais longo ao mais curto: o primeiro que casa vale.
    rules: Vec<Rule>,
}

#[derive(Debug, Clone)]
struct Rule {
    /// Sem a `/` final (vazio para `/`).
    prefix: String,
    notice: Notice,
}

/// Os cabeçalhos de uma depreciação, montados uma vez, e as datas como foram escritas.
#[derive(Debug, Clone)]
pub(crate) struct Notice {
    deprecation: HeaderValue,
    sunset: Option<HeaderValue>,
    link: Option<HeaderValue>,
    /// As datas como na configuração ou no `#[action]`, para o `rors routes` (ADR 0328).
    pub(crate) dates: RouteDeprecation,
    /// O link como foi escrito, para o JSDoc do `api-client.ts` (ADR 0335).
    href: Option<String>,
}

impl Notice {
    /// Os cabeçalhos de `since` (obrigatória), `sunset` e `link` (vazios omitem). `None` se
    /// `since` não for uma data `AAAA-MM-DD`; um `sunset` ou `link` inválido fica de fora.
    pub(crate) fn new(since: &str, sunset: &str, link_text: &str) -> Option<Self> {
        let since_days = rors_core::config::civil_days(since)?;
        let deprecation = HeaderValue::from_str(&format!("@{}", since_days.checked_mul(86_400)?)).ok()?;
        let sunset_days = rors_core::config::civil_days(sunset);
        let sunset_header = sunset_days.and_then(|days| HeaderValue::from_str(&http_date(days)).ok());
        let link = (!link_text.is_empty())
            .then(|| HeaderValue::from_str(&format!("<{link_text}>; rel=\"deprecation\"")).ok())
            .flatten();
        let dates = RouteDeprecation { since: since.to_owned(), sunset: sunset_days.map(|_| sunset.to_owned()) };
        let href = link.as_ref().map(|_| link_text.to_owned());
        Some(Self { deprecation, sunset: sunset_header, link, dates, href })
    }

    /// O texto do `@deprecated` no `api-client.ts` (ADR 0335): as datas e o link.
    pub(crate) fn jsdoc(&self) -> String {
        let mut text = format!("Depreciada desde {}", self.dates.since);
        if let Some(sunset) = &self.dates.sunset {
            text.push_str(&format!("; sai em {sunset}"));
        }
        text.push('.');
        if let Some(href) = &self.href {
            text.push_str(&format!(" Veja {href}"));
        }
        text
    }

    /// Acrescenta os cabeçalhos a `headers`.
    pub(crate) fn apply(&self, headers: &mut HeaderMap) {
        headers.insert("deprecation", self.deprecation.clone());
        if let Some(sunset) = &self.sunset {
            headers.insert("sunset", sunset.clone());
        }
        if let Some(link) = &self.link {
            // `append`: a action pode ter posto outro `Link` (paginação, por exemplo).
            headers.append(header::LINK, link.clone());
        }
    }
}

impl Deprecations {
    /// Monta os cabeçalhos de cada regra. A configuração já foi validada no carregamento: uma
    /// regra que ainda assim não vira cabeçalho fica de fora.
    pub(crate) fn from_config(rules: &[Deprecation]) -> Self {
        let mut rules: Vec<Rule> = rules
            .iter()
            .filter_map(|rule| {
                let notice = Notice::new(&rule.since, &rule.sunset, &rule.link)?;
                Some(Rule { prefix: rule.path.trim_end_matches('/').to_owned(), notice })
            })
            .collect();
        rules.sort_by_key(|r| std::cmp::Reverse(r.prefix.len()));
        Self { rules }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Se alguma regra cobre `path` (o modelo da rota, no OpenAPI).
    pub(crate) fn covers(&self, path: &str) -> bool {
        self.rules.iter().any(|r| covers(&r.prefix, path))
    }

    /// A depreciação da regra que vale para `path`: a de prefixo mais longo.
    pub(crate) fn notice(&self, path: &str) -> Option<&Notice> {
        self.rules.iter().find(|r| covers(&r.prefix, path)).map(|r| &r.notice)
    }

    /// Marca as rotas que alguma regra cobre, com as datas da regra que vale (a de prefixo
    /// mais longo, a mesma dos cabeçalhos). Uma action com a própria depreciação no
    /// `#[action]` fica com ela (ADR 0334).
    pub(crate) fn mark(&self, infos: &mut [RouteInfo]) {
        for info in infos.iter_mut().filter(|i| i.deprecated.is_none()) {
            info.deprecated = self.rules.iter().find(|r| covers(&r.prefix, info.path)).map(|r| r.notice.dates.clone());
        }
    }

    /// Acrescenta os cabeçalhos da regra que cobre `path`, se houver. Uma resposta que já tem
    /// `Deprecation` veio de uma action com a própria depreciação, mais específica que o
    /// prefixo, e fica como está (ADR 0334).
    pub(crate) fn apply(&self, path: &str, headers: &mut HeaderMap) {
        if headers.contains_key("deprecation") {
            return;
        }
        let Some(rule) = self.rules.iter().find(|r| covers(&r.prefix, path)) else { return };
        rule.notice.apply(headers);
    }
}

/// `prefix` cobre `path` por segmento: `/api/v1` cobre `/api/v1` e `/api/v1/x`, não `/api/v10`.
fn covers(prefix: &str, path: &str) -> bool {
    path.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Data HTTP (RFC 9110 §5.6.7) da meia-noite UTC de `days` desde 1970-01-01.
fn http_date(days: i64) -> String {
    crate::http_date::format(days.saturating_mul(86_400))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn rule(path: &str, since: &str, sunset: &str, link: &str) -> Deprecation {
        Deprecation { path: path.into(), since: since.into(), sunset: sunset.into(), link: link.into() }
    }

    #[test]
    fn http_date_is_the_imf_fixdate_of_utc_midnight() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(20_999), "Wed, 30 Jun 2027 00:00:00 GMT");
        assert_eq!(http_date(19_782), "Thu, 29 Feb 2024 00:00:00 GMT");
        assert_eq!(http_date(11_016), "Tue, 29 Feb 2000 00:00:00 GMT");
    }

    #[test]
    fn the_longest_prefix_covering_the_path_by_segment_wins() {
        let deps = Deprecations::from_config(&[
            rule("/api/", "2026-12-01", "", ""),
            rule("/api/v1", "2026-01-01", "2027-06-30", "https://exemplo.com/v2"),
        ]);
        let headers = |path: &str| {
            let mut h = HeaderMap::new();
            deps.apply(path, &mut h);
            h
        };
        let v1 = headers("/api/v1/products");
        assert_eq!(v1["deprecation"], "@1767225600");
        assert_eq!(v1["sunset"], "Wed, 30 Jun 2027 00:00:00 GMT");
        assert_eq!(v1["link"], "<https://exemplo.com/v2>; rel=\"deprecation\"");
        let api = headers("/api/v10");
        assert_eq!(api["deprecation"], "@1796083200", "`/api/v1` não cobre `/api/v10`; `/api` cobre");
        assert!(!api.contains_key("sunset") && !api.contains_key("link"));
        assert!(headers("/apis").is_empty() && headers("/").is_empty());
        assert!(Deprecations::from_config(&[]).is_empty());
    }

    pub(crate) fn info(path: &'static str) -> RouteInfo {
        RouteInfo {
            name: "x.y",
            method: crate::action::HttpMethod::Get,
            path,
            kind: crate::action::ActionKind::Query,
            handler: "app::x::y",
            file: "src/x.rs".into(),
            line: 1,
            authz: crate::policy::Authz::Skipped,
            skip_authz: None,
            sensitive: false,
            body_limit: None,
            timeout_ms: None,
            rate_limit: None,
            compress: true,
            decompress: None,
            deprecated: None,
        }
    }

    #[test]
    fn the_routes_carry_the_dates_of_the_rule_that_wins() {
        let deps = Deprecations::from_config(&[
            rule("/api", "2026-12-01", "", ""),
            rule("/api/v1", "2026-01-01", "2027-06-30", ""),
        ]);
        let mut infos = [info("/api/v1/products"), info("/api/v10"), info("/apis")];
        deps.mark(&mut infos);
        let dates: Vec<_> =
            infos.iter().map(|i| i.deprecated.as_ref().map(|d| (d.since.as_str(), d.sunset.as_deref()))).collect();
        assert_eq!(dates, [Some(("2026-01-01", Some("2027-06-30"))), Some(("2026-12-01", None)), None]);
    }

    #[test]
    fn a_deprecation_link_is_appended_to_links_the_action_set() {
        let deps = Deprecations::from_config(&[rule("/", "2026-12-01", "", "https://exemplo.com/novo")]);
        let mut h = HeaderMap::new();
        h.insert(header::LINK, HeaderValue::from_static("</p/2>; rel=\"next\""));
        deps.apply("/x", &mut h);
        assert_eq!(h.get_all(header::LINK).iter().count(), 2);
    }
}
