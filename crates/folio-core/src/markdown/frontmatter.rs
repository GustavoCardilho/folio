//! YAML frontmatter serialization for Obsidian notes.

use crate::model::{Lang, Meta};

use super::RenderOptions;

/// Render the YAML frontmatter block (`---\n...\n---`), without trailing newline.
pub(crate) fn render_frontmatter(meta: &Meta, opts: &RenderOptions) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("---".to_string());

    if let Some(title) = non_empty_trimmed(meta.title.as_deref()) {
        lines.push(format!("title: {}", format_yaml_scalar(title)));
    }

    push_yaml_list(&mut lines, "authors", &meta.authors);

    if let Some(year) = meta.year {
        lines.push(format!("year: {year}"));
    }

    if let Some(doi) = non_empty_trimmed(meta.doi.as_deref()) {
        lines.push(format!("doi: {}", format_yaml_scalar(doi)));
    }

    push_yaml_list(&mut lines, "keywords", &meta.keywords);

    let lang_str = match meta.lang {
        Lang::En => "en",
        Lang::Pt => "pt",
    };
    lines.push(format!("lang: {lang_str}"));
    lines.push(format!("pages: {}", meta.pages));

    push_yaml_list(&mut lines, "fonts", &meta.fonts);

    if let Some(source) = non_empty_trimmed(Some(meta.source.as_str())) {
        lines.push(format!("source: {}", format_yaml_scalar(source)));
    }

    if let Some(source_id) = non_empty_trimmed(Some(opts.source_id.as_str())) {
        lines.push(format!("source_id: {}", format_yaml_scalar(source_id)));
    }

    if let Some(converted_at) = non_empty_trimmed(Some(opts.converted_at.as_str())) {
        lines.push(format!("converted_at: {}", format_yaml_scalar(converted_at)));
    }

    lines.push("tags: [article]".to_string());
    lines.push("---".to_string());

    lines.join("\n")
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn push_yaml_list(lines: &mut Vec<String>, key: &str, items: &[String]) {
    let filtered: Vec<&str> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if filtered.is_empty() {
        return;
    }
    lines.push(format!("{key}:"));
    for item in filtered {
        lines.push(format!("  - {}", format_yaml_scalar(item)));
    }
}

/// Format a YAML scalar string: plain when unambiguous and safe across YAML 1.1/1.2
/// (including Obsidian's parser), double-quoted with proper escapes otherwise.
pub(crate) fn format_yaml_scalar(s: &str) -> String {
    if !needs_yaml_quotes(s) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\x0b' => out.push_str("\\v"),
            '\x0c' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\x1b' => out.push_str("\\e"),
            '\u{0085}' => out.push_str("\\N"),
            '\u{00A0}' => out.push_str("\\_"),
            '\u{2028}' => out.push_str("\\L"),
            '\u{2029}' => out.push_str("\\P"),
            c if c.is_control() => {
                use std::fmt::Write;
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn needs_yaml_quotes(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }

    let first = s.chars().next().unwrap();
    let last = s.chars().last().unwrap();
    if first.is_whitespace() || last.is_whitespace() {
        return true;
    }

    if matches!(
        first,
        '-' | '?'
            | ':'
            | ','
            | '['
            | ']'
            | '{'
            | '}'
            | '#'
            | '&'
            | '*'
            | '!'
            | '|'
            | '>'
            | '\''
            | '"'
            | '%'
            | '@'
            | '`'
            | '~'
    ) {
        return true;
    }

    if s == "---" || s == "..." || s.starts_with("---") || s.starts_with("...") {
        return true;
    }

    for ch in s.chars() {
        if ch.is_control()
            || matches!(
                ch,
                ':' | '#'
                    | '"'
                    | '\''
                    | '\\'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '\u{0085}'
                    | '\u{00A0}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        {
            return true;
        }
    }

    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "null"
            | "~"
            | "true"
            | "false"
            | "yes"
            | "no"
            | "on"
            | "off"
            | "y"
            | "n"
            | ".nan"
            | ".inf"
            | "+.inf"
            | "-.inf"
            | "nan"
            | "inf"
            | "+inf"
            | "-inf"
    ) {
        return true;
    }

    if looks_like_yaml_number(s) || looks_like_iso_date(s) {
        return true;
    }

    false
}

fn looks_like_yaml_number(s: &str) -> bool {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if body.is_empty() {
        return false;
    }

    // YAML 1.1 / 1.2 base-prefixed integers (0x, 0o, 0b).
    if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit() || c == '_');
    }
    if let Some(oct) = body.strip_prefix("0o").or_else(|| body.strip_prefix("0O")) {
        return !oct.is_empty() && oct.chars().all(|c| matches!(c, '0'..='7' | '_'));
    }
    if let Some(bin) = body.strip_prefix("0b").or_else(|| body.strip_prefix("0B")) {
        return !bin.is_empty() && bin.chars().all(|c| matches!(c, '0' | '1' | '_'));
    }

    let compact: String = body.chars().filter(|&c| c != '_').collect();
    if compact.is_empty() {
        return false;
    }
    compact.parse::<i64>().is_ok() || compact.parse::<f64>().is_ok()
}

fn looks_like_iso_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 10 {
        return false;
    }
    let is_ymd = bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    is_ymd && (bytes.len() == 10 || matches!(bytes[10], b'T' | b't' | b' '))
}
