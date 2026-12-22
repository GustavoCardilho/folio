//! Atomic file writing, output validation and cancellation helpers shared by
//! merge, split and security operations.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mupdf::pdf::{PdfDocument, PdfWriteOptions};
use mupdf::Error;
use tempfile::TempPath;

pub(crate) enum IoError {
    Cancelled,
    OutputIsInput(PathBuf),
    OutputExists(PathBuf),
    Unreadable { path: PathBuf, detail: String },
    WriteFailed { path: PathBuf, detail: String },
}

impl IoError {
    fn write_failed(path: &Path, err: impl ToString) -> Self {
        Self::WriteFailed { path: path.to_path_buf(), detail: err.to_string() }
    }
}

pub(crate) fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Refuses an output that is not a file or, by any path or link, is an input.
pub(crate) fn check_output(inputs: &[PathBuf], output: &Path, cancel: &AtomicBool) -> Result<(), IoError> {
    match fs::metadata(output) {
        // Opening a pipe, as done below, could wait forever.
        Ok(meta) if meta.is_dir() => return Err(IoError::write_failed(output, "it is a folder")),
        Ok(meta) if !meta.is_file() => return Err(IoError::write_failed(output, "it is not a regular file")),
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(IoError::write_failed(output, err)),
    }
    let existing = same_file::Handle::from_path(output).map_err(|err| IoError::write_failed(output, err))?;
    for input in inputs {
        if is_cancelled(cancel) {
            return Err(IoError::Cancelled);
        }
        let handle = same_file::Handle::from_path(input)
            .map_err(|err| IoError::Unreadable { path: input.clone(), detail: err.to_string() })?;
        if handle == existing {
            return Err(IoError::OutputIsInput(input.clone()));
        }
    }
    Ok(())
}

/// Through a link, replace the file it points to and not the link.
pub(crate) fn resolve_target(output: &Path) -> PathBuf {
    fs::canonicalize(output).unwrap_or_else(|_| output.to_path_buf())
}

/// A new file in the folder of `target`, removed unless it is persisted.
pub(crate) fn temporary_file(target: &Path, output: &Path, tag: &str) -> Result<TempPath, IoError> {
    let folder = match target.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    temporary_file_in(folder, output, tag)
}

/// A new file directly inside `folder`, removed unless it is persisted.
pub(crate) fn temporary_file_in(folder: &Path, report_path: &Path, tag: &str) -> Result<TempPath, IoError> {
    // Random names come from the clock alone, so jobs started at the same
    // instant in the same folder would otherwise pick the same one.
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    tempfile::Builder::new()
        .prefix(&format!(".folio-{tag}-{}-{serial}-", std::process::id()))
        .suffix(".tmp")
        .tempfile_in(folder)
        .map(tempfile::NamedTempFile::into_temp_path)
        .map_err(|err| IoError::write_failed(report_path, err))
}

/// MuPDF creates the file anew, so it gets the usual permissions and not the
/// private ones of a temporary file.
pub(crate) fn save(doc: &PdfDocument, path: &Path) -> Result<(), Error> {
    save_with_options(doc, path, PdfWriteOptions::default())
}

/// Like [`save`], using explicit [`PdfWriteOptions`].
pub(crate) fn save_with_options(doc: &PdfDocument, path: &Path, options: PdfWriteOptions) -> Result<(), Error> {
    if let Some(path) = path.to_str() {
        return doc.save_with_options(path, options);
    }
    // The crate only takes UTF-8 names; this needs memory for the whole file.
    let mut data = Vec::new();
    doc.write_to_with_options(&mut data, options)?;
    fs::remove_file(path)?;
    fs::File::create(path)?.write_all(&data)?;
    Ok(())
}

/// Gives the finished file its name.
///
/// On Windows, MuPDF opens files so that processes started meanwhile (the image
/// engine of a running conversion) inherit them. Such a process keeps the file
/// from being renamed until it ends, so a file in use is worth waiting for.
pub(crate) fn persist(mut temporary: TempPath, target: &Path, replace: bool) -> std::io::Result<()> {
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

/// Classifies a [`persist`] failure into [`IoError::OutputExists`] when
/// `replace` is false and the target appeared concurrently, or
/// [`IoError::WriteFailed`] otherwise.
pub(crate) fn persist_checked(
    temporary: TempPath,
    target: &Path,
    output: &Path,
    replace: bool,
) -> Result<(), IoError> {
    persist(temporary, target, replace).map_err(|err| {
        if !replace && err.kind() == ErrorKind::AlreadyExists {
            IoError::OutputExists(output.to_path_buf())
        } else {
            IoError::write_failed(output, err)
        }
    })
}

/// Makes sure the written file is on disk and as private as the one it replaces.
pub(crate) fn settle(temporary: &Path, target: &Path) -> std::io::Result<u64> {
    let file = fs::OpenOptions::new().write(true).open(temporary)?;
    file.sync_all()?;
    // On Windows this would only copy the read-only mark, and a read-only
    // temporary file cannot be removed when the operation is cancelled.
    #[cfg(unix)]
    if let Ok(replaced) = fs::metadata(target) {
        let _ = file.set_permissions(replaced.permissions());
    }
    #[cfg(not(unix))]
    let _ = target;
    Ok(file.metadata()?.len())
}
