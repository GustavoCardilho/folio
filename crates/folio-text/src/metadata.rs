//! PDF Info dictionary extraction and PDF date -> ISO-8601 parsing.

use folio_core::model::PdfInfo;
use mupdf::{Document, MetadataName};

/// Extract [`PdfInfo`] from the PDF Info dictionary via MuPDF metadata lookup.
pub(crate) fn extract_info(doc: &Document) -> PdfInfo {
    let field = |name: MetadataName| -> Option<String> {
        let raw = doc.metadata(name).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    };

    PdfInfo {
        title: field(MetadataName::Title),
        author: field(MetadataName::Author),
        subject: field(MetadataName::Subject),
        keywords: field(MetadataName::Keywords),
        creator: field(MetadataName::Creator),
        producer: field(MetadataName::Producer),
        creation_date: field(MetadataName::CreationDate).and_then(|raw| parse_pdf_date(&raw)),
    }
}

/// Parse a PDF date string (ISO 32000-1 §7.9.4) or ISO-8601 date string into
/// normalized ISO-8601 format. Returns `None` if unparseable.
///
/// Supported inputs include:
/// - `D:20261221103000-03'00'` -> `2026-12-21T10:30:00-03:00`
/// - `D:20261221103000Z` -> `2026-12-21T10:30:00Z`
/// - `D:20261221` -> `2026-12-21`
/// - `2026-12-21T10:30:00Z` -> `2026-12-21T10:30:00Z`
pub(crate) fn parse_pdf_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    // Fast path for already-formatted ISO-8601 strings (e.g. from XMP).
    if let Some(iso) = parse_iso8601_passthrough(s) {
        return Some(iso);
    }

    // Standard PDF date: optional `D:` prefix followed by digits and optional TZ.
    let body = s
        .strip_prefix("D:")
        .or_else(|| s.strip_prefix("d:"))
        .unwrap_or(s);

    // Split leading contiguous ASCII digits from optional timezone suffix.
    let digit_end = body
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(body.len());
    let digits = &body[..digit_end];
    let tz_raw = body[digit_end..].trim();

    if digits.len() < 4 || !matches!(digits.len(), 4 | 6 | 8 | 10 | 12 | 14) {
        return None;
    }

    let year: u16 = digits[0..4].parse().ok()?;
    if year == 0 {
        return None;
    }
    if digits.len() == 4 {
        return tz_raw.is_empty().then(|| format!("{year:04}"));
    }

    let month: u8 = digits[4..6].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    if digits.len() == 6 {
        return tz_raw.is_empty().then(|| format!("{year:04}-{month:02}"));
    }

    let day: u8 = digits[6..8].parse().ok()?;
    if !(1..=31).contains(&day) {
        return None;
    }
    if digits.len() == 8 {
        return tz_raw
            .is_empty()
            .then(|| format!("{year:04}-{month:02}-{day:02}"));
    }

    let hour: u8 = digits[8..10].parse().ok()?;
    if hour > 23 {
        return None;
    }
    let minute: u8 = if digits.len() >= 12 {
        let m: u8 = digits[10..12].parse().ok()?;
        if m > 59 {
            return None;
        }
        m
    } else {
        0
    };
    let second: u8 = if digits.len() == 14 {
        let sec: u8 = digits[12..14].parse().ok()?;
        if sec > 60 {
            return None;
        }
        sec
    } else {
        0
    };

    let tz = parse_pdf_timezone(tz_raw)?;
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{tz}"
    ))
}

fn parse_pdf_timezone(tz: &str) -> Option<String> {
    if tz.is_empty() {
        return Some(String::new());
    }

    let cleaned: String = tz
        .chars()
        .filter(|c| *c != '\'' && !c.is_whitespace())
        .collect();
    if cleaned.eq_ignore_ascii_case("Z")
        || cleaned.eq_ignore_ascii_case("Z0000")
        || cleaned.eq_ignore_ascii_case("Z00:00")
    {
        return Some("Z".to_owned());
    }

    let sign = cleaned.chars().next()?;
    if sign != '+' && sign != '-' {
        return None;
    }
    let rest: String = cleaned[1..].chars().filter(|c| *c != ':').collect();
    if !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (tz_h, tz_m): (u8, u8) = match rest.len() {
        2 => (rest.parse().ok()?, 0),
        4 => (rest[0..2].parse().ok()?, rest[2..4].parse().ok()?),
        _ => return None,
    };
    if tz_h > 23 || tz_m > 59 {
        return None;
    }
    Some(format!("{sign}{tz_h:02}:{tz_m:02}"))
}

fn parse_iso8601_passthrough(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: u16 = s[0..4].parse().ok()?;
    let month: u8 = s[5..7].parse().ok()?;
    let day: u8 = s.get(8..10)?.parse().ok()?;
    if year == 0 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if s.len() == 10 {
        return Some(s.to_owned());
    }
    if bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ' {
        return None;
    }
    let time_part = &s[11..];
    if time_part.len() < 8 || time_part.as_bytes()[2] != b':' || time_part.as_bytes()[5] != b':' {
        return None;
    }
    let hour: u8 = time_part[0..2].parse().ok()?;
    let min: u8 = time_part[3..5].parse().ok()?;
    let sec: u8 = time_part.get(6..8)?.parse().ok()?;
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let mut rest = &time_part[8..];
    let mut frac = "";
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot
            .bytes()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(after_dot.len());
        if frac_len == 0 {
            return None;
        }
        frac = &rest[..1 + frac_len];
        rest = &after_dot[frac_len..];
    }
    let tz = parse_pdf_timezone(rest)?;
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}{frac}{tz}"
    ))
}

#[cfg(test)]
mod tests {
    use super::parse_pdf_date;

    #[test]
    fn odd_dates_with_accents_are_not_dates() {
        for date in [
            "2024-05-1ç",
            "2024-05-çã",
            "çãé-05-12",
            "2024-05-12T10:30:1é",
            "2024-05-12T10:30:45çZ",
            "2024-05-12T10:30:45.1ç",
            "D:20240512103045ç",
            "D:2024ção",
            "ção",
            "20 de março de 2024",
        ] {
            assert_eq!(parse_pdf_date(date), None, "{date}");
        }
    }

    #[test]
    fn parses_standard_pdf_dates() {
        assert_eq!(
            parse_pdf_date("D:20261221103000-03'00'").as_deref(),
            Some("2026-12-21T10:30:00-03:00")
        );
        assert_eq!(
            parse_pdf_date("D:20261221103000Z").as_deref(),
            Some("2026-12-21T10:30:00Z")
        );
        assert_eq!(
            parse_pdf_date("D:20261221103000Z00'00'").as_deref(),
            Some("2026-12-21T10:30:00Z")
        );
        assert_eq!(
            parse_pdf_date("D:20261221103000+0200").as_deref(),
            Some("2026-12-21T10:30:00+02:00")
        );
        assert_eq!(
            parse_pdf_date("D:20261221103000").as_deref(),
            Some("2026-12-21T10:30:00")
        );
        assert_eq!(parse_pdf_date("D:20261221").as_deref(), Some("2026-12-21"));
        assert_eq!(parse_pdf_date("D:202612").as_deref(), Some("2026-12"));
        assert_eq!(parse_pdf_date("D:2026").as_deref(), Some("2026"));
        assert_eq!(
            parse_pdf_date("20261221103000Z").as_deref(),
            Some("2026-12-21T10:30:00Z")
        );
    }

    #[test]
    fn parses_iso8601_passthrough_and_rejects_garbage() {
        assert_eq!(parse_pdf_date("2026-12-21").as_deref(), Some("2026-12-21"));
        assert_eq!(
            parse_pdf_date("2026-12-21T10:30:00Z").as_deref(),
            Some("2026-12-21T10:30:00Z")
        );
        assert_eq!(
            parse_pdf_date("2026-12-21T10:30:00-03:00").as_deref(),
            Some("2026-12-21T10:30:00-03:00")
        );
        assert_eq!(parse_pdf_date(""), None);
        assert_eq!(parse_pdf_date("not-a-date"), None);
        assert_eq!(parse_pdf_date("D:20261399"), None);
    }
}
