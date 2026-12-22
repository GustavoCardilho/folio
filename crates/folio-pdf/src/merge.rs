//! Joins PDFs into one file, which appears complete or not at all.

use std::fs;
use std::io::{ErrorKind, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mupdf::pdf::PdfDocument;
use mupdf::Error;
use tempfile::TempPath;

use crate::copy::{Copier, Stop};
use crate::forms::{self, Forms};
use crate::layers::Layers;
use crate::outline::Outline;
use crate::page_tree;
use crate::source::{self, PdfProblem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergePhase {
    /// `done` of `total` files were copied.
    Reading,
    /// Writing the result: `done` goes from 0 to a `total` of 1.
    Saving,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeProgress {
    pub phase: MergePhase,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub output: PathBuf,
    pub files: usize,
    pub pages: usize,
    pub bytes: u64,
    /// Inputs whose digital signature does not hold in the result.
    pub signed_inputs: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("no files to merge")]
    NoInputs,
    #[error("file does not exist: {}", .0.display())]
    Missing(PathBuf),
    #[error("{} needs a password", .0.display())]
    Encrypted(PathBuf),
    #[error("cannot read {}: {detail}", path.display())]
    Unreadable { path: PathBuf, detail: String },
    #[error("the output is also one of the inputs: {}", .0.display())]
    OutputIsInput(PathBuf),
    #[error("cannot write {}: {detail}", path.display())]
    WriteFailed { path: PathBuf, detail: String },
    #[error("cancelled")]
    Cancelled,
    #[error("internal error: {0}")]
    Internal(String),
}

impl MergeError {
    fn from_problem(path: &Path, problem: PdfProblem) -> Self {
        let path = path.to_path_buf();
        match problem {
            PdfProblem::Missing => Self::Missing(path),
            PdfProblem::Encrypted => Self::Encrypted(path),
            PdfProblem::Unreadable(detail) => Self::Unreadable { path, detail },
        }
    }

    fn write_failed(path: &Path, err: impl ToString) -> Self {
        Self::WriteFailed { path: path.to_path_buf(), detail: err.to_string() }
    }
}

/// Merges `inputs`, in order, into `output`. An `output` that exists, even if
/// it only appears during the merge, is an error unless `replace` is set.
///
/// The inputs are never modified. The result is assembled in memory and written
/// next to `output` before taking its place. Setting `cancel` stops the merge;
/// while MuPDF writes the file it only takes effect at the end of the writing.
pub fn merge(
    inputs: &[PathBuf],
    output: &Path,
    replace: bool,
    mut on_progress: impl FnMut(MergeProgress),
    cancel: &AtomicBool,
) -> Result<MergeReport, MergeError> {
    catch_unwind(AssertUnwindSafe(|| run(inputs, output, replace, &mut on_progress, cancel)))
        .unwrap_or_else(|_| Err(MergeError::Internal("PDF backend panic".into())))
}

fn run(
    inputs: &[PathBuf],
    output: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(MergeProgress),
    cancel: &AtomicBool,
) -> Result<MergeReport, MergeError> {
    stop_if(cancel)?;
    if inputs.is_empty() {
        return Err(MergeError::NoInputs);
    }
    for input in inputs {
        stop_if(cancel)?;
        source::check_file(input).map_err(|problem| MergeError::from_problem(input, problem))?;
    }
    check_output(inputs, output, cancel)?;
    if !replace && output.symlink_metadata().is_ok() {
        return Err(MergeError::write_failed(output, "it already exists"));
    }
    // Through a link, replace the file it points to and not the link.
    let target = fs::canonicalize(output).unwrap_or_else(|_| output.to_path_buf());
    // Find out that the folder is not writable before the long part.
    drop(temporary_file(&target, output)?);

    let mut doc = PdfDocument::new();
    let mut merged = Merged::new(&mut doc).map_err(internal)?;
    let total = inputs.len();
    for (done, input) in inputs.iter().enumerate() {
        on_progress(MergeProgress { phase: MergePhase::Reading, done, total });
        stop_if(cancel)?;
        merged.add_file(&mut doc, input, cancel)?;
    }
    on_progress(MergeProgress { phase: MergePhase::Reading, done: total, total });
    stop_if(cancel)?;
    let (pages, signed_inputs) = merged.finish(&mut doc).map_err(internal)?;

    let saving = |done| MergeProgress { phase: MergePhase::Saving, done, total: 1 };
    on_progress(saving(0));
    stop_if(cancel)?;
    let temporary = temporary_file(&target, output)?;
    save(&doc, &temporary).map_err(|err| MergeError::write_failed(output, err))?;
    let bytes = settle(&temporary, &target).map_err(|err| MergeError::write_failed(output, err))?;
    stop_if(cancel)?;
    persist(temporary, &target, replace).map_err(|err| MergeError::write_failed(output, err))?;
    on_progress(saving(1));

    Ok(MergeReport { output: output.to_path_buf(), files: total, pages, bytes, signed_inputs })
}

fn internal(err: Error) -> MergeError {
    MergeError::Internal(err.to_string())
}

fn stop_if(cancel: &AtomicBool) -> Result<(), MergeError> {
    if cancel.load(Ordering::Relaxed) { Err(MergeError::Cancelled) } else { Ok(()) }
}

/// Refuses an output that is not a file or, by any path or link, is an input.
fn check_output(inputs: &[PathBuf], output: &Path, cancel: &AtomicBool) -> Result<(), MergeError> {
    match fs::metadata(output) {
        // Opening a pipe, as done below, could wait forever.
        Ok(meta) if meta.is_dir() => return Err(MergeError::write_failed(output, "it is a folder")),
        Ok(meta) if !meta.is_file() => return Err(MergeError::write_failed(output, "it is not a regular file")),
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(MergeError::write_failed(output, err)),
    }
    let existing = same_file::Handle::from_path(output).map_err(|err| MergeError::write_failed(output, err))?;
    for input in inputs {
        stop_if(cancel)?;
        let handle = same_file::Handle::from_path(input)
            .map_err(|err| MergeError::Unreadable { path: input.clone(), detail: err.to_string() })?;
        if handle == existing {
            return Err(MergeError::OutputIsInput(input.clone()));
        }
    }
    Ok(())
}

/// A new file in the folder of `target`, removed unless it is persisted.
fn temporary_file(target: &Path, output: &Path) -> Result<TempPath, MergeError> {
    let folder = match target.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    // Random names come from the clock alone, so merges started at the same
    // instant in the same folder would otherwise pick the same one.
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    tempfile::Builder::new()
        .prefix(&format!(".folio-merge-{}-{serial}-", std::process::id()))
        .suffix(".tmp")
        .tempfile_in(folder)
        .map(tempfile::NamedTempFile::into_temp_path)
        .map_err(|err| MergeError::write_failed(output, err))
}

/// MuPDF creates the file anew, so it gets the usual permissions and not the
/// private ones of a temporary file.
fn save(doc: &PdfDocument, path: &Path) -> Result<(), Error> {
    if let Some(path) = path.to_str() {
        return doc.save(path);
    }
    // The crate only takes UTF-8 names; this needs memory for the whole file.
    let mut data = Vec::new();
    doc.write_to(&mut data)?;
    fs::remove_file(path)?;
    fs::File::create(path)?.write_all(&data)?;
    Ok(())
}

/// Gives the finished file its name.
///
/// On Windows, MuPDF opens files so that processes started meanwhile (the image
/// engine of a running conversion) inherit them. Such a process keeps the file
/// from being renamed until it ends, so a file in use is worth waiting for.
fn persist(mut temporary: TempPath, target: &Path, replace: bool) -> std::io::Result<()> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let result = if replace { temporary.persist(target) } else { temporary.persist_noclobber(target) };
        let Err(err) = result else { return Ok(()) };
        let in_use = cfg!(windows) && err.error.raw_os_error() == Some(ERROR_SHARING_VIOLATION);
        if !in_use || Instant::now() >= deadline {
            return Err(err.error);
        }
        temporary = err.path;
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Makes sure the written file is on disk and as private as the one it replaces.
fn settle(temporary: &Path, target: &Path) -> std::io::Result<u64> {
    let file = fs::OpenOptions::new().write(true).open(temporary)?;
    file.sync_all()?;
    // On Windows this would only copy the read-only mark, and a read-only
    // temporary file cannot be removed when the merge is cancelled.
    #[cfg(unix)]
    if let Ok(replaced) = fs::metadata(target) {
        let _ = file.set_permissions(replaced.permissions());
    }
    #[cfg(not(unix))]
    let _ = target;
    Ok(file.metadata()?.len())
}

/// Everything of the result that spans files.
struct Merged {
    pages: Vec<i32>,
    outline: Outline,
    forms: Forms,
    layers: Layers,
    signed: Vec<PathBuf>,
}

impl Merged {
    fn new(doc: &mut PdfDocument) -> Result<Self, Error> {
        // MuPDF puts an Info dictionary in the catalog, where it has no meaning.
        doc.catalog()?.dict_delete("Info")?;
        Ok(Self {
            pages: Vec::new(),
            outline: Outline::new(doc)?,
            forms: Forms::new(doc)?,
            layers: Layers::new(doc)?,
            signed: Vec::new(),
        })
    }

    fn add_file(&mut self, doc: &mut PdfDocument, path: &Path, cancel: &AtomicBool) -> Result<(), MergeError> {
        let source = source::open(path).map_err(|problem| MergeError::from_problem(path, problem))?;
        self.copy_from(&source, doc, path, cancel).map_err(|stop| match stop {
            Stop::Cancelled => MergeError::Cancelled,
            Stop::Backend(err) => MergeError::Unreadable { path: path.to_path_buf(), detail: err.to_string() },
        })
    }

    fn copy_from(
        &mut self,
        source: &source::Source,
        doc: &mut PdfDocument,
        path: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), Stop> {
        let mut copier = Copier::new(&source.doc, source.pages, doc, cancel)?;
        let patches = self.forms.add_file(&mut copier)?;
        copier.copy_pages()?;
        self.layers.add_file(&mut copier)?;
        let title = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy();
        self.outline.add_file(&mut copier, &title)?;
        copier.drain()?;
        forms::apply(patches, copier.dst)?;
        self.pages.append(&mut copier.pages);
        if copier.signed && !self.signed.iter().any(|known| known == path) {
            self.signed.push(path.to_path_buf());
        }
        Ok(())
    }

    fn finish(self, doc: &mut PdfDocument) -> Result<(usize, Vec<PathBuf>), Error> {
        page_tree::build(doc, &self.pages)?;
        self.outline.write(doc)?;
        self.forms.write(doc)?;
        self.layers.write(doc)?;
        Ok((self.pages.len(), self.signed))
    }
}
