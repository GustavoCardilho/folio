//! PDF text extraction: glyph runs with font, size, style flags, color and
//! position, plus the Info dictionary. Output is [`folio_core::model::RawDocument`].
//!
//! Owned by the text workstream.

use folio_core::model::RawDocument;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum TextError {
    #[error("cannot open PDF: {0}")]
    Open(String),
    #[error("PDF is encrypted")]
    Encrypted,
    #[error("PDF backend error: {0}")]
    Backend(String),
}

pub fn extract(path: &Path) -> Result<RawDocument, TextError> {
    let _ = path;
    todo!("text workstream")
}
