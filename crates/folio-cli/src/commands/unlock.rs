use crate::commands::common::{
    check_not_exists, map_tool_error, with_password_retry, PasswordArgs,
};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::Args;
use folio_cli::live::LiveWriter;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
pub struct UnlockArgs {
    /// Encrypted PDF file.
    pub input: PathBuf,
    /// Unlocked PDF file to create (must differ from input).
    #[arg(long, short)]
    pub output: PathBuf,
    #[command(flatten)]
    pub password: PasswordArgs,
    /// Replace the output if it already exists.
    #[arg(long)]
    pub force: bool,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct UnlockJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: UnlockArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;
    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("unlock", vec![input_abs.clone()], 1);

    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        folio_pdf::unlock(
            &args.input,
            pw,
            &args.output,
            args.force,
            &AtomicBool::new(false),
        )
    });

    let report = match result {
        Ok(report) => report,
        Err(err) => {
            let cli_err = map_tool_error(err);
            live.job_failed("unlock", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "unlock",
        vec![input_abs],
        vec![output_abs.clone()],
        1,
        1,
        None,
    );

    if args.json {
        print_json(&UnlockJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            " unlocked  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "           warning: the digital signature of {} is not valid in the unlocked file",
                args.input.display()
            );
        }
    }
    Ok(())
}
