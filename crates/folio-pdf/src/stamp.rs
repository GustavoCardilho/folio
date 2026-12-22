//! Watermarks, page numbers, and live stamp previews using shared PDF drawing
//! code.
//!
//! All stamps are positioned in the reader's visible page frame (respecting
//! CropBox, inherited MediaBox/Rotate, and `/Rotate` 0/90/180/270) inside an
//! isolated graphics state so unbalanced page content cannot distort them.
//! Shared resources (one font, one ExtGState, one image XObject, and shared
//! `q` prefix streams) are added once per document and referenced by every
//! stamped page.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{Buffer, Colorspace, Error, Font, Image, ImageFormat, Matrix, Pixmap};

use crate::copy;
use crate::edit::{prepare_output, resolve_page_set, save_and_commit, EditPhase, EditProgress, EditReport};
use crate::error::ToolError;
use crate::forms;
use crate::io;
use crate::ranges::PageRange;
use crate::source;
use crate::view::{PageSize, PdfView};

/// Maximum file/byte size accepted for a watermark image (20 MiB), checked
/// before reading or decoding.
pub const MAX_WATERMARK_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// Maximum decoded pixel count accepted for a watermark image (16 megapixels),
/// checked from image headers before decoding.
pub const MAX_WATERMARK_IMAGE_PIXELS: u64 = 16_000_000;

/// Cap on prepended/appended `q`/`Q` balance tokens when isolating malformed
/// page content streams.
const MAX_GSTATE_BALANCE: usize = 64;

/// Maximum number of tiles emitted on a single page in [`WatermarkPosition::Tiled`].
const MAX_TILES_PER_PAGE: usize = 200;

/// sRGB color with components in `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Color {
    /// Black (`#000000`).
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0 };
    /// Neutral gray (`#666666`).
    pub const GRAY: Self = Self { r: 0.4, g: 0.4, b: 0.4 };

    /// Creates a color from 8-bit sRGB channels (`0..=255`).
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
        }
    }

    /// Parses `#RRGGBB` or `RRGGBB`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self::rgb(r, g, b))
    }

    fn validate(self) -> Result<(), ToolError> {
        let valid = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
        if valid(self.r) && valid(self.g) && valid(self.b) {
            Ok(())
        } else {
            Err(ToolError::InvalidOptions("color components must be finite numbers in 0.0..=1.0".into()))
        }
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::GRAY
    }
}

/// Whether a watermark is drawn above or below the page's existing content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layer {
    /// Drawn on top of the page's content.
    #[default]
    Over,
    /// Drawn behind the page's content.
    Under,
}

/// Content of a [`Watermark`]: real Latin PDF text or a PNG/JPEG image.
#[derive(Debug, Clone, PartialEq)]
pub enum WatermarkContent {
    /// Real PDF text (Latin / WinAnsiEncoding; supports `\n` line breaks).
    Text(String),
    /// Path to a PNG or JPEG image file (size-checked before reading/decoding).
    ImagePath(PathBuf),
    /// Raw PNG or JPEG bytes in memory (size-checked before decoding).
    ImageBytes(Vec<u8>),
}

/// One of nine anchor positions on a page, or repeated across the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatermarkPosition {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    #[default]
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// Repeated in a brick grid across the visible page.
    Tiled,
}

/// Options for [`watermark`].
#[derive(Debug, Clone, PartialEq)]
pub struct Watermark {
    pub content: WatermarkContent,
    /// Opacity in `0.0..=1.0` (e.g. `0.25`).
    pub opacity: f32,
    /// Counter-clockwise rotation angle in degrees (e.g. `45.0`).
    pub angle: f32,
    /// For text, font size in PDF points; for images, length of the longest
    /// side in PDF points (preserving aspect ratio).
    pub size: f32,
    /// Fill color for text watermarks (ignored for raster images).
    pub color: Color,
    /// Placement on the visible page.
    pub position: WatermarkPosition,
    /// Whether to draw above or behind existing page content.
    pub layer: Layer,
    /// 1-based page ranges to stamp; `None` stamps all pages.
    pub pages: Option<Vec<PageRange>>,
}

/// One of six header/footer positions for [`number_pages`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NumberPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
}

/// Options for [`number_pages`].
#[derive(Debug, Clone, PartialEq)]
pub struct Numbering {
    pub position: NumberPosition,
    /// Template supporting `{n}` and `{total}` (e.g. `"{n}"`, `"{n} de {total}"`,
    /// `"Página {n}"`).
    pub template: String,
    /// Number printed on the first numbered page (typically `1`).
    pub start_number: u32,
    /// 1-based page ranges to number; `None` numbers all pages.
    pub pages: Option<Vec<PageRange>>,
    /// Font size in PDF points (e.g. `10.0`).
    pub size: f32,
    /// Distance from the visible CropBox edge in PDF points (e.g. `24.0`).
    pub margin: f32,
    /// Fill color for the page number text.
    pub color: Color,
}

/// A stamp that can be rendered onto a single page via [`preview`].
#[derive(Debug, Clone, PartialEq)]
pub enum Stamp {
    Watermark(Watermark),
    Numbering(Numbering),
}

/// Applies a text or PNG/JPEG image watermark to `input`, writing atomically
/// to `output`.
///
/// Shares one font/ExtGState/image XObject across all stamped pages, isolates
/// each stamp from unbalanced page graphics states, and preserves AES-256
/// protection when `input` required a password to open.
pub fn watermark(
    input: &Path,
    password: Option<&str>,
    options: &Watermark,
    output: &Path,
    replace: bool,
    mut on_progress: impl FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run_watermark(input, password, options, output, replace, &mut on_progress, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

/// Stamps real-text page numbers onto `input`, writing atomically to `output`.
///
/// When `options.pages` skips pages (for example, skipping a cover with
/// `2-`), `{n}` starts at `options.start_number` on the first numbered page
/// and `{total}` equals `start_number + numbered_pages - 1` (e.g. `1 de 4`
/// through `4 de 4` on a 5-page PDF whose cover is skipped).
///
/// Shares one font across all pages, isolates each stamp from unbalanced page
/// graphics states, and preserves AES-256 protection when `input` required a
/// password to open.
pub fn number_pages(
    input: &Path,
    password: Option<&str>,
    options: &Numbering,
    output: &Path,
    replace: bool,
    mut on_progress: impl FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run_number_pages(input, password, options, output, replace, &mut on_progress, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

/// Renders 1-based `page` of `view` at `scale` with `stamp` applied, returning
/// PNG bytes bounded to [`crate::MAX_RENDER_PIXELS`].
///
/// Uses the same PDF drawing code as [`watermark`] and [`number_pages`]
/// without mutating or duplicating `view`'s document.
pub fn preview(view: &PdfView, page: u32, scale: f32, stamp: &Stamp) -> Result<Vec<u8>, ToolError> {
    catch_unwind(AssertUnwindSafe(|| run_preview(view, page, scale, stamp)))
        .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

enum PreparedWatermark {
    Text {
        lines: Vec<EncodedLine>,
        ascent: f32,
        block_width: f32,
        block_height: f32,
    },
    Image {
        image: Image,
        width_pt: f32,
        height_pt: f32,
    },
}

struct EncodedLine {
    winansi: Vec<u8>,
    width: f32,
}

struct SharedResources {
    font: Option<PdfObject>,
    ext_gstate: Option<PdfObject>,
    image: Option<PdfObject>,
    /// Cached `q\n...` prefix streams keyed by `q` count.
    q_prefixes: HashMap<usize, PdfObject>,
}

impl SharedResources {
    fn new() -> Self {
        Self { font: None, ext_gstate: None, image: None, q_prefixes: HashMap::new() }
    }

    fn font(&mut self, doc: &mut PdfDocument) -> Result<PdfObject, Error> {
        if let Some(ref existing) = self.font {
            return Ok(existing.clone());
        }
        let mut dict = doc.new_dict()?;
        dict.dict_put("Type", PdfObject::new_name("Font")?)?;
        dict.dict_put("Subtype", PdfObject::new_name("Type1")?)?;
        dict.dict_put("BaseFont", PdfObject::new_name("Helvetica")?)?;
        dict.dict_put("Encoding", PdfObject::new_name("WinAnsiEncoding")?)?;
        let indirect = doc.add_object(&dict)?;
        self.font = Some(indirect.clone());
        Ok(indirect)
    }

    fn ext_gstate(&mut self, doc: &mut PdfDocument, opacity: f32) -> Result<PdfObject, Error> {
        if let Some(ref existing) = self.ext_gstate {
            return Ok(existing.clone());
        }
        let mut dict = doc.new_dict()?;
        dict.dict_put("Type", PdfObject::new_name("ExtGState")?)?;
        dict.dict_put("ca", PdfObject::new_real(opacity)?)?;
        dict.dict_put("CA", PdfObject::new_real(opacity)?)?;
        let indirect = doc.add_object(&dict)?;
        self.ext_gstate = Some(indirect.clone());
        Ok(indirect)
    }

    fn image(&mut self, doc: &mut PdfDocument, image: &Image) -> Result<PdfObject, Error> {
        if let Some(ref existing) = self.image {
            return Ok(existing.clone());
        }
        let indirect = doc.add_image(image)?;
        self.image = Some(indirect.clone());
        Ok(indirect)
    }

    fn q_prefix(&mut self, doc: &mut PdfDocument, count: usize) -> Result<PdfObject, Error> {
        if let Some(existing) = self.q_prefixes.get(&count) {
            return Ok(existing.clone());
        }
        let bytes = "q\n".repeat(count);
        let buf = Buffer::from_bytes(bytes.as_bytes())?;
        let stream = doc.add_stream(&buf, None, false)?;
        self.q_prefixes.insert(count, stream.clone());
        Ok(stream)
    }
}

fn run_watermark(
    input: &Path,
    password: Option<&str>,
    options: &Watermark,
    output: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    stop_if(cancel)?;
    let prepared = prepare_watermark(options)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;
    let target = prepare_output(input, output, replace, "watermark", cancel)?;

    let mut source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;
    let selected = resolve_page_set(options.pages.as_deref(), source.pages)?;
    let reencrypt_password = source.locked.then_some(password).flatten();
    let signed_input = forms::has_digital_signature(&source.doc, source.pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

    let mut shared = SharedResources::new();
    let total = selected.len();
    for (done, page_num) in selected.into_iter().enumerate() {
        on_progress(EditProgress { phase: EditPhase::Processing, done, total });
        stop_if(cancel)?;
        let idx = i32::try_from(page_num - 1)
            .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
        apply_watermark_to_page(&mut source.doc, idx, options, &prepared, &mut shared)
            .map_err(|err| ToolError::Internal(format!("failed to watermark page {page_num}: {err}")))?;
    }
    on_progress(EditProgress { phase: EditPhase::Processing, done: total, total });
    stop_if(cancel)?;

    let bytes = save_and_commit(
        &source.doc,
        source.pages,
        reencrypt_password,
        &target,
        output,
        replace,
        "watermark",
        on_progress,
        cancel,
    )?;

    Ok(EditReport {
        output: output.to_path_buf(),
        pages: source.pages as usize,
        bytes,
        signed_input,
    })
}

fn run_number_pages(
    input: &Path,
    password: Option<&str>,
    options: &Numbering,
    output: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    stop_if(cancel)?;
    let font = validate_numbering(options)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;
    let target = prepare_output(input, output, replace, "number", cancel)?;

    let mut source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;
    let selected = resolve_page_set(options.pages.as_deref(), source.pages)?;
    let reencrypt_password = source.locked.then_some(password).flatten();
    let signed_input = forms::has_digital_signature(&source.doc, source.pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

    let mut shared = SharedResources::new();
    let total_count = selected.len();
    let last_number = numbering_total(options.start_number, total_count);

    for (done, page_num) in selected.into_iter().enumerate() {
        on_progress(EditProgress { phase: EditPhase::Processing, done, total: total_count });
        stop_if(cancel)?;
        let n = options.start_number.saturating_add(done as u32);
        let label = format_number_template(&options.template, n, last_number);
        let encoded = encode_line(&font, &label, options.size)?;
        let idx = i32::try_from(page_num - 1)
            .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
        apply_number_to_page(&mut source.doc, idx, options, &font, &encoded, &mut shared)
            .map_err(|err| ToolError::Internal(format!("failed to number page {page_num}: {err}")))?;
    }
    on_progress(EditProgress { phase: EditPhase::Processing, done: total_count, total: total_count });
    stop_if(cancel)?;

    let bytes = save_and_commit(
        &source.doc,
        source.pages,
        reencrypt_password,
        &target,
        output,
        replace,
        "number",
        on_progress,
        cancel,
    )?;

    Ok(EditReport {
        output: output.to_path_buf(),
        pages: source.pages as usize,
        bytes,
        signed_input,
    })
}

fn run_preview(view: &PdfView, page: u32, scale: f32, stamp: &Stamp) -> Result<Vec<u8>, ToolError> {
    let total_pages = view.page_count();
    if page == 0 || page > total_pages {
        return Err(ToolError::PageOutOfRange { page, pages: total_pages });
    }
    if !scale.is_finite() || scale <= 0.0 {
        return Err(ToolError::InvalidOptions("preview scale must be finite and positive".into()));
    }

    match stamp {
        Stamp::Watermark(options) => {
            let prepared = prepare_watermark(options)?;
            let selected = resolve_page_set(options.pages.as_deref(), total_pages)?;
            if !selected.contains(&page) {
                return view.render(page, scale);
            }
            let (page_rgba, effective, size) = view.render_rgba(page, scale)?;
            let stamp_rgba = render_stamp_overlay(size, effective, |doc, shared| {
                apply_watermark_to_page(doc, 0, options, &prepared, shared)
            })?;
            composite_preview(&page_rgba, &stamp_rgba, options.layer)
        }
        Stamp::Numbering(options) => {
            let font = validate_numbering(options)?;
            let selected = resolve_page_set(options.pages.as_deref(), total_pages)?;
            let Some(pos) = selected.iter().position(|&p| p == page) else {
                return view.render(page, scale);
            };
            let n = options.start_number.saturating_add(pos as u32);
            let last_number = numbering_total(options.start_number, selected.len());
            let label = format_number_template(&options.template, n, last_number);
            let encoded = encode_line(&font, &label, options.size)?;

            let (page_rgba, effective, size) = view.render_rgba(page, scale)?;
            let stamp_rgba = render_stamp_overlay(size, effective, |doc, shared| {
                apply_number_to_page(doc, 0, options, &font, &encoded, shared)
            })?;
            composite_preview(&page_rgba, &stamp_rgba, Layer::Over)
        }
    }
}

fn render_stamp_overlay(
    size: PageSize,
    effective_scale: f32,
    draw: impl FnOnce(&mut PdfDocument, &mut SharedResources) -> Result<(), Error>,
) -> Result<Pixmap, ToolError> {
    let mut doc = PdfDocument::new();
    let _page = doc
        .new_page((size.width.max(1.0), size.height.max(1.0)))
        .map_err(|err| ToolError::Internal(format!("failed to create preview page: {err}")))?;
    let mut shared = SharedResources::new();
    draw(&mut doc, &mut shared)
        .map_err(|err| ToolError::Internal(format!("failed to draw preview stamp: {err}")))?;
    let pdf_page = doc
        .load_pdf_page(0)
        .map_err(|err| ToolError::Internal(format!("failed to load preview page: {err}")))?;
    let matrix = Matrix::new_scale(effective_scale, effective_scale);
    pdf_page
        .to_pixmap(&matrix, &Colorspace::device_rgb(), true, false)
        .map_err(|err| ToolError::Internal(format!("failed to render preview stamp: {err}")))
}

fn composite_preview(page_rgba: &Pixmap, stamp_rgba: &Pixmap, layer: Layer) -> Result<Vec<u8>, ToolError> {
    let w = page_rgba.width() as i32;
    let h = page_rgba.height() as i32;
    let mut out = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w, h, false)
        .map_err(|err| ToolError::Internal(format!("failed to allocate preview pixmap: {err}")))?;
    out.clear_with(255)
        .map_err(|err| ToolError::Internal(format!("failed to clear preview pixmap: {err}")))?;

    match layer {
        Layer::Over => {
            blend_premultiplied_over_rgb(&mut out, page_rgba);
            blend_premultiplied_over_rgb(&mut out, stamp_rgba);
        }
        Layer::Under => {
            blend_premultiplied_over_rgb(&mut out, stamp_rgba);
            blend_premultiplied_over_rgb(&mut out, page_rgba);
        }
    }

    let mut png = Vec::new();
    out.write_to(&mut png, ImageFormat::PNG)
        .map_err(|err| ToolError::Internal(format!("failed to encode preview PNG: {err}")))?;
    Ok(png)
}

/// Composites a MuPDF premultiplied RGBA pixmap (`n == 4`) over an opaque RGB
/// pixmap (`n == 3`).
fn blend_premultiplied_over_rgb(dst: &mut Pixmap, src: &Pixmap) {
    if dst.n() != 3 || src.n() != 4 {
        return;
    }
    let width = (dst.width().min(src.width())) as usize;
    let height = (dst.height().min(src.height())) as usize;
    let dst_stride = dst.stride().max(0) as usize;
    let src_stride = src.stride().max(0) as usize;
    let dst_samples = dst.samples_mut();
    let src_samples = src.samples();

    for y in 0..height {
        let dst_row = &mut dst_samples[y * dst_stride..y * dst_stride + width * 3];
        let src_row = &src_samples[y * src_stride..y * src_stride + width * 4];
        for x in 0..width {
            let s = &src_row[x * 4..x * 4 + 4];
            let sa = u16::from(s[3]);
            if sa == 0 {
                continue;
            }
            let d = &mut dst_row[x * 3..x * 3 + 3];
            if sa == 255 {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
            } else {
                let inv = 255 - sa;
                for c in 0..3 {
                    let blended = u16::from(s[c]) + (u16::from(d[c]) * inv + 127) / 255;
                    d[c] = blended.min(255) as u8;
                }
            }
        }
    }
}

fn prepare_watermark(options: &Watermark) -> Result<PreparedWatermark, ToolError> {
    if !options.opacity.is_finite() || !(0.0..=1.0).contains(&options.opacity) {
        return Err(ToolError::InvalidOptions("watermark opacity must be in 0.0..=1.0".into()));
    }
    if !options.angle.is_finite() {
        return Err(ToolError::InvalidOptions("watermark angle must be finite".into()));
    }
    if !options.size.is_finite() || options.size <= 0.0 {
        return Err(ToolError::InvalidOptions("watermark size must be finite and positive".into()));
    }
    options.color.validate()?;

    match &options.content {
        WatermarkContent::Text(text) => {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            if normalized.trim().is_empty() {
                return Err(ToolError::InvalidOptions("watermark text cannot be empty".into()));
            }
            // Validate all characters across all lines first so UnsupportedText
            // reports every bad character in one go.
            check_supported_chars(&normalized, true)?;

            let font = load_helvetica()?;
            let ascent = font.ascender() * options.size;
            let descent = font.descender() * options.size;
            let line_height = options.size * 1.25;
            let mut encoded_lines = Vec::new();
            let mut max_width = 0.0f32;
            for line in normalized.split('\n') {
                let encoded = encode_line(&font, line, options.size)?;
                max_width = max_width.max(encoded.width);
                encoded_lines.push(encoded);
            }
            let block_height = (encoded_lines.len().saturating_sub(1) as f32) * line_height
                + (ascent - descent);
            Ok(PreparedWatermark::Text {
                lines: encoded_lines,
                ascent,
                block_width: max_width,
                block_height,
            })
        }
        WatermarkContent::ImagePath(path) => {
            let meta = fs::metadata(path).map_err(|err| {
                ToolError::InvalidImage(format!("cannot read {}: {err}", path.display()))
            })?;
            if !meta.is_file() {
                return Err(ToolError::InvalidImage(format!(
                    "{} is not a regular file",
                    path.display()
                )));
            }
            if meta.len() == 0 {
                return Err(ToolError::InvalidImage("image file is empty".into()));
            }
            if meta.len() > MAX_WATERMARK_IMAGE_BYTES {
                return Err(ToolError::InvalidImage(format!(
                    "image exceeds the {} MiB size limit",
                    MAX_WATERMARK_IMAGE_BYTES / (1024 * 1024)
                )));
            }
            let bytes = fs::read(path).map_err(|err| {
                ToolError::InvalidImage(format!("cannot read {}: {err}", path.display()))
            })?;
            prepare_image_bytes(&bytes, options.size)
        }
        WatermarkContent::ImageBytes(bytes) => {
            if bytes.is_empty() {
                return Err(ToolError::InvalidImage("image data is empty".into()));
            }
            if bytes.len() as u64 > MAX_WATERMARK_IMAGE_BYTES {
                return Err(ToolError::InvalidImage(format!(
                    "image exceeds the {} MiB size limit",
                    MAX_WATERMARK_IMAGE_BYTES / (1024 * 1024)
                )));
            }
            prepare_image_bytes(bytes, options.size)
        }
    }
}

fn prepare_image_bytes(bytes: &[u8], target_size: f32) -> Result<PreparedWatermark, ToolError> {
    let (hdr_w, hdr_h) = inspect_png_or_jpeg_header(bytes)?;
    let pixels = u64::from(hdr_w).saturating_mul(u64::from(hdr_h));
    if hdr_w == 0 || hdr_h == 0 || pixels > MAX_WATERMARK_IMAGE_PIXELS {
        return Err(ToolError::InvalidImage(format!(
            "image dimensions {hdr_w}x{hdr_h} exceed the {MAX_WATERMARK_IMAGE_PIXELS} pixel limit"
        )));
    }
    let image = Image::from_bytes(bytes)
        .map_err(|err| ToolError::InvalidImage(format!("failed to decode image: {err}")))?;
    let w = image.width();
    let h = image.height();
    if w == 0 || h == 0 || u64::from(w).saturating_mul(u64::from(h)) > MAX_WATERMARK_IMAGE_PIXELS {
        return Err(ToolError::InvalidImage("invalid decoded image dimensions".into()));
    }
    let longest = w.max(h) as f32;
    let scale = target_size / longest;
    Ok(PreparedWatermark::Image {
        image,
        width_pt: w as f32 * scale,
        height_pt: h as f32 * scale,
    })
}

/// Validates PNG or JPEG magic bytes and parses pixel dimensions before
/// decoding the image payload.
fn inspect_png_or_jpeg_header(bytes: &[u8]) -> Result<(u32, u32), ToolError> {
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.starts_with(PNG_MAGIC) {
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return Err(ToolError::InvalidImage("corrupted PNG header".into()));
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        return Ok((width, height));
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return parse_jpeg_dimensions(bytes)
            .ok_or_else(|| ToolError::InvalidImage("corrupted JPEG header".into()));
    }
    Err(ToolError::InvalidImage("only PNG and JPEG images are supported".into()))
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        // Standalone markers without length
        if marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            if marker == 0xD9 {
                return None;
            }
            continue;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        // SOF0..SOF3, SOF5..SOF7, SOF9..SOF11, SOF13..SOF15
        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof {
            if seg_len < 7 {
                return None;
            }
            let height = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
            let width = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            return Some((width, height));
        }
        i += seg_len;
    }
    None
}

fn validate_numbering(options: &Numbering) -> Result<Font, ToolError> {
    if options.template.trim().is_empty() {
        return Err(ToolError::InvalidOptions("page number template cannot be empty".into()));
    }
    if !options.size.is_finite() || options.size <= 0.0 {
        return Err(ToolError::InvalidOptions("page number size must be finite and positive".into()));
    }
    if !options.margin.is_finite() || options.margin < 0.0 {
        return Err(ToolError::InvalidOptions("page number margin must be finite and non-negative".into()));
    }
    options.color.validate()?;
    // Validate the static text of the template up front.
    let sample = format_number_template(&options.template, 1, 1);
    check_supported_chars(&sample, false)?;
    load_helvetica()
}

fn numbering_total(start_number: u32, count: usize) -> u32 {
    if count == 0 {
        start_number
    } else {
        start_number.saturating_add((count - 1) as u32)
    }
}

fn format_number_template(template: &str, n: u32, total: u32) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{n}") {
            let _ = write!(out, "{n}");
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{total}") {
            let _ = write!(out, "{total}");
            rest = after;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

fn load_helvetica() -> Result<Font, ToolError> {
    Font::new("Helvetica").map_err(|err| ToolError::Internal(format!("failed to load Helvetica: {err}")))
}

/// Checks every character against WinAnsiEncoding and returns
/// [`ToolError::UnsupportedText`] naming all distinct unsupported characters.
fn check_supported_chars(text: &str, allow_newlines: bool) -> Result<(), ToolError> {
    let mut bad = String::new();
    for ch in text.chars() {
        if allow_newlines && ch == '\n' {
            continue;
        }
        if unicode_to_winansi(ch).is_none() && !bad.contains(ch) {
            bad.push(ch);
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(ToolError::UnsupportedText { chars: bad })
    }
}

fn encode_line(font: &Font, text: &str, size: f32) -> Result<EncodedLine, ToolError> {
    check_supported_chars(text, false)?;
    let mut winansi = Vec::with_capacity(text.len());
    let mut width = 0.0f32;
    for ch in text.chars() {
        let byte = unicode_to_winansi(ch).expect("checked above");
        winansi.push(byte);
        let glyph = font.encode_character(ch as i32).unwrap_or(0);
        let adv = if glyph > 0 {
            font.advance_glyph(glyph).unwrap_or(0.5)
        } else {
            0.5
        };
        width += adv * size;
    }
    Ok(EncodedLine { winansi, width })
}

/// Maps a Unicode scalar to its Windows-1252 (`WinAnsiEncoding`) byte, or
/// `None` if Helvetica WinAnsi cannot represent it.
fn unicode_to_winansi(ch: char) -> Option<u8> {
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        return Some(code as u8);
    }
    if (0xA0..=0xFF).contains(&code) && code != 0xAD {
        return Some(code as u8);
    }
    match ch {
        '\u{20AC}' => Some(0x80), // €
        '\u{201A}' => Some(0x82), // ‚
        '\u{0192}' => Some(0x83), // ƒ
        '\u{201E}' => Some(0x84), // „
        '\u{2026}' => Some(0x85), // …
        '\u{2020}' => Some(0x86), // †
        '\u{2021}' => Some(0x87), // ‡
        '\u{02C6}' => Some(0x88), // ˆ
        '\u{2030}' => Some(0x89), // ‰
        '\u{0160}' => Some(0x8A), // Š
        '\u{2039}' => Some(0x8B), // ‹
        '\u{0152}' => Some(0x8C), // Œ
        '\u{017D}' => Some(0x8E), // Ž
        '\u{2018}' => Some(0x91), // ‘
        '\u{2019}' => Some(0x92), // ’
        '\u{201C}' => Some(0x93), // “
        '\u{201D}' => Some(0x94), // ”
        '\u{2022}' => Some(0x95), // •
        '\u{2013}' => Some(0x96), // –
        '\u{2014}' => Some(0x97), // —
        '\u{02DC}' => Some(0x98), // ˜
        '\u{2122}' => Some(0x99), // ™
        '\u{0161}' => Some(0x9A), // š
        '\u{203A}' => Some(0x9B), // ›
        '\u{0153}' => Some(0x9C), // œ
        '\u{017E}' => Some(0x9E), // ž
        '\u{0178}' => Some(0x9F), // Ÿ
        _ => None,
    }
}

/// Computes the matrix mapping reader-visible bottom-left space
/// `(u in 0..W, v in 0..H, +u right, +v up)` to raw PDF user space, plus `(W, H)`.
fn reader_to_pdf_matrix(doc: &PdfDocument, page_index: i32) -> Result<(Matrix, f32, f32), Error> {
    let page = doc.load_pdf_page(page_index)?;
    let bounds = page.bounds()?;
    let width = (bounds.x1 - bounds.x0).max(1.0);
    let height = (bounds.y1 - bounds.y0).max(1.0);
    let page_ctm = page.ctm()?;
    let inv_page_ctm = page_ctm.invert().ok_or(Error::NonInvertibleMatrix)?;
    // Map (u, v) in reader bottom-left space -> (bounds.x0 + u, bounds.y1 - v) in MuPDF visible space.
    let vis_from_reader = Matrix::new(1.0, 0.0, 0.0, -1.0, bounds.x0, bounds.y1);
    let pdf_from_reader = vis_from_reader * inv_page_ctm;
    Ok((pdf_from_reader, width, height))
}

fn apply_watermark_to_page(
    doc: &mut PdfDocument,
    page_index: i32,
    options: &Watermark,
    prepared: &PreparedWatermark,
    shared: &mut SharedResources,
) -> Result<(), Error> {
    let (to_pdf, width, height) = reader_to_pdf_matrix(doc, page_index)?;
    let mut page_obj = doc.find_page(page_index)?;

    let gs_ref = shared.ext_gstate(doc, options.opacity)?;
    let gs_name = attach_resource(doc, &mut page_obj, "ExtGState", "FolioGS", &gs_ref)?;

    let (bw, bh) = match prepared {
        PreparedWatermark::Text { block_width, block_height, .. } => (*block_width, *block_height),
        PreparedWatermark::Image { width_pt, height_pt, .. } => (*width_pt, *height_pt),
    };

    let centers = watermark_centers(width, height, bw, bh, options.angle, options.position);
    let theta = options.angle.to_radians();
    let (sin, cos) = theta.sin_cos();

    let mut ops = String::new();
    let _ = writeln!(
        ops,
        "q\n{} {} {} {} {} {} cm\n/{gs_name} gs",
        fmt_num(to_pdf.a),
        fmt_num(to_pdf.b),
        fmt_num(to_pdf.c),
        fmt_num(to_pdf.d),
        fmt_num(to_pdf.e),
        fmt_num(to_pdf.f),
    );

    match prepared {
        PreparedWatermark::Text { lines, ascent, block_height, .. } => {
            let font_ref = shared.font(doc)?;
            let font_name = attach_resource(doc, &mut page_obj, "Font", "FolioF", &font_ref)?;
            let line_height = options.size * 1.25;
            let _ = writeln!(
                ops,
                "{} {} {} rg",
                fmt_num(options.color.r),
                fmt_num(options.color.g),
                fmt_num(options.color.b),
            );
            for (cx, cy) in centers {
                let _ = writeln!(
                    ops,
                    "q {} {} {} {} {} {} cm BT /{font_name} {} Tf",
                    fmt_num(cos),
                    fmt_num(sin),
                    fmt_num(-sin),
                    fmt_num(cos),
                    fmt_num(cx),
                    fmt_num(cy),
                    fmt_num(options.size),
                );
                for (i, line) in lines.iter().enumerate() {
                    if line.winansi.is_empty() {
                        continue;
                    }
                    let lx = -line.width / 2.0;
                    let ly = (block_height / 2.0) - ascent - (i as f32) * line_height;
                    let hex = hex_string(&line.winansi);
                    let _ = writeln!(ops, "1 0 0 1 {} {} Tm <{hex}> Tj", fmt_num(lx), fmt_num(ly));
                }
                ops.push_str("ET Q\n");
            }
        }
        PreparedWatermark::Image { image, width_pt, height_pt } => {
            let img_ref = shared.image(doc, image)?;
            let img_name = attach_resource(doc, &mut page_obj, "XObject", "FolioIm", &img_ref)?;
            for (cx, cy) in centers {
                let _ = writeln!(
                    ops,
                    "q {} {} {} {} {} {} cm {} 0 0 {} {} {} cm /{img_name} Do Q",
                    fmt_num(cos),
                    fmt_num(sin),
                    fmt_num(-sin),
                    fmt_num(cos),
                    fmt_num(cx),
                    fmt_num(cy),
                    fmt_num(*width_pt),
                    fmt_num(*height_pt),
                    fmt_num(-width_pt / 2.0),
                    fmt_num(-height_pt / 2.0),
                );
            }
        }
    }

    ops.push_str("Q\n");
    attach_content_stream(doc, &mut page_obj, &ops, options.layer, shared)
}

fn apply_number_to_page(
    doc: &mut PdfDocument,
    page_index: i32,
    options: &Numbering,
    font: &Font,
    encoded: &EncodedLine,
    shared: &mut SharedResources,
) -> Result<(), Error> {
    let (to_pdf, width, height) = reader_to_pdf_matrix(doc, page_index)?;
    let mut page_obj = doc.find_page(page_index)?;

    let font_ref = shared.font(doc)?;
    let font_name = attach_resource(doc, &mut page_obj, "Font", "FolioF", &font_ref)?;

    let ascent = font.ascender() * options.size;
    let descent = font.descender() * options.size;
    let x = match options.position {
        NumberPosition::TopLeft | NumberPosition::BottomLeft => options.margin,
        NumberPosition::TopCenter | NumberPosition::BottomCenter => (width - encoded.width) / 2.0,
        NumberPosition::TopRight | NumberPosition::BottomRight => width - options.margin - encoded.width,
    };
    let y = match options.position {
        NumberPosition::BottomLeft | NumberPosition::BottomCenter | NumberPosition::BottomRight => {
            options.margin - descent
        }
        NumberPosition::TopLeft | NumberPosition::TopCenter | NumberPosition::TopRight => {
            height - options.margin - ascent
        }
    };

    let hex = hex_string(&encoded.winansi);
    let mut ops = String::new();
    let _ = writeln!(
        ops,
        "q\n{} {} {} {} {} {} cm\n{} {} {} rg\nBT /{font_name} {} Tf 1 0 0 1 {} {} Tm <{hex}> Tj ET\nQ",
        fmt_num(to_pdf.a),
        fmt_num(to_pdf.b),
        fmt_num(to_pdf.c),
        fmt_num(to_pdf.d),
        fmt_num(to_pdf.e),
        fmt_num(to_pdf.f),
        fmt_num(options.color.r),
        fmt_num(options.color.g),
        fmt_num(options.color.b),
        fmt_num(options.size),
        fmt_num(x),
        fmt_num(y),
    );
    attach_content_stream(doc, &mut page_obj, &ops, Layer::Over, shared)
}

fn watermark_centers(
    page_w: f32,
    page_h: f32,
    bw: f32,
    bh: f32,
    angle_deg: f32,
    position: WatermarkPosition,
) -> Vec<(f32, f32)> {
    let theta = angle_deg.to_radians();
    let cos = theta.cos().abs();
    let sin = theta.sin().abs();
    let rot_w = bw * cos + bh * sin;
    let rot_h = bw * sin + bh * cos;

    if position == WatermarkPosition::Tiled {
        let step_x = (rot_w * 1.45 + 36.0).max(page_w / 3.0).max(40.0);
        let step_y = (rot_h * 1.65 + 36.0).max(page_h / 4.0).max(40.0);
        let mut centers = Vec::new();
        let mut row = 0i32;
        let mut y = step_y * 0.5;
        while y < page_h + step_y * 0.5 {
            let offset = if row % 2 == 0 { 0.0 } else { step_x * 0.5 };
            let mut x = offset + step_x * 0.25;
            if offset > 0.0 && x > step_x * 0.5 {
                x -= step_x;
            }
            while x < page_w + step_x * 0.5 {
                centers.push((x, y));
                if centers.len() >= MAX_TILES_PER_PAGE {
                    return centers;
                }
                x += step_x;
            }
            y += step_y;
            row += 1;
        }
        return centers;
    }

    let margin = 36.0f32.min(page_w * 0.08).min(page_h * 0.08);
    let cx = match position {
        WatermarkPosition::TopLeft | WatermarkPosition::MiddleLeft | WatermarkPosition::BottomLeft => {
            margin + rot_w / 2.0
        }
        WatermarkPosition::TopCenter | WatermarkPosition::Center | WatermarkPosition::BottomCenter => {
            page_w / 2.0
        }
        WatermarkPosition::TopRight | WatermarkPosition::MiddleRight | WatermarkPosition::BottomRight => {
            page_w - margin - rot_w / 2.0
        }
        WatermarkPosition::Tiled => unreachable!(),
    };
    let cy = match position {
        WatermarkPosition::TopLeft | WatermarkPosition::TopCenter | WatermarkPosition::TopRight => {
            page_h - margin - rot_h / 2.0
        }
        WatermarkPosition::MiddleLeft | WatermarkPosition::Center | WatermarkPosition::MiddleRight => {
            page_h / 2.0
        }
        WatermarkPosition::BottomLeft
        | WatermarkPosition::BottomCenter
        | WatermarkPosition::BottomRight => margin + rot_h / 2.0,
        WatermarkPosition::Tiled => unreachable!(),
    };
    vec![(cx, cy)]
}

/// Attaches a shared indirect resource object under `page /Resources /<category>`
/// using a collision-free name starting with `prefix`, never mutating shared or
/// inherited resource dictionaries in place.
fn attach_resource(
    doc: &mut PdfDocument,
    page: &mut PdfObject,
    category: &str,
    prefix: &str,
    target: &PdfObject,
) -> Result<String, Error> {
    let mut resources = match copy::get(page, "Resources")? {
        Some(res) if res.is_dict()? => {
            if res.is_indirect()? {
                let shallow = res.copy_dict()?;
                page.dict_put("Resources", shallow)?;
                page.get_dict("Resources")?.ok_or(Error::UnexpectedNullPtr)?
            } else {
                res
            }
        }
        _ => {
            let shallow = match copy::inherited(page, "Resources")? {
                Some((_, inherited)) if inherited.is_dict()? => inherited.copy_dict()?,
                _ => doc.new_dict()?,
            };
            page.dict_put("Resources", shallow)?;
            page.get_dict("Resources")?.ok_or(Error::UnexpectedNullPtr)?
        }
    };

    let mut subdict = match copy::get(&resources, category)? {
        Some(sub) if sub.is_dict()? => {
            if sub.is_indirect()? {
                let shallow = sub.copy_dict()?;
                resources.dict_put(category, shallow)?;
                resources.get_dict(category)?.ok_or(Error::UnexpectedNullPtr)?
            } else {
                sub
            }
        }
        _ => {
            let fresh = doc.new_dict()?;
            resources.dict_put(category, fresh)?;
            resources.get_dict(category)?.ok_or(Error::UnexpectedNullPtr)?
        }
    };

    // Reuse an existing entry if this page already points to the exact same object.
    let target_num = target.as_indirect()?;
    for entry in copy::entries(&subdict)? {
        if entry.value.is_indirect()? && entry.value.as_indirect()? == target_num {
            if let Ok(name) = String::from_utf8(entry.name) {
                return Ok(name);
            }
        }
    }

    let mut candidate = prefix.to_string();
    let mut suffix = 1usize;
    while subdict.get_dict(candidate.as_str())?.is_some() {
        candidate = format!("{prefix}{suffix}");
        suffix += 1;
    }
    subdict.dict_put(candidate.as_str(), target.clone())?;
    Ok(candidate)
}

/// Attaches `stamp_ops` to `page /Contents`, isolating existing page content
/// streams so unbalanced `q`/`Q` or leftover CTMs/clips cannot distort an
/// overlay stamp.
fn attach_content_stream(
    doc: &mut PdfDocument,
    page: &mut PdfObject,
    stamp_ops: &str,
    layer: Layer,
    shared: &mut SharedResources,
) -> Result<(), Error> {
    let existing = existing_content_streams(page)?;
    if existing.is_empty() {
        let buf = Buffer::from_bytes(stamp_ops.as_bytes())?;
        let stream = doc.add_stream(&buf, None, false)?;
        page.dict_put("Contents", stream)?;
        return Ok(());
    }

    let mut contents = doc.new_array()?;
    match layer {
        Layer::Under => {
            // Running before existing content already has a clean graphics state,
            // and `stamp_ops` is balanced with `q ... Q`.
            let buf = Buffer::from_bytes(stamp_ops.as_bytes())?;
            let stream = doc.add_stream(&buf, None, false)?;
            contents.array_push(stream)?;
            for s in existing {
                contents.array_push(s)?;
            }
        }
        Layer::Over => {
            let (prepend, append) = count_q_balance(&existing);
            let q_prefix = shared.q_prefix(doc, prepend)?;
            contents.array_push(q_prefix)?;
            for s in existing {
                contents.array_push(s)?;
            }
            let mut tail = String::with_capacity(append * 2 + stamp_ops.len());
            for _ in 0..append {
                tail.push_str("Q\n");
            }
            tail.push_str(stamp_ops);
            let buf = Buffer::from_bytes(tail.as_bytes())?;
            let stream = doc.add_stream(&buf, None, false)?;
            contents.array_push(stream)?;
        }
    }
    page.dict_put("Contents", contents)
}

fn existing_content_streams(page: &PdfObject) -> Result<Vec<PdfObject>, Error> {
    let Some(contents) = copy::get(page, "Contents")? else {
        return Ok(Vec::new());
    };
    if contents.is_array()? {
        let mut out = Vec::new();
        for item in copy::items(&contents)? {
            if !item.is_null()? {
                out.push(item);
            }
        }
        Ok(out)
    } else if !contents.is_null()? {
        Ok(vec![contents])
    } else {
        Ok(Vec::new())
    }
}

/// Computes `(prepend_q, append_Q)` needed around `streams` so any unbalanced
/// `q` or `Q` operators (or depth-0 CTM/clip mutations) inside `streams` are
/// completely neutralized before an overlay stamp runs.
fn count_q_balance(streams: &[PdfObject]) -> (usize, usize) {
    let mut depth: i32 = 0;
    let mut min_depth: i32 = 0;
    for stream in streams {
        let Ok(data) = stream.read_stream() else {
            continue;
        };
        scan_q_balance(&data, &mut depth, &mut min_depth);
    }
    // Always wrap in at least one extra q/Q level so depth-0 cm/clip/color
    // mutations inside the page content are restored before our stamp runs.
    let prepend = ((-min_depth).max(0) as usize).saturating_add(1).min(MAX_GSTATE_BALANCE);
    let append = ((depth - min_depth).max(0) as usize).saturating_add(1).min(MAX_GSTATE_BALANCE);
    (prepend, append)
}

/// Lightweight PDF content-stream scanner that tracks net `q`/`Q` depth while
/// skipping comments, literal strings, hex strings, names, and inline images.
fn scan_q_balance(bytes: &[u8], depth: &mut i32, min_depth: &mut i32) {
    let is_delim = |b: u8| b.is_ascii_whitespace() || b"()<>[]{}/%".contains(&b);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if b == b'(' {
            i += 1;
            let mut parens = 1usize;
            while i < bytes.len() && parens > 0 {
                match bytes[i] {
                    b'\\' => i += 2,
                    b'(' => {
                        parens += 1;
                        i += 1;
                    }
                    b')' => {
                        parens -= 1;
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            continue;
        }
        if b == b'<' {
            if bytes.get(i + 1) == Some(&b'<') {
                i += 2;
            } else {
                i += 1;
                while i < bytes.len() && bytes[i] != b'>' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            }
            continue;
        }
        if b == b'>' {
            i += if bytes.get(i + 1) == Some(&b'>') { 2 } else { 1 };
            continue;
        }
        if b == b'/' {
            i += 1;
            while i < bytes.len() && !is_delim(bytes[i]) {
                i += 1;
            }
            continue;
        }
        if matches!(b, b'[' | b']' | b'{' | b'}' | b')') {
            i += 1;
            continue;
        }

        let start = i;
        while i < bytes.len() && !is_delim(bytes[i]) {
            i += 1;
        }
        let token = &bytes[start..i];
        match token {
            b"q" => *depth = depth.saturating_add(1),
            b"Q" => {
                *depth = depth.saturating_sub(1);
                if *depth < *min_depth {
                    *min_depth = *depth;
                }
            }
            b"ID" => {
                // Skip inline image payload until whitespace + "EI" + delim/EOF.
                if i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                while i + 2 <= bytes.len() {
                    if bytes[i..].starts_with(b"EI")
                        && (i == 0 || bytes[i - 1].is_ascii_whitespace())
                        && bytes.get(i + 2).is_none_or(|&next| is_delim(next))
                    {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
    }
}

fn hex_string(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(hex, "{b:02X}");
    }
    hex
}

fn fmt_num(value: f32) -> String {
    let mut s = format!("{value:.4}");
    while s.contains('.') && s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" {
        "0".to_string()
    } else {
        s
    }
}

fn stop_if(cancel: &AtomicBool) -> Result<(), ToolError> {
    if io::is_cancelled(cancel) { Err(ToolError::Cancelled) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_portuguese_accents_and_reports_unsupported_chars() {
        let pt = "CONFIDENCIAL — Ação, revisão, café, ônibus, coração, €100, áéíóúâêôãõçÁÉÍÓÚÂÊÔÃÕÇ";
        assert!(check_supported_chars(pt, false).is_ok());

        let err = check_supported_chars("Olá 日本語 🎉 日", false).unwrap_err();
        assert!(matches!(err, ToolError::UnsupportedText { ref chars } if chars == "日本語🎉"));
        assert!(err.to_string().contains("日本語🎉"));
    }

    #[test]
    fn scans_unbalanced_q_and_ignores_strings_and_comments() {
        let mut depth = 0;
        let mut min = 0;
        scan_q_balance(b"q (q Q Q) Tj % Q Q\n 2 0 0 2 0 0 cm q", &mut depth, &mut min);
        assert_eq!((depth, min), (2, 0));

        let mut depth = 0;
        let mut min = 0;
        scan_q_balance(b"Q Q 2 0 0 2 0 0 cm", &mut depth, &mut min);
        assert_eq!((depth, min), (-2, -2));
    }

    #[test]
    fn formats_page_number_templates() {
        assert_eq!(format_number_template("{n}", 3, 10), "3");
        assert_eq!(format_number_template("{n} de {total}", 2, 4), "2 de 4");
        assert_eq!(format_number_template("Página {n} / {total}", 1, 5), "Página 1 / 5");
        assert_eq!(numbering_total(1, 4), 4);
        assert_eq!(numbering_total(5, 4), 8);
    }

    #[test]
    fn parses_color_hex() {
        assert_eq!(Color::from_hex("#d74a21"), Some(Color::rgb(0xd7, 0x4a, 0x21)));
        assert_eq!(Color::from_hex("000000"), Some(Color::BLACK));
        assert_eq!(Color::from_hex("#fff"), None);
        assert_eq!(Color::from_hex("#zzzzzz"), None);
    }

    #[test]
    fn rejects_non_png_jpeg_before_decoding() {
        assert!(matches!(
            inspect_png_or_jpeg_header(b"GIF89a\x01\x00\x01\x00"),
            Err(ToolError::InvalidImage(_))
        ));
        assert!(matches!(
            inspect_png_or_jpeg_header(b"RIFF\x00\x00\x00\x00WEBP"),
            Err(ToolError::InvalidImage(_))
        ));
        // Huge fake PNG dimensions caught from IHDR before decoding
        let mut fake_png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        fake_png.extend_from_slice(&10_000u32.to_be_bytes());
        fake_png.extend_from_slice(&10_000u32.to_be_bytes());
        assert!(matches!(
            prepare_image_bytes(&fake_png, 100.0),
            Err(ToolError::InvalidImage(_))
        ));
    }
}
