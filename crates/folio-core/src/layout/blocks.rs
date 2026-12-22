//! Grouping ordered lines into [`RawBlock`]s, classifying paragraph alignment,
//! merging lines into styled [`Span`]s with de-hyphenation, and detecting
//! list items and preformatted (table / display math / code) blocks.

use crate::model::{Align, Lang, Rect, Span};

use super::columns::{ColumnBounds, PageLayout};
use super::figures::{slice_band_mapping, PlacementAnchor};
use super::hyphenation::{decide_join, LineJoin};
use super::lines::{normalize_spans, push_merged_span, spans_plain_text, Line};

/// Intermediate block of lines before heading/section classification.
#[derive(Debug, Clone)]
pub struct RawBlock {
    pub page: u32,
    pub page_height: f32,
    pub anchor: PlacementAnchor,
    pub column_bounds: ColumnBounds,
    pub full_width: bool,
    pub lines: Vec<Line>,
    pub bbox: Rect,
    pub dominant_size: f32,
    pub bold_ratio: f32,
    pub mono_ratio: f32,
    pub align: Align,
    pub plain_text: String,
    pub is_preformatted: bool,
}

/// Group all lines across all pages into reading-order [`RawBlock`]s.
pub fn group_pages_into_blocks(
    page_layouts: &[PageLayout],
    body_size: f32,
    lang: Lang,
) -> Vec<RawBlock> {
    let body_line_step = estimate_body_line_step(page_layouts, body_size);
    let mut blocks = Vec::new();

    for layout in page_layouts {
        let band_map = slice_band_mapping(layout);
        for (s_idx, slice) in layout.slices.iter().enumerate() {
            if slice.lines.is_empty() {
                continue;
            }
            let (band, col) = band_map[s_idx];
            let slice_blocks = group_slice_lines(
                layout.page,
                layout.height,
                band,
                col,
                slice.bounds,
                slice.full_width,
                &slice.lines,
                body_size,
                body_line_step,
                lang,
            );
            blocks.extend(slice_blocks);
        }
    }

    blocks
}

#[allow(clippy::too_many_arguments)]
fn group_slice_lines(
    page: u32,
    page_height: f32,
    band: usize,
    column: usize,
    bounds: ColumnBounds,
    full_width: bool,
    lines: &[Line],
    body_size: f32,
    body_line_step: f32,
    lang: Lang,
) -> Vec<RawBlock> {
    if lines.is_empty() {
        return Vec::new();
    }

    let mut groups: Vec<Vec<Line>> = Vec::new();
    let mut current: Vec<Line> = vec![lines[0].clone()];

    for i in 1..lines.len() {
        let prev = &lines[i - 1];
        let curr = &lines[i];
        let next = lines.get(i + 1);

        if should_split_block(
            prev,
            curr,
            next,
            &current,
            bounds,
            page_height,
            body_size,
            body_line_step,
        ) {
            groups.push(current);
            current = vec![curr.clone()];
        } else {
            current.push(curr.clone());
        }
    }
    if !current.is_empty() {
        groups.push(current);
    }

    groups
        .into_iter()
        .map(|g| build_raw_block(page, page_height, band, column, bounds, full_width, g, lang))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn should_split_block(
    prev: &Line,
    curr: &Line,
    next: Option<&Line>,
    current_group: &[Line],
    bounds: ColumnBounds,
    page_height: f32,
    body_size: f32,
    body_line_step: f32,
) -> bool {
    let max_size = prev.dominant_size.max(curr.dominant_size);
    let expected_step = body_line_step.max(max_size * 1.15);
    let dy = curr.baseline - prev.baseline;
    let gap = curr.bbox.y0 - prev.bbox.y1;

    // 0. Keep grid-aligned table rows together (including bold header -> regular rows
    //    and generous table row padding up to ~3.2x font size).
    if dy > 0.0 && dy <= max_size * 3.2 && lines_share_table_grid(prev, curr) {
        return false;
    }

    // 1. Vertical gap significantly larger than normal line spacing.
    if dy > expected_step * 1.36 || gap > max_size * 0.72 {
        return true;
    }

    // 2. Significant font size change (e.g. heading <-> body, body <-> footnote).
    if (curr.dominant_size - prev.dominant_size).abs() > 0.75 {
        return true;
    }

    // 3. Special section markers or publication metadata lines starting on a new line.
    let curr_trim = curr.text.trim();
    if starts_with_keywords_label(curr_trim)
        || starts_with_abstract_label(curr_trim)
        || starts_with_pub_metadata_label(curr_trim)
    {
        return true;
    }

    // 3b. Centered front-matter lines (e.g. author / affiliation / publication info)
    //     with distinct italic style or size stay as separate paragraphs.
    if bounds.width() > 120.0
        && line_is_centered(prev, bounds)
        && line_is_centered(curr, bounds)
        && ((prev.italic_ratio - curr.italic_ratio).abs() >= 0.80
            || (prev.dominant_size - curr.dominant_size).abs() >= 0.45)
    {
        return true;
    }

    // 4. Bold short heading line transitioning to/from regular body text.
    let prev_is_bold_heading = prev.bold_ratio >= 0.85
        && prev.text.trim().chars().count() <= 100
        && !prev.text.trim().ends_with(',');
    let curr_is_bold_heading = curr.bold_ratio >= 0.85
        && curr.text.trim().chars().count() <= 100
        && !curr.text.trim().ends_with(',');
    if prev_is_bold_heading != curr_is_bold_heading
        && (prev.dominant_size - body_size).abs() <= 1.0
        && (curr.dominant_size - body_size).abs() <= 1.0
    {
        // Only split when one side is clearly non-bold prose (bold_ratio < 0.3),
        // so an inline bold phrase at the start of a paragraph doesn't falsely split.
        if (prev_is_bold_heading && curr.bold_ratio < 0.3 && current_group.len() <= 2)
            || (curr_is_bold_heading && prev.bold_ratio < 0.3)
        {
            return true;
        }
    }

    // 5. Bullet or numbered list item start.
    if parse_bullet_prefix(curr_trim).is_some() {
        return true;
    }
    if parse_ordered_prefix(curr_trim).is_some()
        && (parse_ordered_prefix(prev.text.trim()).is_some()
            || prev.bbox.x1 < bounds.x1 - bounds.width() * 0.15
            || ends_sentence(prev.text.trim()))
    {
        return true;
    }

    // 6. Footnote zone at bottom of page: a new footnote starting with a marker splits.
    if curr.dominant_size <= body_size - 0.75
        && curr.bbox.y0 >= page_height * 0.62
        && starts_with_footnote_marker(curr)
    {
        return true;
    }

    // 7. First-line paragraph indentation (LaTeX / academic style with no extra vertical gap).
    let col_w = bounds.width();
    let prev_indent = prev.bbox.x0 - bounds.x0;
    let curr_indent = curr.bbox.x0 - bounds.x0;
    let group_is_hanging_item = current_group.first().is_some_and(|first| {
        let ft = first.text.trim();
        parse_bullet_prefix(ft).is_some()
            || parse_ordered_prefix(ft).is_some()
            || starts_with_footnote_marker(first)
    });
    let curr_starts_lower = curr_trim.chars().next().is_some_and(char::is_lowercase);
    if col_w > 80.0
        && !group_is_hanging_item
        && !(curr_starts_lower && !ends_sentence(prev.text.trim()))
        && curr_indent >= 8.0
        && prev_indent <= 4.5
        && !prev.text.trim_end().ends_with('-')
    {
        // Distinguish first-line paragraph indent from hanging indent (used in References):
        // in a hanging indent, subsequent lines ALSO stay indented; in a first-line
        // paragraph indent, the next line returns to `bounds.x0` (or `prev` ended a sentence
        // / was visibly shorter than full column width).
        let next_returns_to_margin = next.is_none_or(|n| (n.bbox.x0 - bounds.x0) <= 5.0);
        let prev_short_or_sentence_end =
            prev.bbox.x1 < bounds.x1 - 12.0 || ends_sentence(prev.text.trim());
        if next_returns_to_margin && prev_short_or_sentence_end {
            return true;
        }
    }

    // 8. Hanging indent return to left margin (e.g., new bibliography entry).
    if col_w > 80.0
        && prev_indent >= 8.0
        && curr_indent <= 4.5
        && current_group.first().is_some_and(|first| (first.bbox.x0 - bounds.x0) <= 5.0)
        && ends_sentence(prev.text.trim())
    {
        return true;
    }

    // 9. Alignment jump (e.g. centered title/author line -> left-aligned text).
    if col_w > 120.0 {
        let prev_centered = line_is_centered(prev, bounds);
        let curr_centered = line_is_centered(curr, bounds);
        if prev_centered != curr_centered {
            // Avoid splitting the last short line of a centered block if it's still centered,
            // or a short left-aligned last line of a paragraph.
            if prev_centered && curr_indent <= 5.0 {
                return true;
            }
            if curr_centered && prev_indent <= 5.0 && ends_sentence(prev.text.trim()) {
                return true;
            }
        }
    }

    // 10. Clearly terminated short line followed by uppercase start (non-indented, tight-gap prose).
    col_w > 120.0
        && prev.bbox.x1 < bounds.x1 - col_w * 0.30
        && ends_sentence(prev.text.trim())
        && curr_trim.chars().next().is_some_and(char::is_uppercase)
        && dy > expected_step * 1.15
}

#[allow(clippy::too_many_arguments)]
fn build_raw_block(
    page: u32,
    page_height: f32,
    band: usize,
    column: usize,
    bounds: ColumnBounds,
    full_width: bool,
    lines: Vec<Line>,
    lang: Lang,
) -> RawBlock {
    let mut bbox = lines[0].bbox;
    for l in &lines[1..] {
        bbox = bbox.union(&l.bbox);
    }

    let mut total_chars = 0usize;
    let mut size_weighted = 0.0f32;
    let mut bold_weighted = 0.0f32;
    let mut mono_weighted = 0.0f32;
    for l in &lines {
        let c = l.text.chars().filter(|ch| !ch.is_whitespace()).count().max(1);
        total_chars += c;
        size_weighted += l.dominant_size * c as f32;
        bold_weighted += l.bold_ratio * c as f32;
        mono_weighted += l.mono_ratio * c as f32;
    }
    let denom = total_chars.max(1) as f32;
    let dominant_size = size_weighted / denom;
    let bold_ratio = bold_weighted / denom;
    let mono_ratio = mono_weighted / denom;

    let align = classify_alignment(&lines, bounds);
    let is_preformatted = looks_preformatted(&lines, bounds, mono_ratio, align);
    let spans = merge_lines_to_spans(&lines, lang);
    let plain_text = spans_plain_text(&spans);

    RawBlock {
        page,
        page_height,
        anchor: PlacementAnchor {
            page,
            band,
            column,
            y0: bbox.y0,
        },
        column_bounds: bounds,
        full_width,
        lines,
        bbox,
        dominant_size,
        bold_ratio,
        mono_ratio,
        align,
        plain_text,
        is_preformatted,
    }
}

/// Merge consecutive [`Line`]s into a single [`Vec<Span>`], applying EN/PT
/// de-hyphenation at line ends and merging adjacent equal-style spans.
pub fn merge_lines_to_spans(lines: &[Line], lang: Lang) -> Vec<Span> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut acc: Vec<Span> = lines[0].to_spans();
    let mut prev_text = lines[0].text.clone();

    for line in &lines[1..] {
        let next_spans = line.to_spans();
        if next_spans.is_empty() {
            continue;
        }
        let join = decide_join(&prev_text, &line.text, lang);
        match join {
            LineJoin::Space => {
                push_merged_span(&mut acc, Span::plain(" "));
                for s in next_spans {
                    push_merged_span(&mut acc, s);
                }
            }
            LineJoin::JoinKeepHyphen => {
                trim_trailing_whitespace_spans(&mut acc);
                let mut iter = next_spans.into_iter();
                if let Some(mut first) = iter.next() {
                    first.text = first.text.trim_start().to_string();
                    push_merged_span(&mut acc, first);
                }
                for s in iter {
                    push_merged_span(&mut acc, s);
                }
            }
            LineJoin::JoinDropHyphen => {
                trim_trailing_whitespace_spans(&mut acc);
                drop_trailing_hyphen_span(&mut acc);
                let mut iter = next_spans.into_iter();
                if let Some(mut first) = iter.next() {
                    first.text = first.text.trim_start().to_string();
                    push_merged_span(&mut acc, first);
                }
                for s in iter {
                    push_merged_span(&mut acc, s);
                }
            }
        }
        prev_text = line.text.clone();
    }

    normalize_spans(acc)
}

/// Format a preformatted block preserving line breaks, relative leading
/// indentation (for code listings), and column spacing (for tables).
pub fn format_preformatted_text(lines: &[Line]) -> String {
    let min_x0 = lines
        .iter()
        .map(|l| l.bbox.x0)
        .fold(f32::INFINITY, f32::min);
    let is_mono_block = lines.iter().all(|l| l.mono_ratio >= 0.80);

    let mut out_lines = Vec::with_capacity(lines.len());
    for line in lines {
        let mut s = String::new();
        let char_w = if is_mono_block {
            (line.dominant_size * 0.60).max(3.5)
        } else {
            (line.dominant_size * 0.55).max(3.5)
        };
        if is_mono_block && min_x0.is_finite() && line.bbox.x0 > min_x0 + 2.0 {
            let lead_spaces = ((line.bbox.x0 - min_x0) / char_w).round() as usize;
            for _ in 0..lead_spaces.min(24) {
                s.push(' ');
            }
        }
        for (i, run) in line.runs.iter().enumerate() {
            if i > 0 {
                let gap = run.bbox.x0 - line.runs[i - 1].bbox.x1;
                if gap >= line.dominant_size * 1.4 {
                    let spaces = ((gap / char_w).round() as usize).clamp(2, 12);
                    for _ in 0..spaces {
                        s.push(' ');
                    }
                } else if gap >= (line.dominant_size * 0.15).max(1.0)
                    && !s.ends_with(char::is_whitespace)
                    && !run.text.starts_with(char::is_whitespace)
                {
                    s.push(' ');
                }
            }
            s.push_str(&run.text);
        }
        out_lines.push(s.trim_end().to_string());
    }
    out_lines.join("\n")
}

/// Classify block alignment from its lines' bounding boxes vs. column bounds.
pub fn classify_alignment(lines: &[Line], bounds: ColumnBounds) -> Align {
    let col_w = bounds.width();
    if lines.is_empty() || col_w <= 10.0 {
        return Align::Left;
    }

    let edge_tol = (col_w * 0.045).max(6.0);
    let center_tol = (col_w * 0.06).max(8.0);
    let min_inset = (col_w * 0.06).max(12.0);

    // 1. Check Justify (requires >= 2 lines; non-last lines flush to both margins).
    if lines.len() >= 2 {
        let check_lines = &lines[..lines.len() - 1];
        let justified_count = check_lines
            .iter()
            .enumerate()
            .filter(|(idx, l)| {
                let left_m = (l.bbox.x0 - bounds.x0).max(0.0);
                let right_m = (bounds.x1 - l.bbox.x1).max(0.0);
                // Allow first-line paragraph indent on line 0.
                let left_ok = left_m <= edge_tol || (*idx == 0 && left_m <= 28.0);
                let right_ok = right_m <= edge_tol;
                left_ok && right_ok && l.bbox.width() >= col_w * 0.72
            })
            .count();
        if justified_count * 4 >= check_lines.len() * 3 {
            return Align::Justify;
        }
    }

    // 2. Check Center: every line is roughly symmetric around column midpoint and
    //    genuinely inset from both column edges (average inset >= min_inset).
    let mut all_centered = true;
    let mut inset_sum = 0.0f32;
    for l in lines {
        let left_m = (l.bbox.x0 - bounds.x0).max(0.0);
        let right_m = (bounds.x1 - l.bbox.x1).max(0.0);
        if (left_m - right_m).abs() > center_tol {
            all_centered = false;
            break;
        }
        inset_sum += left_m.min(right_m);
    }
    if all_centered && (inset_sum / lines.len() as f32) >= min_inset {
        return Align::Center;
    }

    // 3. Check Right: every line flush right and significantly inset from left.
    let right_min_inset = (col_w * 0.15).max(20.0);
    let all_right = lines.iter().all(|l| {
        let left_m = (l.bbox.x0 - bounds.x0).max(0.0);
        let right_m = (bounds.x1 - l.bbox.x1).max(0.0);
        right_m <= edge_tol && left_m >= right_min_inset
    });
    if all_right {
        return Align::Right;
    }

    Align::Left
}

fn line_is_centered(line: &Line, bounds: ColumnBounds) -> bool {
    let col_w = bounds.width();
    if col_w <= 20.0 {
        return false;
    }
    let left_m = (line.bbox.x0 - bounds.x0).max(0.0);
    let right_m = (bounds.x1 - line.bbox.x1).max(0.0);
    let tol = (col_w * 0.06).max(8.0);
    let min_inset = (col_w * 0.08).max(14.0);
    (left_m - right_m).abs() <= tol && left_m >= min_inset && right_m >= min_inset
}

/// Detect blocks that look like tables, display math, or monospace code blocks.
fn looks_preformatted(
    lines: &[Line],
    bounds: ColumnBounds,
    mono_ratio: f32,
    align: Align,
) -> bool {
    if lines.is_empty() {
        return false;
    }

    // 1. Multi-line monospace block (code snippet).
    if lines.len() >= 2 && mono_ratio >= 0.80 {
        return true;
    }

    // 2. Table heuristic: >= 2 lines with multi-cell grid alignment (matching
    //    either left edges x0 or right edges x1 across rows).
    if lines.len() >= 2 {
        let multi_cell_lines = lines.iter().filter(|l| l.cell_edges().len() >= 2).count();
        if multi_cell_lines >= 2
            && multi_cell_lines * 2 >= lines.len()
            && lines.windows(2).any(|w| lines_share_table_grid(&w[0], &w[1]))
        {
            return true;
        }
    }

    // 3. Display math heuristic: short block (1..=5 lines) with high math symbol
    //    density or math fonts, or centered equation with `=` / equation number `(n)`.
    if lines.len() <= 5 {
        let mut total_non_ws = 0usize;
        let mut math_chars = 0usize;
        let mut math_font_chars = 0usize;
        let mut long_alpha_words = 0usize;
        let mut has_equals = false;

        for l in lines {
            for r in &l.runs {
                let is_math_font = is_math_font_name(&r.font);
                for c in r.text.chars() {
                    if c.is_whitespace() {
                        continue;
                    }
                    total_non_ws += 1;
                    if is_math_font {
                        math_font_chars += 1;
                    }
                    if is_math_symbol(c) {
                        math_chars += 1;
                    }
                    if c == '=' || c == '≈' || c == '≤' || c == '≥' {
                        has_equals = true;
                    }
                }
            }
            for w in l.text.split_whitespace() {
                let alpha = w.chars().filter(|c| c.is_alphabetic()).count();
                if alpha >= 4 && !w.chars().any(is_math_symbol) {
                    long_alpha_words += 1;
                }
            }
        }

        if total_non_ws >= 3 {
            let sym_ratio = math_chars as f32 / total_non_ws as f32;
            let font_ratio = math_font_chars as f32 / total_non_ws as f32;

            // Right-aligned equation number like "(1)" or "(2.3)" at far right of a line.
            let has_eq_number = lines.iter().any(|l| {
                l.runs.last().is_some_and(|last| {
                    let t = last.text.trim();
                    is_equation_number(t)
                        && (bounds.x1 - last.bbox.x1).abs() <= 18.0
                        && l.runs.len() >= 2
                })
            });

            if font_ratio >= 0.35 && long_alpha_words <= 3 {
                return true;
            }
            if has_equals && has_eq_number && long_alpha_words <= 4 {
                return true;
            }
            if sym_ratio >= 0.18 && has_equals && long_alpha_words <= 3 {
                return true;
            }
            if align == Align::Center && has_equals && sym_ratio >= 0.08 && long_alpha_words <= 2 {
                return true;
            }
        }
    }

    false
}

/// Return true if two lines look like rows of the same table grid: each line
/// splits into >= 2 wide-gap cells, has similar font size, and at least 2 cells
/// align on either their left edge (`x0`) or right edge (`x1`) within ±8pt.
fn lines_share_table_grid(a: &Line, b: &Line) -> bool {
    if (a.dominant_size - b.dominant_size).abs() > 1.0 {
        return false;
    }
    let ca = a.cell_edges();
    let cb = b.cell_edges();
    if ca.len() < 2 || cb.len() < 2 {
        return false;
    }
    let aligned_cells = ca
        .iter()
        .filter(|&&(ax0, ax1)| {
            cb.iter()
                .any(|&(bx0, bx1)| (ax0 - bx0).abs() <= 8.0 || (ax1 - bx1).abs() <= 8.0)
        })
        .count();
    aligned_cells >= 2
}

fn is_math_font_name(font: &str) -> bool {
    let f = font.to_lowercase();
    f.contains("cmmi")
        || f.contains("cmsy")
        || f.contains("cmex")
        || f.contains("math")
        || f.contains("symbol")
        || f.contains("stix")
        || f.contains("euclid")
        || f.contains("msam")
        || f.contains("msbm")
}

fn is_math_symbol(c: char) -> bool {
    matches!(
        c,
        '=' | '+' | '-' | '*' | '/' | '|' | '−' | '×' | '÷' | '±' | '∓' | '≈' | '≠' | '≤' | '≥'
            | '<' | '>' | '∑' | '∏' | '∫' | '∮' | '√' | '∞' | '∂' | '∇' | '∈' | '∉' | '⊂' | '⊆'
            | '∪' | '∩' | '∀' | '∃' | '→' | '←' | '⇒' | '⇔' | '↔' | '∧' | '∨' | '¬'
            | '⋅' | '·' | '⊗' | '⊕' | '^' | '_'
            | 'α'..='ω'
            | 'Α'..='Ω'
    )
}

fn is_equation_number(s: &str) -> bool {
    let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) else {
        return false;
    };
    !inner.is_empty()
        && inner.len() <= 8
        && inner.chars().all(|c| c.is_ascii_digit() || c == '.')
        && inner.chars().any(|c| c.is_ascii_digit())
}

/// If `text` begins with a bullet list marker (`•`, `–`, `-`, `*`, etc.),
/// return the byte length of the prefix (including trailing whitespace).
pub fn parse_bullet_prefix(text: &str) -> Option<usize> {
    let mut chars = text.chars();
    let first = chars.next()?;
    let is_bullet = matches!(
        first,
        '•' | '◦' | '▪' | '▫' | '‣' | '⁃' | '–' | '—' | '-' | '*' | '·'
    );
    if !is_bullet {
        return None;
    }
    let after_first = &text[first.len_utf8()..];
    // Require whitespace after ASCII `-`/`*`/dashes; Unicode bullets may directly precede text.
    if matches!(first, '-' | '*' | '–' | '—' | '·') && !after_first.starts_with(char::is_whitespace) {
        return None;
    }
    let ws_len = after_first.len() - after_first.trim_start().len();
    let total = first.len_utf8() + ws_len;
    if total < text.len() {
        Some(total)
    } else {
        None
    }
}

/// If `text` begins with an ordered list marker (`1. `, `2) `, `(1) `, `a) `, `i) `),
/// return `(byte_len_of_prefix, ordinal_index_hint)`.
pub fn parse_ordered_prefix(text: &str) -> Option<(usize, u32)> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    // Form "(1) ..."
    if bytes[0] == b'(' {
        let close = text[1..].find(')')?;
        let inner = &text[1..1 + close];
        if !inner.is_empty() && inner.len() <= 3 && inner.chars().all(|c| c.is_ascii_digit()) {
            let num: u32 = inner.parse().ok()?;
            let after = &text[2 + close..];
            if after.starts_with(char::is_whitespace) {
                let ws_len = after.len() - after.trim_start().len();
                let total = 2 + close + ws_len;
                if total < text.len() {
                    return Some((total, num));
                }
            }
        }
        return None;
    }

    // Form "1. ..." or "1) ..."
    let digit_end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if digit_end > 0 && digit_end <= 3 {
        let rest = &text[digit_end..];
        if let Some(after_delim) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
            if after_delim.starts_with(char::is_whitespace) {
                let num: u32 = text[..digit_end].parse().ok()?;
                let ws_len = after_delim.len() - after_delim.trim_start().len();
                let total = digit_end + 1 + ws_len;
                if total < text.len() {
                    return Some((total, num));
                }
            }
        }
    }

    // Form "a) ..." or "b) ..." (single lowercase letter + `) `)
    let mut chars = text.chars();
    let c0 = chars.next()?;
    if c0.is_ascii_lowercase() && chars.next() == Some(')') {
        let after = &text[2..];
        if after.starts_with(char::is_whitespace) {
            let ws_len = after.len() - after.trim_start().len();
            let total = 2 + ws_len;
            if total < text.len() {
                return Some((total, (c0 as u8 - b'a' + 1) as u32));
            }
        }
    }

    None
}

/// Strip `prefix_bytes` characters from the start of `spans`, preserving styles
/// on the remaining text.
pub fn strip_prefix_from_spans(spans: &[Span], mut bytes_to_strip: usize) -> Vec<Span> {
    let mut out = Vec::new();
    for s in spans {
        if bytes_to_strip == 0 {
            out.push(s.clone());
        } else if bytes_to_strip >= s.text.len() {
            bytes_to_strip -= s.text.len();
        } else {
            // Walk to a safe UTF-8 char boundary.
            let mut idx = bytes_to_strip;
            while idx < s.text.len() && !s.text.is_char_boundary(idx) {
                idx += 1;
            }
            let mut trimmed = s.clone();
            trimmed.text = s.text[idx..].to_string();
            bytes_to_strip = 0;
            if !trimmed.text.is_empty() {
                out.push(trimmed);
            }
        }
    }
    normalize_spans(out)
}

fn starts_with_pub_metadata_label(s: &str) -> bool {
    let lower = s.trim_start().to_lowercase();
    for prefix in [
        "published:",
        "received:",
        "accepted:",
        "doi:",
        "publicado:",
        "recebido:",
        "aceito:",
        "correspondence:",
        "corresponding author:",
    ] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    false
}

pub(crate) fn starts_with_keywords_label(s: &str) -> bool {
    let lower = s.trim_start().to_lowercase();
    for prefix in [
        "keywords:",
        "keywords—",
        "keywords —",
        "key words:",
        "key words—",
        "index terms—",
        "index terms:",
        "index terms —",
        "palavras-chave:",
        "palavras-chave—",
        "palavras-chave —",
        "palavras chave:",
        "descritores:",
    ] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    false
}

pub(crate) fn starts_with_abstract_label(s: &str) -> bool {
    let lower = s.trim_start().to_lowercase();
    for prefix in [
        "abstract:",
        "abstract—",
        "abstract —",
        "abstract–",
        "abstract.",
        "resumo:",
        "resumo—",
        "resumo —",
        "resumo–",
        "resumo.",
        "summary:",
        "summary—",
    ] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    false
}

pub(crate) fn starts_with_footnote_marker(line: &Line) -> bool {
    if let Some(first) = line.runs.first() {
        let t = first.text.trim();
        // Leading small superscript digit or symbol
        if !t.is_empty()
            && t.chars().count() <= 3
            && (t.chars().all(|c| c.is_ascii_digit() || is_unicode_sup_digit(c))
                || matches!(t, "*" | "†" | "‡" | "§"))
            && line.runs.len() >= 2
        {
            return true;
        }
    }
    let t = line.text.trim_start();
    // "1 Text...", "1. Text...", "¹ Text...", "* Text..."
    if let Some(first_c) = t.chars().next() {
        if is_unicode_sup_digit(first_c) || matches!(first_c, '*' | '†' | '‡') {
            return t.chars().count() > 2;
        }
    }
    let digit_end = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    if digit_end > 0 && digit_end <= 2 && digit_end < t.len() {
        let rest = &t[digit_end..];
        if rest.starts_with(' ') || rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

pub(crate) fn is_unicode_sup_digit(c: char) -> bool {
    matches!(
        c,
        '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹'
    )
}

pub(crate) fn ends_sentence(s: &str) -> bool {
    let t = s.trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    t.ends_with('.') || t.ends_with('!') || t.ends_with('?') || t.ends_with(':')
}

fn estimate_body_line_step(page_layouts: &[PageLayout], body_size: f32) -> f32 {
    let mut steps: Vec<f32> = Vec::new();
    for layout in page_layouts {
        for slice in &layout.slices {
            for w in slice.lines.windows(2) {
                if (w[0].dominant_size - body_size).abs() <= 0.75
                    && (w[1].dominant_size - body_size).abs() <= 0.75
                {
                    let dy = w[1].baseline - w[0].baseline;
                    if dy >= body_size * 0.8 && dy <= body_size * 2.2 {
                        steps.push(dy);
                    }
                }
            }
        }
    }
    if steps.is_empty() {
        return body_size * 1.25;
    }
    steps.sort_by(f32::total_cmp);
    steps[steps.len() / 2]
}

fn trim_trailing_whitespace_spans(spans: &mut Vec<Span>) {
    while let Some(last) = spans.last_mut() {
        let trimmed = last.text.trim_end();
        if trimmed.is_empty() {
            spans.pop();
        } else {
            last.text.truncate(trimmed.len());
            break;
        }
    }
}

fn drop_trailing_hyphen_span(spans: &mut Vec<Span>) {
    if let Some(last) = spans.last_mut() {
        if let Some(c) = last.text.chars().last() {
            if super::hyphenation::is_break_hyphen(c) {
                last.text.truncate(last.text.len() - c.len_utf8());
                if last.text.is_empty() {
                    spans.pop();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::lines::group_runs_into_lines;
    use crate::model::TextRun;

    fn mk_run(text: &str, x0: f32, x1: f32, baseline: f32, size: f32) -> TextRun {
        TextRun {
            text: text.to_string(),
            font: "Times-Roman".to_string(),
            size,
            bold: false,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(x0, baseline - size * 0.8, x1, baseline + size * 0.2),
            baseline,
        }
    }

    #[test]
    fn classifies_left_center_right_and_justify() {
        let bounds = ColumnBounds { x0: 72.0, x1: 520.0 };

        let centered = group_runs_into_lines(1, &[mk_run("Centered Title", 220.0, 372.0, 80.0, 14.0)]);
        assert_eq!(classify_alignment(&centered, bounds), Align::Center);

        let right = group_runs_into_lines(1, &[mk_run("May 2024", 460.0, 519.0, 80.0, 10.0)]);
        assert_eq!(classify_alignment(&right, bounds), Align::Right);

        let justified = group_runs_into_lines(
            1,
            &[
                mk_run("First justified line touches both edges cleanly.", 72.0, 519.0, 100.0, 10.0),
                mk_run("Second justified line touches both edges cleanly.", 72.0, 520.0, 113.0, 10.0),
                mk_run("Short last line.", 72.0, 180.0, 126.0, 10.0),
            ],
        );
        assert_eq!(classify_alignment(&justified, bounds), Align::Justify);

        let left = group_runs_into_lines(
            1,
            &[
                mk_run("Left aligned ragged line one.", 72.0, 340.0, 100.0, 10.0),
                mk_run("Left aligned ragged line two.", 72.0, 390.0, 113.0, 10.0),
            ],
        );
        assert_eq!(classify_alignment(&left, bounds), Align::Left);
    }

    #[test]
    fn detects_table_and_display_math_as_preformatted() {
        let bounds = ColumnBounds { x0: 72.0, x1: 520.0 };

        // Table with aligned columns
        let table_runs = vec![
            mk_run("Model", 72.0, 110.0, 100.0, 10.0),
            mk_run("Precision", 200.0, 250.0, 100.0, 10.0),
            mk_run("Recall", 320.0, 360.0, 100.0, 10.0),
            mk_run("Baseline", 72.0, 118.0, 114.0, 10.0),
            mk_run("0.81", 200.0, 224.0, 114.0, 10.0),
            mk_run("0.79", 320.0, 344.0, 114.0, 10.0),
        ];
        let table_lines = group_runs_into_lines(1, &table_runs);
        assert!(looks_preformatted(&table_lines, bounds, 0.0, Align::Left));

        // Display math with equation number
        let math_runs = vec![
            mk_run("E = ∑ αᵢ · xᵢ² + β", 210.0, 340.0, 200.0, 10.0),
            mk_run("(1)", 505.0, 519.0, 200.0, 10.0),
        ];
        let math_lines = group_runs_into_lines(1, &math_runs);
        assert!(looks_preformatted(&math_lines, bounds, 0.0, Align::Left));
    }

    #[test]
    fn merges_lines_with_dehyphenation_and_preserves_styles() {
        let mut r1 = mk_run("informa-", 72.0, 120.0, 100.0, 10.0);
        r1.italic = true;
        let mut r2 = mk_run("tion", 72.0, 95.0, 113.0, 10.0);
        r2.italic = true;
        let lines = group_runs_into_lines(1, &[r1, r2]);
        let spans = merge_lines_to_spans(&lines, Lang::En);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, "information");
        assert!(spans[0].italic);
    }

    #[test]
    fn keeps_hanging_indent_list_and_footnote_continuations_attached() {
        use crate::layout::columns::layout_page;

        // Multi-line bullet item with hanging indent (x0 = 54 for '-', 66 for continuation)
        let list_runs = vec![
            mk_run("-", 54.0, 57.3, 100.0, 10.0),
            mk_run("Mutable Arena: an append-only memory region", 66.0, 270.0, 100.0, 10.0),
            mk_run("accepting tokenized documents with wait-free readers.", 66.0, 284.0, 112.4, 10.0),
            mk_run("-", 54.0, 57.3, 127.0, 10.0),
            mk_run("Warm Tier: compressed in-memory segments.", 66.0, 270.0, 127.0, 10.0),
        ];
        let layout = layout_page(1, 300.0, 792.0, &list_runs);
        let blocks = group_pages_into_blocks(&[layout], 10.0, Lang::En);
        assert_eq!(
            blocks.len(),
            2,
            "expected 2 bullet blocks, got {:?}",
            blocks.iter().map(|b| &b.plain_text).collect::<Vec<_>>()
        );
        assert!(blocks[0].plain_text.contains("accepting tokenized documents"));
    }

    #[test]
    fn separates_centered_affiliation_and_published_metadata_lines() {
        use crate::layout::columns::layout_page;

        let mut affil = mk_run(
            "Department of Computer Science, Northbridge University, Seattle, WA, USA",
            167.8,
            444.2,
            114.5,
            9.0,
        );
        affil.italic = true;
        let pub_line = mk_run(
            "Published: March 2025 | DOI: 10.1234/folio.2025.0042",
            211.4,
            400.6,
            128.5,
            8.5,
        );
        // Add a full-width reference run so bounds reflect the full page content width.
        let body = mk_run(
            "Full width body line defining the page left and right text bounds accurately.",
            54.0,
            558.0,
            200.0,
            10.0,
        );
        let layout = layout_page(1, 612.0, 792.0, &[affil, pub_line, body]);
        let blocks = group_pages_into_blocks(&[layout], 10.0, Lang::En);
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0].plain_text.contains("Northbridge University"));
        assert!(blocks[1].plain_text.starts_with("Published: March 2025"));
    }

    #[test]
    fn groups_grid_aligned_table_with_bold_header_and_right_aligned_numbers() {
        use crate::layout::columns::layout_page;

        let mk_bold = |text: &str, x0: f32, x1: f32, y: f32| {
            let mut r = mk_run(text, x0, x1, y, 8.5);
            r.bold = true;
            r
        };
        let runs = vec![
            mk_bold("Index Type", 92.0, 136.4, 477.5),
            mk_bold("Build Time (s)", 252.6, 308.8, 477.5),
            mk_bold("Median Latency (ms)", 339.1, 423.2, 477.5),
            mk_bold("Memory (MB)", 466.2, 520.0, 477.5),
            mk_run("Flat", 92.0, 106.2, 497.5, 8.5),
            mk_run("4.2", 297.0, 308.8, 497.5, 8.5),
            mk_run("38.6", 406.7, 423.2, 497.5, 8.5),
            mk_run("3072", 501.1, 520.0, 497.5, 8.5),
            mk_run("Hybrid", 92.0, 116.6, 517.5, 8.5),
            mk_run("96.8", 292.3, 308.8, 517.5, 8.5),
            mk_run("3.1", 411.4, 423.2, 517.5, 8.5),
            mk_run("1740", 501.1, 520.0, 517.5, 8.5),
        ];
        let layout = layout_page(1, 612.0, 792.0, &runs);
        let blocks = group_pages_into_blocks(&[layout], 10.0, Lang::En);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].is_preformatted);
        let formatted = format_preformatted_text(&blocks[0].lines);
        assert_eq!(formatted.lines().count(), 3);
        assert!(formatted.contains("Index Type") && formatted.contains("Hybrid"));
    }

    #[test]
    fn preserves_relative_indentation_in_monospace_preformatted_blocks() {
        let mk_mono = |text: &str, x0: f32, x1: f32, y: f32| {
            let mut r = mk_run(text, x0, x1, y, 8.8);
            r.monospace = true;
            r
        };
        let lines = group_runs_into_lines(
            1,
            &[
                mk_mono("def f(x):", 92.0, 140.0, 125.5),
                mk_mono("return x + 1", 113.1, 176.0, 137.7),
            ],
        );
        let text = format_preformatted_text(&lines);
        assert_eq!(text, "def f(x):\n    return x + 1");
    }
}
