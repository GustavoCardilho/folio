//! Ruling lines of a page: the thin horizontal and vertical strokes and filled
//! rectangles that tables are drawn with.
//!
//! A dedicated MuPDF device collects them instead of `Page::drawings()`: pages
//! with vector plots can hold tens of thousands of paths, and almost all of
//! them can be discarded without storing the path or converting its color. It
//! also sees rules that are not paths at all: Ghostscript turns those of a
//! `dvips` document (much of arXiv) into one-pixel images stretched to size.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use folio_core::model::Rect;
use mupdf::{
    ColorParams, Colorspace, Device, Error, Function, Image, Matrix, NativeDevice, Page, Path, PathWalker, Point,
    Rect as MuRect, StrokeState, Text,
};

/// Thickest stroke or filled rectangle still taken for a line (points).
const MAX_THICKNESS: f32 = 3.0;
/// How far from exactly horizontal or vertical a segment may be (points).
const SKEW_TOLERANCE: f32 = 0.3;
/// Tilt allowed in an image used as a line: about half a degree.
const MAX_SLOPE: f32 = 0.01;
/// Pieces of one line this close to each other are joined (points). Covers
/// borders drawn cell by cell and common dash patterns.
const JOIN_GAP: f32 = 2.5;
/// Distance between the axes of two pieces of the same line (points).
const JOIN_OFFSET: f32 = 0.6;
/// Joined lines shorter than this are ticks, minus signs or fraction bars.
const MIN_LENGTH: f32 = 5.0;
/// Upper bounds that keep pathological pages cheap.
const MAX_PIECES: usize = 200_000;
const MAX_RULES: usize = 10_000;
const MAX_AREAS: usize = 50_000;
/// Lengths and distances that show that a line crosses another (points).
const CROSSING: f32 = 5.0;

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
    let on_page = |piece: &Rect| {
        let r = Rect::new(
            (piece.x0 - ox).max(0.0),
            (piece.y0 - oy).max(0.0),
            (piece.x1 - ox).min(width),
            (piece.y1 - oy).min(height),
        );
        // Written so that NaN is dropped too.
        (r.width() >= 0.0 && r.height() >= 0.0).then_some(r)
    };
    let mut device = std::mem::take(&mut *collector.borrow_mut());
    let areas: Vec<Rect> = device.areas.iter().filter_map(on_page).collect();
    for r in device.take_pieces().iter().filter_map(on_page) {
        if r.width() >= r.height() {
            horizontal.push(r);
        } else {
            vertical.push(transpose(&r));
        }
    }

    let mut rules = join_pieces(horizontal);
    let vertical: Vec<Rect> = join_pieces(vertical).iter().map(transpose).collect();
    rules.extend(color_borders(&areas, &rules, &vertical));
    rules.extend(vertical);
    if rules.len() > MAX_RULES {
        let length = |r: &Rect| r.width().max(r.height());
        rules.sort_by(|a, b| length(b).total_cmp(&length(a)));
        rules.truncate(MAX_RULES);
    }
    rules
}

/// Edges of colored areas that the lines between columns cross: the color alone
/// separates two rows, as a header without a rule from the first of them.
fn color_borders(areas: &[Rect], horizontal: &[Rect], vertical: &[Rect]) -> Vec<Rect> {
    if vertical.len() < 2 || vertical.len() > MAX_RULES / 10 {
        return Vec::new();
    }
    let edges = areas.iter().flat_map(|a| [a.y0, a.y1].map(|y| Rect::new(a.x0, y, a.x1, y)));
    let mut edges = join_pieces(edges.collect());
    edges.truncate(MAX_RULES);
    edges.retain(|e| {
        let crossing = vertical.iter().filter(|v| {
            v.x0 > e.x0 + CROSSING
                && v.x1 < e.x1 - CROSSING
                && v.y0 < e.y0 - CROSSING
                && v.y1 > e.y1 + CROSSING
        });
        crossing.take(2).count() == 2
    });
    // Next to a rule it is only the end of the color that fills the row.
    edges.retain(|e| {
        !horizontal.iter().any(|h| {
            (h.y0 - e.y0).abs() <= CROSSING && h.x0 < e.x1 - CROSSING && h.x1 > e.x0 + CROSSING
        })
    });
    edges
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
    /// White lines, and the colored areas they may be visible against.
    white: Vec<Rect>,
    areas: Vec<Rect>,
    /// Bounding boxes of the active clips, each already inside the previous.
    clips: Vec<Rect>,
}

impl RuleDevice {
    fn add(&mut self, found: Vec<Rect>, color_space: &Colorspace, color: &[f32], alpha: f32, cp: ColorParams) {
        if found.is_empty() || alpha <= 0.0 {
            return;
        }
        if is_white(color_space, color, cp) {
            let visible = self.visible(found);
            let room = MAX_PIECES.saturating_sub(self.white.len());
            self.white.extend(visible.into_iter().take(room));
        } else {
            self.keep(found);
        }
    }

    /// Store what is visible of `found`.
    fn keep(&mut self, found: Vec<Rect>) {
        let visible = self.visible(found);
        let room = MAX_PIECES.saturating_sub(self.pieces.len());
        self.pieces.extend(visible.into_iter().take(room));
    }

    fn visible(&self, found: Vec<Rect>) -> Vec<Rect> {
        let clip = self.clips.last().copied();
        let visible = found.into_iter().filter_map(|r| match clip {
            Some(clip) => intersection(&r, &clip),
            None => Some(r),
        });
        visible.collect()
    }

    /// All the lines a reader sees. White ones only show against a color: they
    /// are the borders of many tables with colored cells.
    fn take_pieces(&mut self) -> Vec<Rect> {
        // By height, to look only at the areas near each line.
        let row = |y: f32| (y / 16.0).floor() as i32;
        let mut rows: HashMap<i32, Vec<usize>> = HashMap::new();
        for (i, area) in self.areas.iter().enumerate() {
            for r in row(area.y0 - 1.5)..=row(area.y1 + 1.5) {
                rows.entry(r).or_default().push(i);
            }
        }
        let on_color = |line: &Rect| {
            let near = Rect::new(line.x0 - 1.5, line.y0 - 1.5, line.x1 + 1.5, line.y1 + 1.5);
            let length = line.width().max(line.height());
            let mut touched = 0.0;
            for r in row(near.y0)..=row(near.y1) {
                for &i in rows.get(&r).map(Vec::as_slice).unwrap_or_default() {
                    if let Some(shared) = intersection(&self.areas[i], &near) {
                        touched += shared.width().max(shared.height()).min(length);
                    }
                }
                if touched >= length * 0.5 {
                    return true;
                }
            }
            false
        };
        let shown: Vec<Rect> = self.white.iter().filter(|line| on_color(line)).copied().collect();
        self.pieces.extend(shown);
        std::mem::take(&mut self.pieces)
    }

    /// Every clip operator has a matching `pop_clip`, so one is pushed even
    /// when its shape is unknown: it then hides nothing.
    fn push_clip(&mut self, shape: Option<Rect>) {
        let everything = Rect::new(f32::MIN, f32::MIN, f32::MAX, f32::MAX);
        let current = self.clips.last().copied().unwrap_or(everything);
        let clip = match shape {
            // Nothing in common: an empty box outside any page.
            Some(shape) => intersection(&shape, &current)
                .unwrap_or(Rect::new(f32::MAX, f32::MAX, f32::MAX, f32::MAX)),
            None => current,
        };
        self.clips.push(clip);
    }
}

fn intersection(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = Rect::new(a.x0.max(b.x0), a.y0.max(b.y0), a.x1.min(b.x1), a.y1.min(b.y1));
    (r.x0 <= r.x1 && r.y0 <= r.y1).then_some(r)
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
            let (thin, areas) = outlines.rects();
            if !areas.is_empty() && alpha > 0.0 && !is_white(color_space, color, cp) {
                let visible = self.visible(areas);
                let room = MAX_AREAS.saturating_sub(self.areas.len());
                self.areas.extend(visible.into_iter().take(room));
            }
            self.add(thin, color_space, color, alpha, cp);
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
        // The pen is a circle that the matrix may stretch in one direction.
        let pen = stroke_state.line_width();
        let (across_x, across_y) = (pen * ctm.a.hypot(ctm.c), pen * ctm.b.hypot(ctm.d));
        if let Ok(outlines) = Outlines::read(path, &ctm) {
            self.add(outlines.straight_edges(across_x, across_y), color_space, color, alpha, cp);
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

    fn fill_image(&mut self, image: &Image, ctm: Matrix, alpha: f32, _cp: ColorParams) {
        // Only a pixel or two stretched to a line, not a slice of a picture.
        if alpha <= 0.0 || image.width() > 2 || image.height() > 2 {
            return;
        }
        if let Some(line) = thin_image(&ctm) {
            if is_visible(image) {
                self.keep(vec![line]);
            }
        }
    }

    fn clip_path(&mut self, path: &Path, _even_odd: bool, ctm: Matrix, _scissor: MuRect) {
        self.push_clip(Outlines::read(path, &ctm).ok().and_then(|o| o.bounds()));
    }

    fn clip_stroke_path(&mut self, _path: &Path, _stroke: &StrokeState, _ctm: Matrix, _scissor: MuRect) {
        self.push_clip(None);
    }

    fn clip_text(&mut self, _text: &Text, _ctm: Matrix, _scissor: MuRect) {
        self.push_clip(None);
    }

    fn clip_stroke_text(&mut self, _text: &Text, _stroke: &StrokeState, _ctm: Matrix, _scissor: MuRect) {
        self.push_clip(None);
    }

    fn clip_image_mask(&mut self, _image: &Image, ctm: Matrix, _scissor: MuRect) {
        self.push_clip(Some(unit_square(&ctm)));
    }

    /// A soft mask becomes a clip once it is complete.
    fn end_mask(&mut self, _function: &Function) {
        self.push_clip(None);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }
}

/// Whether the few pixels of `image` are anything but white or transparent.
fn is_visible(image: &Image) -> bool {
    let Ok(pixmap) = image.to_pixmap() else { return false };
    let channels = usize::from(pixmap.n()).max(1);
    let colors = channels - usize::from(pixmap.alpha());
    pixmap.samples().chunks(channels).any(|pixel| {
        let opaque = !pixmap.alpha() || pixel.last().is_some_and(|a| *a > 0);
        // Additive color spaces only: in CMYK (4 channels) white is zero.
        let white = if colors == 4 {
            pixel[..4].iter().all(|c| *c <= 5)
        } else {
            pixel[..colors.min(pixel.len())].iter().all(|c| *c >= 250)
        };
        opaque && !white
    })
}

/// The box of an image, which fills the unit square.
fn unit_square(ctm: &Matrix) -> Rect {
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    bounds(&corners.map(|(x, y)| Point::new(x, y).transform(ctm)))
}

/// The area of an image if it is as thin as a line and hardly tilted.
fn thin_image(ctm: &Matrix) -> Option<Rect> {
    let b = unit_square(ctm);
    let along = |main: f32, off: f32| off.abs() <= main.abs() * MAX_SLOPE;
    let straight = (along(ctm.a, ctm.b) && along(ctm.d, ctm.c))
        || (along(ctm.b, ctm.a) && along(ctm.c, ctm.d))
        // The short side of a line is too short for its direction to matter.
        || along(ctm.a, ctm.b) && ctm.c.abs() <= SKEW_TOLERANCE
        || along(ctm.d, ctm.c) && ctm.b.abs() <= SKEW_TOLERANCE;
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

    fn bounds(&self) -> Option<Rect> {
        let boxes = self.subpaths.iter().filter(|s| !s.points.is_empty()).map(|s| bounds(&s.points));
        boxes.reduce(|a, b| a.union(&b))
    }

    /// Filled subpaths that are rectangles: the thin ones, and the others.
    fn rects(&self) -> (Vec<Rect>, Vec<Rect>) {
        let (mut thin, mut areas) = (Vec::new(), Vec::new());
        for sub in &self.subpaths {
            if sub.points.len() < 3 || sub.curved.contains(&true) {
                continue;
            }
            let b = bounds(&sub.points);
            let axis_aligned = sub.points.iter().all(|p| {
                let near = |v: f32, a: f32, b: f32| (v - a).abs().min((v - b).abs()) <= SKEW_TOLERANCE;
                near(p.x, b.x0, b.x1) && near(p.y, b.y0, b.y1)
            });
            if axis_aligned {
                let is_thin = b.width().min(b.height()) <= MAX_THICKNESS;
                if is_thin { &mut thin } else { &mut areas }.push(b);
            }
        }
        (thin, areas)
    }

    /// Horizontal and vertical edges of stroked subpaths.
    /// `across_x` and `across_y` are the widths of the pen in each direction.
    fn straight_edges(&self, across_x: f32, across_y: f32) -> Vec<Rect> {
        let (half_x, half_y) = (across_x * 0.5, across_y * 0.5);
        let mut out = Vec::new();
        for sub in &self.subpaths {
            for (i, edge) in sub.points.windows(2).enumerate() {
                if sub.curved[i + 1] {
                    continue;
                }
                let b = bounds(edge);
                if b.height() <= SKEW_TOLERANCE && b.width() > 0.0 && across_y <= MAX_THICKNESS {
                    out.push(Rect::new(b.x0, b.y0 - half_y, b.x1, b.y1 + half_y));
                } else if b.width() <= SKEW_TOLERANCE && b.height() > 0.0 && across_x <= MAX_THICKNESS {
                    out.push(Rect::new(b.x0 - half_x, b.y0, b.x1 + half_x, b.y1));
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
