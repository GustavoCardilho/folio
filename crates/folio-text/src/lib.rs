//! PDF text extraction: glyph runs with font, size, style flags, color and
//! position, the ruling lines of each page, plus the Info dictionary. Output is [`folio_core::model::RawDocument`].
//!
//! # Backend choice: `mupdf`
//!
//! `folio-text` uses the `mupdf` crate (`default-features = false`, `base14-fonts`):
//! - **Zero external setup**: `mupdf-sys` compiles MuPDF statically from source
//!   during a plain `cargo build`, with no system packages or runtime shared
//!   library downloads required (unlike `pdfium-render`).
//! - **Engine parity with Python**: Folio's image engine uses PyMuPDF, which
//!   wraps the same MuPDF C core, ensuring identical CropBox normalization,
//!   rotation handling, and coordinate conventions across both engines.
//! - **Rich style extraction**: MuPDF's structured text device (`fz_stext_page`)
//!   provides per-glyph Unicode (with ligature expansion), effective text-matrix
//!   font size, baseline origin, quad bounds, sRGB color, and synthetic bold
//!   detection, while `PdfPage` / `PdfObject` expose raw PDF `/FontDescriptor`
//!   `/Flags`, `/FontWeight`, and `/ItalicAngle`.
//! - **License alignment**: MuPDF is AGPL-3.0, matching Folio's `AGPL-3.0-only`
//!   license.

mod font;
mod metadata;
mod rules;
mod runs;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use folio_core::model::{Page, RawDocument};
use mupdf::pdf::PdfDocument;
use mupdf::TextPageFlags;

#[derive(Debug, thiserror::Error)]
pub enum TextError {
    #[error("cannot open PDF: {0}")]
    Open(String),
    #[error("PDF is encrypted")]
    Encrypted,
    #[error("PDF backend error: {0}")]
    Backend(String),
}

/// Extract pages, styled [`TextRun`](folio_core::model::TextRun)s, and
/// [`PdfInfo`](folio_core::model::PdfInfo) from a PDF file.
///
/// Coordinates are normalized to PDF points with a top-left origin relative to
/// each page's CropBox after applying page rotation. Encrypted PDFs with an
/// empty user password are unlocked automatically; password-protected PDFs
/// return [`TextError::Encrypted`].
pub fn extract(path: &Path) -> Result<RawDocument, TextError> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(TextError::Open(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        Err(err) => {
            return Err(TextError::Open(format!("{}: {err}", path.display())));
        }
    }

    // Catch any unexpected panic inside the C FFI wrapper on malformed PDFs.
    catch_unwind(AssertUnwindSafe(|| extract_inner(path))).unwrap_or_else(|_| {
        Err(TextError::Backend(format!(
            "internal PDF backend panic while reading {}",
            path.display()
        )))
    })
}

fn open_pdf(path: &Path) -> Result<PdfDocument, TextError> {
    #[cfg(unix)]
    {
        PdfDocument::open(path).map_err(|err| TextError::Open(format!("{}: {err}", path.display())))
    }
    #[cfg(not(unix))]
    {
        let path_str = path
            .to_str()
            .ok_or_else(|| TextError::Open(format!("non-UTF-8 path: {}", path.display())))?;
        PdfDocument::open(path_str)
            .map_err(|err| TextError::Open(format!("{}: {err}", path.display())))
    }
}

fn extract_inner(path: &Path) -> Result<RawDocument, TextError> {
    let mut doc = open_pdf(path)?;

    if doc
        .needs_password()
        .map_err(|err| TextError::Backend(err.to_string()))?
    {
        let unlocked = doc
            .authenticate("")
            .map_err(|err| TextError::Backend(err.to_string()))?;
        if !unlocked {
            return Err(TextError::Encrypted);
        }
    }

    let info = metadata::extract_info(&doc);

    let page_count = doc
        .page_count()
        .map_err(|err| TextError::Backend(err.to_string()))?;
    if page_count < 0 {
        return Err(TextError::Backend(format!(
            "invalid negative page count: {page_count}"
        )));
    }

    // Omit PRESERVE_LIGATURES so MuPDF expands fi/fl/ff/ffi/ffl into plain letters,
    // omit DEHYPHENATE (owned by layout analysis), and enable CLIP so text
    // outside the page's CropBox or clip paths is discarded.
    let flags = TextPageFlags::CLIP;

    let mut pages = Vec::with_capacity(page_count as usize);
    for idx in 0..page_count {
        let pdf_page = doc
            .load_pdf_page(idx)
            .map_err(|err| TextError::Backend(format!("page {}: {err}", idx + 1)))?;

        let bounds = pdf_page
            .bounds()
            .map_err(|err| TextError::Backend(format!("page {} bounds: {err}", idx + 1)))?;

        let width = (bounds.x1 - bounds.x0).max(0.0);
        let height = (bounds.y1 - bounds.y0).max(0.0);
        let origin_offset = (bounds.x0, bounds.y0);

        let descriptors = font::collect_page_font_descriptors(&pdf_page);
        let text_page = pdf_page
            .to_text_page(flags)
            .map_err(|err| TextError::Backend(format!("page {} text: {err}", idx + 1)))?;

        let runs = runs::extract_page_runs(&text_page, origin_offset, &descriptors);
        let rules = rules::extract_page_rules(&pdf_page, origin_offset, width, height);

        pages.push(Page {
            number: (idx + 1) as u32,
            width,
            height,
            runs,
            rules,
        });
    }

    Ok(RawDocument { pages, info })
}
