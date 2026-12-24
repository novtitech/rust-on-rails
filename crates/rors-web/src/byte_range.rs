//! O pedido parcial `Range: bytes=…` (RFC 9110 §14), para retomar um download (ADR 0436).

use std::convert::Infallible;
use std::ops::RangeInclusive;

use axum::extract::OptionalFromRequestParts;
use axum::http::header;
use axum::http::request::Parts;

use crate::LastModified;

/// Maior cabeçalho `Range` lido; acima disso ele é ignorado.
const MAX_RANGE_HEADER: usize = 128;

/// Um trecho pedido em `Range: bytes=…`, com o `If-Range` que o acompanha.
///
/// Use como `Option<ByteRange>` numa action de download: `None` quando não há `Range` ou ele
/// é ignorado (outra unidade, vários trechos, sintaxe inválida, cabeçalho longo demais), o que
/// a RFC 9110 permite e faz o cliente receber o arquivo inteiro. Um `If-Range` com `ETag` ou
/// com data diferente da do arquivo também faz o trecho ser ignorado em [`resolve`](Self::resolve).
///
/// ```ignore
/// #[action(GET "/relatorios/{id}/arquivo", name = "reports.file")]
/// pub async fn file(ctx: Ctx, Path(id): Path<ReportId>, range: Option<ByteRange>) -> Result<Download> {
///     let report = Report::find(id, &ctx.db()).await?;
///     ctx.storage().download_range(&report.file_key()?, &report.file_name, range.as_ref()).await
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    spec: Spec,
    if_range: IfRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spec {
    /// `bytes=a-b` ou `bytes=a-`.
    From { start: u64, end: Option<u64> },
    /// `bytes=-n`: os últimos `n` bytes.
    Last(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IfRange {
    Absent,
    /// Uma data HTTP, em segundos desde 1970.
    Date(i64),
    /// Um `ETag` ou valor ilegível: nunca combina, o arquivo vai inteiro.
    Other,
}

/// O que fazer com um [`ByteRange`] para um conteúdo de tamanho conhecido.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RangeResolution {
    /// Enviar o conteúdo inteiro (`200`): o `If-Range` não combinou.
    Full,
    /// Enviar só estes bytes, inclusive nas duas pontas (`206`).
    Partial(RangeInclusive<u64>),
    /// O trecho começa depois do fim (`416`).
    Unsatisfiable,
}

impl ByteRange {
    /// Lê `bytes=a-b`, `bytes=a-` ou `bytes=-n`. `None` para qualquer outra coisa.
    pub fn parse(range: &str) -> Option<Self> {
        Some(Self { spec: parse_spec(range)?, if_range: IfRange::Absent })
    }

    /// O mesmo trecho, válido só se o arquivo ainda tem a data `if_range` (o `If-Range` da
    /// requisição). Um valor que não é data HTTP nunca combina.
    #[must_use]
    pub fn with_if_range(mut self, if_range: &str) -> Self {
        self.if_range = crate::http_date::parse(if_range.trim()).map_or(IfRange::Other, IfRange::Date);
        self
    }

    /// O trecho dentro de um conteúdo de `len` bytes cuja data é `last_modified`.
    ///
    /// Com `If-Range`, o trecho só vale se a data for exatamente `last_modified`; senão o
    /// conteúdo vai inteiro, porque ele pode ter mudado desde o pedaço que o cliente já tem.
    /// O fim passa do tamanho? Vai até o último byte. O começo passa? `416`.
    pub fn resolve(&self, len: u64, last_modified: Option<LastModified>) -> RangeResolution {
        let unchanged = match self.if_range {
            IfRange::Absent => true,
            IfRange::Date(at) => last_modified.is_some_and(|m| m.unix_secs() == at),
            IfRange::Other => false,
        };
        if !unchanged {
            return RangeResolution::Full;
        }
        let Some(last) = len.checked_sub(1) else {
            return RangeResolution::Unsatisfiable;
        };
        match self.spec {
            Spec::From { start, .. } if start > last => RangeResolution::Unsatisfiable,
            Spec::From { start, end } => RangeResolution::Partial(start..=end.map_or(last, |e| e.min(last))),
            Spec::Last(0) => RangeResolution::Unsatisfiable,
            Spec::Last(n) => RangeResolution::Partial(len.saturating_sub(n)..=last),
        }
    }
}

/// Um único `range-spec` em bytes; vários trechos ou espaços no meio dos números são ignorados.
fn parse_spec(range: &str) -> Option<Spec> {
    if range.len() > MAX_RANGE_HEADER {
        return None;
    }
    let (unit, spec) = range.trim().split_once('=')?;
    if !unit.trim().eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return None;
    }
    let (first, last) = spec.trim().split_once('-')?;
    let number = |s: &str| -> Option<u64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    match (first.is_empty(), last.is_empty()) {
        (true, true) => None,
        (true, false) => Some(Spec::Last(number(last)?)),
        (false, true) => Some(Spec::From { start: number(first)?, end: None }),
        (false, false) => {
            let (start, end) = (number(first)?, number(last)?);
            (start <= end).then_some(Spec::From { start, end: Some(end) })
        }
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for ByteRange {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, Self::Rejection> {
        let Some(range) = parts.headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(Self::parse) else {
            return Ok(None);
        };
        Ok(Some(match parts.headers.get(header::IF_RANGE) {
            None => range,
            Some(value) => range.with_if_range(value.to_str().unwrap_or_default()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(range: &str, len: u64) -> Option<RangeResolution> {
        ByteRange::parse(range).map(|r| r.resolve(len, None))
    }

    #[test]
    fn the_three_forms_resolve_inside_the_content() {
        assert_eq!(resolve("bytes=0-99", 1000), Some(RangeResolution::Partial(0..=99)));
        assert_eq!(resolve("bytes=900-", 1000), Some(RangeResolution::Partial(900..=999)));
        assert_eq!(resolve("bytes=-100", 1000), Some(RangeResolution::Partial(900..=999)));
        assert_eq!(resolve("bytes=990-5000", 1000), Some(RangeResolution::Partial(990..=999)), "o fim é cortado");
        assert_eq!(resolve("bytes=-5000", 1000), Some(RangeResolution::Partial(0..=999)));
        assert_eq!(resolve("Bytes = 5-5", 10), Some(RangeResolution::Partial(5..=5)));
    }

    #[test]
    fn a_start_past_the_end_is_unsatisfiable() {
        assert_eq!(resolve("bytes=1000-", 1000), Some(RangeResolution::Unsatisfiable));
        assert_eq!(resolve("bytes=-0", 1000), Some(RangeResolution::Unsatisfiable));
        assert_eq!(resolve("bytes=0-", 0), Some(RangeResolution::Unsatisfiable), "conteúdo vazio");
    }

    #[test]
    fn anything_else_is_ignored_so_the_whole_file_goes() {
        let long = format!("bytes=0-{}", "9".repeat(200));
        for ignored in [
            "",
            "bytes=",
            "bytes=-",
            "bytes=5-1",
            "bytes=0-1,5-9",
            "items=0-1",
            "bytes=a-b",
            "bytes=+1-2",
            "bytes=1 -2",
            "bytes=99999999999999999999-",
            long.as_str(),
        ] {
            assert_eq!(ByteRange::parse(ignored), None, "{ignored:?}");
        }
    }

    #[test]
    fn if_range_honours_the_range_only_for_the_same_date() {
        let at = LastModified::from_unix_secs(784_111_777).unwrap();
        let range = ByteRange::parse("bytes=0-1").unwrap();
        let same = range.with_if_range("Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(same.resolve(10, Some(at)), RangeResolution::Partial(0..=1));
        let older = range.with_if_range("Sun, 06 Nov 1994 08:49:36 GMT");
        assert_eq!(older.resolve(10, Some(at)), RangeResolution::Full, "o arquivo mudou");
        assert_eq!(same.resolve(10, None), RangeResolution::Full, "sem data, não dá para conferir");
        assert_eq!(range.with_if_range("\"etag-1\"").resolve(10, Some(at)), RangeResolution::Full);
    }
}
