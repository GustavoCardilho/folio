//! Ruling lines of a page: the thin horizontal and vertical strokes and filled
//! rectangles that tables are drawn with.
//!
//! A dedicated MuPDF device collects them instead of `Page::drawings()`: pages
//! with vector plots can hold tens of thousands of paths, and almost all of
//! them can be discarded without storing the path or converting its color. It
//! also sees rules that are not paths at all: Ghostscript turns those of a
//! `dvips` document (much of arXiv) into one-pixel images stretched to size.

use std::cell::RefCell;
use std::rc::Rc;

use folio_core::model::Rect;
use mupdf::{
    ColorParams, Colorspace, Device, Error, Image, Matrix, NativeDevice, Page, Path, PathWalker, Point,
    StrokeState,
};

/// Thickest stroke or filled rectangle still taken for a line (points).
const MAX_THICKNESS: f32 = 3.0;
/// How far from exactly horizontal or vertical a segment may be (points).
const SKEW_TOLERANCE: f32 = 0.3;
/// Pieces of one line this close to each other are joined (points). Covers
/// borders drawn cell by cell and common dash patterns.
const JOIN_GAP: f32 = 2.5;
/// Distance between the axes of two pieces of the same line (points).
const JOIN_OFFSET: f32 = 0.6;
/// Joined lines shorter than this are ticks, minus signs or fraction bars.
const MIN_LENGTH: f32 = 5.0;
/// Upper bounds that keep pathological pages cheap.
const MAX_PIECES: usize = 200_000;
const MAX_RULES: usize = 2_000;

/// Read the ruling lines of `page`, relative to the page origin `(ox, oy)`.
/// They only help layout, so a page that cannot be read has none.
pub(crate) fn extract_page_rules(page: &Page, (ox, oy): (f32, f32), width: f32, height: f32) -> Vec<Rect> {
    let collector = Rc::new(RefCell::new(RuleDevice::default()));
    let Ok(device) = Device::from_native(collector.clone()) else {
        return Vec::new();
    };
    // `Page::run` applies the page rotation, exactly as text extraction does.
    let ran = page.run(&device, &Matrix::IDENTITY);
    drop(device);
    if ran.is_err() {
        return Vec::new();
    }

    let mut horizontal = Vec::new();
    let mut vertical = Vec::new();
    for piece in std::mem::take(&mut collector.borrow_mut().pieces) {
        let r = Rect::new(
            (piece.x0 - ox).max(0.0),
            (piece.y0 - oy).max(0.0),
            (piece.x1 - ox).min(width),
            (piece.y1 - oy).min(height),
        );
        // Written so that NaN is dropped too.
        if !(r.width() >= 0.0 && r.height() >= 0.0) {
            continue;
        }
        if r.width() >= r.height() {
            horizontal.push(r);
        } else {
            vertical.push(transpose(&r));
        }
    }

    let mut rules = join_pieces(horizontal);
    rules.extend(join_pieces(vertical).iter().map(transpose));
    if rules.len() > MAX_RULES {
        let length = |r: &Rect| r.width().max(r.height());
        rules.sort_by(|a, b| length(b).total_cmp(&length(a)));
        rules.truncate(MAX_RULES);
    }
    rules
}

fn transpose(r: &Rect) -> Rect {
    Rect::new(r.y0, r.x0, r.y1, r.x1)
}

/// Join horizontal pieces that lie on the same line and touch or nearly touch.
fn join_pieces(mut pieces: Vec<Rect>) -> Vec<Rect> {
    let axis = |r: &Rect| (r.y0 + r.y1) * 0.5;
    pieces.sort_by(|a, b| axis(a).total_cmp(&axis(b)));

    let mut joined: Vec<Rect> = Vec::new();
    let mut start = 0;
    while start < pieces.len() {
        let mut end = start + 1;
        while end < pieces.len() && axis(&pieces[end]) - axis(&pieces[end - 1]) <= JOIN_OFFSET
            // Bounds the drift when many lines sit very close to each other.
            && axis(&pieces[end]) - axis(&pieces[start]) <= MAX_THICKNESS
        {
            end += 1;
        }
        let line = &mut pieces[start..end];
        line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut current = line[0];
        for piece in &line[1..] {
            if piece.x0 - current.x1 <= JOIN_GAP {
                current = current.union(piece);
            } else {
                joined.push(current);
                current = *piece;
            }
        }
        joined.push(current);
        start = end;
    }
    joined.retain(|r| r.width() >= MIN_LENGTH);
    joined
}

#[derive(Default)]
struct RuleDevice {
    pieces: Vec<Rect>,
}

impl RuleDevice {
    fn add(&mut self, found: Vec<Rect>, color_space: &Colorspace, color: &[f32], alpha: f32, cp: ColorParams) {
        if found.is_empty() || alpha <= 0.0 || is_white(color_space, color, cp) {
            return;
        }
        let room = MAX_PIECES.saturating_sub(self.pieces.len());
        self.pieces.extend(found.into_iter().take(room));
    }
}

fn is_white(color_space: &Colorspace, color: &[f32], cp: ColorParams) -> bool {
    color_space
        .convert_color(color, &Colorspace::device_rgb(), None, cp)
        .is_ok_and(|rgb: Vec<f32>| rgb.iter().all(|c| *c >= 0.98))
}

impl NativeDevice for RuleDevice {
    fn fill_path(
        &mut self,
        path: &Path,
        _even_odd: bool,
        ctm: Matrix,
        color_space: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        if let Ok(outlines) = Outlines::read(path, &ctm) {
            self.add(outlines.thin_rects(), color_space, color, alpha, cp);
        }
    }

    fn stroke_path(
        &mut self,
        path: &Path,
        stroke_state: &StrokeState,
        ctm: Matrix,
        color_space: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        let scale = (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt();
        let thickness = stroke_state.line_width() * scale;
        if thickness.is_nan() || thickness > MAX_THICKNESS {
            return;
        }
        if let Ok(outlines) = Outlines::read(path, &ctm) {
            self.add(outlines.straight_edges(thickness), color_space, color, alpha, cp);
        }
    }

    fn fill_image_mask(
        &mut self,
        _image: &Image,
        ctm: Matrix,
        color_space: &Colorspace,
        color: &[f32],
        alpha: f32,
        cp: ColorParams,
    ) {
        self.add(thin_image(&ctm).into_iter().collect(), color_space, color, alpha, cp);
    }
}

/// The area of an image if it is as thin as a line. Images fill the unit square.
fn thin_image(ctm: &Matrix) -> Option<Rect> {
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let b = bounds(&corners.map(|(x, y)| Point::new(x, y).transform(ctm)));
    let straight = ctm.b.abs().max(ctm.c.abs()) <= SKEW_TOLERANCE
        || ctm.a.abs().max(ctm.d.abs()) <= SKEW_TOLERANCE;
    (straight && b.width().min(b.height()) <= MAX_THICKNESS).then_some(b)
}

/// The subpaths of a path in page coordinates.
struct Outlines<'a> {
    ctm: &'a Matrix,
    subpaths: Vec<Subpath>,
}

#[derive(Default)]
struct Subpath {
    points: Vec<Point>,
    /// `true` at `i` when the edge that ends at point `i` is a curve.
    curved: Vec<bool>,
}

impl<'a> Outlines<'a> {
    fn read(path: &Path, ctm: &'a Matrix) -> Result<Self, Error> {
        let mut outlines = Self { ctm, subpaths: Vec::new() };
        path.walk(&mut outlines)?;
        Ok(outlines)
    }

    fn push(&mut self, x: f32, y: f32, curved: bool) {
        let point = Point::new(x, y).transform(self.ctm);
        if self.subpaths.is_empty() {
            self.subpaths.push(Subpath::default());
        }
        if let Some(sub) = self.subpaths.last_mut() {
            sub.points.push(point);
            sub.curved.push(curved);
        }
    }

    /// Filled subpaths that are thin rectangles.
    fn thin_rects(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        for sub in &self.subpaths {
            if sub.points.len() < 3 || sub.curved.contains(&true) {
                continue;
            }
            let b = bounds(&sub.points);
            let axis_aligned = sub.points.iter().all(|p| {
                let near = |v: f32, a: f32, b: f32| (v - a).abs().min((v - b).abs()) <= SKEW_TOLERANCE;
                near(p.x, b.x0, b.x1) && near(p.y, b.y0, b.y1)
            });
            if axis_aligned && b.width().min(b.height()) <= MAX_THICKNESS {
                out.push(b);
            }
        }
        out
    }

    /// Horizontal and vertical edges of stroked subpaths.
    fn straight_edges(&self, thickness: f32) -> Vec<Rect> {
        let half = thickness * 0.5;
        let mut out = Vec::new();
        for sub in &self.subpaths {
            for (i, edge) in sub.points.windows(2).enumerate() {
                if sub.curved[i + 1] {
                    continue;
                }
                let b = bounds(edge);
                if b.height() <= SKEW_TOLERANCE && b.width() > 0.0 {
                    out.push(Rect::new(b.x0, b.y0 - half, b.x1, b.y1 + half));
                } else if b.width() <= SKEW_TOLERANCE && b.height() > 0.0 {
                    out.push(Rect::new(b.x0 - half, b.y0, b.x1 + half, b.y1));
                }
            }
        }
        out
    }
}

fn bounds(points: &[Point]) -> Rect {
    let mut b = Rect::new(points[0].x, points[0].y, points[0].x, points[0].y);
    for p in &points[1..] {
        b = b.union(&Rect::new(p.x, p.y, p.x, p.y));
    }
    b
}

impl PathWalker for Outlines<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.subpaths.push(Subpath::default());
        self.push(x, y, false);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y, false);
    }

    fn curve_to(&mut self, _cx1: f32, _cy1: f32, _cx2: f32, _cy2: f32, ex: f32, ey: f32) {
        self.push(ex, ey, true);
    }

    fn close(&mut self) {
        if let Some(sub) = self.subpaths.last_mut() {
            if let Some(&first) = sub.points.first() {
                sub.points.push(first);
                sub.curved.push(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_borders_drawn_cell_by_cell() {
        let pieces = vec![
            Rect::new(200.0, 99.8, 300.0, 100.2),
            Rect::new(100.0, 99.8, 200.0, 100.2),
            Rect::new(100.0, 120.0, 180.0, 120.5),
            Rect::new(220.0, 120.0, 300.0, 120.5),
        ];
        assert_eq!(
            join_pieces(pieces),
            vec![
                Rect::new(100.0, 99.8, 300.0, 100.2),
                Rect::new(100.0, 120.0, 180.0, 120.5),
                Rect::new(220.0, 120.0, 300.0, 120.5),
            ]
        );
    }

    #[test]
    fn drops_ticks_and_minus_signs() {
        assert!(join_pieces(vec![Rect::new(10.0, 10.0, 13.0, 10.4)]).is_empty());
    }
}
