//! Expressões cron do Rust on Rails (ADR 0046): leitura, conferência e horários em UTC.
//!
//! Cinco campos, `minuto hora dia mês dia-da-semana`, como no cron do Unix:
//!
//! | Campo | Valores |
//! |-------|---------|
//! | minuto | `0`–`59` |
//! | hora | `0`–`23` |
//! | dia do mês | `1`–`31` |
//! | mês | `1`–`12` |
//! | dia da semana | `0`–`7` (`0` e `7` são domingo) |
//!
//! Cada campo aceita `*`, um número, um intervalo `a-b`, um passo (`*/15`, `a-b/2`, `a/2`) e
//! listas separadas por vírgula. Também valem `@hourly`, `@daily` (`@midnight`), `@weekly`,
//! `@monthly` e `@yearly` (`@annually`). Com o dia do mês **e** o dia da semana restritos, basta
//! um dos dois, como no cron do Unix.
//!
//! ```
//! let schedule = rors_cron::Schedule::parse("30 3 * * 1-5")?; // 03:30 UTC, de segunda a sexta
//! // 2026-12-07T00:00:00Z (segunda-feira) → 2026-12-07T03:30:00Z
//! assert_eq!(schedule.next_after(1_796_601_600), Some(1_796_601_600 + 3 * 3600 + 30 * 60));
//! # Ok::<(), rors_cron::CronError>(())
//! ```

use std::fmt;

/// Maior expressão aceita, em bytes.
pub const MAX_LEN: usize = 200;

/// Quantos dias a busca percorre antes de desistir: cobre o intervalo entre dois 29 de
/// fevereiro (até 8 anos, quando a virada do século não é bissexta).
const SEARCH_DAYS: i64 = 366 * 9;

const SECS_PER_DAY: i64 = 86_400;

/// Expressão cron inválida, com o motivo e como corrigir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronError(String);

impl fmt::Display for CronError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CronError {}

fn error(message: impl Into<String>) -> CronError {
    CronError(message.into())
}

/// Uma expressão cron conferida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    minutes: u64,
    hours: u32,
    /// Bits 1 a 31.
    days: u32,
    /// Bits 1 a 12.
    months: u16,
    /// Bits 0 (domingo) a 6.
    weekdays: u8,
    /// O campo do dia do mês começa com `*`.
    any_day: bool,
    /// O campo do dia da semana começa com `*`.
    any_weekday: bool,
}

struct Field {
    name: &'static str,
    min: u8,
    max: u8,
}

const MINUTE: Field = Field { name: "minuto", min: 0, max: 59 };
const HOUR: Field = Field { name: "hora", min: 0, max: 23 };
const DAY: Field = Field { name: "dia do mês", min: 1, max: 31 };
const MONTH: Field = Field { name: "mês", min: 1, max: 12 };
const WEEKDAY: Field = Field { name: "dia da semana", min: 0, max: 7 };

fn number(text: &str, field: &Field) -> Result<u8, CronError> {
    if text.is_empty() || text.len() > 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(error(format!(
            "`{text}` no campo {}: use números de {} a {} (nomes como `MON` ou `JAN` não são aceitos)",
            field.name, field.min, field.max
        )));
    }
    let value: u8 = text.parse().map_err(|_| error(format!("`{text}` no campo {}", field.name)))?;
    if value < field.min || value > field.max {
        return Err(error(format!("`{value}` fora do campo {}, que vai de {} a {}", field.name, field.min, field.max)));
    }
    Ok(value)
}

/// Os valores do campo, como bits.
fn field(text: &str, field: &Field) -> Result<u64, CronError> {
    let mut bits = 0_u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => {
                let step = number(step, &Field { name: field.name, min: 1, max: field.max })
                    .map_err(|_| error(format!("passo `/{step}` no campo {}: use de 1 a {}", field.name, field.max)))?;
                (range, Some(step))
            }
            None => (part, None),
        };
        let (from, to) = if range == "*" {
            (field.min, field.max)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, b) = (number(a, field)?, number(b, field)?);
            if a > b {
                return Err(error(format!(
                    "intervalo `{range}` no campo {} de trás para frente; escreva `{b}-{a}`",
                    field.name
                )));
            }
            (a, b)
        } else {
            let a = number(range, field)?;
            // `5/15` é `5-59/15`, como no cron do Unix
            (a, if step.is_some() { field.max } else { a })
        };
        let step = usize::from(step.unwrap_or(1));
        for value in (from..=to).step_by(step) {
            bits |= 1 << value;
        }
    }
    Ok(bits)
}

fn days_in_month(month: u32, leap: bool) -> u32 {
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Data civil (ano, mês, dia) do dia `days` desde 1970-01-01 (algoritmo de Howard Hinnant).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, u32::try_from(month).unwrap_or(1), u32::try_from(day).unwrap_or(1))
}

/// `unix_secs` (segundos desde 1970) como `AAAA-MM-DDThh:mm:ssZ`, em UTC.
#[must_use]
pub fn format_utc(unix_secs: i64) -> String {
    let (year, month, day) = civil(unix_secs.div_euclid(SECS_PER_DAY));
    let rest = unix_secs.rem_euclid(SECS_PER_DAY);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

impl Schedule {
    /// Lê e confere a expressão.
    ///
    /// # Errors
    ///
    /// Número de campos diferente de cinco, valor fora do campo, sintaxe desconhecida ou uma
    /// data que nunca acontece (`0 0 30 2 *`), com a mensagem de como corrigir.
    pub fn parse(expr: &str) -> Result<Self, CronError> {
        let expr = expr.trim();
        if expr.len() > MAX_LEN {
            return Err(error(format!("expressão cron com mais de {MAX_LEN} bytes")));
        }
        let expr = match expr {
            "@yearly" | "@annually" => "0 0 1 1 *",
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" | "@midnight" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            other if other.starts_with('@') => {
                return Err(error(format!(
                    "`{other}` desconhecido; use `@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly` ou cinco campos"
                )));
            }
            other => other,
        };
        let fields: Vec<&str> = expr.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            return Err(error(format!(
                "`{expr}` tem {} campo(s); use cinco: minuto hora dia-do-mês mês dia-da-semana (ex.: `30 3 * * *`, 03:30 UTC)",
                fields.len()
            )));
        };
        let mut weekdays = field(weekday, &WEEKDAY)?;
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays & !(1 << 7)) | 1;
        }
        let schedule = Self {
            minutes: field(minute, &MINUTE)?,
            hours: u32::try_from(field(hour, &HOUR)?).unwrap_or(0),
            days: u32::try_from(field(day, &DAY)?).unwrap_or(0),
            months: u16::try_from(field(month, &MONTH)?).unwrap_or(0),
            weekdays: u8::try_from(weekdays).unwrap_or(0),
            any_day: day.starts_with('*'),
            any_weekday: weekday.starts_with('*'),
        };
        // Só com o dia do mês restrito (e o da semana livre) a data pode nunca existir.
        if !schedule.any_day && schedule.any_weekday {
            let possible = (1..=12_u32)
                .filter(|m| schedule.months & (1 << m) != 0)
                .any(|m| (1..=days_in_month(m, true)).any(|d| schedule.days & (1 << d) != 0));
            if !possible {
                return Err(error(format!(
                    "`{expr}` nunca acontece: nenhum dos dias pedidos existe nos meses pedidos"
                )));
            }
        }
        Ok(schedule)
    }

    fn day_matches(&self, days_since_epoch: i64) -> bool {
        let (_, month, day) = civil(days_since_epoch);
        if self.months & (1 << month) == 0 {
            return false;
        }
        let weekday = u32::try_from((days_since_epoch + 4).rem_euclid(7)).unwrap_or(0);
        let by_day = self.days & (1 << day) != 0;
        let by_weekday = self.weekdays & (1 << weekday) != 0;
        match (self.any_day, self.any_weekday) {
            (true, true) => true,
            (true, false) => by_weekday,
            (false, true) => by_day,
            // os dois restritos: basta um, como no cron do Unix
            (false, false) => by_day || by_weekday,
        }
    }

    /// Se o minuto que contém o instante `unix_secs` (segundos desde 1970, UTC) é um horário da
    /// expressão.
    #[must_use]
    pub fn matches(&self, unix_secs: i64) -> bool {
        let day = unix_secs.div_euclid(SECS_PER_DAY);
        let minute_of_day = unix_secs.rem_euclid(SECS_PER_DAY) / 60;
        self.day_matches(day)
            && self.hours & (1 << (minute_of_day / 60)) != 0
            && self.minutes & (1 << (minute_of_day % 60)) != 0
    }

    /// O primeiro horário da expressão depois de `unix_secs` (segundos desde 1970, UTC), no
    /// início do minuto. `None` se não houver nenhum nos próximos 9 anos ou fora da faixa de
    /// `i64`.
    #[must_use]
    pub fn next_after(&self, unix_secs: i64) -> Option<i64> {
        let start = unix_secs.div_euclid(60).checked_add(1)?.checked_mul(60)?;
        let first_day = start.div_euclid(SECS_PER_DAY);
        let first_minute = start.rem_euclid(SECS_PER_DAY) / 60;
        for offset in 0..SEARCH_DAYS {
            let day = first_day.checked_add(offset)?;
            if !self.day_matches(day) {
                continue;
            }
            let from = if offset == 0 { first_minute } else { 0 };
            if let Some(minute) = (from..24 * 60).find(|m| self.minute_matches(*m)) {
                return day.checked_mul(SECS_PER_DAY)?.checked_add(minute * 60);
            }
        }
        None
    }

    /// O último horário da expressão até `unix_secs`, inclusive (no início do minuto). `None` se
    /// não houver nenhum nos 9 anos anteriores ou fora da faixa de `i64`.
    #[must_use]
    pub fn latest_at_or_before(&self, unix_secs: i64) -> Option<i64> {
        let first_day = unix_secs.div_euclid(SECS_PER_DAY);
        let first_minute = unix_secs.rem_euclid(SECS_PER_DAY) / 60;
        for offset in 0..SEARCH_DAYS {
            let day = first_day.checked_sub(offset)?;
            if !self.day_matches(day) {
                continue;
            }
            let to = if offset == 0 { first_minute } else { 24 * 60 - 1 };
            if let Some(minute) = (0..=to).rev().find(|m| self.minute_matches(*m)) {
                return day.checked_mul(SECS_PER_DAY)?.checked_add(minute * 60);
            }
        }
        None
    }

    fn minute_matches(&self, minute_of_day: i64) -> bool {
        self.hours & (1 << (minute_of_day / 60)) != 0 && self.minutes & (1 << (minute_of_day % 60)) != 0
    }
}

impl std::str::FromStr for Schedule {
    type Err = CronError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-07T00:00:00Z, uma segunda-feira.
    const MONDAY: i64 = 1_796_601_600;
    const H: i64 = 3600;
    const D: i64 = SECS_PER_DAY;

    fn s(expr: &str) -> Schedule {
        Schedule::parse(expr).unwrap_or_else(|e| panic!("{expr}: {e}"))
    }

    fn err(expr: &str) -> String {
        Schedule::parse(expr).unwrap_err().to_string()
    }

    /// Segundos desde 1970 de uma data UTC (inverso de `civil`).
    fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
        let y = if month <= 2 { year - 1 } else { year };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = if month > 2 { month - 3 } else { month + 9 };
        let doy = (153 * mp + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        (era * 146_097 + doe - 719_468) * D + hour * H + minute * 60
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(at(1970, 1, 1, 0, 0), 0);
        assert_eq!(at(2026, 12, 7, 0, 0), MONDAY);
        for days in (-800_000..800_000).step_by(997) {
            let (y, m, d) = civil(days);
            assert_eq!(at(y, i64::from(m), i64::from(d), 0, 0), days * D, "{days}");
        }
        assert_eq!((MONDAY / D + 4).rem_euclid(7), 1, "segunda-feira");
        assert_eq!(format_utc(MONDAY + 3 * H + 30 * 60 + 5), "2026-12-07T03:30:05Z");
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn common_expressions() {
        assert_eq!(s("30 3 * * *").next_after(MONDAY), Some(MONDAY + 3 * H + 30 * 60));
        assert_eq!(s("*/15 * * * *").next_after(MONDAY), Some(MONDAY + 15 * 60), "estritamente depois");
        assert_eq!(s("*/15 * * * *").next_after(MONDAY - 1), Some(MONDAY));
        assert_eq!(s("@hourly").next_after(MONDAY + 59), Some(MONDAY + H));
        assert_eq!(s("@daily").next_after(MONDAY), Some(MONDAY + D));
        assert_eq!(s("@weekly").next_after(MONDAY), Some(MONDAY + 6 * D), "domingo");
        assert_eq!(s("0 0 * * 7").next_after(MONDAY), Some(MONDAY + 6 * D), "7 também é domingo");
        assert_eq!(s("@monthly").next_after(MONDAY), Some(at(2027, 1, 1, 0, 0)));
        assert_eq!(s("@yearly").next_after(MONDAY), Some(at(2027, 1, 1, 0, 0)));
        assert_eq!(
            s("0 9 * * 1-5").next_after(at(2026, 12, 11, 10, 0)),
            Some(at(2026, 12, 14, 9, 0)),
            "sexta → segunda"
        );
        assert_eq!(s("5/20 * * * *").next_after(MONDAY), Some(MONDAY + 5 * 60), "`a/n` começa em `a`");
        assert_eq!(s("0 0 29 2 *").next_after(MONDAY), Some(at(2028, 2, 29, 0, 0)), "bissexto");
        assert_eq!(s("0 12 1,15 * *").next_after(at(2026, 12, 1, 12, 0)), Some(at(2026, 12, 15, 12, 0)));
    }

    #[test]
    fn day_of_month_and_weekday_restricted_match_either() {
        // dia 13 ou sexta-feira
        let either = s("0 0 13 * 5");
        assert_eq!(either.next_after(MONDAY), Some(at(2026, 12, 11, 0, 0)), "a sexta vem antes do dia 13");
        assert_eq!(either.next_after(at(2026, 12, 11, 0, 0)), Some(at(2026, 12, 13, 0, 0)));
    }

    #[test]
    fn latest_at_or_before_includes_the_current_minute() {
        let daily = s("30 3 * * *");
        assert_eq!(daily.latest_at_or_before(MONDAY + 3 * H + 30 * 60 + 59), Some(MONDAY + 3 * H + 30 * 60));
        assert_eq!(daily.latest_at_or_before(MONDAY + 3 * H + 29 * 60), Some(MONDAY - D + 3 * H + 30 * 60));
        assert_eq!(s("0 0 29 2 *").latest_at_or_before(MONDAY), Some(at(2024, 2, 29, 0, 0)));
        assert!(daily.matches(MONDAY + 3 * H + 30 * 60 + 10) && !daily.matches(MONDAY + 3 * H + 31 * 60));
    }

    /// Confere `next_after` e `latest_at_or_before` contra uma busca minuto a minuto.
    #[test]
    fn search_agrees_with_a_minute_by_minute_scan() {
        let expressions = [
            "* * * * *",
            "*/7 * * * *",
            "0 */5 * * *",
            "15,45 8-18 * * 1-5",
            "0 0 1 * *",
            "0 0 * * 0",
            "0 6 13 * 5",
            "10-20/3 1,13 2-9 * *",
            "59 23 31 * *",
            "0 12 * 1,3,5,7,9,11 3",
        ];
        let mut seed: u64 = 0x2026_1207;
        for expr in expressions {
            let schedule = s(expr);
            for _ in 0..20 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let start = MONDAY + i64::try_from(seed >> 40).unwrap() % (400 * D);
                let next = (start / 60 + 1..).map(|m| m * 60).take(70 * 24 * 60).find(|t| schedule.matches(*t));
                assert_eq!(schedule.next_after(start), next, "{expr} depois de {start}");
                let latest = (0..70 * 24 * 60).map(|k| (start / 60 - k) * 60).find(|t| schedule.matches(*t));
                assert_eq!(schedule.latest_at_or_before(start), latest, "{expr} até {start}");
            }
        }
    }

    #[test]
    fn mistakes_are_explained() {
        assert!(err("* * * *").contains("tem 4 campo(s); use cinco"));
        assert!(err("* * * * * *").contains("tem 6 campo(s)"));
        assert!(err("60 * * * *").contains("`60` fora do campo minuto, que vai de 0 a 59"));
        assert!(err("* 24 * * *").contains("campo hora"));
        assert!(err("* * 0 * *").contains("dia do mês"));
        assert!(err("* * * 13 *").contains("mês"));
        assert!(err("* * * * 8").contains("dia da semana"));
        assert!(err("* * * * MON").contains("nomes como `MON`"));
        assert!(err("30-10 * * * *").contains("escreva `10-30`"));
        assert!(err("*/0 * * * *").contains("passo `/0`"));
        assert!(err("*/61 * * * *").contains("passo"));
        assert!(err("1,,2 * * * *").contains("``"));
        assert!(err("-1 * * * *").contains("minuto"));
        assert!(err("@every 5m").contains("`@every 5m` desconhecido"));
        assert!(err("0 0 30 2 *").contains("nunca acontece"));
        assert!(err("0 0 31 4,6 *").contains("nunca acontece"));
        assert!(Schedule::parse("0 0 30 2 1").is_ok(), "com o dia da semana, basta a segunda-feira");
        assert!(err(&"* ".repeat(200)).contains("200 bytes"));
        assert!(Schedule::parse("").is_err());
    }

    #[test]
    fn extremes_do_not_overflow() {
        let every = s("* * * * *");
        assert_eq!(every.next_after(i64::MAX), None);
        assert_eq!(every.latest_at_or_before(i64::MIN), None);
        assert!(every.next_after(-1).is_some());
    }
}
