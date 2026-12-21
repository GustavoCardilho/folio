//! Obsidian Markdown writer: [`Document`] -> note text.
//!
//! Owned by the writer workstream. See design spec "Markdown output".

use crate::model::Document;

#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    /// Folder (relative to the note) holding this note's images, e.g.
    /// `"assets/my-article"`. Figures render as `![[<assets_dir>/<file>]]`.
    pub assets_dir: String,
    /// Wrap centered/right-aligned non-heading paragraphs in
    /// `<p align="...">` instead of rendering them as plain paragraphs.
    pub keep_alignment: bool,
    /// ISO-8601 timestamp written as `converted_at` in frontmatter.
    pub converted_at: String,
}

pub fn render(doc: &Document, opts: &RenderOptions) -> String {
    let _ = (doc, opts);
    todo!("writer workstream")
}
