//! Cabeçalhos `Deprecation`, `Sunset` e `Link` nos prefixos de `[[web.deprecations]]` (ADR 0164).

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
    deprecation: HeaderValue,
    sunset: Option<HeaderValue>,
    link: Option<HeaderValue>,
    /// As datas como na configuração, para o `rors routes` (ADR 0327).
    notice: RouteDeprecation,
}

impl Deprecations {
    /// Monta os cabeçalhos de cada regra. A configuração já foi validada no carregamento: uma
    /// regra que ainda assim não vira cabeçalho fica de fora.
    pub(crate) fn from_config(rules: &[Deprecation]) -> Self {
        let mut rules: Vec<Rule> = rules
            .iter()
            .filter_map(|rule| {
                let since = rule.since_days()?;
                let deprecation = HeaderValue::from_str(&format!("@{}", since.checked_mul(86_400)?)).ok()?;
                let sunset = rule.sunset_days().and_then(|days| HeaderValue::from_str(&http_date(days)).ok());
                let link = (!rule.link.is_empty())
                    .then(|| HeaderValue::from_str(&format!("<{}>; rel=\"deprecation\"", rule.link)).ok())
                    .flatten();
                let notice = RouteDeprecation {
                    since: rule.since.clone(),
                    sunset: rule.sunset_days().map(|_| rule.sunset.clone()),
                };
                Some(Rule { prefix: rule.path.trim_end_matches('/').to_owned(), deprecation, sunset, link, notice })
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

    /// Marca as rotas que alguma regra cobre, com as datas da regra que vale (a de prefixo
    /// mais longo, a mesma dos cabeçalhos).
    pub(crate) fn mark(&self, infos: &mut [RouteInfo]) {
        for info in infos {
            info.deprecated = self.rules.iter().find(|r| covers(&r.prefix, info.path)).map(|r| r.notice.clone());
        }
    }

    /// Acrescenta os cabeçalhos da regra que cobre `path`, se houver.
    pub(crate) fn apply(&self, path: &str, headers: &mut HeaderMap) {
        let Some(rule) = self.rules.iter().find(|r| covers(&r.prefix, path)) else { return };
        headers.insert("deprecation", rule.deprecation.clone());
        if let Some(sunset) = &rule.sunset {
            headers.insert("sunset", sunset.clone());
        }
        if let Some(link) = &rule.link {
            // `append`: a action pode ter posto outro `Link` (paginação, por exemplo).
            headers.append(header::LINK, link.clone());
        }
    }
}

/// `prefix` cobre `path` por segmento: `/api/v1` cobre `/api/v1` e `/api/v1/x`, não `/api/v10`.
fn covers(prefix: &str, path: &str) -> bool {
    path.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Data HTTP (RFC 9110 §5.6.7) da meia-noite UTC de `days` desde 1970-01-01.
fn http_date(days: i64) -> String {
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // `civil_from_days` de Howard Hinnant, o inverso de `rors_core::config::civil_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let weekday = usize::try_from(days.rem_euclid(7)).ok().and_then(|i| WEEKDAYS.get(i)).unwrap_or(&"Thu");
    let month_name = usize::try_from(month - 1).ok().and_then(|i| MONTHS.get(i)).unwrap_or(&"Jan");
    format!("{weekday}, {day:02} {month_name} {year} 00:00:00 GMT")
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
            body_limit: None,
            timeout_ms: None,
            rate_limit: None,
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
