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
    // of a full-width abstract right above a 2-column body) AND short leading
    // headings right above a spanning band (e.g. left-aligned "Abstract" heading
    // directly above a full-width abstract paragraph).
    for i in 1..y_rows.len() {
        if !is_spanning[i] && is_spanning[i - 1] {
            let dy = y_rows[i].baseline - y_rows[i - 1].baseline;
            let max_step = y_rows[i - 1].size.max(y_rows[i].size) * 1.75;
            let has_only_col0 = y_rows[i]
                .runs
                .iter()
                .all(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < gutters[0]);
            let starts_near_prev =
                (y_rows[i].runs[0].bbox.x0 - y_rows[i - 1].runs[0].bbox.x0).abs() <= 24.0;
            if dy > 0.0 && dy <= max_step && has_only_col0 && starts_near_prev {
                is_spanning[i] = true;
            }
        }
    }
    for i in (0..y_rows.len().saturating_sub(1)).rev() {
        if !is_spanning[i] && is_spanning[i + 1] {
            let dy = y_rows[i + 1].baseline - y_rows[i].baseline;
            let max_step = y_rows[i].size.max(y_rows[i + 1].size) * 2.5;
            let has_only_col0 = y_rows[i]
                .runs
                .iter()
                .all(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < gutters[0]);
            // Ensure no right-column run exists at a similar y coordinate.
            let right_neighbor = y_rows.iter().any(|other| {
                (other.baseline - y_rows[i].baseline).abs() <= 16.0
                    && other
                        .runs
                        .iter()
                        .any(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 > gutters[0])
            });
            if dy > 0.0 && dy <= max_step && has_only_col0 && !right_neighbor {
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
///
/// Handles staggered baselines across columns (when headings, lists, or figures
/// shift one column's baselines out of phase with the neighboring column) by
/// checking vertical overlap between runs on the left and right of candidate
/// empty vertical corridors rather than requiring exact same-baseline alignment.
fn detect_gutters(rows: &[YRow], min_x: f32, max_x: f32) -> Vec<f32> {
    let content_w = max_x - min_x;
    if content_w < 160.0 || rows.len() < 6 {
        return Vec::new();
    }

    // Try 3-column first (two gutters around 1/3 and 2/3), then 2-column (one gutter around 1/2).
    if let Some((g1, g2)) = find_three_col_gutters(rows, min_x, content_w) {
        return vec![g1, g2];
    }
    if let Some(g) = find_two_col_gutter(rows, min_x, content_w) {
        return vec![g];
    }
    Vec::new()
}

/// Evaluate candidate gutter position `gx`: finds the vertical overlap region
/// where non-crossing rows exist on BOTH sides of `gx`, returning
/// `(left_rows_in_overlap, right_rows_in_overlap, crossing_in_overlap, overlap_height)`.
fn evaluate_gutter_x(rows: &[YRow], gx: f32) -> (usize, usize, usize, f32) {
    let mut left_y0 = f32::INFINITY;
    let mut left_y1 = f32::NEG_INFINITY;
    let mut right_y0 = f32::INFINITY;
    let mut right_y1 = f32::NEG_INFINITY;

    let mut left_only_rows: Vec<&YRow> = Vec::new();
    let mut right_only_rows: Vec<&YRow> = Vec::new();

    for row in rows {
        if row_crosses_gutter(row, gx) {
            continue;
        }
        let has_left = row.runs.iter().any(|r| r.bbox.x1 <= gx + 0.5);
        let has_right = row.runs.iter().any(|r| r.bbox.x0 >= gx - 0.5);
        if has_left {
            left_y0 = left_y0.min(row.y0);
            left_y1 = left_y1.max(row.y1);
            left_only_rows.push(row);
        }
        if has_right {
            right_y0 = right_y0.min(row.y0);
            right_y1 = right_y1.max(row.y1);
            right_only_rows.push(row);
        }
    }

    if !left_y0.is_finite() || !right_y0.is_finite() {
        return (0, 0, rows.len(), 0.0);
    }

    let ov_y0 = left_y0.max(right_y0);
    let ov_y1 = left_y1.min(right_y1);
    let ov_h = (ov_y1 - ov_y0).max(0.0);
    if ov_h < 30.0 {
        return (0, 0, rows.len(), 0.0);
    }

    let left_in_ov = left_only_rows
        .iter()
        .filter(|r| r.y1 >= ov_y0 - 4.0 && r.y0 <= ov_y1 + 4.0)
        .count();
    let right_in_ov = right_only_rows
        .iter()
        .filter(|r| r.y1 >= ov_y0 - 4.0 && r.y0 <= ov_y1 + 4.0)
        .count();
    let crossing_in_ov = rows
        .iter()
        .filter(|r| r.y1 >= ov_y0 && r.y0 <= ov_y1 && row_crosses_gutter(r, gx))
        .count();

    (left_in_ov, right_in_ov, crossing_in_ov, ov_h)
}

fn find_best_gutter_in_range(
    rows: &[YRow],
    min_x: f32,
    lo_frac: f32,
    hi_frac: f32,
    content_w: f32,
    min_side_rows: usize,
) -> Option<(f32, f32, usize)> {
    let x_lo = (min_x + lo_frac * content_w).floor() as i32;
    let x_hi = (min_x + hi_frac * content_w).ceil() as i32;
    if x_lo >= x_hi {
        return None;
    }

    let mut valid_scores: Vec<(i32, usize)> = Vec::with_capacity((x_hi - x_lo) as usize);
    for xi in x_lo..x_hi {
        let gx = xi as f32;
        let (l_cnt, r_cnt, cross_cnt, ov_h) = evaluate_gutter_x(rows, gx);
        let side_min = l_cnt.min(r_cnt);
        let total_ov = (l_cnt + r_cnt).max(1);
        // Require a clean corridor: substantial rows on both sides overlapping
        // vertically, and at most tiny crossing noise (< 10%).
        let ok = side_min >= min_side_rows && ov_h >= 36.0 && cross_cnt * 10 <= total_ov;
        valid_scores.push((xi, if ok { side_min } else { 0 }));
    }

    // Find widest/strongest contiguous corridor of width >= 8pt.
    let mut best: Option<(f32, f32, usize)> = None;
    let mut i = 0;
    while i < valid_scores.len() {
        if valid_scores[i].1 > 0 {
            let start = i;
            let mut peak = valid_scores[i].1;
            while i < valid_scores.len() && valid_scores[i].1 > 0 {
                peak = peak.max(valid_scores[i].1);
                i += 1;
            }
            let gap_w = (i - start) as f32;
            if gap_w >= 8.0 {
                let center = (valid_scores[start].0 as f32 + valid_scores[i - 1].0 as f32) * 0.5;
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

fn find_two_col_gutter(rows: &[YRow], min_x: f32, content_w: f32) -> Option<f32> {
    let min_side = 4usize;
    let (center, _gap_w, _peak) =
        find_best_gutter_in_range(rows, min_x, 0.35, 0.65, content_w, min_side)?;

    // Validate that both sides have prose-like width (prevents misclassifying a
    // narrow key-value table as a two-column page).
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
        if !left_runs.is_empty() {
            // Use actual summed ink width (not outer span) so sparse multi-column
            // tables on a 1-column page are not mistaken for 2-column prose.
            let ink_l: f32 = left_runs.iter().map(|r| r.bbox.width().max(0.0)).sum();
            left_spans.push(ink_l);
        }
        if !right_runs.is_empty() {
            let ink_r: f32 = right_runs.iter().map(|r| r.bbox.width().max(0.0)).sum();
            right_spans.push(ink_r);
        }
    }

    if left_spans.len() < min_side || right_spans.len() < min_side {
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

fn find_three_col_gutters(rows: &[YRow], min_x: f32, content_w: f32) -> Option<(f32, f32)> {
    if content_w < 300.0 || rows.len() < 8 {
        return None;
    }
    let min_side = 5usize;
    let (g1, _, _) = find_best_gutter_in_range(rows, min_x, 0.25, 0.42, content_w, min_side)?;
    let (g2, _, _) = find_best_gutter_in_range(rows, min_x, 0.58, 0.75, content_w, min_side)?;

    if g2 - g1 < content_w * 0.22 {
        return None;
    }

    // Confirm substantial non-crossing rows in all three columns.
    let col0_rows = rows
        .iter()
        .filter(|row| {
            !row_crosses_gutter(row, g1)
                && row.runs.iter().any(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 < g1)
        })
        .count();
    let col1_rows = rows
        .iter()
        .filter(|row| {
            !row_crosses_gutter(row, g1)
                && !row_crosses_gutter(row, g2)
                && row.runs.iter().any(|r| {
                    let cx = (r.bbox.x0 + r.bbox.x1) * 0.5;
                    cx > g1 && cx < g2
                })
        })
        .count();
    let col2_rows = rows
        .iter()
        .filter(|row| {
            !row_crosses_gutter(row, g2)
                && row.runs.iter().any(|r| (r.bbox.x0 + r.bbox.x1) * 0.5 > g2)
        })
        .count();

    if col0_rows >= min_side && col1_rows >= min_side && col2_rows >= min_side {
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
            breaks: Vec::new(),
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
    fn detects_two_columns_with_staggered_baselines() {
        let mut runs = Vec::new();
        for i in 0..10 {
            // Left and right baselines are shifted by 6pt out of phase!
            let yl = 100.0 + i as f32 * 13.0;
            let yr = 106.0 + i as f32 * 13.0;
            runs.push(mk_run(&format!("Left staggered line {i} text"), 72.0, 280.0, yl, 10.0));
            runs.push(mk_run(&format!("Right staggered line {i} text"), 320.0, 528.0, yr, 10.0));
        }
        let layout = layout_page(1, 612.0, 792.0, &runs);
        assert_eq!(layout.gutters.len(), 1);
        assert_eq!(layout.slices.len(), 2);
        assert!(layout.slices[0].lines[0].text.starts_with("Left staggered"));
        assert!(layout.slices[1].lines[0].text.starts_with("Right staggered"));
    }

    #[test]
    fn does_not_split_single_column_page_with_sparse_table() {
        let mut runs = Vec::new();
        // Full-width prose above table
        for i in 0..4 {
            let y = 80.0 + i as f32 * 14.0;
            runs.push(mk_run(
                "Full width single column prose paragraph spanning across the entire page width.",
                72.0,
                540.0,
                y,
                10.0,
            ));
        }
        // Sparse 4-column table (short cells with wide gaps)
        for (i, (c0, c1, c2, c3)) in [
            ("Flat", "4.2", "38.6", "3072"),
            ("IVF-PQ", "62.5", "6.4", "480"),
            ("HNSW", "184.0", "2.9", "4120"),
            ("Hybrid", "96.8", "3.1", "1740"),
        ]
        .iter()
        .enumerate()
        {
            let y = 200.0 + i as f32 * 20.0;
            runs.push(mk_run(c0, 92.0, 120.0, y, 8.5));
            runs.push(mk_run(c1, 290.0, 308.8, y, 8.5));
            runs.push(mk_run(c2, 406.0, 423.2, y, 8.5));
            runs.push(mk_run(c3, 501.0, 520.0, y, 8.5));
        }
        let layout = layout_page(1, 612.0, 792.0, &runs);
        assert!(
            layout.gutters.is_empty(),
            "sparse table on 1-col page should not trigger 2-col split: {:?}",
            layout.gutters
        );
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
