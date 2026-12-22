//! Shared data model. This is the contract between the text engine
//! (`folio-text`), the image engine (Python, see `figures.rs`), layout
//! analysis (`layout`) and the Markdown writer (`markdown`).
//!
//! Coordinates are PDF points with the origin at the **top-left** of the
//! page's CropBox, x growing right and y growing down. Every producer must
//! normalize rotation and CropBox offsets before emitting values.

use serde::{Deserialize, Serialize};

/// Axis-aligned rectangle `[x0, y0, x1, y1]` in points (top-left origin).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn contains(&self, other: &Rect) -> bool {
        other.x0 >= self.x0 && other.y0 >= self.y0 && other.x1 <= self.x1 && other.y1 <= self.y1
    }
    pub fn union(&self, other: &Rect) -> Rect {
        Rect::new(
            self.x0.min(other.x0),
            self.y0.min(other.y0),
            self.x1.max(other.x1),
            self.y1.max(other.y1),
        )
    }
}

// ---------------------------------------------------------------------------
// Raw extraction output (produced by folio-text)
// ---------------------------------------------------------------------------

/// A run of glyphs on one baseline sharing the same font and style.
/// The text engine should emit runs roughly word- or line-fragment sized;
/// layout analysis groups them into lines and blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRun {
    pub text: String,
    /// PostScript/base font name with any subset prefix removed
    /// (e.g. `"ABCDEF+Times-Bold"` -> `"Times-Bold"`).
    pub font: String,
    /// Font size in points (effective, after text matrix scaling).
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub monospace: bool,
    /// sRGB color as `0xRRGGBB`.
    pub color: u32,
    pub bbox: Rect,
    /// Baseline y coordinate (top-left origin).
    pub baseline: f32,
    /// Where the spaces inside `text` sit on the page, left to right. Tight
    /// table columns are often no further apart than words, so one run can
    /// cover several cells; this is what allows splitting it again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breaks: Vec<WordBreak>,
}

/// One space inside a [`TextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WordBreak {
    /// Byte offset of the space in [`TextRun::text`].
    pub at: usize,
    /// Right edge of the glyph before the space.
    pub x0: f32,
    /// Left edge of the glyph after the space.
    pub x1: f32,
}

/// One page of raw text extraction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// 1-based page number.
    pub number: u32,
    pub width: f32,
    pub height: f32,
    /// Runs in content-stream order (NOT reading order).
    pub runs: Vec<TextRun>,
    /// Ruling lines: thin, visible, strictly horizontal or vertical strokes and
    /// filled rectangles, with the pieces of one line already joined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rect>,
}

/// The PDF Info dictionary / XMP fields, as found. All optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PdfInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    /// ISO-8601 if parseable.
    pub creation_date: Option<String>,
}

/// Everything the text engine returns for one file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawDocument {
    pub pages: Vec<Page>,
    pub info: PdfInfo,
}

// ---------------------------------------------------------------------------
// Figures (produced by the Python image engine, see figures.rs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FigureKind {
    Raster,
    Vector,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    /// Stable id, e.g. `"fig-1"` (1-based, document order).
    pub id: String,
    /// 1-based page number.
    pub page: u32,
    pub bbox: Rect,
    pub kind: FigureKind,
    /// Path of the written image file, relative to the assets dir.
    pub file: String,
    pub caption: Option<String>,
    pub caption_bbox: Option<Rect>,
}

// ---------------------------------------------------------------------------
// Structured document (produced by layout, consumed by markdown writer)
// ---------------------------------------------------------------------------

/// Inline text with styling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub monospace: bool,
    pub superscript: bool,
    pub subscript: bool,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Paragraph { spans: Vec<Span>, align: Align },
    List { ordered: bool, items: Vec<Vec<Span>> },
    /// The article abstract (rendered as an Obsidian callout).
    Abstract { spans: Vec<Span> },
    Figure(Figure),
    /// Footnote definition. `label` matches `Span` text `[^label]` refs the
    /// layout step inserts in paragraphs.
    Footnote { label: String, spans: Vec<Span> },
    /// One bibliography entry.
    Reference { spans: Vec<Span> },
    /// A table. `aligns` has one entry per column, and every row (`header`
    /// included) has exactly that many cells; an empty cell has no spans.
    Table { header: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>>, aligns: Vec<Align> },
    /// Block that looks like display math or a table but could not be
    /// reconstructed; kept verbatim (preserving line breaks).
    Preformatted { text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Pt,
}

/// Metadata that ends up in YAML frontmatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Meta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub year: Option<u16>,
    pub doi: Option<String>,
    pub keywords: Vec<String>,
    pub pages: u32,
    /// Distinct font names used in the document.
    pub fonts: Vec<String>,
    pub lang: Lang,
    /// Original file name.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Document {
    pub meta: Meta,
    pub blocks: Vec<Block>,
}
