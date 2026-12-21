//! Layout analysis: raw runs + figures -> structured [`Document`].
//!
//! Owned by the layout workstream. Responsibilities (see design spec):
//! lines/blocks/paragraphs, columns and reading order, heading levels by font
//! size ranking, header/footer/page-number removal, de-hyphenation (EN/PT),
//! language detection, abstract/references/footnotes detection, alignment,
//! figure placement and dropping text inside figure boxes, metadata (Meta).

use crate::model::{Document, Figure, RawDocument};

/// Tunable thresholds. Defaults must work on the committed fixtures.
#[derive(Debug, Clone)]
pub struct LayoutOptions {
    /// Source file name, copied into `Meta::source`.
    pub source: String,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self { source: String::new() }
    }
}

/// Build the structured document. Must never panic on odd input; degrade to
/// plain paragraphs instead.
pub fn analyze(raw: &RawDocument, figures: &[Figure], opts: &LayoutOptions) -> Document {
    let _ = (raw, figures, opts);
    todo!("layout workstream")
}
