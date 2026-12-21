//! Conversion pipeline shared by the `folio` binary and the desktop app.
//!
//! Owned by the coordinator (integration). The desktop app codes against these
//! signatures; their bodies are filled in during integration.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    /// Vault root. Notes go to `<vault>/<folder>/`.
    pub vault: PathBuf,
    pub folder: String,
    pub keep_alignment: bool,
    pub no_images: bool,
    pub overwrite: bool,
    pub crossref: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConvertStatus {
    Written,
    /// Note already existed and `overwrite` was false.
    Skipped,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConvertReport {
    pub source: PathBuf,
    /// Absolute path of the note (written or the existing one when skipped).
    pub note: PathBuf,
    pub status: ConvertStatus,
    pub title: Option<String>,
    pub figures: usize,
    pub warnings: Vec<String>,
}

/// Convert one PDF into an Obsidian note.
pub fn convert_file(pdf: &Path, opts: &ConvertOptions) -> anyhow::Result<ConvertReport> {
    let _ = (pdf, opts);
    anyhow::bail!("convert is not wired yet")
}
