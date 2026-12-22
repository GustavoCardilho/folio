//! Opening PDFs and reporting what is wrong with them.

use std::io::ErrorKind;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use mupdf::pdf::PdfDocument;

/// Why a file cannot be opened or processed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfProblem {
    /// It requires a password and none was provided.
    Encrypted,
    /// The supplied password did not unlock the PDF.
    WrongPassword,
    /// Not a PDF, damaged beyond repair, without pages, or not readable.
    Unreadable(String),
    /// The file does not exist.
    Missing,
}

/// Basic metadata of a PDF file, or why it could not be opened.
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
    /// Whether the input file had an `/Encrypt` dictionary or required authentication.
    pub encrypted: bool,
    /// Whether the input opened without a user password yet still has an
    /// `/Encrypt` dictionary (owner-password restrictions only).
    pub restricted: bool,
    /// Whether the input required a non-empty password to open (outputs must be
    /// re-encrypted with that same password, except in `unlock`).
    pub locked: bool,
}

/// Page count and size of one PDF, or what keeps it from being opened.
pub fn inspect(path: &Path) -> PdfSummary {
    inspect_with(path, None)
}

/// Like [`inspect`], using `password` to unlock an encrypted PDF.
///
/// Passwords are never included in any [`PdfProblem`] detail.
pub fn inspect_with(path: &Path, password: Option<&str>) -> PdfSummary {
    let bytes = std::fs::metadata(path).map_or(0, |meta| meta.len());
    let opened = catch_unwind(AssertUnwindSafe(|| open(path, password).map(|source| source.pages)))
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

/// Opens a raw [`PdfDocument`] from `path` (handles non-UTF-8 Unix paths).
pub(crate) fn open_raw(path: &Path) -> Result<PdfDocument, PdfProblem> {
    let unreadable = |err: mupdf::Error| PdfProblem::Unreadable(err.to_string());
    #[cfg(unix)]
    let doc = PdfDocument::open(path);
    #[cfg(not(unix))]
    let doc = PdfDocument::open(
        path.to_str().ok_or_else(|| PdfProblem::Unreadable("path is not valid Unicode".into()))?,
    );
    doc.map_err(unreadable)
}

/// Opens a PDF that has pages, optionally unlocking it with `password`.
///
/// Passwords are never included in returned errors.
pub(crate) fn open(path: &Path, password: Option<&str>) -> Result<Source, PdfProblem> {
    check_file(path)?;
    let unreadable = |err: mupdf::Error| PdfProblem::Unreadable(err.to_string());
    let mut doc = open_raw(path)?;

    let needs_password = doc.needs_password().map_err(unreadable)?;
    let has_encrypt_dict = doc
        .trailer()
        .ok()
        .and_then(|trailer| trailer.get_dict("Encrypt").ok().flatten())
        .is_some_and(|encrypt| !encrypt.is_null().unwrap_or(true));
    let encrypted = needs_password || has_encrypt_dict;

    let restricted = !needs_password && has_encrypt_dict;
    let mut locked = false;
    if needs_password {
        match password {
            None => {
                if !doc.authenticate("").map_err(unreadable)? {
                    return Err(PdfProblem::Encrypted);
                }
            }
            Some(pwd) => {
                if pwd.contains('\0') {
                    return Err(PdfProblem::WrongPassword);
                }
                let ok = doc.authenticate(pwd).map_err(|_| PdfProblem::WrongPassword)?;
                if !ok {
                    return Err(PdfProblem::WrongPassword);
                }
                locked = !pwd.is_empty();
            }
        }
    } else if has_encrypt_dict {
        if let Some(pwd) = password {
            if pwd.contains('\0') {
                return Err(PdfProblem::WrongPassword);
            }
            let ok = doc.authenticate(pwd).map_err(|_| PdfProblem::WrongPassword)?;
            if !ok {
                return Err(PdfProblem::WrongPassword);
            }
        }
    }

    // In a damaged file, the read that hits the damage fails and counts no pages,
    // but keeps what could be saved: only the next read finds it.
    let count = match doc.page_count() {
        Ok(count) if count > 0 => count,
        _ => doc.page_count().map_err(unreadable)?,
    };
    match u32::try_from(count) {
        Ok(pages) if pages > 0 => Ok(Source { doc, pages, encrypted, restricted, locked }),
        _ => Err(PdfProblem::Unreadable("the PDF has no pages".into())),
    }
}
