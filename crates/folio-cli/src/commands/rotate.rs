use crate::commands::common::{
    check_not_exists, clear_progress, map_tool_error, print_edit_progress, with_password_retry,
    PasswordArgs,
};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::{Args, ValueEnum};
use folio_cli::live::LiveWriter;
use folio_pdf::{parse_ranges, EditProgress, PdfProblem, ToolError, Turn};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum TurnArg {
    /// 90 degrees clockwise.
    Right,
    /// 180 degrees.
    Half,
    /// 90 degrees counter-clockwise.
    Left,
}

impl From<TurnArg> for Turn {
    fn from(value: TurnArg) -> Self {
        match value {
            TurnArg::Right => Turn::Right,
            TurnArg::Half => Turn::Half,
            TurnArg::Left => Turn::Left,
        }
    }
}

#[derive(Args)]
pub struct RotateArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Relative rotation to apply (`right`, `half`, or `left`).
    #[arg(long, value_enum)]
    pub turn: TurnArg,
    /// 1-based page ranges to rotate (default: all pages).
    #[arg(long, value_name = "RANGE")]
    pub pages: Option<String>,
    /// Output PDF file (must differ from input).
    #[arg(long, short)]
    pub output: PathBuf,
    /// Replace the output if it already exists.
    #[arg(long)]
    pub force: bool,
    #[command(flatten)]
    pub password: PasswordArgs,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct EditJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: RotateArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;
    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("rotate", vec![input_abs.clone()], 1);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        let ranges = parse_optional_pages(&args.input, pw, args.pages.as_deref())?;
        let on_progress = |progress: EditProgress| {
            live.job_progress("rotate", Vec::new(), Vec::new(), progress.done, progress.total);
            if show_progress {
                print_edit_progress("rotate", progress);
            }
        };
        folio_pdf::rotate(
            &args.input,
            pw,
            ranges.as_deref(),
            args.turn.into(),
            &args.output,
            args.force,
            on_progress,
            &AtomicBool::new(false),
        )
    });
    if show_progress {
        clear_progress();
    }

    let report = match result {
        Ok(report) => report,
        Err(err) => {
            let cli_err = map_tool_error(err);
            live.job_failed("rotate", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "rotate",
        vec![input_abs],
        vec![output_abs.clone()],
        report.pages,
        report.pages,
        None,
    );

    if args.json {
        print_json(&EditJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            "  rotated  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "           warning: the digital signature of {} is not valid in the rotated file",
                args.input.display()
            );
        }
    }
    Ok(())
}

pub fn parse_optional_pages(
    input: &std::path::Path,
    password: Option<&str>,
    spec: Option<&str>,
) -> Result<Option<Vec<folio_pdf::PageRange>>, ToolError> {
    let Some(spec) = spec else {
        return Ok(None);
    };
    let pages = inspect_page_count(input, password)?;
    Ok(Some(parse_ranges(spec, pages)?))
}

pub fn inspect_page_count(
    input: &std::path::Path,
    password: Option<&str>,
) -> Result<u32, ToolError> {
    let summary = folio_pdf::inspect_with(input, password);
    match (summary.pages, summary.problem) {
        (Some(p), None) => Ok(p),
        (_, Some(PdfProblem::Missing)) => Err(ToolError::Missing(input.to_path_buf())),
        (_, Some(PdfProblem::Encrypted)) => Err(ToolError::Encrypted(input.to_path_buf())),
        (_, Some(PdfProblem::WrongPassword)) => Err(ToolError::WrongPassword(input.to_path_buf())),
        (_, Some(PdfProblem::Unreadable(detail))) => Err(ToolError::Unreadable {
            path: input.to_path_buf(),
            detail,
        }),
        _ => Err(ToolError::Unreadable {
            path: input.to_path_buf(),
            detail: "could not determine page count".into(),
        }),
    }
}
