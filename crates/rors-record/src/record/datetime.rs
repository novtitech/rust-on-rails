//! `Timestamp` e `Date`: tipos próprios de data e hora dos Records (ADR 0004).
//!
//! São implementados sobre a crate `time`, mas nenhum tipo dela aparece na API pública:
//! trocar a implementação (como aconteceu com o `chrono`, sem manutenção) não muda o código
//! das aplicações. Os dois cobrem os anos 0000 a 9999 (UTC), o intervalo do RFC 3339: valores
//! fora dele são recusados na leitura, sem pânico.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::{Month, OffsetDateTime, UtcOffset};

/// Texto de data ou hora fora do formato esperado.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(String);

impl ParseError {
    pub(crate) fn new(message: String) -> Self {
        Self(message)
    }
}

/// Instante em UTC entre os anos 0000 e 9999, com precisão de microssegundos (a do
/// PostgreSQL), igual nos dois dialetos.
///
/// Serializa em RFC 3339 (`"2026-12-05T21:34:34.123456Z"`).
///
/// ```
/// use rors_record::Timestamp;
///
/// let t: Timestamp = "2026-12-05T21:34:34.1234567-03:00".parse()?;
/// assert_eq!(t.to_string(), "2026-12-06T00:34:34.123456Z");
/// # Ok::<(), rors_record::ParseError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(OffsetDateTime);

/// Anos representáveis em RFC 3339.
const YEARS: std::ops::RangeInclusive<i32> = 0..=9999;

impl Timestamp {
    /// Agora.
    pub fn now() -> Self {
        let now = OffsetDateTime::now_utc();
        Self::from_inner(now).unwrap_or(Self(now))
    }

    /// Converte para UTC e trunca em microssegundos; `None` fora dos anos 0000 a 9999.
    pub(crate) fn from_inner(value: OffsetDateTime) -> Option<Self> {
        let utc = value.checked_to_offset(UtcOffset::UTC)?;
        if !YEARS.contains(&utc.year()) {
            return None;
        }
        utc.replace_nanosecond(utc.nanosecond() / 1_000 * 1_000).ok().map(Self)
    }

    pub(crate) fn into_inner(self) -> OffsetDateTime {
        self.0
    }

    /// Texto de largura fixa (sempre 6 casas de microssegundos), para o SQLite, que guarda
    /// instantes como texto e os compara em ordem lexicográfica.
    #[cfg_attr(
        all(not(feature = "sqlite"), not(test)),
        expect(dead_code, reason = "só o SQLite guarda instantes como texto")
    )]
    pub(crate) fn to_fixed_text(self) -> String {
        let t = self.0;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute(),
            t.second(),
            t.microsecond()
        )
    }

    /// Instante a partir de microssegundos desde 1970-01-01T00:00:00Z; `None` fora dos anos
    /// 0000 a 9999.
    pub fn from_unix_micros(micros: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1_000).ok().and_then(Self::from_inner)
    }

    /// Microssegundos desde 1970-01-01T00:00:00Z.
    pub fn unix_micros(self) -> i64 {
        // Anos entre -9999 e 9999 cabem com folga em i64 microssegundos.
        i64::try_from(self.0.unix_timestamp_nanos() / 1_000).unwrap_or(i64::MAX)
    }

    /// Soma uma duração; `None` se sair dos anos 0000 a 9999.
    pub fn checked_add(self, duration: std::time::Duration) -> Option<Self> {
        self.0.checked_add(time::Duration::try_from(duration).ok()?).and_then(Self::from_inner)
    }

    /// Subtrai uma duração; `None` se sair dos anos 0000 a 9999.
    pub fn checked_sub(self, duration: std::time::Duration) -> Option<Self> {
        self.0.checked_sub(time::Duration::try_from(duration).ok()?).and_then(Self::from_inner)
    }

    /// A data (em UTC) deste instante.
    pub fn date(self) -> Date {
        Date(self.0.date())
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // O intervalo 0000..=9999 garante o RFC 3339; o desvio só existe para um `Display` que
        // falha não fazer `to_string()` entrar em pânico.
        match self.0.format(&Rfc3339) {
            Ok(text) => f.write_str(&text),
            Err(_) => write!(f, "{}", self.0),
        }
    }
}

impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Timestamp({self})")
    }
}

impl FromStr for Timestamp {
    type Err = ParseError;

    /// Lê RFC 3339 com qualquer fuso (`2026-12-05T21:34:34Z`, `...-03:00`), desde que o
    /// instante em UTC fique entre os anos 0000 e 9999.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        OffsetDateTime::parse(s, &Rfc3339).ok().and_then(Self::from_inner).ok_or_else(|| {
            ParseError(format!(
                "data e hora inválida `{s}`: use RFC 3339 entre os anos 0000 e 9999 (UTC), ex.: 2026-12-05T21:34:34Z"
            ))
        })
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Data sem hora (`DATE`), entre os anos 0000 e 9999. Serializa como `"AAAA-MM-DD"`.
///
/// ```
/// use rors_record::Date;
///
/// let d = Date::from_ymd(1991, 3, 14).expect("data válida");
/// assert_eq!(d.to_string(), "1991-03-14");
/// assert!(Date::from_ymd(2026, 2, 30).is_none());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(time::Date);

impl Date {
    /// A data, ou `None` se não existir no calendário ou estiver fora dos anos 0000 a 9999.
    pub fn from_ymd(year: i32, month: u8, day: u8) -> Option<Self> {
        let month = Month::try_from(month).ok()?;
        time::Date::from_calendar_date(year, month, day).ok().and_then(Self::from_inner)
    }

    pub(crate) fn from_inner(value: time::Date) -> Option<Self> {
        YEARS.contains(&value.year()).then_some(Self(value))
    }

    pub(crate) fn into_inner(self) -> time::Date {
        self.0
    }

    /// Ano.
    pub fn year(self) -> i32 {
        self.0.year()
    }

    /// Mês, de 1 a 12.
    pub fn month(self) -> u8 {
        u8::from(self.0.month())
    }

    /// Dia do mês, de 1 a 31.
    pub fn day(self) -> u8 {
        self.0.day()
    }

    /// Hoje, em UTC.
    pub fn today() -> Self {
        Self(OffsetDateTime::now_utc().date())
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year(), self.month(), self.day())
    }
}

impl fmt::Debug for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Date({self})")
    }
}

impl FromStr for Date {
    type Err = ParseError;

    /// Lê `AAAA-MM-DD`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || ParseError(format!("data inválida `{s}`: use AAAA-MM-DD, ex.: 2026-12-05"));
        let mut parts = s.splitn(3, '-');
        let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(invalid());
        };
        let digits = |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
        if !digits(y, 4) || !digits(m, 2) || !digits(d, 2) {
            return Err(invalid());
        }
        let (y, m, d) =
            (y.parse().map_err(|_| invalid())?, m.parse().map_err(|_| invalid())?, d.parse().map_err(|_| invalid())?);
        Self::from_ymd(y, m, d).ok_or_else(invalid)
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_utc_with_microsecond_precision() {
        let t: Timestamp = "2026-12-05T21:34:34.1234567-03:00".parse().unwrap();
        assert_eq!(t.to_string(), "2026-12-06T00:34:34.123456Z");
        assert_eq!(serde_json::to_string(&t).unwrap(), "\"2026-12-06T00:34:34.123456Z\"");
        assert_eq!(serde_json::from_str::<Timestamp>("\"2026-12-06T00:34:34.123456Z\"").unwrap(), t);
        assert_eq!(Timestamp::from_unix_micros(t.unix_micros()), Some(t));
        let later = t.checked_add(std::time::Duration::from_millis(1500)).unwrap();
        assert_eq!(later.to_string(), "2026-12-06T00:34:35.623456Z");
        assert_eq!(later.checked_sub(std::time::Duration::from_millis(1500)), Some(t));
        assert!("ontem".parse::<Timestamp>().unwrap_err().to_string().contains("RFC 3339"));

        assert_eq!(t.date(), Date::from_ymd(2026, 12, 6).unwrap());
        let whole: Timestamp = "2026-12-05T12:00:00Z".parse().unwrap();
        assert_eq!(whole.to_fixed_text(), "2026-12-05T12:00:00.000000Z");
        assert_eq!(t.to_fixed_text(), "2026-12-06T00:34:34.123456Z");
    }

    #[test]
    fn timestamps_outside_years_0000_to_9999_are_rejected_without_panicking() {
        // em UTC: ano 10000 (o `time` entra em pânico ao converter) e ano -1
        for out in ["9999-12-31T23:59:59-01:00", "0000-01-01T00:00:00+05:00"] {
            assert!(out.parse::<Timestamp>().is_err(), "{out}");
            assert!(serde_json::from_str::<Timestamp>(&format!("\"{out}\"")).is_err(), "{out}");
        }
        let edge: Timestamp = "9999-12-31T23:59:59.999999Z".parse().unwrap();
        assert_eq!(edge.to_string(), "9999-12-31T23:59:59.999999Z");
        assert_eq!(edge.checked_add(std::time::Duration::from_micros(1)), None);
        let first: Timestamp = "0000-01-01T00:00:00Z".parse().unwrap();
        assert_eq!(first.checked_sub(std::time::Duration::from_micros(1)), None);
        assert_eq!(Timestamp::from_unix_micros(i64::MAX), None);
        assert_eq!(Timestamp::from_unix_micros(i64::MIN), None);
    }

    #[test]
    fn dates_round_trip_through_text() {
        let d = Date::from_ymd(2024, 2, 29).unwrap();
        assert_eq!((d.year(), d.month(), d.day()), (2024, 2, 29));
        assert_eq!("2024-02-29".parse::<Date>().unwrap(), d);
        assert_eq!(serde_json::to_string(&d).unwrap(), "\"2024-02-29\"");
        assert!(Date::from_ymd(-1, 1, 1).is_none() && Date::from_ymd(10000, 1, 1).is_none());
        for bad in ["2023-02-29", "2024-2-29", "29/02/2024", "", "2024-02-29x", "+999-01-01", "-001-01-01"] {
            assert!(bad.parse::<Date>().is_err(), "{bad}");
        }
    }
}
