//! Opening a PDF once to inspect page geometry, render pages to PNG, extract
//! CropBox-relative text lines, search text and read bookmarks.

use std::cell::Cell;
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use mupdf::pdf::PdfDocument;
use mupdf::text_page::{SearchHitResponse, TextBlockType};
use mupdf::{Colorspace, ImageFormat, Matrix, Outline as MuOutline, Quad, TextPageFlags};

use crate::error::ToolError;
use crate::outline;
use crate::source;

/// Upper bound on pixels rendered by [`PdfView::render`] (16 megapixels).
pub const MAX_RENDER_PIXELS: u64 = 16_000_000;

/// Maximum number of search matches collected on a single page.
const MAX_SEARCH_HITS_PER_PAGE: usize = 500;

/// Maximum total search matches collected across the entire document.
const MAX_SEARCH_HITS_TOTAL: usize = 10_000;

/// Page dimensions in PDF points after applying CropBox and rotation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// Axis-aligned rectangle in PDF points, top-left origin, CropBox-relative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    /// Width of the rectangle in PDF points.
    pub fn width(self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    /// Height of the rectangle in PDF points.
    pub fn height(self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// One line of text on a page, with its bounding box in CropBox-relative PDF points.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub bbox: Rect,
}

/// One search match on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// Bounding boxes covering the match (more than one when it wraps across
    /// lines), in CropBox-relative PDF points with top-left origin.
    pub boxes: Vec<Rect>,
}

/// All search matches found on one page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageSearchHits {
    /// 1-based page number.
    pub page: u32,
    /// Matches found on this page, in reading order.
    pub hits: Vec<SearchHit>,
}

/// One entry in a PDF's bookmark tree (table of contents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// Display title of the bookmark.
    pub title: String,
    /// 1-based destination page number, if this bookmark targets a page.
    pub page: Option<u32>,
    /// Nested child bookmarks.
    pub children: Vec<OutlineItem>,
}

/// Wrapper making `PdfDocument` movable across threads while keeping it `!Sync`.
///
/// Safety: MuPDF's `pdf_document` holds no `fz_context*`; every `mupdf` call
/// uses the current thread's cloned `fz_context` backed by shared locks in
/// `mupdf_new_base_context`. Because `PdfView` is `!Sync`, at most one thread
/// can access the underlying `PdfDocument` at any time.
struct SendDocument(PdfDocument);

// SAFETY: See `SendDocument` doc comment above.
unsafe impl Send for SendDocument {}

/// An open PDF handle for repeated rendering, text extraction, searching and
/// outline reading.
///
/// `PdfView` is `Send` (so it can be moved to a worker thread or stored inside
/// a `Mutex`) and `!Sync` (one thread at a time). All page numbers are 1-based
/// (`1..=page_count`) and all coordinates are CropBox-relative PDF points with
/// a top-left origin after applying page rotation.
pub struct PdfView {
    doc: SendDocument,
    pages: Vec<PageSize>,
    /// Explicitly prevents `Sync` regardless of inner field changes.
    _not_sync: PhantomData<Cell<()>>,
}

impl PdfView {
    /// Opens a PDF for viewing, optionally unlocking it with `password`.
    ///
    /// Passwords are never stored or included in returned errors.
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self, ToolError> {
        catch_unwind(AssertUnwindSafe(|| Self::open_inner(path, password)))
            .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
    }

    fn open_inner(path: &Path, password: Option<&str>) -> Result<Self, ToolError> {
        let source =
            source::open(path, password).map_err(|problem| ToolError::from_problem(path, problem))?;
        let count = i32::try_from(source.pages)
            .map_err(|err| ToolError::Internal(format!("page count overflow: {err}")))?;
        let mut pages = Vec::with_capacity(source.pages as usize);
        for idx in 0..count {
            let page = source
                .doc
                .load_pdf_page(idx)
                .map_err(|err| ToolError::Unreadable { path: path.to_path_buf(), detail: err.to_string() })?;
            let bounds = page
                .bounds()
                .map_err(|err| ToolError::Unreadable { path: path.to_path_buf(), detail: err.to_string() })?;
            pages.push(PageSize {
                width: (bounds.x1 - bounds.x0).max(0.0),
                height: (bounds.y1 - bounds.y0).max(0.0),
            });
        }
        Ok(Self { doc: SendDocument(source.doc), pages, _not_sync: PhantomData })
    }

    /// Number of pages in the document.
    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    /// Sizes of all pages in PDF points, indexed by `page - 1`.
    pub fn pages(&self) -> &[PageSize] {
        &self.pages
    }

    /// Renders 1-based `page` at `scale` (1.0 = 72 DPI) and returns PNG bytes.
    ///
    /// If the requested scale would exceed [`MAX_RENDER_PIXELS`] (16
    /// megapixels), the scale is reduced proportionally so the output stays
    /// within the limit. CropBox and page rotation are respected.
    pub fn render(&self, page: u32, scale: f32) -> Result<Vec<u8>, ToolError> {
        catch_unwind(AssertUnwindSafe(|| self.render_inner(page, scale)))
            .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
    }

    fn render_inner(&self, page: u32, scale: f32) -> Result<Vec<u8>, ToolError> {
        let idx = self.page_index(page)?;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(ToolError::Internal("render scale must be finite and positive".into()));
        }
        let pdf_page = self
            .doc
            .0
            .load_pdf_page(idx)
            .map_err(|err| ToolError::Internal(format!("failed to load page {page}: {err}")))?;
        let bounds = pdf_page
            .bounds()
            .map_err(|err| ToolError::Internal(format!("failed to read page {page} bounds: {err}")))?;
        let effective = bounded_scale(bounds, scale);
        let matrix = Matrix::new_scale(effective, effective);
        let pixmap = pdf_page
            .to_pixmap(&matrix, &Colorspace::device_rgb(), false, true)
            .map_err(|err| ToolError::Internal(format!("failed to render page {page}: {err}")))?;
        let mut png = Vec::new();
        pixmap
            .write_to(&mut png, ImageFormat::PNG)
            .map_err(|err| ToolError::Internal(format!("failed to encode PNG for page {page}: {err}")))?;
        Ok(png)
    }

    /// Extracts visible text lines and their CropBox-relative bounding boxes
    /// for 1-based `page`, after applying page rotation and clipping to the
    /// CropBox.
    pub fn text(&self, page: u32) -> Result<Vec<TextLine>, ToolError> {
        catch_unwind(AssertUnwindSafe(|| self.text_inner(page)))
            .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
    }

    fn text_inner(&self, page: u32) -> Result<Vec<TextLine>, ToolError> {
        let idx = self.page_index(page)?;
        let pdf_page = self
            .doc
            .0
            .load_pdf_page(idx)
            .map_err(|err| ToolError::Internal(format!("failed to load page {page}: {err}")))?;
        let bounds = pdf_page
            .bounds()
            .map_err(|err| ToolError::Internal(format!("failed to read page {page} bounds: {err}")))?;
        let (ox, oy) = (bounds.x0, bounds.y0);
        let text_page = pdf_page
            .to_text_page(TextPageFlags::CLIP)
            .map_err(|err| ToolError::Internal(format!("failed to extract text on page {page}: {err}")))?;

        let mut lines = Vec::new();
        for block in text_page.blocks() {
            if block.r#type() != TextBlockType::Text {
                continue;
            }
            for line in block.lines() {
                if let Some(extracted) = extract_line(&line, ox, oy) {
                    lines.push(extracted);
                }
            }
        }
        Ok(lines)
    }

    /// Searches for `needle` across all pages, returning CropBox-relative match
    /// boxes grouped by 1-based page number.
    ///
    /// Returns an empty list for empty/whitespace-only queries.
    pub fn search(&self, needle: &str) -> Result<Vec<PageSearchHits>, ToolError> {
        catch_unwind(AssertUnwindSafe(|| self.search_inner(needle)))
            .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
    }

    fn search_inner(&self, needle: &str) -> Result<Vec<PageSearchHits>, ToolError> {
        if needle.trim().is_empty() || needle.contains('\0') {
            return Ok(Vec::new());
        }

        let mut results = Vec::new();
        let mut total_hits = 0usize;
        for page_num in 1..=self.page_count() {
            if total_hits >= MAX_SEARCH_HITS_TOTAL {
                break;
            }
            let idx = (page_num - 1) as i32;
            let pdf_page = self
                .doc
                .0
                .load_pdf_page(idx)
                .map_err(|err| ToolError::Internal(format!("failed to load page {page_num}: {err}")))?;
            let bounds = pdf_page
                .bounds()
                .map_err(|err| ToolError::Internal(format!("failed to read page {page_num} bounds: {err}")))?;
            let (ox, oy) = (bounds.x0, bounds.y0);
            let text_page = pdf_page
                .to_text_page(TextPageFlags::CLIP)
                .map_err(|err| ToolError::Internal(format!("failed to search page {page_num}: {err}")))?;

            let remaining = MAX_SEARCH_HITS_TOTAL - total_hits;
            let page_cap = MAX_SEARCH_HITS_PER_PAGE.min(remaining);
            let mut hits = Vec::new();
            text_page
                .search_cb(needle, &mut hits, |hits, quads| {
                    let boxes: Vec<Rect> = quads
                        .iter()
                        .filter_map(|quad| quad_to_rect(quad, ox, oy))
                        .collect();
                    if !boxes.is_empty() {
                        hits.push(SearchHit { boxes });
                    }
                    if hits.len() >= page_cap {
                        SearchHitResponse::AbortSearch
                    } else {
                        SearchHitResponse::ContinueSearch
                    }
                })
                .map_err(|err| ToolError::Internal(format!("failed to search page {page_num}: {err}")))?;

            if !hits.is_empty() {
                total_hits += hits.len();
                results.push(PageSearchHits { page: page_num, hits });
            }
        }
        Ok(results)
    }

    /// Reads the document's bookmark tree (table of contents) with 1-based page
    /// targets. Empty when it is nested too deep to be a real one.
    pub fn outline(&self) -> Result<Vec<OutlineItem>, ToolError> {
        catch_unwind(AssertUnwindSafe(|| self.outline_inner()))
            .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
    }

    fn outline_inner(&self) -> Result<Vec<OutlineItem>, ToolError> {
        let failed = |err| ToolError::Internal(format!("failed to read outline: {err}"));
        if !outline::is_safe_to_nest(&self.doc.0).map_err(failed)? {
            return Ok(Vec::new());
        }
        let raw = self.doc.0.outlines().map_err(failed)?;
        Ok(convert_outline(raw, self.page_count()))
    }

    fn page_index(&self, page: u32) -> Result<i32, ToolError> {
        let total = self.page_count();
        if page == 0 || page > total {
            return Err(ToolError::PageOutOfRange { page, pages: total });
        }
        i32::try_from(page - 1)
            .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))
    }

    /// Renders 1-based `page` to a premultiplied RGBA pixmap (transparent
    /// background) at the bounded scale matching [`Self::render`], returning
    /// `(pixmap, effective_scale, page_size)`.
    pub(crate) fn render_rgba(
        &self,
        page: u32,
        scale: f32,
    ) -> Result<(mupdf::Pixmap, f32, PageSize), ToolError> {
        let idx = self.page_index(page)?;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(ToolError::Internal("render scale must be finite and positive".into()));
        }
        let pdf_page = self
            .doc
            .0
            .load_pdf_page(idx)
            .map_err(|err| ToolError::Internal(format!("failed to load page {page}: {err}")))?;
        let bounds = pdf_page
            .bounds()
            .map_err(|err| ToolError::Internal(format!("failed to read page {page} bounds: {err}")))?;
        let size = PageSize {
            width: (bounds.x1 - bounds.x0).max(0.0),
            height: (bounds.y1 - bounds.y0).max(0.0),
        };
        let effective = bounded_scale(bounds, scale);
        let matrix = Matrix::new_scale(effective, effective);
        let pixmap = pdf_page
            .to_pixmap(&matrix, &Colorspace::device_rgb(), true, true)
            .map_err(|err| ToolError::Internal(format!("failed to render page {page}: {err}")))?;
        Ok((pixmap, effective, size))
    }
}

fn bounded_scale(bounds: mupdf::Rect, requested: f32) -> f32 {
    let width = f64::from((bounds.x1 - bounds.x0).max(0.0));
    let height = f64::from((bounds.y1 - bounds.y0).max(0.0));
    if width <= 0.0 || height <= 0.0 {
        return requested;
    }
    let pixels_for = |s: f64| -> u64 {
        let x0 = (f64::from(bounds.x0) * s).floor();
        let x1 = (f64::from(bounds.x1) * s).ceil();
        let y0 = (f64::from(bounds.y0) * s).floor();
        let y1 = (f64::from(bounds.y1) * s).ceil();
        let w = (x1 - x0).max(1.0) as u64;
        let h = (y1 - y0).max(1.0) as u64;
        w.saturating_mul(h)
    };
    let mut scale = f64::from(requested);
    if pixels_for(scale) <= MAX_RENDER_PIXELS {
        return requested;
    }
    scale = (MAX_RENDER_PIXELS as f64 / (width * height)).sqrt().min(scale);
    while scale > 0.0 && pixels_for(scale) > MAX_RENDER_PIXELS {
        scale *= 0.995;
    }
    scale.max(f64::from(f32::MIN_POSITIVE)) as f32
}

fn extract_line(line: &mupdf::text_page::TextLine<'_>, ox: f32, oy: f32) -> Option<TextLine> {
    let mut text = String::new();
    let mut bbox: Option<Rect> = None;
    let mut pending_space = false;

    for ch in line.chars() {
        let Some(value) = ch.char() else { continue };
        if value.is_whitespace() {
            if !text.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if value.is_control() || value == '\u{FEFF}' {
            continue;
        }
        if pending_space {
            text.push(' ');
            pending_space = false;
        }
        push_char_expanding_ligatures(&mut text, value);
        if let Some(rect) = quad_to_rect(&ch.quad(), ox, oy) {
            bbox = Some(match bbox {
                Some(existing) => existing.union(rect),
                None => rect,
            });
        }
    }

    if text.is_empty() {
        return None;
    }
    let bbox = bbox.or_else(|| {
        let r = line.bounds();
        let rect = Rect { x0: r.x0 - ox, y0: r.y0 - oy, x1: r.x1 - ox, y1: r.y1 - oy };
        (rect.x0.is_finite() && rect.y0.is_finite() && rect.x1.is_finite() && rect.y1.is_finite())
            .then_some(rect)
    })?;
    Some(TextLine { text, bbox })
}

fn quad_to_rect(quad: &Quad, ox: f32, oy: f32) -> Option<Rect> {
    let xs = [quad.ul.x, quad.ur.x, quad.ll.x, quad.lr.x];
    let ys = [quad.ul.y, quad.ur.y, quad.ll.y, quad.lr.y];
    if !xs.iter().all(|v| v.is_finite()) || !ys.iter().all(|v| v.is_finite()) {
        return None;
    }
    let x0 = xs.into_iter().fold(f32::INFINITY, f32::min) - ox;
    let x1 = xs.into_iter().fold(f32::NEG_INFINITY, f32::max) - ox;
    let y0 = ys.into_iter().fold(f32::INFINITY, f32::min) - oy;
    let y1 = ys.into_iter().fold(f32::NEG_INFINITY, f32::max) - oy;
    Some(Rect { x0, y0, x1, y1 })
}

fn push_char_expanding_ligatures(out: &mut String, ch: char) {
    match ch {
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        other => out.push(other),
    }
}

fn convert_outline(items: Vec<MuOutline>, page_count: u32) -> Vec<OutlineItem> {
    items
        .into_iter()
        .map(|item| {
            let page = item
                .dest
                .and_then(|dest| dest.loc.page_number.checked_add(1))
                .filter(|&p| p >= 1 && p <= page_count);
            OutlineItem {
                title: item.title,
                page,
                children: convert_outline(item.down, page_count),
            }
        })
        .collect()
}
