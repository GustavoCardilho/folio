//! Running header, running footer, and standalone page-number removal.

use std::collections::{HashMap, HashSet};

use crate::model::{Page, TextRun};

use super::lines::is_finite_rect;

#[derive(Debug, Clone)]
struct MarginLine {
    page_idx: usize,
    y_center: f32,
    is_top: bool,
    run_indices: Vec<usize>,
    raw_text: String,
    norm_with_digits: String,
    norm_no_digits: String,
}

/// Remove running headers, running footers, and standalone page numbers from
/// every page, returning a parallel `Vec<Vec<TextRun>>` of kept runs per page.
///
/// The input `page_runs` should already have figure-interior runs removed (or
/// be raw page runs).
pub fn remove_headers_footers(pages: &[Page], page_runs: &[Vec<TextRun>]) -> Vec<Vec<TextRun>> {
    if pages.is_empty() || pages.len() != page_runs.len() {
        return page_runs.to_vec();
    }

    let mut drop_flags: Vec<Vec<bool>> = page_runs.iter().map(|r| vec![false; r.len()]).collect();
    let mut candidates: Vec<MarginLine> = Vec::new();
    let body_size = estimate_body_size(page_runs);
    let p1_hints = extract_page1_header_hints(pages.first(), page_runs.first(), body_size);

    for (p_idx, (page, runs)) in pages.iter().zip(page_runs.iter()).enumerate() {
        if page.height <= 0.0 || runs.is_empty() {
            continue;
        }
        let header_limit = page.height * 0.12;
        let footer_limit = page.height * 0.88;

        let line_groups = cluster_margin_lines(runs, header_limit, footer_limit);
        for (y_center, is_top, indices) in line_groups {
            let text = join_indexed_runs(runs, &indices);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }

            // Standalone page number in header or footer margin -> always drop.
            if is_standalone_page_number(trimmed) {
                for &idx in &indices {
                    drop_flags[p_idx][idx] = true;
                }
                continue;
            }

            let norm_with_digits = normalize_for_repeat(trimmed, false);
            let norm_no_digits = normalize_for_repeat(trimmed, true);

            candidates.push(MarginLine {
                page_idx: p_idx,
                y_center,
                is_top,
                run_indices: indices,
                raw_text: trimmed.to_string(),
                norm_with_digits,
                norm_no_digits,
            });
        }
    }

    // Group repeated margin lines across >= 2 distinct pages at similar y.
    if pages.len() >= 2 {
        // Key: (is_top, normalized_text) -> list of indices into `candidates`.
        let mut by_key: HashMap<(bool, String), Vec<usize>> = HashMap::new();
        for (ci, cand) in candidates.iter().enumerate() {
            let key_text = if !cand.norm_no_digits.is_empty() {
                cand.norm_no_digits.clone()
            } else {
                cand.norm_with_digits.clone()
            };
            if key_text.len() < 2 {
                continue;
            }
            by_key.entry((cand.is_top, key_text)).or_default().push(ci);
        }

        for ((_is_top, key_text), group) in by_key {
            if group.len() < 2 {
                continue;
            }
            // Don't strip genuine section headings that somehow appeared near top.
            if is_protected_heading(&key_text) {
                continue;
            }
            // Verify that at least 2 distinct pages share a similar y coordinate (±18pt).
            for &ci in &group {
                let y = candidates[ci].y_center;
                let distinct_pages: HashSet<usize> = group
                    .iter()
                    .filter(|&&other| (candidates[other].y_center - y).abs() <= 18.0)
                    .map(|&other| candidates[other].page_idx)
                    .collect();

                if distinct_pages.len() >= 2 {
                    let cand = &candidates[ci];
                    // Also check raw text isn't a huge multi-sentence paragraph.
                    if cand.raw_text.chars().count() <= 180 {
                        for &ridx in &cand.run_indices {
                            drop_flags[cand.page_idx][ridx] = true;
                        }
                    }
                }
            }
        }
    }

    // Fallback for 2-page articles (where page 1 suppresses the running header
    // so page 2's header appears only once): drop tight outer-margin lines on
    // page >= 2 that match page-1 author surnames or title fragments.
    for cand in &candidates {
        if cand.page_idx >= 1
            && is_single_page_running_header(
                &page_runs[cand.page_idx],
                &cand.run_indices,
                &cand.raw_text,
                cand.y_center,
                cand.is_top,
                pages[cand.page_idx].height,
                body_size,
                &p1_hints,
            )
        {
            for &ridx in &cand.run_indices {
                drop_flags[cand.page_idx][ridx] = true;
            }
        }
    }

    page_runs
        .iter()
        .enumerate()
        .map(|(p_idx, runs)| {
            runs.iter()
                .enumerate()
                .filter(|(i, _)| !drop_flags[p_idx][*i])
                .map(|(_, r)| r.clone())
                .collect()
        })
        .collect()
}

/// Group runs falling in the top or bottom margin into rough horizontal lines.
fn cluster_margin_lines(
    runs: &[TextRun],
    header_limit: f32,
    footer_limit: f32,
) -> Vec<(f32, bool, Vec<usize>)> {
    let mut margin_indices: Vec<(usize, bool, f32)> = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        if !is_finite_rect(&r.bbox) || !r.baseline.is_finite() || r.text.trim().is_empty() {
            continue;
        }
        let y_mid = (r.bbox.y0 + r.bbox.y1) * 0.5;
        if r.bbox.y0 <= header_limit && r.bbox.y1 <= header_limit * 1.4 {
            margin_indices.push((i, true, y_mid));
        } else if r.bbox.y1 >= footer_limit && r.bbox.y0 >= footer_limit * 0.94 {
            margin_indices.push((i, false, y_mid));
        }
    }

    margin_indices.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.total_cmp(&b.2))
            .then_with(|| runs[a.0].bbox.x0.total_cmp(&runs[b.0].bbox.x0))
    });

    let mut groups: Vec<(f32, bool, Vec<usize>)> = Vec::new();
    for (idx, is_top, y_mid) in margin_indices {
        if let Some(last) = groups.last_mut() {
            if last.1 == is_top && (last.0 - y_mid).abs() <= 5.0 {
                let n = last.2.len() as f32;
                last.0 = (last.0 * n + y_mid) / (n + 1.0);
                last.2.push(idx);
                continue;
            }
        }
        groups.push((y_mid, is_top, vec![idx]));
    }

    for (_, _, indices) in &mut groups {
        indices.sort_by(|&a, &b| runs[a].bbox.x0.total_cmp(&runs[b].bbox.x0));
    }
    groups
}

fn join_indexed_runs(runs: &[TextRun], indices: &[usize]) -> String {
    let mut out = String::new();
    for (pos, &idx) in indices.iter().enumerate() {
        if pos > 0 {
            let prev = &runs[indices[pos - 1]];
            let curr = &runs[idx];
            if !prev.text.ends_with(char::is_whitespace)
                && !curr.text.starts_with(char::is_whitespace)
                && curr.bbox.x0 - prev.bbox.x1 >= 1.5
            {
                out.push(' ');
            }
        }
        out.push_str(&runs[idx].text);
    }
    out
}

/// Normalize header/footer text for cross-page comparison, ignoring digits.
pub(crate) fn normalize_for_repeat(s: &str, strip_digits: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    let mut prev_hash = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !strip_digits && !prev_hash {
                out.push('#');
                prev_hash = true;
                prev_space = false;
            }
        } else if c.is_alphabetic() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
            prev_hash = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
            prev_hash = false;
        }
    }
    out.trim().to_string()
}

/// Return true if `s` looks like a standalone page number in a margin.
pub fn is_standalone_page_number(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 28 {
        return false;
    }

    // Pure Arabic digits: "1", "42"
    if t.len() <= 4 && t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }

    // Decorated digits: "- 3 -", "— 12 —", "[4]", "(5)"
    let stripped = t.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | '[' | ']' | '(' | ')' | '|' | '·' | '•')
    });
    if !stripped.is_empty()
        && stripped.len() <= 4
        && stripped.chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }

    // Fraction: "3 / 10" or "3/10"
    if let Some((a, b)) = t.split_once('/') {
        let a = a.trim();
        let b = b.trim();
        if !a.is_empty()
            && !b.is_empty()
            && a.len() <= 4
            && b.len() <= 4
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }

    // Prefixed: "Page 2", "Page 2 of 10", "Página 3", "Pág. 4", "p. 5", "pp. 5"
    let lower = t.to_lowercase();
    for prefix in ["page ", "página ", "pagina ", "pág. ", "pag. ", "pág ", "pag ", "p. ", "pp. "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim();
            if rest.len() <= 4 && rest.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
            for sep in [" of ", " de ", "/"] {
                if let Some((a, b)) = rest.split_once(sep) {
                    let a = a.trim();
                    let b = b.trim();
                    if !a.is_empty()
                        && !b.is_empty()
                        && a.chars().all(|c| c.is_ascii_digit())
                        && b.chars().all(|c| c.is_ascii_digit())
                    {
                        return true;
                    }
                }
            }
        }
    }

    // Small lowercase Roman numerals in header/footer margin: i..xx
    t.len() <= 5
        && matches!(
            lower.as_str(),
            "i" | "ii"
                | "iii"
                | "iv"
                | "v"
                | "vi"
                | "vii"
                | "viii"
                | "ix"
                | "x"
                | "xi"
                | "xii"
                | "xiii"
                | "xiv"
                | "xv"
                | "xvi"
                | "xvii"
                | "xviii"
                | "xix"
                | "xx"
        )
}

struct Page1Hints {
    title_words: HashSet<String>,
    author_words: HashSet<String>,
}

fn estimate_body_size(page_runs: &[Vec<TextRun>]) -> f32 {
    let mut counts: HashMap<i32, (usize, f32)> = HashMap::new();
    for runs in page_runs {
        for r in runs {
            if !r.size.is_finite() || r.size <= 0.0 {
                continue;
            }
            let c = r.text.chars().filter(|ch| !ch.is_whitespace()).count();
            if c == 0 {
                continue;
            }
            let key = (r.size * 2.0).round() as i32;
            let entry = counts.entry(key).or_insert((0, 0.0));
            entry.0 += c;
            entry.1 += r.size * c as f32;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1 .0.cmp(&b.1 .0))
        .map(|(_, (c, sum))| sum / c as f32)
        .unwrap_or(10.0)
}

fn extract_page1_header_hints(
    page1: Option<&Page>,
    runs1: Option<&Vec<TextRun>>,
    body_size: f32,
) -> Page1Hints {
    let mut title_words = HashSet::new();
    let mut author_words = HashSet::new();
    let (Some(page), Some(runs)) = (page1, runs1) else {
        return Page1Hints {
            title_words,
            author_words,
        };
    };
    if page.height <= 0.0 || runs.is_empty() {
        return Page1Hints {
            title_words,
            author_words,
        };
    }

    let max_title_size = runs
        .iter()
        .filter(|r| is_finite_rect(&r.bbox) && r.bbox.y0 <= page.height * 0.40 && r.size.is_finite())
        .map(|r| r.size)
        .fold(0.0_f32, f32::max);

    if max_title_size < body_size + 1.0 {
        return Page1Hints {
            title_words,
            author_words,
        };
    }

    let mut title_y1 = 0.0_f32;
    for r in runs {
        if is_finite_rect(&r.bbox)
            && r.bbox.y0 <= page.height * 0.40
            && (r.size - max_title_size).abs() <= 0.75
        {
            title_y1 = title_y1.max(r.bbox.y1);
            for w in significant_words(&r.text) {
                title_words.insert(w);
            }
        }
    }

    for r in runs {
        if is_finite_rect(&r.bbox)
            && r.bbox.y0 >= title_y1 - 2.0
            && r.bbox.y0 <= title_y1 + 45.0
            && r.size >= body_size - 1.5
            && !r.italic
        {
            for w in significant_words(&r.text) {
                author_words.insert(w);
            }
        }
    }

    Page1Hints {
        title_words,
        author_words,
    }
}

#[allow(clippy::too_many_arguments)]
fn is_single_page_running_header(
    runs: &[TextRun],
    indices: &[usize],
    trimmed: &str,
    y_center: f32,
    is_top: bool,
    page_height: f32,
    body_size: f32,
    hints: &Page1Hints,
) -> bool {
    if trimmed.chars().count() > 180 {
        return false;
    }
    let norm = normalize_for_repeat(trimmed, true);
    if is_protected_heading(&norm) {
        return false;
    }

    let in_tight_margin = if is_top {
        y_center <= page_height * 0.075
    } else {
        y_center >= page_height * 0.925
    };
    if !in_tight_margin {
        return false;
    }

    let max_size = indices
        .iter()
        .map(|&i| runs[i].size)
        .fold(0.0_f32, f32::max);
    let any_bold = indices.iter().any(|&i| runs[i].bold);
    let all_italic = indices.iter().all(|&i| runs[i].italic);
    if max_size > body_size - 0.4 && (!all_italic || max_size > body_size + 0.5) {
        return false;
    }
    if any_bold && max_size >= body_size {
        return false;
    }

    let lower = trimmed.to_lowercase();
    if lower.contains("et al.") {
        return true;
    }

    let words = significant_words(trimmed);
    if words.is_empty() {
        return false;
    }

    let author_hits = words
        .iter()
        .filter(|w| hints.author_words.contains(w.as_str()))
        .count();
    let title_hits = words
        .iter()
        .filter(|w| hints.title_words.contains(w.as_str()))
        .count();

    author_hits >= 1 || title_hits >= 2 || (title_hits >= 1 && title_hits * 2 >= words.len())
}

fn significant_words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect()
}

fn is_protected_heading(norm: &str) -> bool {
    matches!(
        norm,
        "abstract"
            | "resumo"
            | "introduction"
            | "introdução"
            | "references"
            | "referências"
            | "conclusion"
            | "conclusão"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rect;

    fn mk_run(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> TextRun {
        TextRun {
            text: text.to_string(),
            font: "Times-Roman".to_string(),
            size: 9.0,
            bold: false,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(x0, y0, x1, y1),
            baseline: y1 - 2.0,
        }
    }

    #[test]
    fn recognizes_page_number_formats() {
        assert!(is_standalone_page_number("1"));
        assert!(is_standalone_page_number("- 12 -"));
        assert!(is_standalone_page_number("Page 3 of 10"));
        assert!(is_standalone_page_number("Página 4 de 8"));
        assert!(is_standalone_page_number("3 / 12"));
        assert!(is_standalone_page_number("iv"));
        assert!(!is_standalone_page_number("Introduction"));
        assert!(!is_standalone_page_number("1 Introduction"));
    }

    #[test]
    fn removes_repeated_running_headers_and_footers_ignoring_digits() {
        let p1 = Page {
            number: 1,
            width: 612.0,
            height: 792.0,
            rules: Vec::new(),
            runs: vec![
                mk_run("Journal of Testing  1", 72.0, 30.0, 260.0, 40.0),
                mk_run("Body text on page one.", 72.0, 150.0, 300.0, 162.0),
                mk_run("Page 1 of 3", 280.0, 750.0, 340.0, 760.0),
            ],
        };
        let p2 = Page {
            number: 2,
            width: 612.0,
            height: 792.0,
            rules: Vec::new(),
            runs: vec![
                mk_run("Journal of Testing  2", 72.0, 31.0, 260.0, 41.0),
                mk_run("Body text on page two.", 72.0, 150.0, 300.0, 162.0),
                mk_run("Page 2 of 3", 280.0, 750.0, 340.0, 760.0),
            ],
        };
        let pages = vec![p1.clone(), p2.clone()];
        let runs = vec![p1.runs, p2.runs];
        let cleaned = remove_headers_footers(&pages, &runs);

        assert_eq!(cleaned[0].len(), 1);
        assert_eq!(cleaned[0][0].text, "Body text on page one.");
        assert_eq!(cleaned[1].len(), 1);
        assert_eq!(cleaned[1][0].text, "Body text on page two.");
    }

    #[test]
    fn removes_two_page_running_header_matching_authors_or_title() {
        let mut h_left = mk_run("Vance et al.", 54.0, 31.0, 94.0, 41.0);
        h_left.size = 8.5;
        h_left.italic = true;
        let mut h_right =
            mk_run("Adaptive Indexing for Low-Latency Streams", 370.0, 31.0, 558.0, 41.0);
        h_right.size = 8.5;
        h_right.italic = true;

        let mut title =
            mk_run("Adaptive Indexing for Low-Latency Streams", 104.0, 60.0, 508.0, 78.0);
        title.size = 17.0;
        title.bold = true;
        let mut authors = mk_run("Elena Vance, Marcus Chen", 205.0, 90.0, 406.0, 102.0);
        authors.size = 10.5;
        let mut body1 = mk_run(
            "Regular body text on page one establishing ten point font size across the article.",
            54.0,
            200.0,
            500.0,
            212.0,
        );
        body1.size = 10.0;
        let mut body2 = mk_run(
            "Regular body text on page two that must survive header cleanup intact.",
            54.0,
            80.0,
            500.0,
            92.0,
        );
        body2.size = 10.0;

        let p1 = Page {
            number: 1,
            width: 612.0,
            height: 792.0,
            rules: Vec::new(),
            runs: vec![title, authors, body1],
        };
        let p2 = Page {
            number: 2,
            width: 612.0,
            height: 792.0,
            rules: Vec::new(),
            runs: vec![h_left, h_right, body2],
        };
        let cleaned = remove_headers_footers(&[p1.clone(), p2.clone()], &[p1.runs, p2.runs]);
        assert_eq!(cleaned[1].len(), 1);
        assert!(cleaned[1][0].text.contains("must survive header cleanup"));
    }
}
