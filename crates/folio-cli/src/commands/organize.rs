use crate::commands::common::{
    check_not_exists, clear_progress, map_tool_error, print_edit_progress, with_password_retry,
    PasswordArgs,
};
use crate::commands::rotate::inspect_page_count;
use crate::commands::{abs_path_string, print_json, CliError};
use clap::Args;
use folio_cli::live::LiveWriter;
use folio_pdf::{parse_ranges, EditProgress, PageEdit, RangeError, ToolError, Turn};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Args)]
pub struct OrganizeArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Full output page order with optional turns (e.g. "3, 1, 2:right, 5-").
    #[arg(long, value_name = "SPEC")]
    pub pages: String,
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
struct OrganizeJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: OrganizeArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;
    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("organize", vec![input_abs.clone()], 1);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        let total_pages = inspect_page_count(&args.input, pw)?;
        let edits = parse_organize_spec(&args.pages, total_pages)?;
        let on_progress = |progress: EditProgress| {
            live.job_progress(
                "organize",
                Vec::new(),
                Vec::new(),
                progress.done,
                progress.total,
            );
            if show_progress {
                print_edit_progress("organize", progress);
            }
        };
        folio_pdf::organize(
            &args.input,
            pw,
            &edits,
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
            live.job_failed("organize", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "organize",
        vec![input_abs],
        vec![output_abs.clone()],
        report.pages,
        report.pages,
        None,
    );

    if args.json {
        print_json(&OrganizeJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            " organized  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "            warning: the digital signature of {} is not valid in the organized file",
                args.input.display()
            );
        }
    }
    Ok(())
}

/// Parses an organize spec like `"3, 1, 2:right, 5-"` or `"1-3:half, 1"`.
/// Errors name the exact offending part.
pub fn parse_organize_spec(spec: &str, total_pages: u32) -> Result<Vec<PageEdit>, ToolError> {
    if spec.trim().is_empty() {
        return Err(ToolError::BadRanges(RangeError::Empty));
    }
    let mut edits = Vec::new();
    for raw in spec.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            return Err(ToolError::BadRanges(RangeError::InvalidPart {
                part: String::new(),
            }));
        }
        let (range_part, turn) = match part.split_once(':') {
            Some((left, right)) => {
                if right.contains(':') {
                    return Err(ToolError::BadRanges(RangeError::InvalidPart {
                        part: part.to_string(),
                    }));
                }
                let turn = match right.trim().to_ascii_lowercase().as_str() {
                    "right" => Turn::Right,
                    "half" => Turn::Half,
                    "left" => Turn::Left,
                    _ => {
                        return Err(ToolError::BadRanges(RangeError::InvalidPart {
                            part: part.to_string(),
                        }));
                    }
                };
                (left.trim(), Some(turn))
            }
            None => (part, None),
        };
        if range_part.is_empty() {
            return Err(ToolError::BadRanges(RangeError::InvalidPart {
                part: part.to_string(),
            }));
        }
        let ranges = parse_ranges(range_part, total_pages).map_err(|err| {
            // Preserve the full item (including `:turn`) in the error message.
            let mapped = match err {
                RangeError::Empty => RangeError::InvalidPart {
                    part: part.to_string(),
                },
                RangeError::InvalidPart { .. } => RangeError::InvalidPart {
                    part: part.to_string(),
                },
                RangeError::OutOfBounds { page, pages, .. } => RangeError::OutOfBounds {
                    part: part.to_string(),
                    page,
                    pages,
                },
                RangeError::Reversed { start, end, .. } => RangeError::Reversed {
                    part: part.to_string(),
                    start,
                    end,
                },
            };
            ToolError::BadRanges(mapped)
        })?;
        for range in ranges {
            for page in range.pages() {
                edits.push(PageEdit { source: page, turn });
            }
        }
    }
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_order_repeats_ranges_and_turns() {
        let edits = parse_organize_spec("3, 1, 2:right, 5-, 1:half", 6).unwrap();
        assert_eq!(
            edits,
            vec![
                PageEdit { source: 3, turn: None },
                PageEdit { source: 1, turn: None },
                PageEdit { source: 2, turn: Some(Turn::Right) },
                PageEdit { source: 5, turn: None },
                PageEdit { source: 6, turn: None },
                PageEdit { source: 1, turn: Some(Turn::Half) },
            ]
        );
    }

    #[test]
    fn errors_name_the_offending_part() {
        let err = parse_organize_spec("1, 2:upside, 3", 5).unwrap_err();
        assert!(err.to_string().contains("2:upside"), "{err}");

        let err = parse_organize_spec("1, 9:left", 5).unwrap_err();
        assert!(err.to_string().contains("9:left"), "{err}");

        let err = parse_organize_spec("1, 2:right:left", 5).unwrap_err();
        assert!(err.to_string().contains("2:right:left"), "{err}");

        let err = parse_organize_spec("   ", 5).unwrap_err();
        assert!(matches!(err, ToolError::BadRanges(RangeError::Empty)));
    }
}
