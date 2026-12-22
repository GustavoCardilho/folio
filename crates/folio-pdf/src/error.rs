//! Errors shared by the PDF tools ([`split`], [`protect`], [`unlock`], [`PdfView`]).
//!
//! Passwords are never stored in any error variant or formatted into error
//! messages.

use std::path::{Path, PathBuf};

use crate::io::IoError;
use crate::ranges::RangeError;
use crate::source::PdfProblem;

/// Error returned by [`crate::split`], [`crate::protect`], [`crate::unlock`],
/// and [`crate::PdfView`].
///
/// Passwords are never included in any variant or its `Display` output.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    /// The input file does not exist.
    #[error("file does not exist: {}", .0.display())]
    Missing(PathBuf),
    /// The input PDF requires a password and none was supplied.
    #[error("{} needs a password", .0.display())]
    Encrypted(PathBuf),
    /// The input PDF opens without a user password, but removing its owner
    /// restrictions requires the owner password.
    #[error("{} has owner restrictions and needs the owner password", .0.display())]
    Restricted(PathBuf),
    /// The supplied password did not unlock the PDF.
    #[error("wrong password for {}", .0.display())]
    WrongPassword(PathBuf),
    /// `unlock` was called on a PDF that is not encrypted.
    #[error("{} is not encrypted", .0.display())]
    NotEncrypted(PathBuf),
    /// `protect` was called on a password-protected PDF without its current password.
    #[error("{} is already password-protected", .0.display())]
    AlreadyProtected(PathBuf),
    /// The requested new password does not meet requirements.
    #[error("invalid password: {0}")]
    WeakPassword(String),
    /// Invalid page range specification.
    #[error("{0}")]
    BadRanges(#[from] RangeError),
    /// A split plan would create more files than allowed.
    #[error("split would create {count} files (maximum is {max})")]
    TooManyParts { count: usize, max: usize },
    /// The input cannot be read as a valid PDF with pages.
    #[error("cannot read {}: {detail}", path.display())]
    Unreadable { path: PathBuf, detail: String },
    /// An output path resolves to the input file itself.
    #[error("the output is also the input: {}", .0.display())]
    OutputIsInput(PathBuf),
    /// An output path already exists and `replace` was `false`.
    #[error("output already exists: {}", .0.display())]
    OutputExists(PathBuf),
    /// Writing or placing an output file failed.
    #[error("cannot write {}: {detail}", path.display())]
    WriteFailed { path: PathBuf, detail: String },
    /// Requested 1-based page number is outside `1..=pages`.
    #[error("page {page} is out of range (document has {pages} pages)")]
    PageOutOfRange { page: u32, pages: u32 },
    /// Stamp text contains characters not supported by the Latin stamp font.
    #[error("unsupported characters in stamp text: {chars}")]
    UnsupportedText { chars: String },
    /// Watermark image is missing, too large, corrupted, or not PNG/JPEG.
    #[error("invalid watermark image: {0}")]
    InvalidImage(String),
    /// Invalid tool configuration (such as an empty page list or out-of-range opacity).
    #[error("invalid options: {0}")]
    InvalidOptions(String),
    /// The caller set the cancellation flag.
    #[error("cancelled")]
    Cancelled,
    /// Unexpected internal or backend error.
    #[error("internal error: {0}")]
    Internal(String),
}

impl ToolError {
    pub(crate) fn from_problem(path: &Path, problem: PdfProblem) -> Self {
        let path = path.to_path_buf();
        match problem {
            PdfProblem::Missing => Self::Missing(path),
            PdfProblem::Encrypted => Self::Encrypted(path),
            PdfProblem::WrongPassword => Self::WrongPassword(path),
            PdfProblem::Unreadable(detail) => Self::Unreadable { path, detail },
        }
    }

    pub(crate) fn write_failed(path: &Path, err: impl ToString) -> Self {
        Self::WriteFailed { path: path.to_path_buf(), detail: err.to_string() }
    }

    pub(crate) fn from_io(err: IoError) -> Self {
        match err {
            IoError::Cancelled => Self::Cancelled,
            IoError::OutputIsInput(path) => Self::OutputIsInput(path),
            IoError::OutputExists(path) => Self::OutputExists(path),
            IoError::Unreadable { path, detail } => Self::Unreadable { path, detail },
            IoError::WriteFailed { path, detail } => Self::WriteFailed { path, detail },
        }
    }
}
