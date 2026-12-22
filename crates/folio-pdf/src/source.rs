//! Opening PDFs and reporting what is wrong with them.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use mupdf::pdf::PdfDocument;
use mupdf::MetadataName;

use crate::copy;
use crate::error::ToolError;
use crate::forms;
use crate::view::PageSize;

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

/// Encryption state of a PDF file reported by [`info`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncryptionState {
    /// Not encrypted.
    None,
    /// Requires a password to open.
    Locked,
    /// Opens without a user password, but has owner-password restrictions.
    Restricted,
}

/// Detailed metadata and structure summary returned by [`info`].
#[derive(Debug, Clone, PartialEq)]
pub struct PdfInfo {
    pub path: PathBuf,
    pub bytes: u64,
    pub encryption: EncryptionState,
    /// Page count when readable (`None` if locked and unreadable without a password).
    pub pages: Option<u32>,
    /// Visible CropBox page sizes in PDF points; empty when locked without a password.
    pub page_sizes: Vec<PageSize>,
    pub title: Option<String>,
    pub author: Option<String>,
    /// Whether a digital signature is present (`None` when locked without a password).
    pub signed: Option<bool>,
}

/// Inspects a PDF's page count, page sizes, title, author, encryption state
/// and digital signature presence.
///
/// Succeeds on a locked PDF even when `password` is `None`, reporting
/// [`EncryptionState::Locked`]. Passing a wrong `password` returns
/// [`ToolError::WrongPassword`] without leaking the password.
pub fn info(path: &Path, password: Option<&str>) -> Result<PdfInfo, ToolError> {
    catch_unwind(AssertUnwindSafe(|| info_inner(path, password)))
        .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

fn info_inner(path: &Path, password: Option<&str>) -> Result<PdfInfo, ToolError> {
    check_file(path).map_err(|problem| ToolError::from_problem(path, problem))?;
    let bytes = std::fs::metadata(path).map_or(0, |meta| meta.len());
    let unreadable = |err: mupdf::Error| ToolError::Unreadable {
        path: path.to_path_buf(),
        detail: err.to_string(),
    };
    let mut doc = open_raw(path).map_err(|problem| ToolError::from_problem(path, problem))?;

    let needs_password = doc.needs_password().map_err(unreadable)?;
    let has_encrypt_dict = doc
        .trailer()
        .ok()
        .and_then(|trailer| trailer.get_dict("Encrypt").ok().flatten())
        .is_some_and(|encrypt| !encrypt.is_null().unwrap_or(true));

    // Probe empty-password access first so an owner-restricted PDF (empty user
    // password) is always classified as `Restricted`, even when its owner
    // password is supplied.
    let opens_without_password = !needs_password || doc.authenticate("").map_err(unreadable)?;

    let mut unlocked = true;
    let encryption = if !opens_without_password {
        match password {
            None => {
                unlocked = false;
                EncryptionState::Locked
            }
            Some(pwd) => {
                if pwd.contains('\0') {
                    return Err(ToolError::WrongPassword(path.to_path_buf()));
                }
                let ok = doc
                    .authenticate(pwd)
                    .map_err(|_| ToolError::WrongPassword(path.to_path_buf()))?;
                if !ok {
                    return Err(ToolError::WrongPassword(path.to_path_buf()));
                }
                EncryptionState::Locked
            }
        }
    } else if has_encrypt_dict || needs_password {
        if let Some(pwd) = password {
            if pwd.contains('\0') {
                return Err(ToolError::WrongPassword(path.to_path_buf()));
            }
            let ok = doc
                .authenticate(pwd)
                .map_err(|_| ToolError::WrongPassword(path.to_path_buf()))?;
            if !ok {
                return Err(ToolError::WrongPassword(path.to_path_buf()));
            }
        }
        EncryptionState::Restricted
    } else {
        EncryptionState::None
    };

    let meta_field = |doc: &PdfDocument, name: MetadataName| -> Option<String> {
        doc.metadata(name)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    if !unlocked {
        let pages = doc
            .page_count()
            .ok()
            .and_then(|c| u32::try_from(c).ok())
            .filter(|&c| c > 0);
        return Ok(PdfInfo {
            path: path.to_path_buf(),
            bytes,
            encryption,
            pages,
            page_sizes: Vec::new(),
            // Never return encrypted metadata strings as garbage when locked.
            title: None,
            author: None,
            signed: None,
        });
    }

    check_page_tree(&doc).map_err(|problem| ToolError::from_problem(path, problem))?;
    let count = match doc.page_count() {
        Ok(count) if count > 0 => count,
        _ => doc.page_count().map_err(unreadable)?,
    };
    let pages = u32::try_from(count)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| ToolError::Unreadable {
            path: path.to_path_buf(),
            detail: "the PDF has no pages".into(),
        })?;

    let mut page_sizes = Vec::with_capacity(pages as usize);
    for idx in 0..count {
        let page = doc.load_pdf_page(idx).map_err(unreadable)?;
        let bounds = page.bounds().map_err(unreadable)?;
        page_sizes.push(PageSize {
            width: (bounds.x1 - bounds.x0).max(0.0),
            height: (bounds.y1 - bounds.y0).max(0.0),
        });
    }

    let signed = forms::has_digital_signature(&doc, pages).map_err(unreadable)?;
    Ok(PdfInfo {
        path: path.to_path_buf(),
        bytes,
        encryption,
        pages: Some(pages),
        page_sizes,
        title: meta_field(&doc, MetadataName::Title),
        author: meta_field(&doc, MetadataName::Author),
        signed: Some(signed),
    })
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

/// Refuses a page tree nested so deep that MuPDF, which calls itself for each
/// level, would overflow the stack and take the whole process down.
fn check_page_tree(doc: &PdfDocument) -> Result<(), PdfProblem> {
    const MAX_DEPTH: usize = 1_000;
    let unreadable = |err: mupdf::Error| PdfProblem::Unreadable(err.to_string());
    // Every level takes an object: most files need no look at their pages.
    if doc.count_objects().map_err(unreadable)? as usize <= MAX_DEPTH {
        return Ok(());
    }
    let Ok(Some(root)) = doc.catalog().and_then(|catalog| copy::get_dict(&catalog, "Pages")) else {
        return Ok(());
    };
    let mut seen = HashSet::new();
    let mut waiting = vec![(root, 1)];
    while let Some((node, depth)) = waiting.pop() {
        if depth > MAX_DEPTH {
            return Err(PdfProblem::Unreadable("the pages are nested too deep".into()));
        }
        let kids = copy::get_items(&node, "Kids").map_err(unreadable)?;
        // A page may be listed twice, but a group in two places could hide a
        // deeper path.
        if !kids.is_empty() && copy::number(&node).map_err(unreadable)?.is_some_and(|num| !seen.insert(num)) {
            return Err(PdfProblem::Unreadable("the page tree repeats a group of pages".into()));
        }
        waiting.extend(kids.into_iter().map(|kid| (kid, depth + 1)));
    }
    Ok(())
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

    check_page_tree(&doc)?;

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
