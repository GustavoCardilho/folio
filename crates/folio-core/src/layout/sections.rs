//! Semantic section and special block conversion:
//! - Abstract / Resumo / Summary -> [`Block::Abstract`]
//! - Keywords / Palavras-chave -> extracted into `Meta::keywords` (not emitted as a block)
//! - References / Referências / Bibliography -> [`Block::Reference`] entries
//! - Footnotes -> [`Block::Footnote`] + inserting `[^label]` in referencing spans
//! - Lists (bullet & ordered) -> [`Block::List`]
//! - Preformatted (tables / display math / code) -> [`Block::Preformatted`]

use std::collections::HashMap;

use crate::model::{Block, Figure, Lang, Span};

use super::blocks::{
    ends_sentence, format_preformatted_text, is_unicode_sup_digit, merge_lines_to_spans,
    parse_bullet_prefix, parse_ordered_prefix, starts_with_abstract_label,
    starts_with_footnote_marker, starts_with_keywords_label, strip_prefix_from_spans, RawBlock,
};
use super::figures::{is_duplicate_caption, PlacementAnchor};
use super::headings::{
    is_abstract_heading, is_appendix_heading, is_references_heading, HeadingMap,
};
use super::hyphenation::{decide_join, LineJoin};
use super::lines::{normalize_spans, push_merged_span, spans_plain_text, Line};
use super::tables::starts_table_caption;

/// Result of converting [`RawBlock`]s into anchored semantic [`Block`]s.
pub struct SectionOutput {
    /// Body blocks in reading order with their placement anchors (for figure interleaving).
    pub anchored_blocks: Vec<(PlacementAnchor, Block)>,
    /// Collected footnote definitions (emitted at the end of the document).
    pub footnotes: Vec<Block>,
    /// Keywords extracted from `Keywords:` / `Palavras-chave:` lines.
    pub keywords: Vec<String>,
    /// Index of the first Abstract or section block on page 1 (helps `meta` bound authors).
    pub first_section_idx: Option<usize>,
}

struct FootnoteEntry {
    page: u32,
    label: String,
    spans: Vec<Span>,
}

/// Convert [`RawBlock`]s into semantic [`Block`]s, extracting keywords and
/// wiring footnote definitions + inline `[^n]` references.
pub fn build_blocks(
    raw_blocks: &[RawBlock],
    headings: &HeadingMap,
    figures: &[Figure],
    lang: Lang,
) -> SectionOutput {
    let mut anchored: Vec<(PlacementAnchor, Block)> = Vec::new();
    let mut footnote_entries: Vec<FootnoteEntry> = Vec::new();
    let mut keywords: Vec<String> = Vec::new();
    let mut first_section_idx: Option<usize> = None;

    // 1. Pre-identify page-bottom footnote blocks so they don't interrupt body flow.
    //    Also attach immediately following small-font continuation blocks (no new
    //    marker) on the same page to the previous footnote.
    let mut is_footnote_block = vec![false; raw_blocks.len()];
    let mut last_fn_page_y1: Option<(u32, f32)> = None;
    for (idx, b) in raw_blocks.iter().enumerate() {
        if headings.levels.contains_key(&idx) || b.is_preformatted {
            last_fn_page_y1 = None;
            continue;
        }
        if is_page_bottom_footnote(b, headings.body_size) {
            is_footnote_block[idx] = true;
            let entries = extract_footnotes_from_block(b, lang);
            footnote_entries.extend(entries);
            last_fn_page_y1 = Some((b.page, b.bbox.y1));
        } else if let Some((fn_page, fn_y1)) = last_fn_page_y1 {
            let is_continuation = b.page == fn_page
                && b.page_height > 0.0
                && b.dominant_size <= headings.body_size - 0.75
                && b.bbox.y0 >= b.page_height * 0.62
                && (b.bbox.y0 - fn_y1) <= b.dominant_size * 1.5;
            if is_continuation {
                if let Some(last_fn) = footnote_entries.last_mut() {
                    is_footnote_block[idx] = true;
                    let cont_spans = merge_lines_to_spans(&b.lines, lang);
                    if !cont_spans.is_empty() {
                        merge_span_lists(&mut last_fn.spans, cont_spans, lang);
                    }
                    last_fn_page_y1 = Some((b.page, b.bbox.y1));
                    continue;
                }
            }
            last_fn_page_y1 = None;
        }
    }

    // 2. Walk remaining blocks in reading order, handling Abstract, Keywords,
    //    References, Lists, Preformatted, Headings, and Paragraphs.
    let mut in_references = false;
    let mut ref_col_left: Option<(u32, usize, f32)> = None; // (page, col, min_x0)
    let mut prev_mono_pre: Option<(u32, usize, f32)> = None; // (page, col, y1)
    let mut i = 0;
    while i < raw_blocks.len() {
        if is_footnote_block[i] {
            i += 1;
            continue;
        }

        let b = &raw_blocks[i];
        let trimmed = b.plain_text.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Skip duplicate captions when caption_bbox was omitted by the image engine.
        if is_duplicate_caption(b.page, trimmed, figures) {
            i += 1;
            continue;
        }

        // Keywords / Palavras-chave line -> extract to Meta.keywords, emit NO block.
        if starts_with_keywords_label(trimmed) {
            if first_section_idx.is_none() && b.page == 1 {
                first_section_idx = Some(i);
            }
            keywords.extend(parse_keywords_line(trimmed));
            i += 1;
            continue;
        }

        let heading_level = headings.levels.get(&i).copied();

        // Check References boundary exit on Appendix.
        if in_references && heading_level.is_some() && is_appendix_heading(trimmed) {
            in_references = false;
        }

        // References section: keep the heading, then parse all following blocks as Reference entries.
        if let Some(level) = heading_level {
            if b.page == 1 && level >= 2 && first_section_idx.is_none() {
                first_section_idx = Some(i);
            }

            // Abstract / Resumo / Summary standalone heading -> consume content until next heading/keywords.
            if is_abstract_heading(trimmed) {
                if first_section_idx.is_none() && b.page == 1 {
                    first_section_idx = Some(i);
                }
                let anchor = b.anchor;
                let mut abs_spans: Vec<Span> = Vec::new();
                i += 1;
                while i < raw_blocks.len() {
                    if is_footnote_block[i] {
                        i += 1;
                        continue;
                    }
                    let nb = &raw_blocks[i];
                    let nt = nb.plain_text.trim();
                    if headings.levels.contains_key(&i) || starts_with_keywords_label(nt) {
                        break;
                    }
                    // Also stop if a block looks like a new major section or is on a later page after long abstract.
                    if nb.is_preformatted {
                        break;
                    }
                    let spans = merge_lines_to_spans(&nb.lines, lang);
                    if !spans.is_empty() {
                        if !abs_spans.is_empty() {
                            push_merged_span(&mut abs_spans, Span::plain("\n\n"));
                        }
                        for s in spans {
                            push_merged_span(&mut abs_spans, s);
                        }
                    }
                    i += 1;
                }
                if !abs_spans.is_empty() {
                    anchored.push((anchor, Block::Abstract { spans: normalize_spans(abs_spans) }));
                }
                continue;
            }

            if is_references_heading(trimmed) {
                in_references = true;
            }

            let mut spans = merge_lines_to_spans(&b.lines, lang);
            // Headings in PDFs typically use a bold base font; strip uniform
            // bold across the entire heading so Markdown emits `## Title`
            // rather than `## **Title**` while keeping partial emphasis intact.
            if spans
                .iter()
                .filter(|s| !s.text.trim().is_empty())
                .all(|s| s.bold)
            {
                for s in &mut spans {
                    s.bold = false;
                }
                spans = normalize_spans(spans);
            }
            anchored.push((b.anchor, Block::Heading { level, spans }));
            i += 1;
            continue;
        }

        // Inline Abstract (`Abstract—...`, `Resumo: ...`) -> Block::Abstract.
        if starts_with_abstract_label(trimmed) {
            if first_section_idx.is_none() && b.page == 1 {
                first_section_idx = Some(i);
            }
            let prefix_len = strip_abstract_prefix_len(trimmed);
            let spans = merge_lines_to_spans(&b.lines, lang);
            let stripped = strip_prefix_from_spans(&spans, prefix_len);
            if !stripped.is_empty() {
                anchored.push((b.anchor, Block::Abstract { spans: stripped }));
            }
            i += 1;
            continue;
        }

        // Tables of an appendix that comes after the references.
        if in_references && starts_table_caption(trimmed) {
            let spans = merge_lines_to_spans(&b.lines, lang);
            anchored.push((b.anchor, Block::Paragraph { spans, align: b.align }));
            i += 1;
            continue;
        }

        // References section entries.
        if in_references {
            let ref_entries = split_reference_entries(b, lang);
            for (entry_idx, (anchor, spans)) in ref_entries.into_iter().enumerate() {
                if spans.is_empty() {
                    continue;
                }
                let entry_x0 = if entry_idx == 0 {
                    b.lines.first().map_or(b.bbox.x0, |l| l.bbox.x0)
                } else {
                    b.bbox.x0
                };
                let entry_text = spans_plain_text(&spans);
                let is_hanging_cont = match ref_col_left {
                    Some((rp, rc, min_x0))
                        if rp == anchor.page
                            && rc == anchor.column
                            && entry_x0 >= min_x0 + 6.0
                            && !starts_with_ref_marker(entry_text.trim_start()) =>
                    {
                        matches!(anchored.last(), Some((_, Block::Reference { .. })))
                    }
                    _ => false,
                };

                if is_hanging_cont {
                    if let Some((_, Block::Reference { spans: prev_spans })) = anchored.last_mut() {
                        merge_span_lists(prev_spans, spans, lang);
                    }
                } else {
                    match ref_col_left {
                        Some((rp, rc, min_x0)) if rp == anchor.page && rc == anchor.column => {
                            ref_col_left = Some((rp, rc, min_x0.min(entry_x0)));
                        }
                        _ => {
                            ref_col_left = Some((anchor.page, anchor.column, entry_x0));
                        }
                    }
                    anchored.push((anchor, Block::Reference { spans }));
                }
            }
            i += 1;
            continue;
        }

        // Preformatted (tables / display math / monospace code).
        if b.is_preformatted {
            let text = format_preformatted_text(&b.lines);
            if !text.trim().is_empty() {
                let merge_mono = b.mono_ratio >= 0.80
                    && prev_mono_pre.is_some_and(|(pp, pc, py1)| {
                        pp == b.anchor.page
                            && pc == b.anchor.column
                            && (b.bbox.y0 - py1) <= b.dominant_size * 3.5
                    });
                if merge_mono {
                    if let Some((_, Block::Preformatted { text: prev_text })) = anchored.last_mut()
                    {
                        prev_text.push_str("\n\n");
                        prev_text.push_str(&text);
                        prev_mono_pre = Some((b.anchor.page, b.anchor.column, b.bbox.y1));
                        i += 1;
                        continue;
                    }
                }
                prev_mono_pre = if b.mono_ratio >= 0.80 {
                    Some((b.anchor.page, b.anchor.column, b.bbox.y1))
                } else {
                    None
                };
                anchored.push((b.anchor, Block::Preformatted { text }));
            }
            i += 1;
            continue;
        }
        prev_mono_pre = None;

        // Bullet list (collect consecutive bullet blocks into one Block::List).
        if parse_bullet_prefix(trimmed).is_some() {
            let anchor = b.anchor;
            let mut items: Vec<Vec<Span>> = Vec::new();
            while i < raw_blocks.len()
                && !is_footnote_block[i]
                && !headings.levels.contains_key(&i)
            {
                let cur = &raw_blocks[i];
                let ct = cur.plain_text.trim();
                let Some(plen) = parse_bullet_prefix(ct) else {
                    break;
                };
                // A block may contain multiple bullet lines if tight-spaced; split by line.
                items.extend(extract_bullet_items_from_block(cur, plen, lang));
                i += 1;
            }
            if !items.is_empty() {
                anchored.push((anchor, Block::List { ordered: false, items }));
            }
            continue;
        }

        // Ordered list (require >= 2 consecutive ordered items, or indented single item).
        if let Some((first_plen, first_num)) = parse_ordered_prefix(trimmed) {
            let mut items: Vec<Vec<Span>> = Vec::new();
            let mut j = i;
            let mut expected_next = first_num;
            while j < raw_blocks.len()
                && !is_footnote_block[j]
                && !headings.levels.contains_key(&j)
            {
                let cur = &raw_blocks[j];
                let ct = cur.plain_text.trim();
                if let Some((plen, num)) = parse_ordered_prefix(ct) {
                    if j == i || num == expected_next || num == expected_next + 1 {
                        let spans = merge_lines_to_spans(&cur.lines, lang);
                        let item_spans = strip_prefix_from_spans(&spans, plen);
                        if !item_spans.is_empty() {
                            items.push(item_spans);
                        }
                        expected_next = num + 1;
                        j += 1;
                        continue;
                    }
                }
                break;
            }
            let indented = b.bbox.x0 - b.column_bounds.x0 >= 6.0;
            if items.len() >= 2 || (items.len() == 1 && indented && first_plen > 0) {
                anchored.push((b.anchor, Block::List { ordered: true, items }));
                i = j;
                continue;
            }
        }

        // Default: Paragraph.
        let spans = merge_lines_to_spans(&b.lines, lang);
        if !spans.is_empty() {
            // Check if this paragraph is a direct continuation of the previous paragraph
            // or list item across a column or page break (previous ended mid-sentence,
            // current starts lowercase or unindented / previous ended with a break hyphen).
            if let Some(target) = continued_block(&anchored, b, &spans) {
                match anchored.get_mut(target) {
                    Some((_, Block::Paragraph { spans: prev_spans, .. })) => {
                        merge_span_lists(prev_spans, spans, lang);
                    }
                    Some((_, Block::List { items, .. })) => {
                        if let Some(last_item) = items.last_mut() {
                            merge_span_lists(last_item, spans, lang);
                        }
                    }
                    _ => {
                        anchored.push((b.anchor, Block::Paragraph { spans, align: b.align }));
                    }
                }
            } else {
                anchored.push((b.anchor, Block::Paragraph { spans, align: b.align }));
            }
        }

        i += 1;
    }

    // 3. Wire footnote references (`[^label]`) into referencing paragraph/abstract spans.
    if !footnote_entries.is_empty() {
        wire_footnote_refs(&mut anchored, &footnote_entries);
    }

    let footnotes = footnote_entries
        .into_iter()
        .map(|f| Block::Footnote {
            label: f.label,
            spans: f.spans,
        })
        .collect();

    // Deduplicate keywords preserving order.
    let mut dedup_kw = Vec::new();
    for kw in keywords {
        if !dedup_kw
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&kw))
        {
            dedup_kw.push(kw);
        }
    }

    SectionOutput {
        anchored_blocks: anchored,
        footnotes,
        keywords: dedup_kw,
        first_section_idx,
    }
}

/// Index of the paragraph or list that `curr_raw` continues, if any.
///
/// A table and its caption at the top of a column or page often interrupt a
/// paragraph: the caption stays apart and the paragraph goes on after it.
fn continued_block(
    anchored: &[(PlacementAnchor, Block)],
    curr_raw: &RawBlock,
    curr_spans: &[Span],
) -> Option<usize> {
    let curr_text = spans_plain_text(curr_spans);
    if starts_table_caption(&curr_text) {
        return None;
    }
    let last = anchored.len().checked_sub(1)?;
    let is_caption = |i: usize| {
        matches!(&anchored[i].1, Block::Paragraph { spans, .. } if {
            let text = spans_plain_text(spans);
            starts_table_caption(&text) && ends_sentence(text.trim_end())
        })
    };
    let target = (0..=last).rev().find(|&i| !is_caption(i))?;
    let interrupted = target != last;
    let clear = curr_text.trim_start().starts_with(char::is_lowercase);
    ((!interrupted || clear) && should_merge_continuation(&anchored[target], curr_raw, curr_spans))
        .then_some(target)
}

fn should_merge_continuation(
    (prev_anchor, prev_block): &(PlacementAnchor, Block),
    curr_raw: &RawBlock,
    curr_spans: &[Span],
) -> bool {
    let prev_spans = match prev_block {
        Block::Paragraph { spans, .. } => spans.as_slice(),
        Block::List { items, .. } => match items.last() {
            Some(last) => last.as_slice(),
            None => return false,
        },
        _ => return false,
    };

    // Only merge across a column break or consecutive page break (not within the same column,
    // where `blocks.rs` already decided to split).
    let across_break = (curr_raw.anchor.page == prev_anchor.page
        && (curr_raw.anchor.column != prev_anchor.column
            || curr_raw.anchor.band != prev_anchor.band))
        || (curr_raw.anchor.page == prev_anchor.page + 1);
    if !across_break {
        return false;
    }

    let prev_text = spans_plain_text(prev_spans);
    let prev_trim = prev_text.trim_end();
    let curr_text = spans_plain_text(curr_spans);
    let curr_trim = curr_text.trim_start();
    if prev_trim.is_empty() || curr_trim.is_empty() {
        return false;
    }
    if ends_sentence(prev_trim) {
        return false;
    }

    let prev_hyphen = prev_trim
        .chars()
        .last()
        .is_some_and(super::hyphenation::is_break_hyphen);
    let curr_starts_lower = curr_trim.chars().next().is_some_and(char::is_lowercase);
    let not_indented = curr_raw.lines.first().is_some_and(|l| {
        (l.bbox.x0 - curr_raw.column_bounds.x0) <= 6.0
    });

    prev_hyphen || curr_starts_lower || not_indented
}

fn merge_span_lists(prev: &mut Vec<Span>, next: Vec<Span>, lang: Lang) {
    let prev_text = spans_plain_text(prev);
    let next_text = spans_plain_text(&next);
    match decide_join(&prev_text, &next_text, lang) {
        LineJoin::Space => {
            push_merged_span(prev, Span::plain(" "));
            for s in next {
                push_merged_span(prev, s);
            }
        }
        LineJoin::JoinKeepHyphen => {
            for s in next {
                push_merged_span(prev, s);
            }
        }
        LineJoin::JoinDropHyphen => {
            if let Some(last) = prev.last_mut() {
                let trimmed = last.text.trim_end();
                if let Some(c) = trimmed.chars().last() {
                    if super::hyphenation::is_break_hyphen(c) {
                        last.text.truncate(trimmed.len() - c.len_utf8());
                    }
                }
            }
            for s in next {
                push_merged_span(prev, s);
            }
        }
    }
    *prev = normalize_spans(std::mem::take(prev));
}

fn is_page_bottom_footnote(b: &RawBlock, body_size: f32) -> bool {
    if b.page_height <= 0.0 {
        return false;
    }
    // Strictly smaller than body size and in the bottom 38% of the page.
    if b.dominant_size > body_size - 0.75 {
        return false;
    }
    if b.bbox.y0 < b.page_height * 0.62 {
        return false;
    }
    b.lines.first().is_some_and(starts_with_footnote_marker)
}

fn extract_footnotes_from_block(b: &RawBlock, lang: Lang) -> Vec<FootnoteEntry> {
    // Split lines whenever a new footnote marker appears at the start of a line.
    let mut groups: Vec<Vec<Line>> = Vec::new();
    for line in &b.lines {
        if starts_with_footnote_marker(line) || groups.is_empty() {
            groups.push(vec![line.clone()]);
        } else {
            groups.last_mut().unwrap().push(line.clone());
        }
    }

    let mut out = Vec::new();
    for group in groups {
        let Some((label, body_spans)) = parse_footnote_group(&group, lang) else {
            continue;
        };
        if !body_spans.is_empty() {
            out.push(FootnoteEntry {
                page: b.page,
                label,
                spans: body_spans,
            });
        }
    }
    out
}

fn parse_footnote_group(lines: &[Line], lang: Lang) -> Option<(String, Vec<Span>)> {
    let spans = merge_lines_to_spans(lines, lang);
    let full = spans_plain_text(&spans);
    let trimmed = full.trim_start();
    let leading_ws = full.len() - trimmed.len();

    // Case 1: Leading Unicode superscript digit(s), e.g. "¹ Texto..."
    let sup_len: usize = trimmed
        .chars()
        .take_while(|&c| is_unicode_sup_digit(c))
        .map(char::len_utf8)
        .sum();
    if sup_len > 0 {
        let label = unicode_sup_to_ascii(&trimmed[..sup_len]);
        let after = &trimmed[sup_len..];
        let ws = after.len() - after.trim_start().len();
        let body = strip_prefix_from_spans(&spans, leading_ws + sup_len + ws);
        return Some((label, body));
    }

    // Case 2: Leading symbol marker (`*`, `†`, `‡`)
    if let Some(c) = trimmed.chars().next() {
        if matches!(c, '*' | '†' | '‡') {
            let after = &trimmed[c.len_utf8()..];
            let ws = after.len() - after.trim_start().len();
            let body = strip_prefix_from_spans(&spans, leading_ws + c.len_utf8() + ws);
            return Some((c.to_string(), body));
        }
    }

    // Case 3: Leading ASCII digits ("1 Text", "1. Text", "1) Text", or superscript run "1" + "Text")
    let digit_len: usize = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .map(char::len_utf8)
        .sum();
    if digit_len > 0 && digit_len <= 3 {
        let label = trimmed[..digit_len].to_string();
        let mut after = &trimmed[digit_len..];
        let mut extra = 0usize;
        if let Some(rest) = after.strip_prefix('.').or_else(|| after.strip_prefix(')')) {
            extra += 1;
            after = rest;
        }
        let ws = after.len() - after.trim_start().len();
        let body = strip_prefix_from_spans(&spans, leading_ws + digit_len + extra + ws);
        return Some((label, body));
    }

    None
}

fn wire_footnote_refs(
    anchored: &mut [(PlacementAnchor, Block)],
    footnotes: &[FootnoteEntry],
) {
    // Map page -> list of footnote labels on that page.
    let mut by_page: HashMap<u32, Vec<&str>> = HashMap::new();
    let mut all_labels: Vec<&str> = Vec::new();
    for f in footnotes {
        by_page.entry(f.page).or_default().push(&f.label);
        if !all_labels.contains(&f.label.as_str()) {
            all_labels.push(&f.label);
        }
    }

    for (anchor, block) in anchored.iter_mut() {
        let labels = by_page
            .get(&anchor.page)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if labels.is_empty() {
            continue;
        }
        match block {
            Block::Paragraph { spans, .. } | Block::Abstract { spans } => {
                replace_sup_markers_with_refs(spans, labels);
            }
            Block::List { items, .. } => {
                for item in items {
                    replace_sup_markers_with_refs(item, labels);
                }
            }
            _ => {}
        }
    }
}

fn replace_sup_markers_with_refs(spans: &mut Vec<Span>, page_labels: &[&str]) {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());

    for span in spans.drain(..) {
        if span.superscript {
            let t = span.text.trim();
            let norm = unicode_sup_to_ascii(t);
            let after_math_var = out
                .last()
                .is_some_and(|prev| ends_with_single_math_var(&prev.text));
            // Exact match (e.g. superscript "1"), skipping math exponents like `x²`.
            if !after_math_var && page_labels.contains(&norm.as_str()) {
                push_merged_span(&mut out, Span::plain(format!("[^{norm}]")));
                continue;
            }
            // Comma-separated superscripts like "1,2"
            if !after_math_var && norm.contains(',') {
                let parts: Vec<&str> = norm.split(',').map(str::trim).collect();
                if !parts.is_empty() && parts.iter().all(|p| page_labels.contains(p)) {
                    for p in parts {
                        push_merged_span(&mut out, Span::plain(format!("[^{p}]")));
                    }
                    continue;
                }
            }
        } else if span.text.chars().any(is_unicode_sup_digit) {
            // Handle inline Unicode superscript digits inside a plain span (e.g. "palavra¹.")
            let mut buf = String::new();
            let chars: Vec<char> = span.text.chars().collect();
            let mut k = 0;
            while k < chars.len() {
                if is_unicode_sup_digit(chars[k]) {
                    let start = k;
                    while k < chars.len() && is_unicode_sup_digit(chars[k]) {
                        k += 1;
                    }
                    let sup_str: String = chars[start..k].iter().collect();
                    let ascii = unicode_sup_to_ascii(&sup_str);
                    if page_labels.contains(&ascii.as_str()) {
                        if !buf.is_empty() {
                            let mut s = span.clone();
                            s.text = std::mem::take(&mut buf);
                            push_merged_span(&mut out, s);
                        }
                        push_merged_span(&mut out, Span::plain(format!("[^{ascii}]")));
                    } else {
                        buf.push_str(&sup_str);
                    }
                } else {
                    buf.push(chars[k]);
                    k += 1;
                }
            }
            if !buf.is_empty() {
                let mut s = span;
                s.text = buf;
                push_merged_span(&mut out, s);
            }
            continue;
        }

        push_merged_span(&mut out, span);
    }

    *spans = normalize_spans(out);
}

fn ends_with_single_math_var(s: &str) -> bool {
    let mut chars = s.chars().rev();
    let Some(last) = chars.next() else {
        return false;
    };
    if !last.is_ascii_alphabetic() {
        return false;
    }
    match chars.next() {
        None => true,
        Some(prev) => prev.is_whitespace() || matches!(prev, '(' | '[' | '=' | '+' | '-' | '·' | '*'),
    }
}

fn unicode_sup_to_ascii(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '⁰' => '0',
            '¹' => '1',
            '²' => '2',
            '³' => '3',
            '⁴' => '4',
            '⁵' => '5',
            '⁶' => '6',
            '⁷' => '7',
            '⁸' => '8',
            '⁹' => '9',
            other => other,
        })
        .collect()
}

/// Split a references [`RawBlock`] into individual bibliography entries using
/// `[n]`, `n.`, or hanging indent.
fn split_reference_entries(b: &RawBlock, lang: Lang) -> Vec<(PlacementAnchor, Vec<Span>)> {
    if b.lines.is_empty() {
        return Vec::new();
    }

    let min_x0 = b
        .lines
        .iter()
        .map(|l| l.bbox.x0)
        .fold(f32::INFINITY, f32::min);
    let has_hanging_indent = b.lines.iter().any(|l| l.bbox.x0 >= min_x0 + 5.0);

    let mut groups: Vec<Vec<Line>> = Vec::new();
    for line in &b.lines {
        let t = line.text.trim_start();
        let starts_ref_marker = starts_with_ref_marker(t);
        let starts_at_hanging_root =
            has_hanging_indent && !groups.is_empty() && (line.bbox.x0 - min_x0).abs() <= 4.0;

        if groups.is_empty() || starts_ref_marker || starts_at_hanging_root {
            groups.push(vec![line.clone()]);
        } else {
            groups.last_mut().unwrap().push(line.clone());
        }
    }

    groups
        .into_iter()
        .map(|g| {
            let mut anchor = b.anchor;
            anchor.y0 = g[0].bbox.y0;
            let spans = merge_lines_to_spans(&g, lang);
            (anchor, spans)
        })
        .collect()
}

fn starts_with_ref_marker(s: &str) -> bool {
    // Form "[1] ..." or "[12] ..."
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let inner = &rest[..end];
            if !inner.is_empty()
                && inner.len() <= 4
                && inner.chars().all(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    // Form "1. ..." or "12. ..."
    let digits: usize = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = &s[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

fn extract_bullet_items_from_block(
    b: &RawBlock,
    _first_plen: usize,
    lang: Lang,
) -> Vec<Vec<Span>> {
    let mut groups: Vec<Vec<Line>> = Vec::new();
    for line in &b.lines {
        if parse_bullet_prefix(line.text.trim_start()).is_some() || groups.is_empty() {
            groups.push(vec![line.clone()]);
        } else {
            groups.last_mut().unwrap().push(line.clone());
        }
    }

    groups
        .into_iter()
        .filter_map(|g| {
            let spans = merge_lines_to_spans(&g, lang);
            let full = spans_plain_text(&spans);
            let trimmed = full.trim_start();
            let leading_ws = full.len() - trimmed.len();
            let plen = parse_bullet_prefix(trimmed).unwrap_or(0);
            let stripped = strip_prefix_from_spans(&spans, leading_ws + plen);
            if stripped.is_empty() {
                None
            } else {
                Some(stripped)
            }
        })
        .collect()
}

/// `s` after `prefix`, which is in lower case. The length of a prefix cannot be
/// measured in the lower case of `s`: some letters change their number of bytes.
fn strip_prefix_ignoring_case<'s>(s: &'s str, prefix: &str) -> Option<&'s str> {
    let mut rest = s.chars();
    for expected in prefix.chars() {
        let found = rest.next()?;
        if found != expected && !found.to_lowercase().eq(std::iter::once(expected)) {
            return None;
        }
    }
    Some(rest.as_str())
}

fn strip_abstract_prefix_len(s: &str) -> usize {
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
        if let Some(after) = strip_prefix_ignoring_case(s, prefix) {
            return s.len() - after.trim_start().len();
        }
    }
    0
}

/// Parse a `Keywords: ...` / `Palavras-chave: ...` line into individual keywords.
pub fn parse_keywords_line(line: &str) -> Vec<String> {
    let mut rest = line.trim();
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
        if let Some(after) = strip_prefix_ignoring_case(line.trim(), prefix) {
            rest = after.trim();
            break;
        }
    }

    rest.trim_end_matches('.')
        .split([',', ';', '·', '•'])
        .map(|k| k.trim().trim_end_matches('.').trim().to_string())
        .filter(|k| !k.is_empty() && k.chars().count() <= 80)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_cut_between_characters() {
        // The Kelvin sign has three bytes, and its lower case `k` only one.
        assert_eq!(parse_keywords_line("\u{212A}eywords: ação; visão"), ["ação", "visão"]);
        assert_eq!(parse_keywords_line("PALAVRAS-CHAVE: Çedilha, é."), ["Çedilha", "é"]);
        let text = "RESUMO— Ação e reação";
        assert_eq!(&text[strip_abstract_prefix_len(text)..], "Ação e reação");
        assert_eq!(strip_abstract_prefix_len("İ"), 0);
    }

    #[test]
    fn parses_en_and_pt_keywords() {
        assert_eq!(
            parse_keywords_line("Keywords: layout analysis, PDF parsing, Obsidian."),
            vec!["layout analysis", "PDF parsing", "Obsidian"]
        );
        assert_eq!(
            parse_keywords_line("Palavras-chave: análise de layout; artigos acadêmicos; Markdown."),
            vec!["análise de layout", "artigos acadêmicos", "Markdown"]
        );
    }

    #[test]
    fn replaces_superscript_footnote_markers_with_obsidian_refs() {
        let mut spans = vec![
            Span::plain("As shown previously"),
            Span { text: "1".into(), superscript: true, ..Default::default() },
            Span::plain(", this holds."),
        ];
        replace_sup_markers_with_refs(&mut spans, &["1"]);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, "As shown previously[^1], this holds.");
    }

    #[test]
    fn preserves_multiline_footnotes_with_hanging_indent() {
        use crate::layout::{analyze, LayoutOptions};
        use crate::model::{Page, PdfInfo, RawDocument, Rect, TextRun};

        let mk = |text: &str, x0: f32, x1: f32, y: f32, size: f32| TextRun {
            text: text.into(),
            font: "Times-Roman".into(),
            size,
            bold: false,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(x0, y - size * 0.8, x1, y + size * 0.2),
            baseline: y,
        };

        let raw = RawDocument {
            pages: vec![Page {
                number: 1,
                rules: Vec::new(),
                width: 595.0,
                height: 842.0,
                runs: vec![
                    mk("Texto principal sobre repositórios digitais", 72.0, 320.0, 200.0, 10.0),
                    mk("1", 320.5, 324.0, 196.0, 7.0),
                    mk(" no Brasil com mais texto para estabelecer o tamanho base.", 324.5, 520.0, 200.0, 10.0),
                    // Multi-line hanging-indent footnote at page bottom
                    mk("1", 72.0, 75.2, 767.4, 6.5),
                    mk("No Brasil, a rede reúne repositórios mantidos por", 81.0, 480.0, 770.0, 8.5),
                    mk("universidades públicas e privadas.", 81.0, 220.0, 781.0, 8.5),
                ],
            }],
            info: PdfInfo::default(),
        };

        let doc = analyze(&raw, &[], &LayoutOptions::default());
        let fns: Vec<(String, String)> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Footnote { label, spans } => Some((label.clone(), spans_plain_text(spans))),
                _ => None,
            })
            .collect();
        assert_eq!(fns.len(), 1);
        assert_eq!(fns[0].0, "1");
        assert!(
            fns[0].1.contains("mantidos por universidades públicas e privadas."),
            "footnote truncated: {:?}",
            fns[0].1
        );
        // Orphan continuation line must NOT leak as a body paragraph
        let leaked = doc.blocks.iter().any(|b| match b {
            Block::Paragraph { spans, .. } => spans_plain_text(spans).contains("universidades públicas"),
            _ => false,
        });
        assert!(!leaked, "footnote continuation leaked into body paragraphs");
    }

    #[test]
    fn strips_uniform_base_bold_from_headings() {
        use crate::layout::{analyze, LayoutOptions};
        use crate::model::{Page, PdfInfo, RawDocument, Rect, TextRun};

        let mk = |text: &str, y: f32, size: f32, bold: bool| TextRun {
            text: text.into(),
            font: if bold { "Times-Bold" } else { "Times-Roman" }.into(),
            size,
            bold,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(72.0, y - size * 0.8, 450.0, y + size * 0.2),
            baseline: y,
        };
        let raw = RawDocument {
            pages: vec![Page {
                number: 1,
                rules: Vec::new(),
                width: 612.0,
                height: 792.0,
                runs: vec![
                    mk("Uniform Bold Title", 70.0, 17.0, true),
                    mk("1. Introduction", 110.0, 13.0, true),
                    mk(
                        "Body prose in regular ten point font establishing the document body size.",
                        135.0,
                        10.0,
                        false,
                    ),
                ],
            }],
            info: PdfInfo::default(),
        };
        let doc = analyze(&raw, &[], &LayoutOptions::default());
        let headings: Vec<&[Span]> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Heading { spans, .. } => Some(spans.as_slice()),
                _ => None,
            })
            .collect();
        assert_eq!(headings.len(), 2);
        assert!(headings.iter().all(|hs| hs.iter().all(|s| !s.bold)));
    }
}
