//! Opening the PDFs the user picked, and telling what is wrong with them.

use std::io::ErrorKind;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use mupdf::pdf::PdfDocument;

/// Why a file cannot be merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfProblem {
    /// It only opens with a password.
    Encrypted,
    /// Not a PDF, damaged beyond repair, without pages, or not readable.
    Unreadable(String),
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfSummary {
    pub path: PathBuf,
    /// Known only when there is no problem.
    pub pages: Option<u32>,
    pub bytes: u64,
    pub problem: Option<PdfProblem>,
}

pub(crate) struct Source {
    pub doc: PdfDocument,
    pub pages: u32,
}

/// Page count and size of one PDF, or what keeps it from being merged.
pub fn inspect(path: &Path) -> PdfSummary {
    let bytes = std::fs::metadata(path).map_or(0, |meta| meta.len());
    let opened = catch_unwind(AssertUnwindSafe(|| open(path).map(|source| source.pages)))
        .unwrap_or_else(|_| Err(PdfProblem::Unreadable("internal PDF backend panic".into())));
    let (pages, problem) = match opened {
        Ok(pages) => (Some(pages), None),
        Err(problem) => (None, Some(problem)),
    };
    PdfSummary { path: path.to_path_buf(), pages, bytes, problem }
}

/// [`inspect`] for a whole batch, on a few threads. Same order as `paths`.
pub fn inspect_all(paths: &[PathBuf]) -> Vec<PdfSummary> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 8));
    let next = AtomicUsize::new(0);
    let slots: Vec<OnceLock<PdfSummary>> = paths.iter().map(|_| OnceLock::new()).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads.min(paths.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = paths.get(index) else { break };
                let _ = slots[index].set(inspect(path));
            });
        }
    });
    slots
        .into_iter()
        .zip(paths)
        .map(|(slot, path)| slot.into_inner().unwrap_or_else(|| inspect(path)))
        .collect()
}

/// Whether there is a regular file at `path` at all.
pub(crate) fn check_file(path: &Path) -> Result<(), PdfProblem> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(PdfProblem::Unreadable("not a regular file".into())),
        Err(err) if err.kind() == ErrorKind::NotFound => Err(PdfProblem::Missing),
        Err(err) => Err(PdfProblem::Unreadable(err.to_string())),
    }
}

/// Opens a PDF that has pages and needs no password.
pub(crate) fn open(path: &Path) -> Result<Source, PdfProblem> {
    check_file(path)?;
    let unreadable = |err: mupdf::Error| PdfProblem::Unreadable(err.to_string());

    #[cfg(unix)]
    let doc = PdfDocument::open(path);
    #[cfg(not(unix))]
    let doc = PdfDocument::open(
        path.to_str().ok_or_else(|| PdfProblem::Unreadable("path is not valid Unicode".into()))?,
    );
    let mut doc = doc.map_err(unreadable)?;

    if doc.needs_password().map_err(unreadable)? && !doc.authenticate("").map_err(unreadable)? {
        return Err(PdfProblem::Encrypted);
    }
    // In a damaged file, the read that hits the damage fails and counts no pages,
    // but keeps what could be saved: only the next read finds it.
    let count = match doc.page_count() {
        Ok(count) if count > 0 => count,
        _ => doc.page_count().map_err(unreadable)?,
    };
    match u32::try_from(count) {
        Ok(pages) if pages > 0 => Ok(Source { doc, pages }),
        _ => Err(PdfProblem::Unreadable("the PDF has no pages".into())),
    }
}
