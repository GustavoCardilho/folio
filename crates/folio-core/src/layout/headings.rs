//! Body font-size detection and heading level ranking (levels 1..=6).

use std::collections::HashMap;

use crate::model::TextRun;

use super::blocks::{starts_with_abstract_label, starts_with_keywords_label, RawBlock};

/// Result of heading classification over a document's [`RawBlock`]s.
#[derive(Debug, Clone)]
pub struct HeadingMap {
    pub body_size: f32,
    /// Index of the level-1 article title block (if detected on page 1).
    pub title_block: Option<usize>,
    /// Map from `RawBlock` index -> heading level (`1..=6`).
    pub levels: HashMap<usize, u8>,
}

/// Detect the document's body font size as the most frequent font size
/// (bucketed to 0.5pt) weighted by non-whitespace character count.
pub fn detect_body_size(page_runs: &[Vec<TextRun>]) -> f32 {
    let mut buckets: HashMap<i32, (usize, f32)> = HashMap::new(); // half_pt -> (chars, weighted_sum)
    for runs in page_runs {
        for r in runs {
            if !r.size.is_finite() || r.size <= 0.0 {
                continue;
            }
            let chars = r.text.chars().filter(|c| !c.is_whitespace()).count();
            if chars == 0 {
                continue;
            }
            let key = (r.size * 2.0).round() as i32;
            let entry = buckets.entry(key).or_insert((0, 0.0));
            entry.0 += chars;
            entry.1 += r.size * chars as f32;
        }
    }

    buckets
        .into_iter()
        .max_by(|a, b| a.1 .0.cmp(&b.1 .0).then_with(|| a.0.cmp(&b.0)))
        .map(|(_, (chars, sum))| sum / chars as f32)
        .unwrap_or(10.0)
}

/// Classify title (level 1) and section headings (levels 2..=6).
pub fn classify_headings(blocks: &[RawBlock], body_size: f32) -> HeadingMap {
    let mut levels = HashMap::new();
    if blocks.is_empty() {
        return HeadingMap {
            body_size,
            title_block: None,
            levels,
        };
    }

    // 1. Identify title block on page 1: largest font block in the top half of
    //    page 1 (before any clear section heading like Abstract/Introduction).
    let title_block = find_title_block(blocks, body_size);
    if let Some(t_idx) = title_block {
        levels.insert(t_idx, 1);
    }

    let title_size_bucket = title_block.map(|i| size_bucket(blocks[i].dominant_size));
    let body_bucket = size_bucket(body_size);

    // 2. Gather candidate section headings (excluding title, footnotes, preformatted,
    //    inline abstract/keywords, and blocks immediately in the author zone on page 1).
    let author_zone_end = find_author_zone_end(blocks, title_block, body_size);

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum HeadingTier {
        /// Distinct font size bucket strictly larger than body size (sorted descending).
        LargerSize { bucket: i32, num_depth: u8 },
        /// Body-size bold (or known section) heading, optionally distinguished by numbering depth.
        BodyBold { num_depth: u8 },
    }

    let mut candidates: Vec<(usize, HeadingTier)> = Vec::new();
    let mut in_references = false;

    for (idx, b) in blocks.iter().enumerate() {
        if Some(idx) == title_block {
            continue;
        }
        if b.is_preformatted {
            continue;
        }
        let text = b.plain_text.trim();
        if text.is_empty() || text.chars().count() > 180 || b.lines.len() > 3 {
            continue;
        }
        if starts_with_keywords_label(text) || starts_with_abstract_label(text) {
            continue;
        }
        // Skip small-font blocks (footnotes, captions).
        if b.dominant_size < body_size - 0.6 {
            continue;
        }

        // Skip author/affiliation lines right below the title on page 1 unless
        // they are clearly a known section heading (e.g. "Abstract", "1 Introduction").
        let is_known_sec = is_known_section_heading(text);
        let num_depth = numbered_heading_depth(text);
        if b.page == 1 && idx < author_zone_end && !is_known_sec && num_depth.is_none() {
            continue;
        }

        // Once inside References, only Appendix/Annex headings break out.
        if in_references {
            if is_appendix_heading(text) {
                in_references = false;
            } else {
                continue;
            }
        }

        let bucket = size_bucket(b.dominant_size);
        let is_larger = b.dominant_size >= body_size + 0.75;
        let is_bold_body = !is_larger
            && b.dominant_size >= body_size - 0.5
            && b.bold_ratio >= 0.75
            && b.lines.len() <= 2
            && text.chars().count() <= 110;

        let is_heading = if is_larger {
            // Larger font text is a heading if it looks like a title/heading
            // (not a giant multi-sentence paragraph or display equation).
            // Strip any leading section number (`1. `, `2.1. `, `I. `) before
            // counting sentence boundaries so `1. Introduction` is not mistaken
            // for two sentences.
            let body_part = strip_leading_section_number(text);
            let sentence_count = body_part.matches(". ").count();
            sentence_count == 0
                && !looks_like_equation_line(text)
                && !text.ends_with(',')
                && !text.ends_with(';')
                && (text.chars().count() <= 140 || num_depth.is_some() || is_known_sec)
        } else if is_bold_body {
            // Bold body-size short line: numbered (`1 Introduction`, `2.1 Método`),
            // known section title (`Abstract`, `Resumo`, `References`, `Conclusão`),
            // or short standalone heading without trailing sentence punctuation.
            num_depth.is_some()
                || is_known_sec
                || (b.lines.len() == 1
                    && text.chars().count() <= 70
                    && !text.ends_with('.')
                    && !text.ends_with(',')
                    && !text.ends_with(';')
                    && !text.ends_with(':')
                    && next_block_is_body_prose(blocks, idx, body_size))
        } else {
            is_known_sec
                && b.lines.len() == 1
                && text.chars().count() <= 50
                && (is_all_caps_heading(text)
                    || b.bold_ratio >= 0.5
                    || b.align == crate::model::Align::Center)
        };

        if is_heading {
            if is_references_heading(text) {
                in_references = true;
            }
            let tier = if is_larger && Some(bucket) != Some(body_bucket) {
                // If multiple section headings share the same larger font size
                // (e.g. 12pt for `1 Intro` and 12pt for `1.1 Sub`), use numbering
                // depth to separate them cleanly; otherwise treat unnumbered as depth 1.
                HeadingTier::LargerSize {
                    bucket,
                    num_depth: num_depth.unwrap_or(1),
                }
            } else {
                HeadingTier::BodyBold {
                    num_depth: num_depth.unwrap_or(1),
                }
            };
            candidates.push((idx, tier));
        }
    }

    // 3. Rank distinct tiers to heading levels 2..=6.
    //    Larger sizes come first (descending by size bucket, then ascending by num_depth).
    //    Body-bold tiers follow (ascending by num_depth).
    let mut larger_tiers: Vec<(i32, u8)> = candidates
        .iter()
        .filter_map(|(_, t)| match *t {
            HeadingTier::LargerSize { bucket, num_depth } => Some((bucket, num_depth)),
            _ => None,
        })
        .collect();
    larger_tiers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    larger_tiers.dedup();

    let mut body_depths: Vec<u8> = candidates
        .iter()
        .filter_map(|(_, t)| match *t {
            HeadingTier::BodyBold { num_depth } => Some(num_depth),
            _ => None,
        })
        .collect();
    body_depths.sort_unstable();
    body_depths.dedup();

    // If a section heading happens to have the exact same font size as the
    // title (rare, e.g. uniform-size doc), it still starts at level 2.
    let _ = title_size_bucket;

    let mut tier_to_level: HashMap<HeadingTier, u8> = HashMap::new();
    let mut next_level: u8 = 2;

    for (bucket, num_depth) in larger_tiers {
        tier_to_level.insert(
            HeadingTier::LargerSize { bucket, num_depth },
            next_level.min(6),
        );
        if next_level < 6 {
            next_level += 1;
        }
    }

    for num_depth in body_depths {
        tier_to_level.insert(HeadingTier::BodyBold { num_depth }, next_level.min(6));
        if next_level < 6 {
            next_level += 1;
        }
    }

    for (idx, tier) in candidates {
        if let Some(&lvl) = tier_to_level.get(&tier) {
            levels.insert(idx, lvl.clamp(2, 6));
        }
    }

    HeadingMap {
        body_size,
        title_block,
        levels,
    }
}

fn find_title_block(blocks: &[RawBlock], body_size: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, b) in blocks.iter().enumerate() {
        if b.page != 1 {
            break;
        }
        // Only consider the upper 55% of page 1 for the article title.
        if b.page_height > 0.0 && b.bbox.y0 > b.page_height * 0.55 {
            continue;
        }
        if b.is_preformatted {
            continue;
        }
        let text = b.plain_text.trim();
        if text.is_empty() || text.chars().count() < 4 || text.chars().count() > 260 {
            continue;
        }
        if !text.chars().any(char::is_alphabetic) {
            continue;
        }
        if is_known_section_heading(text)
            || starts_with_abstract_label(text)
            || starts_with_keywords_label(text)
        {
            // Once we hit Abstract or Introduction on page 1, stop looking for title.
            if best.is_some() {
                break;
            }
            continue;
        }

        // Prefer strictly larger font than body size.
        if b.dominant_size >= body_size + 1.0
            && best.is_none_or(|(_, best_sz)| b.dominant_size > best_sz + 0.4)
        {
            best = Some((idx, b.dominant_size));
        }
    }
    best.map(|(i, _)| i)
}

fn find_author_zone_end(blocks: &[RawBlock], title_block: Option<usize>, body_size: f32) -> usize {
    let Some(t_idx) = title_block else {
        return 0;
    };
    for (idx, b) in blocks.iter().enumerate().skip(t_idx + 1) {
        if b.page != 1 {
            return idx;
        }
        let text = b.plain_text.trim();
        if is_known_section_heading(text)
            || starts_with_abstract_label(text)
            || starts_with_keywords_label(text)
            || numbered_heading_depth(text).is_some()
        {
            return idx;
        }
        // If we encounter a long body paragraph (> 200 chars), author zone already ended.
        if text.chars().count() > 200 && (b.dominant_size - body_size).abs() <= 1.0 {
            return idx;
        }
    }
    blocks.len()
}

fn next_block_is_body_prose(blocks: &[RawBlock], idx: usize, body_size: f32) -> bool {
    let Some(next) = blocks.get(idx + 1) else {
        return false;
    };
    (next.dominant_size - body_size).abs() <= 1.0
        && next.bold_ratio < 0.5
        && next.plain_text.trim().chars().count() >= 40
}

fn size_bucket(size: f32) -> i32 {
    (size * 2.0).round() as i32
}

/// Detect numbered section prefixes (`1 Intro`, `1. Intro`, `2.1. Método`,
/// `I. INTRODUCTION`, `A. Appendix`) and return the nesting depth (1, 2, 3...).
pub fn numbered_heading_depth(text: &str) -> Option<u8> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }

    // Split leading token from title body.
    let mut parts = t.splitn(2, char::is_whitespace);
    let prefix = parts.next()?;
    let rest = parts.next()?.trim();
    if rest.is_empty() || !rest.chars().any(char::is_alphabetic) {
        return None;
    }
    // Reject figure/table captions like "1. Accuracy per epoch" only if it's a long sentence.
    if rest.chars().count() > 110 {
        return None;
    }

    // Arabic dotted numbering: "1", "1.", "2.1", "2.1.", "3.1.2"
    let trimmed_prefix = prefix.trim_end_matches('.');
    if !trimmed_prefix.is_empty()
        && trimmed_prefix
            .split('.')
            .all(|seg| !seg.is_empty() && seg.len() <= 2 && seg.chars().all(|c| c.is_ascii_digit()))
    {
        // Avoid misclassifying years like "2024 Conference..." as a section number.
        if trimmed_prefix.len() == 4 && !trimmed_prefix.contains('.') {
            return None;
        }
        let depth = trimmed_prefix.split('.').count().min(5) as u8;
        // Require rest to start with uppercase letter (or quote/paren + uppercase).
        if rest.chars().next().is_some_and(char::is_uppercase) {
            return Some(depth);
        }
    }

    // Roman numeral section prefix: "I.", "II.", "III.", "IV.", "V.", "VI."
    if let Some(roman) = prefix.strip_suffix('.') {
        if matches!(
            roman,
            "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX" | "X"
        ) && rest.chars().next().is_some_and(char::is_uppercase)
        {
            return Some(1);
        }
    }

    None
}

/// Return true if `text` matches a known academic section title in EN or PT.
pub fn is_known_section_heading(text: &str) -> bool {
    let norm = normalize_heading_name(text);
    matches!(
        norm.as_str(),
        "abstract"
            | "resumo"
            | "summary"
            | "introduction"
            | "introdução"
            | "introducao"
            | "background"
            | "related work"
            | "trabalhos relacionados"
            | "literature review"
            | "revisão da literatura"
            | "revisao da literatura"
            | "theoretical background"
            | "fundamentação teórica"
            | "fundamentacao teorica"
            | "methods"
            | "method"
            | "methodology"
            | "métodos"
            | "metodos"
            | "método"
            | "metodo"
            | "metodologia"
            | "materials and methods"
            | "materiais e métodos"
            | "materiais e metodos"
            | "experimental setup"
            | "experiments"
            | "experimentos"
            | "evaluation"
            | "avaliação"
            | "avaliacao"
            | "results"
            | "resultados"
            | "discussion"
            | "discussão"
            | "discussao"
            | "results and discussion"
            | "resultados e discussão"
            | "resultados e discussao"
            | "conclusion"
            | "conclusions"
            | "conclusão"
            | "conclusao"
            | "conclusões"
            | "conclusoes"
            | "considerações finais"
            | "consideracoes finais"
            | "future work"
            | "trabalhos futuros"
            | "acknowledgments"
            | "acknowledgements"
            | "agradecimentos"
            | "references"
            | "referências"
            | "referencias"
            | "referências bibliográficas"
            | "referencias bibliograficas"
            | "bibliography"
            | "bibliografia"
            | "works cited"
            | "appendix"
            | "apêndice"
            | "apendice"
            | "annex"
            | "anexo"
            | "funding"
            | "data availability"
    )
}

pub fn is_abstract_heading(text: &str) -> bool {
    let norm = normalize_heading_name(text);
    matches!(norm.as_str(), "abstract" | "resumo" | "summary")
}

pub fn is_references_heading(text: &str) -> bool {
    let norm = normalize_heading_name(text);
    matches!(
        norm.as_str(),
        "references"
            | "referências"
            | "referencias"
            | "referências bibliográficas"
            | "referencias bibliograficas"
            | "bibliography"
            | "bibliografia"
            | "works cited"
    )
}

pub fn is_appendix_heading(text: &str) -> bool {
    let norm = normalize_heading_name(text);
    norm == "appendix"
        || norm.starts_with("appendix ")
        || norm == "apêndice"
        || norm == "apendice"
        || norm.starts_with("apêndice ")
        || norm.starts_with("apendice ")
        || norm == "annex"
        || norm == "anexo"
}

fn normalize_heading_name(text: &str) -> String {
    let trimmed = text.trim().trim_end_matches(':').trim();
    // Strip optional leading section number ("1. Introduction" -> "Introduction").
    let without_num = if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let f = first.trim_end_matches('.');
        let is_num = !f.is_empty()
            && (f.split('.').all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                || matches!(f, "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX" | "X"));
        if is_num {
            rest.trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    without_num
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn strip_leading_section_number(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let f = first.trim_end_matches('.');
        let is_num = !f.is_empty()
            && (f
                .split('.')
                .all(|s| !s.is_empty() && s.len() <= 2 && s.chars().all(|c| c.is_ascii_digit()))
                || matches!(
                    f,
                    "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX" | "X"
                ));
        if is_num {
            return rest.trim();
        }
    }
    trimmed
}

fn looks_like_equation_line(text: &str) -> bool {
    text.contains(" = ")
        || text.contains("<=")
        || text.contains(">=")
        || text.contains("exp(")
        || text.contains('∑')
        || text.contains('∫')
}

fn is_all_caps_heading(text: &str) -> bool {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 3 && letters.iter().all(|c| c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::blocks::group_pages_into_blocks;
    use crate::layout::columns::layout_page;
    use crate::model::{Lang, Rect};

    fn mk_run(text: &str, x0: f32, x1: f32, y: f32, size: f32, bold: bool) -> TextRun {
        TextRun {
            text: text.to_string(),
            font: if bold { "Times-Bold" } else { "Times-Roman" }.to_string(),
            size,
            bold,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(x0, y - size * 0.8, x1, y + size * 0.2),
            baseline: y,
        }
    }

    #[test]
    fn detects_body_size_by_char_count() {
        let runs = vec![vec![
            mk_run("Title", 72.0, 200.0, 60.0, 18.0, true),
            mk_run("1 Introduction", 72.0, 200.0, 100.0, 12.0, true),
            mk_run("This is a long body paragraph with many characters in ten point font.", 72.0, 500.0, 125.0, 10.0, false),
        ]];
        assert!((detect_body_size(&runs) - 10.0).abs() < 0.1);
    }

    #[test]
    fn ranks_title_and_nested_headings_up_to_level_6() {
        let runs = vec![
            mk_run("Article Main Title", 100.0, 400.0, 60.0, 18.0, true),
            mk_run("1 Introduction", 72.0, 200.0, 120.0, 13.0, true),
            mk_run("Body paragraph text explaining the main problem in detail for testing.", 72.0, 500.0, 145.0, 10.0, false),
            mk_run("1.1 Background", 72.0, 200.0, 180.0, 11.5, true),
            mk_run("More body paragraph text explaining background concepts in detail.", 72.0, 500.0, 205.0, 10.0, false),
            mk_run("1.1.1 Specific Detail", 72.0, 220.0, 240.0, 10.0, true),
            mk_run("Final body paragraph text elaborating on the specific detail here.", 72.0, 500.0, 265.0, 10.0, false),
        ];
        let body = detect_body_size(std::slice::from_ref(&runs));
        let layout = layout_page(1, 612.0, 792.0, &runs);
        let blocks = group_pages_into_blocks(&[layout], body, Lang::En);
        let hmap = classify_headings(&blocks, body);

        assert_eq!(hmap.title_block, Some(0));
        assert_eq!(hmap.levels.get(&0), Some(&1)); // Title
        assert_eq!(hmap.levels.get(&1), Some(&2)); // 13pt
        assert_eq!(hmap.levels.get(&3), Some(&3)); // 11.5pt
        assert_eq!(hmap.levels.get(&5), Some(&4)); // 10pt bold
    }

    #[test]
    fn classifies_dotted_numbered_section_headings_and_skips_equations() {
        let runs = vec![
            mk_run("Article Main Title", 100.0, 400.0, 60.0, 17.0, true),
            mk_run("1. Introduction", 72.0, 200.0, 120.0, 13.0, true),
            mk_run(
                "Body paragraph text explaining the problem in ten point font across the column.",
                72.0,
                500.0,
                145.0,
                10.0,
                false,
            ),
            mk_run("k(T) = A * exp(-Ea / (R * T))", 200.0, 380.0, 175.0, 11.0, false),
            mk_run("2. Metodologia e Fluxo", 72.0, 240.0, 210.0, 13.0, true),
            mk_run(
                "More ten point body prose describing methodology and curation steps in detail.",
                72.0,
                500.0,
                235.0,
                10.0,
                false,
            ),
            mk_run("2.1 Padronização de Metadados", 72.0, 240.0, 270.0, 11.5, true),
            mk_run(
                "Subsection body text elaborating on metadata standardization practices here.",
                72.0,
                500.0,
                295.0,
                10.0,
                false,
            ),
        ];
        let body = detect_body_size(std::slice::from_ref(&runs));
        let layout = layout_page(1, 612.0, 792.0, &runs);
        let blocks = group_pages_into_blocks(&[layout], body, Lang::En);
        let hmap = classify_headings(&blocks, body);

        assert_eq!(hmap.levels.get(&0), Some(&1)); // Title
        assert_eq!(hmap.levels.get(&1), Some(&2)); // 1. Introduction
        assert_eq!(hmap.levels.get(&3), None);     // Equation must NOT be a heading
        assert_eq!(hmap.levels.get(&4), Some(&2)); // 2. Metodologia e Fluxo
        assert_eq!(hmap.levels.get(&6), Some(&3)); // 2.1 Padronização de Metadados
    }

    #[test]
    fn parses_numbered_heading_depths() {
        assert_eq!(numbered_heading_depth("1 Introduction"), Some(1));
        assert_eq!(numbered_heading_depth("2. Método"), Some(1));
        assert_eq!(numbered_heading_depth("2.1 Evaluation"), Some(2));
        assert_eq!(numbered_heading_depth("3.2.1 Details"), Some(3));
        assert_eq!(numbered_heading_depth("II. RELATED WORK"), Some(1));
        assert_eq!(numbered_heading_depth("2024 Proceedings"), None);
    }
}
