use crate::commands::common::{
    can_prompt, check_not_exists, map_tool_error, prompt_password, read_line_from_stdin,
    read_password_file, read_two_lines_from_stdin,
};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::Args;
use folio_cli::live::LiveWriter;
use folio_pdf::EncryptionState;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
pub struct ProtectArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Protected PDF file to create (must differ from input).
    #[arg(long, short)]
    pub output: PathBuf,
    /// Read the new password from standard input (line 1, or line 2 when
    /// --current-password-stdin is also set).
    #[arg(long, conflicts_with = "password_file")]
    pub password_stdin: bool,
    /// Read the new password from a UTF-8 file (first line).
    #[arg(long, value_name = "PATH", conflicts_with = "password_stdin")]
    pub password_file: Option<PathBuf>,
    /// Read the current password of an already-locked PDF from standard input
    /// (line 1; if --password-stdin is also set, line 2 is the new password).
    #[arg(long, conflicts_with = "current_password_file")]
    pub current_password_stdin: bool,
    /// Read the current password of an already-locked PDF from a UTF-8 file (first line).
    #[arg(long, value_name = "PATH", conflicts_with = "current_password_stdin")]
    pub current_password_file: Option<PathBuf>,
    /// Replace the output if it already exists.
    #[arg(long)]
    pub force: bool,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct ProtectJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: ProtectArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;

    let info = folio_pdf::info(&args.input, None).map_err(map_tool_error)?;
    let (current_password, new_password) = resolve_passwords(&args, info.encryption)?;

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("protect", vec![input_abs.clone()], 1);

    let result = folio_pdf::protect(
        &args.input,
        current_password.as_deref(),
        &new_password,
        &args.output,
        args.force,
        &AtomicBool::new(false),
    );

    let report = match result {
        Ok(report) => report,
        Err(err) => {
            let cli_err = map_tool_error(err);
            live.job_failed("protect", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "protect",
        vec![input_abs],
        vec![output_abs.clone()],
        1,
        1,
        None,
    );

    if args.json {
        print_json(&ProtectJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            " protected  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "            warning: the digital signature of {} is not valid in the protected file",
                args.input.display()
            );
        }
    }
    Ok(())
}

fn resolve_passwords(
    args: &ProtectArgs,
    encryption: EncryptionState,
) -> Result<(Option<String>, String), CliError> {
    if args.current_password_stdin && args.password_stdin {
        let (cur, new_pw) = read_two_lines_from_stdin()?;
        return Ok((Some(cur), new_pw));
    }

    let current = if args.current_password_stdin {
        Some(read_line_from_stdin()?)
    } else if let Some(ref path) = args.current_password_file {
        Some(read_password_file(path)?)
    } else if encryption == EncryptionState::Locked {
        if can_prompt() {
            Some(prompt_password("Current password: ")?)
        } else {
            return Err(CliError::new(
                "encrypted",
                format!(
                    "{} is already locked (pass --current-password-stdin or --current-password-file)",
                    args.input.display()
                ),
            ));
        }
    } else {
        None
    };

    let new_pw = if args.password_stdin {
        read_line_from_stdin()?
    } else if let Some(ref path) = args.password_file {
        read_password_file(path)?
    } else if can_prompt() {
        let first = prompt_password("New password: ")?;
        let confirm = prompt_password("Confirm password: ")?;
        if first != confirm {
            return Err(CliError::new("invalid_args", "passwords do not match"));
        }
        first
    } else {
        return Err(CliError::new(
            "invalid_args",
            "new password required (pass --password-stdin or --password-file)",
        ));
    };

    Ok((current, new_pw))
}
