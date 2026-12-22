//! Document metadata extraction (`Meta`): title, authors, year, DOI, keywords,
//! page count, distinct fonts, language, and source file name.

use std::collections::BTreeSet;

use crate::model::{Lang, Meta, PdfInfo, RawDocument};

use super::blocks::RawBlock;
use super::headings::HeadingMap;

/// Extract structured [`Meta`] from the raw PDF document, layout blocks,
/// headings, detected language, and body-extracted keywords.
pub fn extract_meta(
    raw: &RawDocument,
    blocks: &[RawBlock],
    headings: &HeadingMap,
    first_section_idx: Option<usize>,
    body_keywords: Vec<String>,
    lang: Lang,
    source: &str,
) -> Meta {
    let title = extract_title(&raw.info, blocks, headings);
    let authors = extract_authors(&raw.info, blocks, headings.title_block, first_section_idx);
    let doi = extract_doi_from_doc(raw);
    let year = extract_year(raw, blocks);

    let keywords = if !body_keywords.is_empty() {
        body_keywords
    } else {
        raw.info
            .keywords
            .as_deref()
            .map(split_info_keywords)
            .unwrap_or_default()
    };

    let fonts = collect_distinct_fonts(raw);

    Meta {
        title,
        authors,
        year,
        doi,
        keywords,
        pages: raw.pages.len() as u32,
        fonts,
        lang,
        source: source.to_string(),
    }
}

/// Choose PDF Info title if plausible, else the largest text block on page 1.
pub fn extract_title(
    info: &PdfInfo,
    blocks: &[RawBlock],
    headings: &HeadingMap,
) -> Option<String> {
    if let Some(ref info_title) = info.title {
        let cleaned = clean_whitespace(info_title);
        if is_plausible_title(&cleaned) {
            return Some(cleaned);
        }
    }

    if let Some(idx) = headings.title_block {
        let cleaned = clean_whitespace(&blocks[idx].plain_text);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }

    // Fallback: largest text block on page 1.
    blocks
        .iter()
        .filter(|b| b.page == 1 && !b.plain_text.trim().is_empty())
        .max_by(|a, b| a.dominant_size.total_cmp(&b.dominant_size))
        .map(|b| clean_whitespace(&b.plain_text))
        .filter(|s| !s.is_empty())
}

fn is_plausible_title(s: &str) -> bool {
    let len = s.chars().count();
    if !(3..=300).contains(&len) {
        return false;
    }
    if !s.chars().any(char::is_alphabetic) {
        return false;
    }
    let lower = s.to_lowercase();
    // Reject obvious generator/filename artifacts.
    !(lower.ends_with(".pdf")
        || lower.ends_with(".doc")
        || lower.ends_with(".docx")
        || lower.ends_with(".tex")
        || lower.ends_with(".dvi")
        || lower.starts_with("microsoft word")
        || lower.starts_with("untitled")
        || lower == "document"
        || lower == "none"
        || lower == "slide 1")
}

/// Extract author names from page-1 blocks between the title and the abstract /
/// first section heading, falling back to `PdfInfo::author`.
pub fn extract_authors(
    info: &PdfInfo,
    blocks: &[RawBlock],
    title_block: Option<usize>,
    first_section_idx: Option<usize>,
) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();

    if let Some(t_idx) = title_block {
        let end = first_section_idx
            .unwrap_or(blocks.len())
            .min(blocks.len());
        for b in &blocks[(t_idx + 1).min(end)..end] {
            if b.page != 1 || b.is_preformatted {
                break;
            }
            for line in &b.lines {
                let text = line.text.trim();
                if text.is_empty() || looks_like_non_author_line(text) {
                    continue;
                }
                let parsed = split_author_line(text);
                candidates.extend(parsed);
            }
        }
    }

    if candidates.is_empty() {
        if let Some(ref info_author) = info.author {
            candidates = split_author_line(info_author);
        }
    }

    // Deduplicate preserving order.
    let mut dedup = Vec::new();
    for a in candidates {
        if !dedup
            .iter()
            .any(|e: &String| e.eq_ignore_ascii_case(&a))
        {
            dedup.push(a);
        }
    }
    dedup
}

fn looks_like_non_author_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    let trimmed = line.trim();

    // Epigraph / attribution / quotation lines
    if trimmed.starts_with("--")
        || trimmed.starts_with('—')
        || trimmed.starts_with('–')
        || trimmed.starts_with('"')
        || trimmed.starts_with('“')
        || lower.contains("lecture notes")
    {
        return true;
    }

    // Pure email or URL line
    if trimmed.contains("http://")
        || trimmed.contains("https://")
        || trimmed.contains("doi.org")
        || trimmed.starts_with("doi:")
        || (trimmed.contains('@') && !trimmed.contains(' '))
    {
        return true;
    }

    // Publication / date / copyright / correspondence metadata
    for kw in [
        "university",
        "universidade",
        "department",
        "departamento",
        "institute",
        "instituto",
        "faculty",
        "faculdade",
        "laboratory",
        "laboratório",
        "laboratorio",
        "school of",
        "center for",
        "centre for",
        "centro de",
        "college of",
        "program in",
        "programa de",
        "pós-graduação",
        "pos-graduacao",
        "received",
        "recebido",
        "accepted",
        "aceito",
        "published",
        "publicado",
        "corresponding author",
        "autor correspondente",
        "copyright",
        "©",
        "issn",
        "isbn",
        "proceedings of",
        "journal of",
        "revista ",
        "brazil",
        "brasil",
        "são paulo",
        "sao paulo",
        "rio de janeiro",
        "campinas",
        "united states",
        "usa",
        "uk",
        "germany",
        "france",
        "canada",
        "abstract",
        "resumo",
        "keywords",
        "palavras-chave",
    ] {
        if lower.contains(kw) {
            return true;
        }
    }

    // Lines starting with an affiliation number followed by a capitalized institution or address
    if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
        && trimmed.chars().count() > 25
    {
        return true;
    }

    // Lines that are mostly digits / dates (e.g. "May 2024", "12/05/2024")
    let alpha = trimmed.chars().filter(|c| c.is_alphabetic()).count();
    let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
    if alpha < 3 || (digits >= 4 && alpha <= 12) {
        return true;
    }

    // Very long prose sentence is not an author list
    if trimmed.chars().count() > 160 && trimmed.ends_with('.') {
        return true;
    }

    false
}

/// Split an author line by `,`, `;`, ` and `, ` e `, `&`, stripping emails and
/// affiliation markers/digits.
pub fn split_author_line(line: &str) -> Vec<String> {
    // Remove inline email addresses and parenthesized/bracketed notes.
    let no_emails: String = line
        .split_whitespace()
        .filter(|tok| !tok.contains('@') && !tok.contains("http"))
        .collect::<Vec<_>>()
        .join(" ");

    // Normalize separators to a single delimiter `\0`.
    let mut normalized = no_emails.replace([';', ',', '&'], "\0");
    for conj in [" and ", " AND ", " And ", " e ", " E "] {
        normalized = normalized.replace(conj, "\0");
    }

    let mut out = Vec::new();
    for part in normalized.split('\0') {
        let cleaned = clean_author_name(part);
        if is_plausible_author_name(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

fn clean_author_name(raw: &str) -> String {
    // Strip affiliation markers (digits, unicode superscripts, *, †, ‡, §, #)
    // and stray punctuation around tokens.
    let mut tokens: Vec<String> = Vec::new();
    for tok in raw.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '*' | '†' | '‡' | '§' | '#' | ',' | ';' | ':' | '(' | ')' | '[' | ']'
                        | '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹'
                        | 'ᵃ' | 'ᵇ' | 'ᶜ' | 'ᵈ'
                )
        });
        // Strip trailing single-letter affiliation markers attached directly after a name
        // only when digits/symbols were present; keep initials like "J." or "M."
        let cleaned = cleaned.trim_end_matches(|c: char| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '*' | '†' | '‡' | '§' | '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹'
                )
        });
        if !cleaned.is_empty() && cleaned.chars().any(char::is_alphabetic) {
            tokens.push(cleaned.to_string());
        }
    }
    tokens.join(" ")
}

fn is_plausible_author_name(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    // An author name typically has 2..=6 words (e.g. "Maria da Silva", "J. R. Smith").
    if !(2..=6).contains(&words.len()) {
        return false;
    }
    // Every non-particle word should start with an uppercase letter.
    let particles = ["de", "da", "do", "dos", "das", "van", "von", "del", "di", "la", "le"];
    let valid_caps = words.iter().all(|w| {
        let lw = w.to_lowercase();
        particles.contains(&lw.as_str()) || w.chars().next().is_some_and(char::is_uppercase)
    });
    valid_caps
}

/// Extract a DOI matching `10.\d{4,9}/[^\s"<>]+` from all text in the document.
pub fn extract_doi_from_doc(raw: &RawDocument) -> Option<String> {
    for page in &raw.pages {
        // Concatenate runs with spaces so DOIs spanning adjacent runs still match.
        let mut page_text = String::new();
        for (i, r) in page.runs.iter().enumerate() {
            if i > 0 {
                let prev = &page.runs[i - 1];
                let same_line = (prev.baseline - r.baseline).abs() <= 3.0;
                let gap = r.bbox.x0 - prev.bbox.x1;
                if !same_line || gap >= 1.5 {
                    page_text.push(' ');
                }
            }
            page_text.push_str(&r.text);
        }
        if let Some(doi) = find_doi(&page_text) {
            return Some(doi);
        }
    }
    if let Some(ref subj) = raw.info.subject {
        if let Some(doi) = find_doi(subj) {
            return Some(doi);
        }
    }
    None
}

/// Find the first DOI (`10.\d{4,9}/...`) inside `text`.
pub fn find_doi(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 7 < bytes.len() {
        if &bytes[i..i + 3] == b"10." {
            // Ensure not immediately preceded by an ASCII digit (e.g. "110.1234/").
            if i > 0 && bytes[i - 1].is_ascii_digit() {
                i += 1;
                continue;
            }
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let registrant_len = j - (i + 3);
            if (4..=9).contains(&registrant_len) && j < bytes.len() && bytes[j] == b'/' {
                let mut end = j + 1;
                while end < bytes.len() {
                    let b = bytes[end];
                    if b.is_ascii_whitespace()
                        || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'|')
                    {
                        break;
                    }
                    end += 1;
                }
                let raw_doi = &text[i..end];
                let cleaned = raw_doi.trim_end_matches(|c: char| {
                    matches!(c, '.' | ',' | ';' | ':' | ')' | ']' | '}')
                });
                // Must have at least 1 character after the slash.
                if cleaned.len() > (j - i) + 1 {
                    return Some(cleaned.to_string());
                }
            }
        }
        i += 1;
    }
    None
}

/// Extract publication year (1900..=2099): prefer page-1 frontmatter/header/footer
/// years, falling back to `PdfInfo::creation_date`.
pub fn extract_year(raw: &RawDocument, _blocks: &[RawBlock]) -> Option<u16> {
    // 1. Scan page 1 runs (including headers/footers/copyright lines).
    if let Some(p1) = raw.pages.first() {
        let page1_text: String = p1
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(y) = find_plausible_year(&page1_text) {
            return Some(y);
        }
    }

    // 2. Fallback to PDF Info creation_date (e.g. "2024-05-12" or "D:20240512...").
    if let Some(ref date) = raw.info.creation_date {
        if let Some(y) = find_plausible_year(date) {
            return Some(y);
        }
    }

    None
}

pub fn find_plausible_year(text: &str) -> Option<u16> {
    // Handle PDF date format "D:YYYY..." explicitly (digits run together without separators).
    if let Some(pos) = text.find("D:").or_else(|| text.find("d:")) {
        let rest = &text[pos + 2..];
        if rest.len() >= 4 && rest.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
            if let Ok(y) = rest[..4].parse::<u16>() {
                if (1950..=2099).contains(&y) {
                    return Some(y);
                }
            }
        }
    }

    // Prefer years near copyright/publication cues (`©`, `2024`, `Published`, `Received`).
    let bytes = text.as_bytes();
    let mut fallback: Option<u16> = None;
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i..i + 4].iter().all(u8::is_ascii_digit) {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let next_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit();
            if prev_ok && next_ok {
                if let Ok(y) = text[i..i + 4].parse::<u16>() {
                    if (1950..=2099).contains(&y) {
                        // Avoid grabbing a DOI registrant like "10.2024/"
                        let is_doi_part = i >= 3 && &bytes[i - 3..i] == b"10.";
                        if !is_doi_part {
                            // By characters: 24 bytes back may be inside an accented letter.
                            let before = &text[..i];
                            let ctx_start =
                                before.char_indices().rev().nth(23).map_or(0, |(at, _)| at);
                            let ctx = before[ctx_start..].to_lowercase();
                            if ctx.contains('©')
                                || ctx.contains("copyright")
                                || ctx.contains("published")
                                || ctx.contains("publicado")
                                || ctx.contains("accepted")
                                || ctx.contains("aceito")
                                || ctx.contains("d:")
                            {
                                return Some(y);
                            }
                            if fallback.is_none() {
                                fallback = Some(y);
                            }
                        }
                    }
                }
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    fallback
}

fn split_info_keywords(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn collect_distinct_fonts(raw: &RawDocument) -> Vec<String> {
    let mut set = BTreeSet::new();
    for page in &raw.pages {
        for run in &page.runs {
            let f = run.font.trim();
            if !f.is_empty() {
                set.insert(f.to_string());
            }
        }
    }
    set.into_iter().collect()
}

fn clean_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_doi_and_strips_trailing_punctuation() {
        assert_eq!(
            find_doi("Available at https://doi.org/10.1145/3544548.3581234."),
            Some("10.1145/3544548.3581234".to_string())
        );
        assert_eq!(
            find_doi("DOI: 10.1000/xyz-123, published in 2024."),
            Some("10.1000/xyz-123".to_string())
        );
        assert_eq!(find_doi("Version 10.2 is out."), None);
    }

    #[test]
    fn splits_and_cleans_en_and_pt_authors() {
        assert_eq!(
            split_author_line("Alice Smith¹*, Bob Jones² and Carol Lee¹"),
            vec!["Alice Smith", "Bob Jones", "Carol Lee"]
        );
        assert_eq!(
            split_author_line("Maria da Silva1, João Pereira2 e Ana Costa1 ana@usp.br"),
            vec!["Maria da Silva", "João Pereira", "Ana Costa"]
        );
    }

    #[test]
    fn rejects_implausible_pdf_info_titles() {
        assert!(!is_plausible_title("Microsoft Word - paper_final.docx"));
        assert!(!is_plausible_title("article.pdf"));
        assert!(!is_plausible_title("Untitled"));
        assert!(is_plausible_title("Layout Analysis for Academic PDFs"));
    }

    #[test]
    fn extracts_plausible_years() {
        assert_eq!(find_plausible_year("Published May 2024 in Journal"), Some(2024));
        assert_eq!(find_plausible_year("DOI 10.2020/abc © 2023 ACM"), Some(2023));
        assert_eq!(find_plausible_year("D:20220315120000Z"), Some(2022));
    }

    #[test]
    fn finds_years_after_accented_text() {
        // At every distance, so that any fixed number of bytes back would at
        // some point fall inside a letter of two or three bytes.
        for letter in ["ç", "ã", "—", "𝑥"] {
            for n in 0..30 {
                let text = format!("{}{}2024", letter.repeat(3), "a ".repeat(n));
                assert_eq!(find_plausible_year(&text), Some(2024), "{text}");
                let text = format!("{} publicado em {}2023", letter.repeat(n), letter);
                assert_eq!(find_plausible_year(&text), Some(2023), "{text}");
            }
        }
    }

    #[test]
    fn rejects_epigraph_attribution_lines_as_authors() {
        assert!(looks_like_non_author_line(
            "-- H. Lindholm, Lecture Notes on Stiff Systems"
        ));
        assert!(looks_like_non_author_line("— Albert Einstein"));
        assert!(!looks_like_non_author_line(
            "Nadia Kowalski, Thomas Lindholm"
        ));
    }
}
