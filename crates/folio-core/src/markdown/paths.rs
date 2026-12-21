//! Filesystem-safe Obsidian note file names and ASCII asset-folder slugs.

const MAX_NOTE_FILENAME_CHARS: usize = 120;
const NOTE_EXTENSION: &str = ".md";
const MAX_NOTE_STEM_CHARS: usize = MAX_NOTE_FILENAME_CHARS - NOTE_EXTENSION.len();

/// Build a filesystem- and Obsidian-safe note file name (`<Title>.md`).
///
/// Strips `\ / : * ? " < > | # ^ [ ]`, collapses runs of whitespace to single
/// spaces, caps total length at 120 characters (including `.md`), and falls
/// back to the stem of `source` (or `"Untitled.md"` if both are empty after
/// sanitization).
pub fn note_file_name(title: Option<&str>, source: &str) -> String {
    let stem = title
        .map(sanitize_note_stem)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let source_stem = extract_file_stem(source);
            let sanitized = sanitize_note_stem(source_stem);
            if sanitized.is_empty() { None } else { Some(sanitized) }
        })
        .unwrap_or_else(|| "Untitled".to_string());

    format!("{stem}{NOTE_EXTENSION}")
}

/// Fold a string into a lowercase ASCII dash-separated slug suitable for
/// asset folder names (e.g. `"Análise de Dados: Parte 1"` -> `"analise-de-dados-parte-1"`).
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_dash = false;

    for ch in s.chars() {
        // Ignore Unicode combining diacritical marks (handles NFD-decomposed accents).
        if is_combining_mark(ch) {
            continue;
        }

        if let Some(folded) = fold_to_ascii_alnum(ch) {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push_str(folded);
        } else if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }

    out
}

fn extract_file_stem(source: &str) -> &str {
    // Handle both POSIX `/` and Windows `\` separators regardless of host OS.
    let file_name = source.rsplit(['/', '\\']).next().unwrap_or(source);
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem,
        _ => file_name,
    }
}

fn sanitize_note_stem(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut prev_space = true;

    for ch in raw.chars() {
        if is_forbidden_note_char(ch) {
            continue;
        }
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }

    let trimmed = cleaned.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let mut truncated: String = trimmed.chars().take(MAX_NOTE_STEM_CHARS).collect();
    while truncated.ends_with(|c: char| c.is_whitespace() || c == '.') {
        truncated.pop();
    }
    truncated
}

fn is_forbidden_note_char(ch: char) -> bool {
    matches!(
        ch,
        '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']'
    )
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn fold_to_ascii_alnum(ch: char) -> Option<&'static str> {
    match ch {
        // Latin-1 Supplement (covers Portuguese, Spanish, French, German, Italian, Nordic)
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ª' => Some("a"),
        'Æ' | 'æ' => Some("ae"),
        'Ç' | 'ç' => Some("c"),
        'È' | 'É' | 'Ê' | 'Ë' | 'è' | 'é' | 'ê' | 'ë' => Some("e"),
        'Ì' | 'Í' | 'Î' | 'Ï' | 'ì' | 'í' | 'î' | 'ï' => Some("i"),
        'Ð' | 'ð' => Some("d"),
        'Ñ' | 'ñ' => Some("n"),
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'º' => Some("o"),
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'ù' | 'ú' | 'û' | 'ü' => Some("u"),
        'Ý' | 'ý' | 'ÿ' | 'Ÿ' => Some("y"),
        'Þ' | 'þ' => Some("th"),
        'ß' => Some("ss"),
        '¹' => Some("1"),
        '²' => Some("2"),
        '³' => Some("3"),

        // Latin Extended-A
        'Ā' | 'ā' | 'Ă' | 'ă' | 'Ą' | 'ą' => Some("a"),
        'Ć' | 'ć' | 'Ĉ' | 'ĉ' | 'Ċ' | 'ċ' | 'Č' | 'č' => Some("c"),
        'Ď' | 'ď' | 'Đ' | 'đ' => Some("d"),
        'Ē' | 'ē' | 'Ĕ' | 'ĕ' | 'Ė' | 'ė' | 'Ę' | 'ę' | 'Ě' | 'ě' => Some("e"),
        'Ĝ' | 'ĝ' | 'Ğ' | 'ğ' | 'Ġ' | 'ġ' | 'Ģ' | 'ģ' => Some("g"),
        'Ĥ' | 'ĥ' | 'Ħ' | 'ħ' => Some("h"),
        'Ĩ' | 'ĩ' | 'Ī' | 'ī' | 'Ĭ' | 'ĭ' | 'Į' | 'į' | 'İ' | 'ı' => Some("i"),
        'Ĳ' | 'ĳ' => Some("ij"),
        'Ĵ' | 'ĵ' => Some("j"),
        'Ķ' | 'ķ' | 'ĸ' => Some("k"),
        'Ĺ' | 'ĺ' | 'Ļ' | 'ļ' | 'Ľ' | 'ľ' | 'Ŀ' | 'ŀ' | 'Ł' | 'ł' => Some("l"),
        'Ń' | 'ń' | 'Ņ' | 'ņ' | 'Ň' | 'ň' | 'ŉ' | 'Ŋ' | 'ŋ' => Some("n"),
        'Ō' | 'ō' | 'Ŏ' | 'ŏ' | 'Ő' | 'ő' => Some("o"),
        'Œ' | 'œ' => Some("oe"),
        'Ŕ' | 'ŕ' | 'Ŗ' | 'ŗ' | 'Ř' | 'ř' => Some("r"),
        'Ś' | 'ś' | 'Ŝ' | 'ŝ' | 'Ş' | 'ş' | 'Š' | 'š' | 'ſ' => Some("s"),
        'Ţ' | 'ţ' | 'Ť' | 'ť' | 'Ŧ' | 'ŧ' => Some("t"),
        'Ũ' | 'ũ' | 'Ū' | 'ū' | 'Ŭ' | 'ŭ' | 'Ů' | 'ů' | 'Ű' | 'ű' | 'Ų' | 'ų' => Some("u"),
        'Ŵ' | 'ŵ' => Some("w"),
        'Ŷ' | 'ŷ' => Some("y"),
        'Ź' | 'ź' | 'Ż' | 'ż' | 'Ž' | 'ž' => Some("z"),

        _ => None,
    }
}
