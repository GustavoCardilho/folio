//! Page-level PDF editing: [`rotate`] and [`organize`].

use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

use crate::copy::{self, Stop};
use crate::error::ToolError;
use crate::forms;
use crate::io;
use crate::ranges::{validate_ranges, PageRange};
use crate::security;
use crate::source;
use crate::split;

/// Relative clockwise rotation applied to a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Turn {
    /// 90 degrees clockwise.
    Right,
    /// 180 degrees.
    Half,
    /// 90 degrees counter-clockwise (270 degrees clockwise).
    Left,
}

impl Turn {
    /// Clockwise rotation in degrees (`90`, `180`, or `270`).
    pub fn degrees(self) -> i32 {
        match self {
            Self::Right => 90,
            Self::Half => 180,
            Self::Left => 270,
        }
    }
}

/// One output page entry for [`organize`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageEdit {
    /// 1-based page number from the input PDF.
    pub source: u32,
    /// Optional relative rotation applied to this output page.
    pub turn: Option<Turn>,
}

/// Stage of an editing operation ([`rotate`], [`organize`], [`crate::watermark`],
/// [`crate::number_pages`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditPhase {
    /// Applying edits across pages (`done` of `total`).
    Processing,
    /// Saving and verifying the output PDF (`done` goes from `0` to `1`).
    Saving,
}

/// Progress update passed to editing callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditProgress {
    pub phase: EditPhase,
    pub done: usize,
    pub total: usize,
}

/// Summary returned by [`rotate`], [`organize`], [`crate::watermark`], and
/// [`crate::number_pages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditReport {
    pub output: PathBuf,
    pub pages: usize,
    pub bytes: u64,
    /// Whether the input had a digital signature (which does not survive editing).
    pub signed_input: bool,
}

/// Rotates selected 1-based `pages` (or all pages when `pages` is `None`) by
/// `turn` relative to each page's current `/Rotate` (including inherited
/// `/Rotate` values), writing atomically to `output`.
///
/// Never modifies `input`. When `input` required a password to open, the output
/// stays AES-256 protected with that same password.
#[allow(clippy::too_many_arguments)]
pub fn rotate(
    input: &Path,
    password: Option<&str>,
    pages: Option<&[PageRange]>,
    turn: Turn,
    output: &Path,
    replace: bool,
    mut on_progress: impl FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run_rotate(input, password, pages, turn, output, replace, &mut on_progress, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

/// Reorders, deletes, duplicates and optionally rotates pages from `input`
/// according to `edits`, writing atomically to `output`.
///
/// Bookmarks, links, forms and layers follow the surviving pages; targets to
/// deleted pages are pruned or nulled without breaking the file. Refuses an
/// empty `edits` slice with [`ToolError::InvalidOptions`]. When `input`
/// required a password to open, the output stays AES-256 protected with that
/// same password.
pub fn organize(
    input: &Path,
    password: Option<&str>,
    edits: &[PageEdit],
    output: &Path,
    replace: bool,
    mut on_progress: impl FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run_organize(input, password, edits, output, replace, &mut on_progress, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

#[allow(clippy::too_many_arguments)]
fn run_rotate(
    input: &Path,
    password: Option<&str>,
    pages: Option<&[PageRange]>,
    turn: Turn,
    output: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    stop_if(cancel)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;
    let target = prepare_output(input, output, replace, "rotate", cancel)?;

    let source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;
    let selected = resolve_page_set(pages, source.pages)?;
    let reencrypt_password = source.locked.then_some(password).flatten();
    let signed_input = forms::has_digital_signature(&source.doc, source.pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

    let total = selected.len();
    for (done, page_num) in selected.into_iter().enumerate() {
        on_progress(EditProgress { phase: EditPhase::Processing, done, total });
        stop_if(cancel)?;
        let idx = i32::try_from(page_num - 1)
            .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
        let mut page_obj = source
            .doc
            .find_page(idx)
            .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;
        apply_relative_turn(&mut page_obj, turn)
            .map_err(|err| ToolError::Internal(format!("failed to rotate page {page_num}: {err}")))?;
    }
    on_progress(EditProgress { phase: EditPhase::Processing, done: total, total });
    stop_if(cancel)?;

    let bytes = save_and_commit(
        &source.doc,
        source.pages,
        reencrypt_password,
        &target,
        output,
        replace,
        "rotate",
        on_progress,
        cancel,
    )?;

    Ok(EditReport {
        output: output.to_path_buf(),
        pages: source.pages as usize,
        bytes,
        signed_input,
    })
}

fn run_organize(
    input: &Path,
    password: Option<&str>,
    edits: &[PageEdit],
    output: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<EditReport, ToolError> {
    stop_if(cancel)?;
    if edits.is_empty() {
        return Err(ToolError::InvalidOptions("organize requires at least one page".into()));
    }
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;
    let target = prepare_output(input, output, replace, "organize", cancel)?;

    let source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;
    let mut page_indices = Vec::with_capacity(edits.len());
    for edit in edits {
        if edit.source == 0 || edit.source > source.pages {
            return Err(ToolError::PageOutOfRange { page: edit.source, pages: source.pages });
        }
        let idx = i32::try_from(edit.source - 1)
            .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
        page_indices.push(idx);
    }

    let reencrypt_password = source.locked.then_some(password).flatten();
    let source_signed = forms::has_digital_signature(&source.doc, source.pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

    let total = edits.len();
    on_progress(EditProgress { phase: EditPhase::Processing, done: 0, total });
    stop_if(cancel)?;

    let mut dst = PdfDocument::new();
    let (pages, copier_signed) =
        split::copy_selected_pages(&source.doc, &page_indices, &mut dst, cancel).map_err(
            |stop| match stop {
                Stop::Cancelled => ToolError::Cancelled,
                Stop::Backend(err) => {
                    ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() }
                }
            },
        )?;
    drop(source);

    for (done, edit) in edits.iter().enumerate() {
        on_progress(EditProgress { phase: EditPhase::Processing, done, total });
        stop_if(cancel)?;
        if let Some(turn) = edit.turn {
            let idx = i32::try_from(done)
                .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
            let mut page_obj = dst
                .find_page(idx)
                .map_err(|err| ToolError::Internal(format!("failed to find copied page: {err}")))?;
            apply_relative_turn(&mut page_obj, turn)
                .map_err(|err| ToolError::Internal(format!("failed to rotate page: {err}")))?;
        }
    }
    on_progress(EditProgress { phase: EditPhase::Processing, done: total, total });
    stop_if(cancel)?;

    let expected_pages = u32::try_from(pages)
        .map_err(|err| ToolError::Internal(format!("page count overflow: {err}")))?;
    let bytes = save_and_commit(
        &dst,
        expected_pages,
        reencrypt_password,
        &target,
        output,
        replace,
        "organize",
        on_progress,
        cancel,
    )?;

    Ok(EditReport {
        output: output.to_path_buf(),
        pages,
        bytes,
        signed_input: source_signed || copier_signed,
    })
}

/// Validates and probes `output` before starting a single-file editing job.
pub(crate) fn prepare_output(
    input: &Path,
    output: &Path,
    replace: bool,
    tag: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, ToolError> {
    let input_slice = [input.to_path_buf()];
    io::check_output(&input_slice, output, cancel).map_err(ToolError::from_io)?;
    if !replace && output.symlink_metadata().is_ok() {
        return Err(ToolError::OutputExists(output.to_path_buf()));
    }
    let target = io::resolve_target(output);
    // Probe writability before doing per-page work.
    drop(io::temporary_file(&target, output, tag).map_err(ToolError::from_io)?);
    Ok(target)
}

/// Saves `doc` to a temporary file next to `target` (preserving AES-256
/// protection when `reencrypt_password` is `Some`), syncs, and persists it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_and_commit(
    doc: &PdfDocument,
    expected_pages: u32,
    reencrypt_password: Option<&str>,
    target: &Path,
    output: &Path,
    replace: bool,
    tag: &str,
    on_progress: &mut dyn FnMut(EditProgress),
    cancel: &AtomicBool,
) -> Result<u64, ToolError> {
    on_progress(EditProgress { phase: EditPhase::Saving, done: 0, total: 1 });
    stop_if(cancel)?;

    let temporary = io::temporary_file(target, output, tag).map_err(ToolError::from_io)?;
    security::save_preserving_protection(doc, &temporary, output, expected_pages, reencrypt_password)?;
    let bytes = io::settle(&temporary, target).map_err(|err| ToolError::write_failed(output, err))?;
    stop_if(cancel)?;
    io::persist_checked(temporary, target, output, replace).map_err(ToolError::from_io)?;

    on_progress(EditProgress { phase: EditPhase::Saving, done: 1, total: 1 });
    Ok(bytes)
}

/// Resolves optional 1-based page ranges into a sorted, deduplicated set of
/// 1-based page numbers.
pub(crate) fn resolve_page_set(
    pages: Option<&[PageRange]>,
    total_pages: u32,
) -> Result<BTreeSet<u32>, ToolError> {
    let mut set = BTreeSet::new();
    match pages {
        None => {
            for page in 1..=total_pages {
                set.insert(page);
            }
        }
        Some(ranges) => {
            validate_ranges(ranges, total_pages)?;
            for &range in ranges {
                for page in range.pages() {
                    set.insert(page);
                }
            }
        }
    }
    Ok(set)
}

/// Reads the effective `/Rotate` of `page` (direct or inherited from parent
/// `/Pages` nodes), normalized to `{0, 90, 180, 270}`.
pub(crate) fn effective_rotate(page: &PdfObject) -> Result<i32, Error> {
    let raw = match copy::get(page, "Rotate")? {
        Some(val) => Some(val),
        None => copy::inherited(page, "Rotate")?.map(|(_, val)| val),
    };
    let deg = raw.map_or(Ok(0), |val| val.as_int())?;
    Ok(deg.rem_euclid(360))
}

fn apply_relative_turn(page: &mut PdfObject, turn: Turn) -> Result<(), Error> {
    let current = effective_rotate(page)?;
    let next = (current + turn.degrees()).rem_euclid(360);
    // Always write explicitly on the page dict so a 0° result overrides an inherited /Rotate.
    page.dict_put("Rotate", PdfObject::new_int(next)?)
}

fn stop_if(cancel: &AtomicBool) -> Result<(), ToolError> {
    if io::is_cancelled(cancel) { Err(ToolError::Cancelled) } else { Ok(()) }
}
