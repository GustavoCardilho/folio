//! Per-page column detection (1, 2, or 3 columns) and vertical band
//! segmentation (e.g. full-width title/abstract area above a two-column body).

use crate::model::TextRun;

use super::lines::{group_runs_into_lines, is_finite_rect, Line};

/// Horizontal bounds `[x0, x1]` of a column or full-width band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnBounds {
    pub x0: f32,
    pub x1: f32,
}

impl ColumnBounds {
    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }
}

/// One column of lines inside a vertical band.
#[derive(Debug, Clone)]
pub struct ColumnSlice {
    pub bounds: ColumnBounds,
    pub lines: Vec<Line>,
    /// True if this slice is full-width (spanning across page gutters).
    pub full_width: bool,
    /// Vertical extent of this band (`[y0, y1]`).
    pub y0: f32,
    pub y1: f32,
}

/// Page layout decomposition: ordered reading-order column slices plus detected
/// gutter x-positions (used later to place figures in the right column/band).
#[derive(Debug, Clone)]
pub struct PageLayout {
    pub page: u32,
    pub width: f32,
    pub height: f32,
    /// Detected vertical gutter centers (empty => 1-column page, 1 => 2-col, 2 => 3-col).
    pub gutters: Vec<f32>,
    /// Column horizontal bounds for the columnar sections of this page.
    pub column_bounds: Vec<ColumnBounds>,
    /// Reading-order slices (top full-width bands, then col 1, col 2, ..., then bottom bands).
    pub slices: Vec<ColumnSlice>,
}

/// A rough y-row of runs sharing a baseline across the whole page width.
struct YRow {
    baseline: f32,
    y0: f32,
    y1: f32,
    size: f32,
    runs: Vec<TextRun>,
}

/// Detect 1/2/3 columns on a page, separate full-width bands from multi-column
/// bands, and return lines grouped in reading order.
pub fn layout_page(page: u32, width: f32, height: f32, runs: &[TextRun]) -> PageLayout {
    let valid: Vec<TextRun> = runs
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

    if valid.is_empty() || width <= 0.0 {
        return PageLayout {
            page,
            width,
            height,
            gutters: Vec::new(),
            column_bounds: vec![ColumnBounds { x0: 0.0, x1: width.max(0.0) }],
            slices: Vec::new(),
        };
    }

    let min_x = valid
        .iter()
        .map(|r| r.bbox.x0)
        .fold(f32::INFINITY, f32::min);
    let max_x = valid
        .iter()
        .map(|r| r.bbox.x1)
        .fold(f32::NEG_INFINITY, f32::max);
    let content_w = max_x - min_x;

    let y_rows = build_y_rows(&valid);
    let gutters = detect_gutters(&y_rows, min_x, max_x);

    if gutters.is_empty() {
        let lines = group_runs_into_lines(page, &valid);
        let bounds = ColumnBounds { x0: min_x, x1: max_x };
        let (y0, y1) = lines_y_range(&lines);
        let slices = if lines.is_empty() {
            Vec::new()
        } else {
            vec![ColumnSlice {
                bounds,
                lines,
                full_width: true,
                y0,
                y1,
            }]
        };
        return PageLayout {
            page,
            width,
            height,
            gutters: Vec::new(),
            column_bounds: vec![bounds],
            slices,
        };
    }

    // Compute per-column nominal bounds from gutters.
    let mut col_bounds = Vec::with_capacity(gutters.len() + 1);
    let mut prev_x = min_x;
    for &gx in &gutters {
        col_bounds.push(ColumnBounds { x0: prev_x, x1: gx });
        prev_x = gx;
    }
    col_bounds.push(ColumnBounds { x0: prev_x, x1: max_x });

    // Classify each y-row as spanning (full-width) vs columnar.
    let mut is_spanning: Vec<bool> = y_rows
        .iter()
        .map(|row| row_is_spanning(row, &gutters, content_w))
        .collect();

    // Absorb trailing short lines of a spanning paragraph (e.g. last short line
    // of a full-width abstract right above a 2-column body) into the spanning band:
    // if row `i` is not marked spanning, follows a spanning row `i-1` within
    // normal line spacing, has runs only in column 0 starting near `min_x`, and
    // has NO runs in columns >= 1 at this row, keep it in the spanning band.
    for i in 1..y_rows.len() {
        if !is_spanning[i] && is_spanning[i - 1] {
            let dy = y_rows[i].baseline - y_rows[i - 1].baseline;
            let max_step = y_rows[i - 1].size.max(y_rows[i].size) * 1.75;
            let has_only_col0 = y_rows[i]
                .runs
                .iter()
                .all(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < gutters[0]);
            let starts_near_prev = (y_rows[i].runs[0].bbox.x0 - y_rows[i - 1].runs[0].bbox.x0).abs()
                <= 24.0;
            // Also verify the next row isn't a simultaneous right-column start at the same y.
            if dy > 0.0 && dy <= max_step && has_only_col0 && starts_near_prev {
                is_spanning[i] = true;
            }
        }
    }

    // Partition y_rows into contiguous bands (either full-width or multi-column).
    let mut slices: Vec<ColumnSlice> = Vec::new();
    let num_cols = gutters.len() + 1;
    let mut i = 0;
    while i < y_rows.len() {
        let spanning = is_spanning[i];
        let start = i;
        while i < y_rows.len() && is_spanning[i] == spanning {
            i += 1;
        }
        let band_rows = &y_rows[start..i];

        if spanning {
            let band_runs: Vec<TextRun> = band_rows
                .iter()
                .flat_map(|r| r.runs.iter().cloned())
                .collect();
            let lines = group_runs_into_lines(page, &band_runs);
            if !lines.is_empty() {
                let (y0, y1) = lines_y_range(&lines);
                slices.push(ColumnSlice {
                    bounds: ColumnBounds { x0: min_x, x1: max_x },
                    lines,
                    full_width: true,
                    y0,
                    y1,
                });
            }
        } else {
            let mut per_col: Vec<Vec<TextRun>> = vec![Vec::new(); num_cols];
            for row in band_rows {
                for run in &row.runs {
                    let cx = (run.bbox.x0 + run.bbox.x1) * 0.5;
                    let col_idx = column_index_for_x(cx, &gutters);
                    per_col[col_idx].push(run.clone());
                }
            }

            // Refine actual column bounds from the runs inside each column.
            for (c_idx, col_runs) in per_col.into_iter().enumerate() {
                let lines = group_runs_into_lines(page, &col_runs);
                if lines.is_empty() {
                    continue;
                }
                let actual_x0 = lines
                    .iter()
                    .map(|l| l.bbox.x0)
                    .fold(f32::INFINITY, f32::min);
                let actual_x1 = lines
                    .iter()
                    .map(|l| l.bbox.x1)
                    .fold(f32::NEG_INFINITY, f32::max);
                // Keep column bounds tightened to observed text edges while respecting gutter limits.
                let bounds = ColumnBounds {
                    x0: actual_x0.max(col_bounds[c_idx].x0),
                    x1: actual_x1.min(col_bounds[c_idx].x1),
                };
                // Update page-level column bounds with observed inner margins.
                col_bounds[c_idx] = bounds;
                let (y0, y1) = lines_y_range(&lines);
                slices.push(ColumnSlice {
                    bounds,
                    lines,
                    full_width: false,
                    y0,
                    y1,
                });
            }
        }
    }

    PageLayout {
        page,
        width,
        height,
        gutters,
        column_bounds: col_bounds,
        slices,
    }
}

/// Map an x-coordinate to its 0-based column index given sorted gutter x-centers.
pub fn column_index_for_x(x: f32, gutters: &[f32]) -> usize {
    for (i, &gx) in gutters.iter().enumerate() {
        if x < gx {
            return i;
        }
    }
    gutters.len()
}

fn build_y_rows(runs: &[TextRun]) -> Vec<YRow> {
    let mut sorted = runs.to_vec();
    sorted.sort_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then_with(|| a.bbox.x0.total_cmp(&b.bbox.x0))
    });

    let mut rows: Vec<YRow> = Vec::new();
    for run in sorted {
        let mut attached = false;
        for row in rows.iter_mut().rev().take(4) {
            let tol = (row.size * 0.35).max(3.0);
            if (run.baseline - row.baseline).abs() <= tol {
                row.y0 = row.y0.min(run.bbox.y0);
                row.y1 = row.y1.max(run.bbox.y1);
                row.size = row.size.max(run.size);
                row.runs.push(run.clone());
                attached = true;
                break;
            }
        }
        if !attached {
            rows.push(YRow {
                baseline: run.baseline,
                y0: run.bbox.y0,
                y1: run.bbox.y1,
                size: run.size,
                runs: vec![run],
            });
        }
    }

    for row in &mut rows {
        row.runs.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    }
    rows
}

/// Detect 0, 1 (2-column), or 2 (3-column) vertical gutters on a page.
fn detect_gutters(rows: &[YRow], min_x: f32, max_x: f32) -> Vec<f32> {
    let content_w = max_x - min_x;
    if content_w < 160.0 || rows.len() < 6 {
        return Vec::new();
    }

    // Sample x at 1pt resolution across the middle region of content width.
    let step = 1.0_f32;
    let bins = ((content_w / step).ceil() as usize).max(1);
    let mut both_sides = vec![0usize; bins];
    let mut crossing = vec![0usize; bins];

    for row in rows {
        if row.runs.is_empty() {
            continue;
        }
        let row_min_x = row.runs.first().unwrap().bbox.x0;
        let row_max_x = row.runs.last().unwrap().bbox.x1;

        for b in 0..bins {
            let x = min_x + b as f32 * step;
            if x <= row_min_x + 1.0 || x >= row_max_x - 1.0 {
                continue;
            }
            let mut crosses = false;
            for r in &row.runs {
                if r.bbox.x0 < x - 0.5 && r.bbox.x1 > x + 0.5 {
                    crosses = true;
                    break;
                }
            }
            if crosses {
                crossing[b] += 1;
            } else {
                // Check if two adjacent runs around `x` have a real gutter gap (not a normal word space).
                let left_edge = row
                    .runs
                    .iter()
                    .filter(|r| r.bbox.x1 <= x + 0.5)
                    .map(|r| r.bbox.x1)
                    .fold(f32::NEG_INFINITY, f32::max);
                let right_edge = row
                    .runs
                    .iter()
                    .filter(|r| r.bbox.x0 >= x - 0.5)
                    .map(|r| r.bbox.x0)
                    .fold(f32::INFINITY, f32::min);
                if left_edge.is_finite() && right_edge.is_finite() && (right_edge - left_edge) >= 8.0
                {
                    both_sides[b] += 1;
                } else {
                    // Normal inter-word space: counts as continuous text crossing `x`.
                    crossing[b] += 1;
                }
            }
        }
    }

    // Try 3-column first (two gutters around 1/3 and 2/3), then 2-column (one gutter around 1/2).
    if let Some((g1, g2)) = find_three_col_gutters(rows, min_x, content_w, &both_sides, &crossing) {
        return vec![g1, g2];
    }
    if let Some(g) = find_two_col_gutter(rows, min_x, content_w, &both_sides, &crossing) {
        return vec![g];
    }
    Vec::new()
}

fn find_best_gutter_in_range(
    min_x: f32,
    lo_frac: f32,
    hi_frac: f32,
    content_w: f32,
    both_sides: &[usize],
    crossing: &[usize],
    min_rows: usize,
) -> Option<(f32, f32, usize)> {
    let bins = both_sides.len();
    let b_lo = ((lo_frac * content_w) as usize).min(bins);
    let b_hi = ((hi_frac * content_w) as usize).min(bins);
    if b_lo >= b_hi {
        return None;
    }

    // Find contiguous runs of bins where both_sides >= min_rows and both_sides dominates crossing.
    let mut best: Option<(f32, f32, usize)> = None; // (center_x, width, peak_both)
    let mut i = b_lo;
    while i < b_hi {
        if both_sides[i] >= min_rows && both_sides[i] > crossing[i] {
            let start = i;
            let mut peak = both_sides[i];
            while i < b_hi && both_sides[i] >= min_rows && both_sides[i] > crossing[i] {
                peak = peak.max(both_sides[i]);
                i += 1;
            }
            let gap_w = (i - start) as f32;
            if gap_w >= 8.0 {
                let center = min_x + (start as f32 + i as f32) * 0.5;
                let better = match best {
                    None => true,
                    Some((_, bw, bp)) => peak > bp || (peak == bp && gap_w > bw),
                };
                if better {
                    best = Some((center, gap_w, peak));
                }
            }
        } else {
            i += 1;
        }
    }
    best
}

fn find_two_col_gutter(
    rows: &[YRow],
    min_x: f32,
    content_w: f32,
    both_sides: &[usize],
    crossing: &[usize],
) -> Option<f32> {
    let min_rows = (rows.len() / 4).max(4);
    let (center, _gap_w, peak) =
        find_best_gutter_in_range(min_x, 0.35, 0.65, content_w, both_sides, crossing, min_rows)?;

    // Validate that rows split by `center` look like real prose columns (not a
    // tiny 2-column key/value table): check average text span on both sides.
    let mut left_spans = Vec::new();
    let mut right_spans = Vec::new();
    for row in rows {
        if row_crosses_gutter(row, center) {
            continue;
        }
        let left_runs: Vec<&TextRun> = row
            .runs
            .iter()
            .filter(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < center)
            .collect();
        let right_runs: Vec<&TextRun> = row
            .runs
            .iter()
            .filter(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 > center)
            .collect();
        if !left_runs.is_empty() && !right_runs.is_empty() {
            let lw = left_runs.last().unwrap().bbox.x1 - left_runs.first().unwrap().bbox.x0;
            let rw = right_runs.last().unwrap().bbox.x1 - right_runs.first().unwrap().bbox.x0;
            left_spans.push(lw);
            right_spans.push(rw);
        }
    }

    if left_spans.len() < min_rows || peak < min_rows {
        return None;
    }

    let avg_l = left_spans.iter().sum::<f32>() / left_spans.len() as f32;
    let avg_r = right_spans.iter().sum::<f32>() / right_spans.len() as f32;
    let col_w = content_w * 0.45;
    if avg_l >= col_w * 0.30 && avg_r >= col_w * 0.30 {
        Some(center)
    } else {
        None
    }
}

fn find_three_col_gutters(
    rows: &[YRow],
    min_x: f32,
    content_w: f32,
    both_sides: &[usize],
    crossing: &[usize],
) -> Option<(f32, f32)> {
    if content_w < 300.0 || rows.len() < 8 {
        return None;
    }
    let min_rows = (rows.len() / 4).max(5);
    let (g1, _, _) =
        find_best_gutter_in_range(min_x, 0.25, 0.42, content_w, both_sides, crossing, min_rows)?;
    let (g2, _, _) =
        find_best_gutter_in_range(min_x, 0.58, 0.75, content_w, both_sides, crossing, min_rows)?;

    if g2 - g1 < content_w * 0.22 {
        return None;
    }

    // Confirm at least `min_rows` rows have text in all 3 columns without crossing either gutter.
    let triple_rows = rows
        .iter()
        .filter(|row| {
            !row_crosses_gutter(row, g1)
                && !row_crosses_gutter(row, g2)
                && row.runs.iter().any(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < g1)
                && row.runs.iter().any(|r| {
                    let cx = (r.bbox.x0 + r.bbox.x1) * 0.5;
                    cx > g1 && cx < g2
                })
                && row.runs.iter().any(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 > g2)
        })
        .count();

    if triple_rows >= min_rows {
        Some((g1, g2))
    } else {
        None
    }
}

fn row_crosses_gutter(row: &YRow, gx: f32) -> bool {
    // Either a single run spans `gx`, or two adjacent runs on opposite sides of
    // `gx` are separated by only a normal word space (< 8pt).
    for r in &row.runs {
        if r.bbox.x0 < gx - 1.0 && r.bbox.x1 > gx + 1.0 {
            return true;
        }
    }
    for w in row.runs.windows(2) {
        if w[0].bbox.x1 <= gx + 1.0 && w[1].bbox.x0 >= gx - 1.0 {
            let gap = w[1].bbox.x0 - w[0].bbox.x1;
            if gap < 8.0 {
                return true;
            }
        }
    }
    false
}

fn row_is_spanning(row: &YRow, gutters: &[f32], _content_w: f32) -> bool {
    gutters.iter().any(|&gx| row_crosses_gutter(row, gx))
}

fn lines_y_range(lines: &[Line]) -> (f32, f32) {
    let mut y0 = f32::INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for l in lines {
        y0 = y0.min(l.bbox.y0);
        y1 = y1.max(l.bbox.y1);
    }
    if y0.is_finite() && y1.is_finite() {
        (y0, y1)
    } else {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rect;

    fn mk_run(text: &str, x0: f32, x1: f32, baseline: f32, size: f32) -> TextRun {
        TextRun {
            text: text.to_string(),
            font: "Times-Roman".to_string(),
            size,
            bold: false,
            italic: false,
            monospace: false,
            color: 0,
            bbox: Rect::new(x0, baseline - size * 0.8, x1, baseline + size * 0.2),
            baseline,
        }
    }

    #[test]
    fn detects_single_column_page() {
        let mut runs = Vec::new();
        for i in 0..12 {
            let y = 100.0 + i as f32 * 14.0;
            runs.push(mk_run(
                "This is a single column line of body prose stretching across the page.",
                72.0,
                520.0,
                y,
                10.0,
            ));
        }
        let layout = layout_page(1, 612.0, 792.0, &runs);
        assert!(layout.gutters.is_empty());
        assert_eq!(layout.slices.len(), 1);
        assert_eq!(layout.slices[0].lines.len(), 12);
    }

    #[test]
    fn detects_two_columns_with_full_width_title_and_abstract() {
        let mut runs = vec![
            // Full-width title & abstract
            mk_run("A Great Paper Title Spanning Both Columns", 120.0, 490.0, 80.0, 16.0),
            mk_run("Abstract: This full width abstract describes the entire paper in", 72.0, 540.0, 115.0, 10.0),
            mk_run("detail before the two columns begin below.", 72.0, 260.0, 128.0, 10.0),
        ];
        // Two-column body: col1 = 72..290, gutter = 290..315, col2 = 315..540
        for i in 0..10 {
            let y = 165.0 + i as f32 * 13.0;
            runs.push(mk_run(&format!("Left column line {i} text here"), 72.0, 288.0, y, 10.0));
            runs.push(mk_run(&format!("Right column line {i} text here"), 318.0, 535.0, y, 10.0));
        }
        let layout = layout_page(1, 612.0, 792.0, &runs);
        assert_eq!(layout.gutters.len(), 1);
        assert!(layout.gutters[0] > 288.0 && layout.gutters[0] < 318.0);
        // Band 0: full width (3 lines including short last line of abstract)
        // Band 1: col 0 (10 lines), then col 1 (10 lines)
        assert_eq!(layout.slices.len(), 3);
        assert!(layout.slices[0].full_width);
        assert_eq!(layout.slices[0].lines.len(), 3);
        assert!(!layout.slices[1].full_width);
        assert_eq!(layout.slices[1].lines.len(), 10);
        assert!(layout.slices[1].lines[0].text.starts_with("Left column line 0"));
        assert_eq!(layout.slices[2].lines.len(), 10);
        assert!(layout.slices[2].lines[0].text.starts_with("Right column line 0"));
    }

    #[test]
    fn detects_three_column_layout() {
        let mut runs = Vec::new();
        for i in 0..12 {
            let y = 100.0 + i as f32 * 13.0;
            runs.push(mk_run(&format!("Col1 line {i} prose"), 40.0, 190.0, y, 9.0));
            runs.push(mk_run(&format!("Col2 line {i} prose"), 215.0, 365.0, y, 9.0));
            runs.push(mk_run(&format!("Col3 line {i} prose"), 390.0, 540.0, y, 9.0));
        }
        let layout = layout_page(1, 612.0, 792.0, &runs);
        assert_eq!(layout.gutters.len(), 2);
        assert_eq!(layout.slices.len(), 3);
        assert!(layout.slices[0].lines[0].text.starts_with("Col1"));
        assert!(layout.slices[1].lines[0].text.starts_with("Col2"));
        assert!(layout.slices[2].lines[0].text.starts_with("Col3"));
    }
}
