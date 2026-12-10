//! Datas HTTP (RFC 9110 §5.6.7): a escrita no formato IMF-fixdate e a leitura dos três formatos
//! que a RFC obriga quem lê a aceitar (ADR 0164, ADR 0329).

/// Primeiro segundo do ano 10000: a última data aceita é 9999-12-31 23:59:59 UTC.
pub(crate) const MAX_SECS: i64 = 253_402_300_800;

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// Maior data aceita na leitura; um cabeçalho maior não é data e é ignorado.
const MAX_LEN: usize = 64;

/// IMF-fixdate (`Wed, 30 Jun 2027 00:00:00 GMT`) de `secs` desde 1970-01-01 00:00:00 UTC.
pub(crate) fn format(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let weekday = usize::try_from(days.rem_euclid(7)).ok().and_then(|i| WEEKDAYS.get(i)).unwrap_or(&"Thu");
    let month_name = usize::try_from(month - 1).ok().and_then(|i| MONTHS.get(i)).unwrap_or(&"Jan");
    format!("{weekday}, {day:02} {month_name} {year} {:02}:{:02}:{:02} GMT", time / 3600, time % 3600 / 60, time % 60)
}

/// Segundos desde 1970 de uma data HTTP em qualquer dos três formatos; `None` se não for uma:
///
/// - IMF-fixdate: `Sun, 06 Nov 1994 08:49:37 GMT`;
/// - RFC 850: `Sunday, 06-Nov-94 08:49:37 GMT` (o ano de dois dígitos fica no século que o
///   deixa a menos de 50 anos no futuro; aqui, de 1970 a 2069);
/// - asctime: `Sun Nov  6 08:49:37 1994`.
///
/// O dia da semana não é conferido, como permite a RFC: o que vale é a data.
pub(crate) fn parse(text: &str) -> Option<i64> {
    if text.len() > MAX_LEN || !text.is_ascii() {
        return None;
    }
    let (weekday, rest) = text.split_once(' ')?;
    let (year, month, day, time) = if weekday.len() == 4 && weekday.ends_with(',') {
        // IMF-fixdate: `06 Nov 1994 08:49:37 GMT`.
        let mut parts = rest.split(' ');
        let day = two_digits(parts.next()?)?;
        let month = month(parts.next()?)?;
        let year = digits(parts.next()?, 4)?;
        let time = time(parts.next()?)?;
        (parts.next()? == "GMT" && parts.next().is_none()).then_some((year, month, day, time))?
    } else if weekday.ends_with(',') {
        // RFC 850: `06-Nov-94 08:49:37 GMT`.
        let mut parts = rest.split(' ');
        let mut date = parts.next()?.split('-');
        let day = two_digits(date.next()?)?;
        let month = month(date.next()?)?;
        let short = digits(date.next()?, 2)?;
        let year = if short < 70 { 2000 + short } else { 1900 + short };
        let time = time(parts.next()?)?;
        (date.next().is_none() && parts.next()? == "GMT" && parts.next().is_none())
            .then_some((year, month, day, time))?
    } else {
        // asctime: `Nov  6 08:49:37 1994`, com o dia de um dígito precedido de espaço.
        let (month_name, rest) = rest.split_once(' ')?;
        let month = month(month_name)?;
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        let (day_text, rest) = rest.split_once(' ')?;
        let day = match day_text.len() {
            1 => digits(day_text, 1)?,
            2 => two_digits(day_text)?,
            _ => return None,
        };
        let (time_text, year_text) = rest.split_once(' ')?;
        (weekday.len() == 3).then_some((digits(year_text, 4)?, month, day, time(time_text)?))?
    };
    let days = days_from_civil(year, month, day)?;
    let secs = days.checked_mul(86_400)?.checked_add(time)?;
    (0..MAX_SECS).contains(&secs).then_some(secs)
}

fn two_digits(text: &str) -> Option<i64> {
    digits(text, 2)
}

/// Exatamente `len` dígitos ASCII.
fn digits(text: &str, len: usize) -> Option<i64> {
    (text.len() == len && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

fn month(name: &str) -> Option<i64> {
    let index = MONTHS.iter().position(|m| *m == name)?;
    i64::try_from(index).ok().map(|i| i + 1)
}

/// `HH:MM:SS` em segundos do dia; o segundo 60 (bissexto) não é aceito.
fn time(text: &str) -> Option<i64> {
    let mut parts = text.split(':');
    let hours = two_digits(parts.next()?)?;
    let minutes = two_digits(parts.next()?)?;
    let seconds = two_digits(parts.next()?)?;
    (parts.next().is_none() && hours < 24 && minutes < 60 && seconds < 60)
        .then_some(hours * 3600 + minutes * 60 + seconds)
}

/// Dias desde 1970-01-01 de uma data do calendário gregoriano; `None` se o dia não existe.
fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=last).contains(&day) {
        return None;
    }
    // `days_from_civil` de Howard Hinnant.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// `civil_from_days` de Howard Hinnant: (ano, mês, dia) de `days` desde 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O exemplo da RFC 9110 §5.6.7.
    const RFC_EXAMPLE: i64 = 784_111_777;

    #[test]
    fn the_three_formats_of_the_rfc_read_as_the_same_instant() {
        assert_eq!(parse("Sun, 06 Nov 1994 08:49:37 GMT"), Some(RFC_EXAMPLE));
        assert_eq!(parse("Sunday, 06-Nov-94 08:49:37 GMT"), Some(RFC_EXAMPLE));
        assert_eq!(parse("Sun Nov  6 08:49:37 1994"), Some(RFC_EXAMPLE));
        assert_eq!(parse("Thu Nov 16 08:49:37 1994"), Some(RFC_EXAMPLE + 10 * 86_400), "dia de dois dígitos");
        assert_eq!(parse("Thursday, 01-Jan-37 00:00:00 GMT"), Some(2_114_380_800), "`37` é 2037");
        assert_eq!(parse(&format(RFC_EXAMPLE)), Some(RFC_EXAMPLE));
    }

    #[test]
    fn what_is_not_an_http_date_is_refused() {
        for text in [
            "",
            "ontem",
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Sun, 06 Nov 1994 08:49:37",
            "Sun, 6 Nov 1994 08:49:37 GMT",
            "Sun, 06 nov 1994 08:49:37 GMT",
            "Sun, 31 Nov 1994 08:49:37 GMT",
            "Sun, 29 Feb 1900 00:00:00 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:49:60 GMT",
            "Sun, 06 Nov 1969 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 GMT extra",
            "Sun, 06 Nov +994 08:49:37 GMT",
            "Sunday, 06-Nov-1994 08:49:37 GMT",
            "Sun Nov 106 08:49:37 1994",
            "Sun, 06 Nov 1994 08:49:37 GMT                                                   ",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn format_writes_the_imf_fixdate_with_the_time() {
        assert_eq!(format(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(format(RFC_EXAMPLE), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(format(MAX_SECS - 1), "Fri, 31 Dec 9999 23:59:59 GMT");
        assert_eq!(parse("Fri, 31 Dec 9999 23:59:59 GMT"), Some(MAX_SECS - 1));
    }
}
