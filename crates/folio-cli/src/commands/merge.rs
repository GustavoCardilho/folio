use crate::commands::{abs_path_string, print_json, resolve_cli_inputs, CliError};
use clap::Args;
use folio_cli::inputs;
use folio_cli::live::LiveWriter;
use folio_pdf::{MergeError, MergePhase, MergeProgress};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
pub struct MergeArgs {
    /// PDF files, or folders whose PDFs are added in natural order.
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,
    /// The PDF to create.
    #[arg(long, short)]
    pub output: PathBuf,
    /// Replace the output if it already exists.
    #[arg(long)]
    pub force: bool,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct MergeJsonOutput {
    ok: bool,
    output: String,
    files: usize,
    pages: usize,
    bytes: u64,
    signed_inputs: Vec<String>,
}

pub fn run(args: MergeArgs) -> Result<(), CliError> {
    let mut files = Vec::new();
    for input in &args.inputs {
        // One argument at a time: sorting is only for what is inside a folder.
        let mut found = resolve_cli_inputs(input)?;
        found.sort_by(|a, b| inputs::natural_cmp(a, b));
        files.append(&mut found);
    }
    // A dangling link counts as existing: do not write through it unasked.
    if !args.force && args.output.symlink_metadata().is_ok() {
        return Err(CliError::new(
            "already_exists",
            format!("{} already exists (pass --force to replace it)", args.output.display()),
        ));
    }

    let input_strings: Vec<String> = files.iter().map(|p| abs_path_string(p)).collect();
    let total = files.len();
    let live = LiveWriter::new();
    live.job_started("merge", input_strings.clone(), total);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let on_progress = |progress: MergeProgress| {
        live.job_progress("merge", Vec::new(), Vec::new(), progress.done, progress.total);
        if show_progress {
            let _ = match progress.phase {
                MergePhase::Reading => {
                    write!(std::io::stderr(), "\r reading  {}/{}", progress.done, progress.total)
                }
                MergePhase::Saving => write!(std::io::stderr(), "\r\x1b[K  saving"),
            };
        }
    };
    let result = folio_pdf::merge(
        &files,
        &args.output,
        args.force,
        on_progress,
        &AtomicBool::new(false),
    );
    if show_progress {
        eprint!("\r\x1b[K");
    }

    let report = match result {
        Ok(report) => report,
        Err(err) => {
            let cli_err = map_merge_error(err);
            live.job_failed("merge", input_strings, Vec::new(), 0, total, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "merge",
        input_strings,
        vec![output_abs.clone()],
        report.files,
        report.files,
        None,
    );

    if args.json {
        print_json(&MergeJsonOutput {
            ok: true,
            output: output_abs,
            files: report.files,
            pages: report.pages,
            bytes: report.bytes,
            signed_inputs: report
                .signed_inputs
                .iter()
                .map(|p| abs_path_string(p))
                .collect(),
        })?;
    } else {
        println!(
            "  merged  {} file(s), {} page(s) -> {}",
            report.files,
            report.pages,
            report.output.display()
        );
        for input in &report.signed_inputs {
            eprintln!(
                "          warning: the digital signature of {} is not valid in the merged file",
                input.display()
            );
        }
    }
    Ok(())
}

fn map_merge_error(err: MergeError) -> CliError {
    let code = match &err {
        MergeError::NoInputs => "no_inputs",
        MergeError::Missing(_) => "not_found",
        MergeError::Encrypted(_) => "encrypted",
        MergeError::Unreadable { .. } => "unreadable",
        MergeError::OutputIsInput(_) => "output_is_input",
        MergeError::WriteFailed { .. } => "write_failed",
        MergeError::Cancelled => "cancelled",
        MergeError::Internal(_) => "internal",
    };
    CliError::new(code, err.to_string())
}
