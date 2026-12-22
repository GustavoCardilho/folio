use crate::commands::common::{
    clear_progress, map_tool_error, with_password_retry, PasswordArgs,
};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::{ArgGroup, Args};
use folio_cli::live::LiveWriter;
use folio_pdf::{
    parse_ranges, PdfProblem, SplitPhase, SplitPlan, SplitProgress, ToolError,
};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
#[command(group(
    ArgGroup::new("mode")
        .required(true)
        .args(["ranges", "every", "each_page", "extract"])
))]
pub struct SplitArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Create one PDF per 1-based range (e.g. "1-3, 5, 8-").
    #[arg(long, value_name = "SPEC")]
    pub ranges: Option<String>,
    /// Split into consecutive chunks of N pages.
    #[arg(long, value_name = "N")]
    pub every: Option<u32>,
    /// Create one PDF per page.
    #[arg(long)]
    pub each_page: bool,
    /// Extract selected 1-based ranges into a single PDF (e.g. "1-3, 5").
    #[arg(long, value_name = "SPEC")]
    pub extract: Option<String>,
    /// Destination directory for the created PDF(s).
    #[arg(long, short)]
    pub output: PathBuf,
    /// Replace existing files in the destination directory.
    #[arg(long)]
    pub force: bool,
    #[command(flatten)]
    pub password: PasswordArgs,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct SplitPartJson {
    output: String,
    pages: usize,
    bytes: u64,
    ranges: Vec<String>,
}

#[derive(Serialize)]
struct SplitJsonOutput {
    ok: bool,
    parts: Vec<SplitPartJson>,
    total_pages: usize,
    total_bytes: u64,
    signed_input: bool,
}

pub fn run(args: SplitArgs) -> Result<(), CliError> {
    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("split", vec![input_abs.clone()], 1);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        let plan = build_plan(&args, pw)?;
        let on_progress = |progress: SplitProgress| {
            live.job_progress("split", Vec::new(), Vec::new(), progress.done, progress.total);
            if show_progress {
                let _ = match progress.phase {
                    SplitPhase::Writing => write!(
                        std::io::stderr(),
                        "\r writing  {}/{}",
                        progress.done,
                        progress.total
                    ),
                    SplitPhase::Finalizing => write!(std::io::stderr(), "\r\x1b[K  saving"),
                };
            }
        };
        folio_pdf::split(
            &args.input,
            pw,
            &plan,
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
            live.job_failed("split", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let outputs: Vec<String> = report
        .parts
        .iter()
        .map(|p| abs_path_string(&p.output))
        .collect();
    let total = report.parts.len();
    live.job_done("split", vec![input_abs], outputs, total, total, None);

    if args.json {
        let parts = report
            .parts
            .iter()
            .map(|p| SplitPartJson {
                output: abs_path_string(&p.output),
                pages: p.pages,
                bytes: p.bytes,
                ranges: p.ranges.iter().map(ToString::to_string).collect(),
            })
            .collect();
        print_json(&SplitJsonOutput {
            ok: true,
            parts,
            total_pages: report.total_pages,
            total_bytes: report.total_bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            "   split  {} file(s), {} page(s) -> {}",
            report.parts.len(),
            report.total_pages,
            args.output.display()
        );
        for part in &report.parts {
            println!("          {} ({} page(s))", part.output.display(), part.pages);
        }
        if report.signed_input {
            eprintln!(
                "          warning: the digital signature of {} is not valid in the split file(s)",
                args.input.display()
            );
        }
    }
    Ok(())
}

fn build_plan(args: &SplitArgs, password: Option<&str>) -> Result<SplitPlan, ToolError> {
    if args.each_page {
        return Ok(SplitPlan::EachPage);
    }
    if let Some(n) = args.every {
        return Ok(SplitPlan::Every(n));
    }
    let summary = folio_pdf::inspect_with(&args.input, password);
    let pages = match (summary.pages, summary.problem) {
        (Some(p), None) => p,
        (_, Some(PdfProblem::Missing)) => return Err(ToolError::Missing(args.input.clone())),
        (_, Some(PdfProblem::Encrypted)) => return Err(ToolError::Encrypted(args.input.clone())),
        (_, Some(PdfProblem::WrongPassword)) => {
            return Err(ToolError::WrongPassword(args.input.clone()));
        }
        (_, Some(PdfProblem::Unreadable(detail))) => {
            return Err(ToolError::Unreadable {
                path: args.input.clone(),
                detail,
            });
        }
        _ => {
            return Err(ToolError::Unreadable {
                path: args.input.clone(),
                detail: "could not determine page count".into(),
            });
        }
    };
    if let Some(ref spec) = args.ranges {
        let parsed = parse_ranges(spec, pages)?;
        return Ok(SplitPlan::Ranges(parsed));
    }
    if let Some(ref spec) = args.extract {
        let parsed = parse_ranges(spec, pages)?;
        return Ok(SplitPlan::Extract(parsed));
    }
    Err(ToolError::InvalidOptions("split mode is required".into()))
}
