//! Grouping raw [`TextRun`]s into visual [`Line`]s and converting runs into
//! styled [`Span`]s (with superscript/subscript detection and adjacent span
//! merging).

use crate::model::{Rect, Span, TextRun};

/// A single horizontal line of text within one column or full-width band.
#[derive(Debug, Clone)]
pub struct Line {
    pub page: u32,
    pub runs: Vec<TextRun>,
    pub bbox: Rect,
    /// Dominant baseline y coordinate (weighted by character count).
    pub baseline: f32,
    /// Dominant font size in points (weighted by character count).
    pub dominant_size: f32,
    /// Fraction of non-whitespace characters that are bold (0.0..=1.0).
    pub bold_ratio: f32,
    /// Fraction of non-whitespace characters that are italic (0.0..=1.0).
    pub italic_ratio: f32,
    /// Fraction of non-whitespace characters that are monospace (0.0..=1.0).
    pub mono_ratio: f32,
    /// Plain concatenated text (with inferred spaces between runs).
    pub text: String,
}

impl Line {
    /// Build a [`Line`] from a non-empty list of runs (sorts them left-to-right).
    pub fn from_runs(page: u32, mut runs: Vec<TextRun>) -> Option<Self> {
        runs.retain(|r| !r.text.is_empty() && is_finite_rect(&r.bbox) && r.baseline.is_finite());
        if runs.is_empty() {
            return None;
        }

        runs.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));

        let mut bbox = runs[0].bbox;
        for r in &runs[1..] {
            bbox = bbox.union(&r.bbox);
        }

        let (dominant_size, baseline) = compute_dominant_metrics(&runs);
        let (bold_ratio, italic_ratio, mono_ratio) = compute_style_ratios(&runs);
        let text = concat_run_text(&runs, dominant_size);

        Some(Self {
            page,
            runs,
            bbox,
            baseline,
            dominant_size,
            bold_ratio,
            italic_ratio,
            mono_ratio,
            text,
        })
    }

    /// Convert this line's runs into styled [`Span`]s, detecting superscripts
    /// and subscripts from baseline offset + smaller font size, and merging
    /// adjacent spans that share the same style.
    pub fn to_spans(&self) -> Vec<Span> {
        let mut raw_spans: Vec<Span> = Vec::new();
        let base_y = self.baseline;
        let base_size = self.dominant_size.max(1.0);

        for (i, run) in self.runs.iter().enumerate() {
            let needs_space = i > 0 && should_insert_space(&self.runs[i - 1], run, base_size);
            if needs_space {
                push_merged_span(&mut raw_spans, Span::plain(" "));
            }

            let is_smaller = run.size <= base_size * 0.85;
            let dy = base_y - run.baseline; // positive => run sits HIGHER (superscript)
            let superscript = is_smaller && dy >= base_size * 0.12;
            let subscript = is_smaller && (-dy) >= base_size * 0.12;

            let span = Span {
                text: run.text.clone(),
                bold: run.bold,
                italic: run.italic,
                monospace: run.monospace,
                superscript,
                subscript,
            };
            push_merged_span(&mut raw_spans, span);
        }

        normalize_spans(raw_spans)
    }

    /// Group runs on this line into horizontal cells separated by wide gaps
    /// (`>= max(1.6 * font_size, 12pt)`), returning each cell's `(x0, x1)` bounds.
    pub fn cell_edges(&self) -> Vec<(f32, f32)> {
        if self.runs.is_empty() {
            return Vec::new();
        }
        let threshold = (self.dominant_size * 1.6).max(12.0);
        let mut cells: Vec<(f32, f32)> = Vec::new();
        let mut cur_x0 = self.runs[0].bbox.x0;
        let mut cur_x1 = self.runs[0].bbox.x1;
        for run in &self.runs[1..] {
            if run.bbox.x0 - cur_x1 >= threshold {
                cells.push((cur_x0, cur_x1));
                cur_x0 = run.bbox.x0;
                cur_x1 = run.bbox.x1;
            } else {
                cur_x1 = cur_x1.max(run.bbox.x1);
            }
        }
        cells.push((cur_x0, cur_x1));
        cells
    }
}

/// Group runs belonging to the same column/region into [`Line`]s ordered top to
/// bottom. Handles superscript and subscript runs whose baselines are shifted
/// relative to their host line.
pub fn group_runs_into_lines(page: u32, runs: &[TextRun]) -> Vec<Line> {
    let mut valid: Vec<TextRun> = runs
        .iter()
        .filter(|r| {
            !r.text.is_empty()
                && !r.text.chars().all(char::is_whitespace)
                && is_finite_rect(&r.bbox)
                && r.baseline.is_finite()
                && r.size.is_finite()
                && r.size > 0.0
        })
        .cloned()
        .collect();

    if valid.is_empty() {
        return Vec::new();
    }

    // Sort by baseline ascending, then x0 ascending.
    valid.sort_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then_with(|| a.bbox.x0.total_cmp(&b.bbox.x0))
    });

    // Pass 1: cluster runs with close baselines.
    let mut clusters: Vec<Vec<TextRun>> = Vec::new();
    for run in valid {
        let mut placed = false;
        // Check recent clusters (since runs are sorted by baseline).
        for cluster in clusters.iter_mut().rev().take(6) {
            let (dom_size, dom_base) = compute_dominant_metrics(cluster);
            let tol = (dom_size * 0.25).max(2.0);
            if (run.baseline - dom_base).abs() <= tol {
                cluster.push(run.clone());
                placed = true;
                break;
            }
        }
        if !placed {
            clusters.push(vec![run]);
        }
    }

    // Pass 2: attach small superscript/subscript orphan runs to their host line.
    // Check per-run collisions (not whole-cluster bbox) so two superscripts on
    // the same host line (e.g. `x² ... note¹`) don't bridge across host words.
    let mut absorbed = vec![false; clusters.len()];
    for i in 0..clusters.len() {
        let (c_size, c_base) = compute_dominant_metrics(&clusters[i]);
        let c_chars: usize = clusters[i]
            .iter()
            .map(|r| r.text.trim().chars().count())
            .sum();

        // Only small, short clusters can be superscript/subscript orphans.
        if c_chars > 24 {
            continue;
        }

        let mut best_host: Option<(usize, f32)> = None;
        for j in 0..clusters.len() {
            if i == j || absorbed[j] {
                continue;
            }
            let (h_size, h_base) = compute_dominant_metrics(&clusters[j]);
            if c_size > h_size * 0.85 {
                continue;
            }
            let h_bbox = cluster_bbox(&clusters[j]);

            // dy > 0 => candidate sits above host baseline (superscript).
            // dy < 0 => candidate sits below host baseline (subscript).
            let dy = h_base - c_base;
            let is_sup_band = dy >= h_size * 0.12 && dy <= h_size * 0.85;
            let is_sub_band = (-dy) >= h_size * 0.12 && (-dy) <= h_size * 0.65;
            if !is_sup_band && !is_sub_band {
                continue;
            }

            let horiz_margin = (h_size * 1.5).max(12.0);
            let all_runs_fit = clusters[i].iter().all(|cr| {
                let near_x = cr.bbox.x0 <= h_bbox.x1 + horiz_margin
                    && cr.bbox.x1 >= h_bbox.x0 - horiz_margin;
                if !near_x {
                    return false;
                }
                !clusters[j].iter().any(|hr| {
                    let overlap = hr.bbox.x1.min(cr.bbox.x1) - hr.bbox.x0.max(cr.bbox.x0);
                    overlap > (cr.bbox.width().min(hr.bbox.width()) * 0.5).max(1.5)
                })
            });
            if !all_runs_fit {
                continue;
            }

            let dist = dy.abs();
            if best_host.is_none_or(|(_, best_d)| dist < best_d) {
                best_host = Some((j, dist));
            }
        }

        if let Some((host_idx, _)) = best_host {
            let mut moved = std::mem::take(&mut clusters[i]);
            clusters[host_idx].append(&mut moved);
            absorbed[i] = true;
        }
    }

    let mut lines: Vec<Line> = clusters
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !absorbed[*i])
        .filter_map(|(_, c)| Line::from_runs(page, c))
        .collect();

    lines.sort_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then_with(|| a.bbox.x0.total_cmp(&b.bbox.x0))
    });
    lines
}

/// Merge adjacent spans with identical styles, absorb whitespace-only spans
/// sitting between two identical-style non-sup/sub spans (e.g. bold or italic
/// phrases broken across words/lines), and drop empty spans.
pub fn normalize_spans(spans: Vec<Span>) -> Vec<Span> {
    let mut collapsed: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        push_merged_span(&mut collapsed, span);
    }

    // Absorb plain whitespace spans sitting between two equal-style spans
    // (excluding superscript/subscript so `x² y²` stays distinct).
    let mut out: Vec<Span> = Vec::with_capacity(collapsed.len());
    let mut i = 0;
    while i < collapsed.len() {
        if i + 1 < collapsed.len()
            && !out.is_empty()
            && is_plain_whitespace(&collapsed[i])
        {
            let prev = out.last().unwrap();
            let next = &collapsed[i + 1];
            if same_style(prev, next) && !prev.superscript && !prev.subscript {
                let prev_mut = out.last_mut().unwrap();
                prev_mut.text.push_str(&collapsed[i].text);
                prev_mut.text.push_str(&next.text);
                i += 2;
                continue;
            }
        }
        push_merged_span(&mut out, collapsed[i].clone());
        i += 1;
    }
    out
}

fn is_plain_whitespace(s: &Span) -> bool {
    !s.text.is_empty()
        && s.text.chars().all(char::is_whitespace)
        && !s.superscript
        && !s.subscript
}

/// Append `span` onto `out`, merging into the last span if styles match.
pub fn push_merged_span(out: &mut Vec<Span>, span: Span) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if same_style(last, &span) {
            last.text.push_str(&span.text);
            return;
        }
        // If `span` is purely whitespace and the previous span is styled (e.g.
        // bold/italic) and not sup/sub, check later — keep plain space separate
        // so bold spans don't accidentally absorb trailing space unless next span
        // is also bold.
    }
    out.push(span);
}

pub fn same_style(a: &Span, b: &Span) -> bool {
    a.bold == b.bold
        && a.italic == b.italic
        && a.monospace == b.monospace
        && a.superscript == b.superscript
        && a.subscript == b.subscript
}

/// Concatenate plain text of a slice of spans.
pub fn spans_plain_text(spans: &[Span]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

/// Determine whether a space should be inserted between two consecutive runs on
/// the same line.
pub fn should_insert_space(prev: &TextRun, next: &TextRun, dominant_size: f32) -> bool {
    if prev.text.ends_with(char::is_whitespace) || next.text.starts_with(char::is_whitespace) {
        return false;
    }
    let gap = next.bbox.x0 - prev.bbox.x1;
    // Superscript/subscript markers directly attached to a word (e.g. `word¹` or `H₂O`)
    // have very small gap; normal word space is typically >= 0.15 * font_size.
    let min_size = prev.size.min(next.size).max(1.0);
    let threshold = (dominant_size.min(min_size) * 0.15).max(1.0);
    gap >= threshold
}

fn concat_run_text(runs: &[TextRun], dominant_size: f32) -> String {
    let mut out = String::new();
    for (i, run) in runs.iter().enumerate() {
        if i > 0 && should_insert_space(&runs[i - 1], run, dominant_size) {
            out.push(' ');
        }
        out.push_str(&run.text);
    }
    out
}

fn compute_dominant_metrics(runs: &[TextRun]) -> (f32, f32) {
    // Prefer the largest/most-weighted size bucket so small superscripts on a
    // line don't skew the line's baseline or font size.
    let mut buckets: Vec<(i32, usize, f32, f32)> = Vec::new(); // (size_half_pt, weight, size_sum, base_sum)
    for r in runs {
        let w = r.text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let key = (r.size * 2.0).round() as i32;
        if let Some(entry) = buckets.iter_mut().find(|b| b.0 == key) {
            entry.1 += w;
            entry.2 += r.size * w as f32;
            entry.3 += r.baseline * w as f32;
        } else {
            buckets.push((key, w, r.size * w as f32, r.baseline * w as f32));
        }
    }
    buckets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    if let Some((_, w, s_sum, b_sum)) = buckets.first() {
        (*s_sum / *w as f32, *b_sum / *w as f32)
    } else {
        (10.0, 0.0)
    }
}

fn compute_style_ratios(runs: &[TextRun]) -> (f32, f32, f32) {
    let mut total = 0usize;
    let mut bold = 0usize;
    let mut italic = 0usize;
    let mut mono = 0usize;
    for r in runs {
        let count = r.text.chars().filter(|c| !c.is_whitespace()).count();
        total += count;
        if r.bold {
            bold += count;
        }
        if r.italic {
            italic += count;
        }
        if r.monospace {
            mono += count;
        }
    }
    if total == 0 {
        (0.0, 0.0, 0.0)
    } else {
        let t = total as f32;
        (bold as f32 / t, italic as f32 / t, mono as f32 / t)
    }
}

fn cluster_bbox(runs: &[TextRun]) -> Rect {
    let mut b = runs[0].bbox;
    for r in &runs[1..] {
        b = b.union(&r.bbox);
    }
    b
}

/// Whether `r` can be on a page: finite, and not absurdly far away (the largest
/// PDF page has 14,400 units a side), so that arithmetic on it is safe.
pub(crate) fn is_finite_rect(r: &Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.abs() <= 1.0e6)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn groups_runs_by_baseline_and_inserts_spaces() {
        let runs = vec![
            mk_run("world", 110.0, 140.0, 100.0, 10.0),
            mk_run("Hello", 72.0, 102.0, 100.5, 10.0),
            mk_run("Second line", 72.0, 140.0, 114.0, 10.0),
        ];
        let lines = group_runs_into_lines(1, &runs);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(lines[1].text, "Second line");
    }

    #[test]
    fn detects_superscript_and_subscript_and_attaches_to_host_line() {
        let runs = vec![
            mk_run("water H", 72.0, 112.0, 100.0, 10.0),
            mk_run("2", 112.5, 116.5, 102.5, 6.5), // subscript
            mk_run("O and note", 117.0, 168.0, 100.0, 10.0),
            mk_run("1", 168.5, 172.5, 96.0, 6.5), // superscript
        ];
        let lines = group_runs_into_lines(1, &runs);
        assert_eq!(lines.len(), 1);
        let spans = lines[0].to_spans();
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[0].text, "water H");
        assert!(!spans[0].subscript && !spans[0].superscript);
        assert_eq!(spans[1].text, "2");
        assert!(spans[1].subscript);
        assert_eq!(spans[2].text, "O and note");
        assert_eq!(spans[3].text, "1");
        assert!(spans[3].superscript);
    }

    #[test]
    fn merges_adjacent_equal_style_spans() {
        let mut r1 = mk_run("bold", 72.0, 96.0, 100.0, 10.0);
        r1.bold = true;
        let mut r2 = mk_run("text", 97.0, 120.0, 100.0, 10.0);
        r2.bold = true;
        let lines = group_runs_into_lines(1, &[r1, r2]);
        let spans = lines[0].to_spans();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, "boldtext");
        assert!(spans[0].bold);
    }

    #[test]
    fn absorbs_whitespace_between_equal_style_spans() {
        let spans = vec![
            Span { text: "freshness-latency".into(), bold: true, ..Default::default() },
            Span::plain(" "),
            Span { text: "trade-off".into(), bold: true, ..Default::default() },
            Span::plain(" and "),
            Span { text: "Ponto de".into(), italic: true, ..Default::default() },
            Span::plain(" "),
            Span { text: "Acesso".into(), italic: true, ..Default::default() },
        ];
        let merged = normalize_spans(spans);
        assert_eq!(merged.len(), 3);
        assert!(merged[0].bold && merged[0].text == "freshness-latency trade-off");
        assert_eq!(merged[1].text, " and ");
        assert!(merged[2].italic && merged[2].text == "Ponto de Acesso");
    }
}
