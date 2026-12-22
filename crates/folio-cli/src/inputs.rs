//! Expands what the user picked (files and folders) into PDFs to convert.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Expansion {
    pub pdfs: Vec<PathBuf>,
    /// Explicitly picked files that are not PDFs.
    pub ignored: usize,
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Every PDF in `paths`, looking inside folders recursively.
pub fn expand(paths: &[PathBuf]) -> Expansion {
    let mut out = Expansion::default();
    let mut dirs = Vec::new();
    for path in paths {
        if path.is_dir() {
            dirs.push(path.clone());
        } else if is_pdf(path) {
            out.pdfs.push(path.clone());
        } else {
            out.ignored += 1;
        }
    }
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                dirs.push(path);
            } else if is_pdf(&path) {
                out.pdfs.push(path);
            }
        }
    }
    out.pdfs.sort();
    out.pdfs.dedup();
    out
}
