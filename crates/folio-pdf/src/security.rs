//! Encrypting (AES-256) and unlocking PDFs with atomic replacement and
//! pre-commit verification.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions, Permission};

use crate::error::ToolError;
use crate::forms;
use crate::io;
use crate::source::{self, PdfProblem, Source};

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
    /// Whether the input had a digital signature, which does not remain valid
    /// after rewriting the PDF.
    pub signed_input: bool,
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
/// - Returns [`ToolError::Encrypted`] when `input` requires a user password and
///   `password` is `None`.
/// - Returns [`ToolError::Restricted`] when `input` opens without a user
///   password but has owner restrictions and `password` is `None`.
/// - Returns [`ToolError::WrongPassword`] when `password` does not unlock
///   `input` (or does not match the owner password on a restricted PDF).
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
    let signed_input = forms::has_digital_signature(&source.doc, pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

    stop_if(cancel)?;
    let temporary = io::temporary_file(&target, output, "protect").map_err(ToolError::from_io)?;

    pad_empty_streams(&source.doc);
    let options = aes256_options(new_password)?;
    io::save_with_options(&source.doc, &temporary, options)
        .map_err(|err| ToolError::write_failed(output, err))?;
    drop(source);

    stop_if(cancel)?;
    verify_protected(&temporary, new_password, pages)?;

    let bytes = io::settle(&temporary, &target).map_err(|err| ToolError::write_failed(output, err))?;
    stop_if(cancel)?;
    io::persist_checked(temporary, &target, output, replace).map_err(ToolError::from_io)?;

    Ok(SecurityReport { output: output.to_path_buf(), pages: pages as usize, bytes, signed_input })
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
    if source.restricted {
        match password {
            None => return Err(ToolError::Restricted(input.to_path_buf())),
            // On an owner-restricted PDF (empty user password), an empty or
            // SASLprep-empty password only matches the empty user password, not
            // the owner password.
            Some(pw) if pw.is_empty() || is_ignorable_only(pw) => {
                return Err(ToolError::WrongPassword(input.to_path_buf()));
            }
            Some(_) => {}
        }
    }
    let pages = source.pages;
    let signed_input = forms::has_digital_signature(&source.doc, pages)
        .map_err(|err| ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() })?;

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

    Ok(SecurityReport { output: output.to_path_buf(), pages: pages as usize, bytes, signed_input })
}

/// Characters stripped to nothing by SASLprep (RFC 4013 / RFC 3454 B.1), which
/// could otherwise collapse to an empty string and match an empty user password.
fn is_ignorable_only(text: &str) -> bool {
    text.chars().all(|ch| {
        matches!(
            ch,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{1806}'
                | '\u{180B}'..='\u{180D}'
                | '\u{200B}'..='\u{200D}'
                | '\u{2060}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
        )
    })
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

/// How a result is protected, so that no tool but [`unlock`] takes it away.
pub(crate) enum Protection<'a> {
    /// As the document being saved is.
    AsIs,
    /// The password that opened the source also opens the result.
    Password(&'a str),
    /// Opens without a password, with the restrictions of the source.
    Restrictions { permissions: u32, owner: String },
}

impl<'a> Protection<'a> {
    /// For a source that is changed and saved: it keeps its own restrictions.
    pub fn of_edited(source: &Source, password: Option<&'a str>) -> Self {
        match password {
            Some(password) if source.locked => Self::Password(password),
            _ => Self::AsIs,
        }
    }

    /// For pages copied from `source` into a new document.
    pub fn of_rebuilt(source: &Source, password: Option<&'a str>) -> Result<Self, ToolError> {
        if source.locked || !source.encrypted {
            return Ok(Self::of_edited(source, password));
        }
        let permissions = restrictions(&source.doc)
            .ok_or_else(|| ToolError::Internal("the restrictions of the PDF could not be read".into()))?;
        // The owner password is only known when it was used to open the source.
        let owner = match password {
            Some(password) if !is_ignorable_only(password) => password.to_string(),
            _ => random_password(),
        };
        Ok(Self::Restrictions { permissions, owner })
    }
}

/// What `doc` allows without its owner password. Read from the file: MuPDF
/// says that everything is allowed once the owner password was given.
fn restrictions(doc: &PdfDocument) -> Option<u32> {
    let encrypt = doc.trailer().ok()?.get_dict("Encrypt").ok()??;
    let bits = encrypt.get_dict("P").ok()??.as_int().ok()?;
    Some(Permission::from_bits_truncate(bits as u32).bits())
}

/// 256 bits that nobody is told, from the seed the system gives to hash maps.
fn random_password() -> String {
    use std::hash::{BuildHasher, RandomState};
    (0..4u8).map(|part| format!("{:016x}", RandomState::new().hash_one(part))).collect()
}

/// Saves `doc` to `temporary` with `protection`, verifying what was encrypted.
pub(crate) fn save_protected(
    doc: &PdfDocument,
    temporary: &Path,
    output: &Path,
    expected_pages: u32,
    protection: &Protection<'_>,
) -> Result<(), ToolError> {
    let write_failed = |err: mupdf::Error| ToolError::write_failed(output, err);
    match protection {
        Protection::AsIs => {
            if restrictions(doc).is_some() {
                pad_empty_streams(doc);
            }
            io::save(doc, temporary).map_err(write_failed)
        }
        Protection::Password(password) => {
            pad_empty_streams(doc);
            io::save_with_options(doc, temporary, aes256_options(password)?).map_err(write_failed)?;
            verify_protected(temporary, password, expected_pages)
        }
        Protection::Restrictions { permissions, owner } => {
            pad_empty_streams(doc);
            let mut options = aes256_options(owner)?;
            options.set_user_password("").set_permissions(Permission::from_bits_truncate(*permissions));
            io::save_with_options(doc, temporary, options).map_err(write_failed)?;
            verify_restricted(temporary, *permissions, expected_pages)
        }
    }
}

fn verify_restricted(path: &Path, permissions: u32, expected_pages: u32) -> Result<(), ToolError> {
    let wrong = |what: &str| ToolError::Internal(format!("restricted PDF {what}"));
    let source = source::open(path, None).map_err(|_| wrong("could not be reopened"))?;
    if !source.restricted || restrictions(&source.doc) != Some(permissions) {
        return Err(wrong("lost its restrictions"));
    }
    if source.pages != expected_pages {
        return Err(wrong("page count mismatch"));
    }
    Ok(())
}

/// Workaround for an upstream MuPDF AES-256 bug: `pdf_encrypted_len` returns 32
/// for a 0-byte stream while `pdf_encrypt_data` writes 0 bytes, leaving a
/// corrupted `/Length 32` empty stream. A single space is as empty to a page or
/// a drawing, and has a length that is written right.
fn pad_empty_streams(doc: &PdfDocument) {
    let count = doc.count_objects().ok().and_then(|count| i32::try_from(count).ok()).unwrap_or(0);
    for num in 1..count {
        let Ok(mut object) = doc.new_indirect(num, 0) else { continue };
        if !object.is_stream().unwrap_or(false) {
            continue;
        }
        // Reading only those that say they are empty keeps big files fast.
        let length = object.get_dict("Length").ok().flatten().and_then(|length| length.as_int().ok());
        if length.unwrap_or(0) <= 0 && object.read_raw_stream().is_ok_and(|raw| raw.is_empty()) {
            let _ = object.write_stream_string(" ");
        }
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
