//! Encrypting (AES-256) and unlocking PDFs with atomic replacement and
//! pre-commit verification.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use mupdf::pdf::{Encryption, PdfWriteOptions};

use crate::error::ToolError;
use crate::io;
use crate::source::{self, PdfProblem};

/// Minimum number of Unicode characters accepted for a new password.
pub const MIN_PASSWORD_CHARS: usize = 4;

/// Maximum UTF-8 byte length accepted for a new password (ISO 32000-2 AES-256
/// and MuPDF's password buffer limit).
pub const MAX_PASSWORD_BYTES: usize = 127;

/// Summary returned by [`protect`] and [`unlock`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityReport {
    pub output: PathBuf,
    pub pages: usize,
    pub bytes: u64,
}

/// Encrypts `input` with AES-256 using `new_password` as both the user and
/// owner password, writing the result atomically to `output`.
///
/// - If `input` already requires a password, pass `current_password: Some(...)`
///   to re-encrypt it with `new_password`; passing `None` returns
///   [`ToolError::AlreadyProtected`].
/// - `new_password` must be at least [`MIN_PASSWORD_CHARS`] characters, at most
///   [`MAX_PASSWORD_BYTES`] UTF-8 bytes, and must not contain NUL bytes.
/// - `output` must not resolve to `input`.
/// - The written temporary file is verified to require `new_password` and to
///   open with it before moving into `output`.
/// - Passwords are never included in returned errors.
pub fn protect(
    input: &Path,
    current_password: Option<&str>,
    new_password: &str,
    output: &Path,
    replace: bool,
    cancel: &AtomicBool,
) -> Result<SecurityReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run_protect(input, current_password, new_password, output, replace, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

/// Removes encryption from `input`, writing an unencrypted copy atomically to
/// `output`.
///
/// - Returns [`ToolError::NotEncrypted`] when `input` is not encrypted.
/// - Returns [`ToolError::Encrypted`] when `input` requires a password and
///   `password` is `None`.
/// - Returns [`ToolError::WrongPassword`] when `password` does not unlock
///   `input`.
/// - `output` must not resolve to `input`.
/// - The written temporary file is verified to open without a password before
///   moving into `output`.
/// - Passwords are never included in returned errors.
pub fn unlock(
    input: &Path,
    password: Option<&str>,
    output: &Path,
    replace: bool,
    cancel: &AtomicBool,
) -> Result<SecurityReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| run_unlock(input, password, output, replace, cancel)))
        .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

fn run_protect(
    input: &Path,
    current_password: Option<&str>,
    new_password: &str,
    output: &Path,
    replace: bool,
    cancel: &AtomicBool,
) -> Result<SecurityReport, ToolError> {
    stop_if(cancel)?;
    validate_new_password(new_password)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;

    let input_slice = [input.to_path_buf()];
    io::check_output(&input_slice, output, cancel).map_err(ToolError::from_io)?;
    if !replace && output.symlink_metadata().is_ok() {
        return Err(ToolError::OutputExists(output.to_path_buf()));
    }
    let target = io::resolve_target(output);

    let source = match source::open(input, current_password) {
        Ok(source) => source,
        Err(PdfProblem::Encrypted) if current_password.is_none() => {
            return Err(ToolError::AlreadyProtected(input.to_path_buf()));
        }
        Err(problem) => return Err(ToolError::from_problem(input, problem)),
    };
    let pages = source.pages;

    stop_if(cancel)?;
    let temporary = io::temporary_file(&target, output, "protect").map_err(ToolError::from_io)?;

    let options = aes256_options(new_password)?;
    io::save_with_options(&source.doc, &temporary, options)
        .map_err(|err| ToolError::write_failed(output, err))?;
    drop(source);

    stop_if(cancel)?;
    verify_protected(&temporary, new_password, pages)?;

    let bytes = io::settle(&temporary, &target).map_err(|err| ToolError::write_failed(output, err))?;
    stop_if(cancel)?;
    io::persist_checked(temporary, &target, output, replace).map_err(ToolError::from_io)?;

    Ok(SecurityReport { output: output.to_path_buf(), pages: pages as usize, bytes })
}

fn run_unlock(
    input: &Path,
    password: Option<&str>,
    output: &Path,
    replace: bool,
    cancel: &AtomicBool,
) -> Result<SecurityReport, ToolError> {
    stop_if(cancel)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;

    let input_slice = [input.to_path_buf()];
    io::check_output(&input_slice, output, cancel).map_err(ToolError::from_io)?;
    if !replace && output.symlink_metadata().is_ok() {
        return Err(ToolError::OutputExists(output.to_path_buf()));
    }
    let target = io::resolve_target(output);

    let source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;
    if !source.encrypted {
        return Err(ToolError::NotEncrypted(input.to_path_buf()));
    }
    let pages = source.pages;

    stop_if(cancel)?;
    let temporary = io::temporary_file(&target, output, "unlock").map_err(ToolError::from_io)?;

    let mut options = PdfWriteOptions::default();
    options.set_encryption(Encryption::None);
    io::save_with_options(&source.doc, &temporary, options)
        .map_err(|err| ToolError::write_failed(output, err))?;
    drop(source);

    stop_if(cancel)?;
    verify_unlocked(&temporary, pages)?;

    let bytes = io::settle(&temporary, &target).map_err(|err| ToolError::write_failed(output, err))?;
    stop_if(cancel)?;
    io::persist_checked(temporary, &target, output, replace).map_err(ToolError::from_io)?;

    Ok(SecurityReport { output: output.to_path_buf(), pages: pages as usize, bytes })
}

fn validate_new_password(password: &str) -> Result<(), ToolError> {
    if password.contains('\0') {
        return Err(ToolError::WeakPassword("password cannot contain null bytes".into()));
    }
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(ToolError::WeakPassword(format!(
            "password must be at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(ToolError::WeakPassword(format!(
            "password must be at most {MAX_PASSWORD_BYTES} bytes in UTF-8"
        )));
    }
    Ok(())
}

/// Builds AES-256 [`PdfWriteOptions`] using `password` for both user and owner.
///
/// Validates buffer bounds (never panics and never includes the password in errors).
pub(crate) fn aes256_options(password: &str) -> Result<PdfWriteOptions, ToolError> {
    if password.contains('\0') {
        return Err(ToolError::WeakPassword("password cannot contain null bytes".into()));
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(ToolError::WeakPassword(format!(
            "password must be at most {MAX_PASSWORD_BYTES} bytes in UTF-8"
        )));
    }
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_user_password(password)
        .set_owner_password(password);
    Ok(options)
}

/// Saves `doc` to `temporary`, re-encrypting with AES-256 and verifying the
/// written file whenever `reencrypt_password` is `Some`.
pub(crate) fn save_preserving_protection(
    doc: &mupdf::pdf::PdfDocument,
    temporary: &Path,
    output: &Path,
    expected_pages: u32,
    reencrypt_password: Option<&str>,
) -> Result<(), ToolError> {
    match reencrypt_password {
        Some(pw) => {
            let options = aes256_options(pw)?;
            io::save_with_options(doc, temporary, options)
                .map_err(|err| ToolError::write_failed(output, err))?;
            verify_protected(temporary, pw, expected_pages)
        }
        None => io::save(doc, temporary).map_err(|err| ToolError::write_failed(output, err)),
    }
}

pub(crate) fn verify_protected(path: &Path, password: &str, expected_pages: u32) -> Result<(), ToolError> {
    let mut doc = source::open_raw(path)
        .map_err(|_| ToolError::Internal("protected PDF could not be reopened".into()))?;
    let needs_password = doc
        .needs_password()
        .map_err(|err| ToolError::Internal(format!("verification failed: {err}")))?;
    if !needs_password {
        return Err(ToolError::Internal("protected PDF does not require a password".into()));
    }
    if doc.authenticate("").unwrap_or(false) {
        return Err(ToolError::Internal("protected PDF opened without a password".into()));
    }
    let unlocked = doc
        .authenticate(password)
        .map_err(|_| ToolError::Internal("protected PDF rejected the new password".into()))?;
    if !unlocked {
        return Err(ToolError::Internal("protected PDF rejected the new password".into()));
    }
    let count = doc
        .page_count()
        .map_err(|err| ToolError::Internal(format!("verification failed: {err}")))?;
    if u32::try_from(count).ok() != Some(expected_pages) {
        return Err(ToolError::Internal("protected PDF page count mismatch".into()));
    }
    Ok(())
}

fn verify_unlocked(path: &Path, expected_pages: u32) -> Result<(), ToolError> {
    let doc = source::open_raw(path)
        .map_err(|_| ToolError::Internal("unlocked PDF could not be reopened".into()))?;
    let needs_password = doc
        .needs_password()
        .map_err(|err| ToolError::Internal(format!("verification failed: {err}")))?;
    if needs_password {
        return Err(ToolError::Internal("unlocked PDF still requires a password".into()));
    }
    let has_encrypt = doc
        .trailer()
        .ok()
        .and_then(|trailer| trailer.get_dict("Encrypt").ok().flatten())
        .is_some_and(|encrypt| !encrypt.is_null().unwrap_or(true));
    if has_encrypt {
        return Err(ToolError::Internal("unlocked PDF still has an encryption dictionary".into()));
    }
    let count = doc
        .page_count()
        .map_err(|err| ToolError::Internal(format!("verification failed: {err}")))?;
    if u32::try_from(count).ok() != Some(expected_pages) {
        return Err(ToolError::Internal("unlocked PDF page count mismatch".into()));
    }
    Ok(())
}

fn stop_if(cancel: &AtomicBool) -> Result<(), ToolError> {
    if io::is_cancelled(cancel) { Err(ToolError::Cancelled) } else { Ok(()) }
}
