//! Shared CLI helpers for password input, `ToolError` mapping, and progress
//! rendering across the PDF tool commands.

use crate::commands::CliError;
use clap::Args;
use folio_pdf::{EditPhase, EditProgress, ToolError};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

/// Password input options shared by commands that open a PDF.
///
/// Passwords are never accepted as command-line arguments.
#[derive(Args, Default, Clone)]
pub struct PasswordArgs {
    /// Read the PDF password from standard input (first line).
    #[arg(long, conflicts_with = "password_file")]
    pub password_stdin: bool,
    /// Read the PDF password from a UTF-8 file (first line).
    #[arg(long, value_name = "PATH", conflicts_with = "password_stdin")]
    pub password_file: Option<PathBuf>,
}

impl PasswordArgs {
    /// Returns `true` if the user explicitly supplied a password source.
    pub fn is_provided(&self) -> bool {
        self.password_stdin || self.password_file.is_some()
    }

    /// Reads the optional password from `--password-stdin` or `--password-file`.
    pub fn read(&self) -> Result<Option<String>, CliError> {
        if self.password_stdin {
            return Ok(Some(read_line_from_stdin()?));
        }
        if let Some(ref path) = self.password_file {
            return Ok(Some(read_password_file(path)?));
        }
        Ok(None)
    }
}

/// Reads the first line of `path` as a UTF-8 password (stripping trailing CR/LF).
pub fn read_password_file(path: &Path) -> Result<String, CliError> {
    let raw = std::fs::read_to_string(path).map_err(|err| {
        CliError::new(
            "io_error",
            format!("cannot read password file {}: {err}", path.display()),
        )
    })?;
    Ok(first_line_trimmed(&raw))
}

/// Reads one line from stdin (stripping trailing CR/LF).
pub fn read_line_from_stdin() -> Result<String, CliError> {
    let mut line = String::new();
    let mut stdin = io::stdin().lock();
    stdin
        .read_line(&mut line)
        .map_err(|err| CliError::new("io_error", format!("failed to read password from stdin: {err}")))?;
    Ok(strip_line_ending(&line))
}

/// Reads two lines from stdin (used when `protect` receives both current and
/// new passwords via stdin).
pub fn read_two_lines_from_stdin() -> Result<(String, String), CliError> {
    let mut stdin = io::stdin().lock();
    let mut first = String::new();
    let mut second = String::new();
    stdin
        .read_line(&mut first)
        .map_err(|err| CliError::new("io_error", format!("failed to read current password from stdin: {err}")))?;
    let n = stdin
        .read_line(&mut second)
        .map_err(|err| CliError::new("io_error", format!("failed to read new password from stdin: {err}")))?;
    if n == 0 {
        return Err(CliError::new(
            "invalid_args",
            "expected two lines on stdin: current password on line 1, new password on line 2",
        ));
    }
    Ok((strip_line_ending(&first), strip_line_ending(&second)))
}

fn first_line_trimmed(text: &str) -> String {
    let line = text.split('\n').next().unwrap_or("");
    line.strip_suffix('\r').unwrap_or(line).to_string()
}

fn strip_line_ending(line: &str) -> String {
    line.trim_end_matches(['\r', '\n']).to_string()
}

/// Whether both stdin and stderr are attached to an interactive terminal.
pub fn can_prompt() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Prompts for a password on stderr with terminal echo disabled.
/// Never logs or echoes the password.
pub fn prompt_password(label: &str) -> Result<String, CliError> {
    if !can_prompt() {
        return Err(CliError::new(
            "encrypted",
            "password required (pass --password-stdin or --password-file)",
        ));
    }
    let mut stderr = io::stderr().lock();
    write!(stderr, "{label}")
        .and_then(|_| stderr.flush())
        .map_err(|err| CliError::new("io_error", format!("failed to write prompt: {err}")))?;
    drop(stderr);

    let result = read_hidden_line();
    let _ = writeln!(io::stderr());
    result
}

/// Runs `op` with `initial_password`. If it fails with `ToolError::Encrypted`
/// or `ToolError::Restricted` when no password was explicitly supplied AND we
/// are on an interactive terminal, prompts once with echo off and retries.
/// Without a terminal, fails immediately without ever hanging on a prompt.
pub fn with_password_retry<T>(
    initial_password: Option<String>,
    explicit_source: bool,
    mut op: impl FnMut(Option<&str>) -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    match op(initial_password.as_deref()) {
        Ok(val) => Ok(val),
        Err(err @ (ToolError::Encrypted(_) | ToolError::Restricted(_)))
            if !explicit_source && can_prompt() =>
        {
            let label = match &err {
                ToolError::Restricted(_) => "Owner password: ",
                _ => "Password: ",
            };
            let Ok(pw) = prompt_password(label) else {
                return Err(err);
            };
            op(Some(&pw))
        }
        Err(err) => Err(err),
    }
}

/// Maps every [`ToolError`] variant to a stable snake_case CLI error code.
pub fn map_tool_error(err: ToolError) -> CliError {
    let code = match &err {
        ToolError::Missing(_) => "not_found",
        ToolError::Encrypted(_) => "encrypted",
        ToolError::Restricted(_) => "restricted",
        ToolError::WrongPassword(_) => "wrong_password",
        ToolError::NotEncrypted(_) => "not_encrypted",
        ToolError::AlreadyProtected(_) => "already_protected",
        ToolError::WeakPassword(_) => "weak_password",
        ToolError::BadRanges(_) => "bad_ranges",
        ToolError::TooManyParts { .. } => "too_many_parts",
        ToolError::Unreadable { .. } => "unreadable",
        ToolError::OutputIsInput(_) => "output_is_input",
        ToolError::OutputExists(_) => "already_exists",
        ToolError::WriteFailed { .. } => "write_failed",
        ToolError::PageOutOfRange { .. } => "page_out_of_range",
        ToolError::UnsupportedText { .. } => "unsupported_text",
        ToolError::InvalidImage(_) => "invalid_image",
        ToolError::InvalidOptions(_) => "invalid_options",
        ToolError::Cancelled => "cancelled",
        ToolError::Internal(_) => "internal",
    };
    CliError::new(code, err.to_string())
}

/// Whether the CLI is running inside an AI agent session (`FOLIO_AGENT` set to
/// a truthy value, e.g. `1`).
pub fn is_agent_session() -> bool {
    std::env::var("FOLIO_AGENT").ok().is_some_and(|v| {
        let trimmed = v.trim();
        !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
    })
}

/// Checks `!force && output.symlink_metadata().is_ok()` up front before doing work.
pub fn check_not_exists(output: &Path, force: bool) -> Result<(), CliError> {
    if !force && output.symlink_metadata().is_ok() {
        return Err(CliError::new(
            "already_exists",
            format!("{} already exists (pass --force to replace it)", output.display()),
        ));
    }
    Ok(())
}

/// Prints a transient progress line on stderr when interactive and not `--json`.
pub fn print_edit_progress(verb: &str, progress: EditProgress) {
    let _ = match progress.phase {
        EditPhase::Processing => {
            write!(io::stderr(), "\r {verb:>7}  {}/{}", progress.done, progress.total)
        }
        EditPhase::Saving => write!(io::stderr(), "\r\x1b[K  saving"),
    };
}

/// Clears any transient progress line on stderr.
pub fn clear_progress() {
    eprint!("\r\x1b[K");
}

#[cfg(unix)]
fn read_hidden_line() -> Result<String, CliError> {
    use std::process::{Command, Stdio};

    struct EchoGuard;
    impl Drop for EchoGuard {
        fn drop(&mut self) {
            let _ = Command::new("stty")
                .arg("echo")
                .stdin(Stdio::inherit())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    let status = Command::new("stty")
        .arg("-echo")
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| CliError::new("io_error", format!("failed to disable terminal echo: {err}")))?;
    if !status.success() {
        return Err(CliError::new("io_error", "failed to disable terminal echo"));
    }
    let _guard = EchoGuard;
    read_line_from_stdin()
}

#[cfg(windows)]
fn read_hidden_line() -> Result<String, CliError> {
    const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6; // -10i32 as u32
    const ENABLE_ECHO_INPUT: u32 = 0x0004;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(nStdHandle: u32) -> *mut std::ffi::c_void;
        fn GetConsoleMode(hConsoleHandle: *mut std::ffi::c_void, lpMode: *mut u32) -> i32;
        fn SetConsoleMode(hConsoleHandle: *mut std::ffi::c_void, dwMode: u32) -> i32;
    }

    struct ConsoleGuard {
        handle: *mut std::ffi::c_void,
        mode: u32,
    }
    impl Drop for ConsoleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = SetConsoleMode(self.handle, self.mode);
            }
        }
    }

    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut mode: u32 = 0;
    if handle.is_null() || unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
        return Err(CliError::new("io_error", "failed to read Windows console mode"));
    }
    if unsafe { SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) } == 0 {
        return Err(CliError::new("io_error", "failed to disable Windows console echo"));
    }
    let _guard = ConsoleGuard { handle, mode };
    read_line_from_stdin()
}

#[cfg(not(any(unix, windows)))]
fn read_hidden_line() -> Result<String, CliError> {
    Err(CliError::new(
        "io_error",
        "hidden password prompt is not supported on this platform; use --password-stdin or --password-file",
    ))
}
