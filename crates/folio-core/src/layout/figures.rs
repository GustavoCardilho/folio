//! Figure text-run filtering (dropping axis labels and duplicate captions) and
//! reading-order placement of figures and tables.

use crate::model::{Block, Figure, Page, Rect, TextRun};

use super::columns::{column_index_for_x, PageLayout};
use super::lines::is_finite_rect;

/// Placement key tracking where an emitted block lives in reading order.
#[derive(Debug, Clone, Copy)]
pub struct PlacementAnchor {
    pub page: u32,
    /// Index of the vertical band on `page` (0-based, top to bottom).
    pub band: usize,
    /// Column index within the band (`0` for full-width bands).
    pub column: usize,
    /// Top y coordinate in points.
    pub y0: f32,
}

/// Filter out text runs on each page that fall inside any figure's `bbox` or
/// `caption_bbox` on that page.
pub fn filter_runs_outside_figures(pages: &[Page], figures: &[Figure]) -> Vec<Vec<TextRun>> {
    pages
        .iter()
        .map(|page| {
            let page_figs: Vec<&Figure> = figures
                .iter()
                .filter(|f| f.page == page.number)
                .collect();

            if page_figs.is_empty() {
                return page.runs.clone();
            }

            page.runs
                .iter()
                .filter(|run| !run_overlaps_any_figure(run, &page_figs))
                .cloned()
                .collect()
        })
        .collect()
}

fn run_overlaps_any_figure(run: &TextRun, figs: &[&Figure]) -> bool {
    if !is_finite_rect(&run.bbox) {
        return false;
    }
    for fig in figs {
        if rect_captures_run(&fig.bbox, &run.bbox) {
            return true;
        }
        if let Some(cap_bbox) = &fig.caption_bbox {
            if rect_captures_run(cap_bbox, &run.bbox) {
                return true;
            }
        }
    }
    false
}

/// Return true if `container` (padded by 2pt) contains `run_bbox`'s center or
/// covers at least 50% of `run_bbox`'s area.
fn rect_captures_run(container: &Rect, run_bbox: &Rect) -> bool {
    if !is_finite_rect(container) || container.width() <= 0.0 || container.height() <= 0.0 {
        return false;
    }
    let pad = 2.0;
    let cx = (run_bbox.x0 + run_bbox.x1) * 0.5;
    let cy = (run_bbox.y0 + run_bbox.y1) * 0.5;
    if cx >= container.x0 - pad
        && cx <= container.x1 + pad
        && cy >= container.y0 - pad
        && cy <= container.y1 + pad
    {
        return true;
    }

    let ix0 = run_bbox.x0.max(container.x0 - pad);
    let iy0 = run_bbox.y0.max(container.y0 - pad);
    let ix1 = run_bbox.x1.min(container.x1 + pad);
    let iy1 = run_bbox.y1.min(container.y1 + pad);
    if ix1 <= ix0 || iy1 <= iy0 {
        return false;
    }
    let inter_area = (ix1 - ix0) * (iy1 - iy0);
    let run_area = (run_bbox.width().max(0.1)) * (run_bbox.height().max(0.1));
    inter_area >= run_area * 0.5
}

/// Return true if `block_text` is a duplicate of a figure caption on `page`
/// (fallback when `caption_bbox` was not provided by the image engine).
pub fn is_duplicate_caption(page: u32, block_text: &str, figures: &[Figure]) -> bool {
    let norm_block = normalize_ws(block_text);
    if norm_block.is_empty() {
        return false;
    }
    figures.iter().any(|f| {
        f.page == page
            && f.caption_bbox.is_none()
            && f.caption
                .as_deref()
                .is_some_and(|c| normalize_ws(c) == norm_block)
    })
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Compute the reading-order [`PlacementAnchor`] for a box (a figure or a
/// table) relative to its page's detected bands and gutters.
fn box_anchor(page: u32, bbox: &Rect, page_layouts: &[PageLayout]) -> PlacementAnchor {
    let Some(layout) = page_layouts.iter().find(|p| p.page == page) else {
        return PlacementAnchor {
            page,
            band: 0,
            column: 0,
            y0: bbox.y0,
        };
    };

    if layout.slices.is_empty() {
        return PlacementAnchor {
            page,
            band: 0,
            column: 0,
            y0: bbox.y0,
        };
    }

    // Group slices into vertical bands (a full-width slice is 1 band;
    // consecutive non-full-width slices form 1 multi-column band).
    let bands = slice_bands(layout);
    let fig_cx = (bbox.x0 + bbox.x1) * 0.5;
    let fig_cy = (bbox.y0 + bbox.y1) * 0.5;

    let spans_gutter = layout
        .gutters
        .iter()
        .any(|&gx| bbox.x0 < gx - 8.0 && bbox.x1 > gx + 8.0);

    // Find the band whose vertical range contains `fig_cy`, or the nearest band.
    let mut best_band = 0usize;
    let mut best_dist = f32::INFINITY;
    for (b_idx, &(by0, by1, _is_full)) in bands.iter().enumerate() {
        if fig_cy >= by0 && fig_cy <= by1 {
            best_band = b_idx;
            break;
        }
        let dist = if fig_cy < by0 { by0 - fig_cy } else { fig_cy - by1 };
        if dist < best_dist {
            best_dist = dist;
            best_band = b_idx;
        }
    }

    let (by0, by1, is_full) = bands[best_band];

    if spans_gutter {
        // Full-width figure: if it sits above a multi-column band, place before
        // that band; if below, place after.
        if !is_full && bbox.y1 <= by0 + 12.0 {
            return PlacementAnchor {
                page,
                band: best_band,
                column: 0,
                y0: bbox.y0,
            };
        }
        if !is_full && bbox.y0 >= by1 - 12.0 {
            return PlacementAnchor {
                page,
                band: best_band + 1,
                column: 0,
                y0: bbox.y0,
            };
        }
        return PlacementAnchor {
            page,
            band: best_band,
            column: 0,
            y0: bbox.y0,
        };
    }

    let col = if is_full || layout.gutters.is_empty() {
        0
    } else {
        column_index_for_x(fig_cx, &layout.gutters)
    };

    PlacementAnchor {
        page,
        band: best_band,
        column: col,
        y0: bbox.y0,
    }
}

/// Compute `(y0, y1, is_full_width)` for each vertical band in `layout`, and
/// map every slice index to `(band_idx, col_idx)`.
pub fn slice_band_mapping(layout: &PageLayout) -> Vec<(usize, usize)> {
    let mut mapping = Vec::with_capacity(layout.slices.len());
    let mut band_idx = 0usize;
    let mut col_in_band = 0usize;
    let mut in_multi_band = false;

    for slice in &layout.slices {
        if slice.full_width {
            if in_multi_band {
                band_idx += 1;
                in_multi_band = false;
            }
            mapping.push((band_idx, 0));
            band_idx += 1;
            col_in_band = 0;
        } else {
            if !in_multi_band {
                in_multi_band = true;
                col_in_band = 0;
            }
            let cx = (slice.bounds.x0 + slice.bounds.x1) * 0.5;
            let col = if layout.gutters.is_empty() {
                col_in_band
            } else {
                column_index_for_x(cx, &layout.gutters)
            };
            mapping.push((band_idx, col));
            col_in_band += 1;
        }
    }
    mapping
}

fn slice_bands(layout: &PageLayout) -> Vec<(f32, f32, bool)> {
    let mapping = slice_band_mapping(layout);
    let max_band = mapping.iter().map(|&(b, _)| b).max().unwrap_or(0);
    let mut bands = vec![(f32::INFINITY, f32::NEG_INFINITY, true); max_band + 1];
    for (slice, &(b, _)) in layout.slices.iter().zip(mapping.iter()) {
        bands[b].0 = bands[b].0.min(slice.y0);
        bands[b].1 = bands[b].1.max(slice.y1);
        bands[b].2 = slice.full_width;
    }
    bands
}

/// Insert `floats` (figures and tables, with their page and box) into
/// `anchored_blocks` in reading order by `(page, band, column, y0)`, preserving
/// the relative order of existing blocks.
pub fn insert_floats(
    anchored_blocks: Vec<(PlacementAnchor, Block)>,
    floats: Vec<(u32, Rect, Block)>,
    page_layouts: &[PageLayout],
) -> Vec<Block> {
    if floats.is_empty() {
        return anchored_blocks.into_iter().map(|(_, b)| b).collect();
    }

    let mut result = anchored_blocks;
    // Side by side, from left to right.
    let mut floats = floats;
    floats.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
    let mut items: Vec<(PlacementAnchor, Block)> = floats
        .into_iter()
        .map(|(page, bbox, block)| (box_anchor(page, &bbox, page_layouts), block))
        .collect();

    // Sort deterministically by reading-order anchor.
    items.sort_by(|(a, _), (b, _)| {
        a.page
            .cmp(&b.page)
            .then_with(|| a.band.cmp(&b.band))
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| a.y0.total_cmp(&b.y0))
    });

    // From the last one: each goes in front of what starts at the same height.
    for (anchor, block) in items.into_iter().rev() {
        let insert_pos = result
            .iter()
            .position(|(b_anchor, _)| {
                (b_anchor.page > anchor.page)
                    || (b_anchor.page == anchor.page && b_anchor.band > anchor.band)
                    || (b_anchor.page == anchor.page
                        && b_anchor.band == anchor.band
                        && b_anchor.column > anchor.column)
                    || (b_anchor.page == anchor.page
                        && b_anchor.band == anchor.band
                        && b_anchor.column == anchor.column
                        && b_anchor.y0 >= anchor.y0)
            })
            .unwrap_or(result.len());

        result.insert(insert_pos, (anchor, block));
    }

    result.into_iter().map(|(_, b)| b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Align, FigureKind, Span};

    fn mk_run(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> TextRun {
        TextRun {
            text: text.to_string(),
            font: "Helvetica".to_string(),
            size: 10.0,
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
    fn drops_runs_inside_figure_and_caption_boxes() {
        let page = Page {
            number: 1,
            width: 612.0,
            height: 792.0,
            rules: Vec::new(),
            runs: vec![
                mk_run("Body before", 72.0, 80.0, 200.0, 92.0),
                mk_run("Axis Label 0.5", 100.0, 150.0, 160.0, 160.0),
                mk_run("Figure 1: Chart caption", 72.0, 265.0, 250.0, 277.0),
                mk_run("Body after", 72.0, 310.0, 200.0, 322.0),
            ],
        };
        let fig = Figure {
            id: "fig-1".into(),
            page: 1,
            bbox: Rect::new(72.0, 110.0, 300.0, 260.0),
            kind: FigureKind::Vector,
            file: "fig-1.png".into(),
            caption: Some("Figure 1: Chart caption".into()),
            caption_bbox: Some(Rect::new(72.0, 262.0, 300.0, 280.0)),
        };

        let filtered = filter_runs_outside_figures(&[page], &[fig]);
        assert_eq!(filtered[0].len(), 2);
        assert_eq!(filtered[0][0].text, "Body before");
        assert_eq!(filtered[0][1].text, "Body after");
    }

    #[test]
    fn inserts_figure_in_reading_order() {
        let b1 = (
            PlacementAnchor { page: 1, band: 0, column: 0, y0: 80.0 },
            Block::Paragraph { spans: vec![Span::plain("Before")], align: Align::Left },
        );
        let b2 = (
            PlacementAnchor { page: 1, band: 0, column: 0, y0: 320.0 },
            Block::Paragraph { spans: vec![Span::plain("After")], align: Align::Left },
        );
        let fig = Figure {
            id: "fig-1".into(),
            page: 1,
            bbox: Rect::new(72.0, 150.0, 300.0, 290.0),
            kind: FigureKind::Raster,
            file: "fig-1.png".into(),
            caption: None,
            caption_bbox: None,
        };
        let blocks = insert_floats(vec![b1, b2], vec![(fig.page, fig.bbox, Block::Figure(fig))], &[]);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[1], Block::Figure(_)));
    }
}
