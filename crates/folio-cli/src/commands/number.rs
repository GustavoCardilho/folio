use crate::commands::common::{
    check_not_exists, clear_progress, map_tool_error, print_edit_progress, with_password_retry,
    PasswordArgs,
};
use crate::commands::rotate::parse_optional_pages;
use crate::commands::{abs_path_string, print_json, CliError};
use clap::{Args, ValueEnum};
use folio_cli::live::LiveWriter;
use folio_pdf::{Color, EditProgress, NumberPosition, Numbering};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum NumberPosArg {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl From<NumberPosArg> for NumberPosition {
    fn from(value: NumberPosArg) -> Self {
        match value {
            NumberPosArg::TopLeft => NumberPosition::TopLeft,
            NumberPosArg::TopCenter => NumberPosition::TopCenter,
            NumberPosArg::TopRight => NumberPosition::TopRight,
            NumberPosArg::BottomLeft => NumberPosition::BottomLeft,
            NumberPosArg::BottomCenter => NumberPosition::BottomCenter,
            NumberPosArg::BottomRight => NumberPosition::BottomRight,
        }
    }
}

#[derive(Args)]
pub struct NumberArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Output PDF file (must differ from input).
    #[arg(long, short)]
    pub output: PathBuf,
    /// Page number template with `{n}` and `{total}` (default: "{n}").
    #[arg(long, value_name = "TPL", default_value = "{n}", allow_hyphen_values = true)]
    pub template: String,
    /// Placement on the page (default: bottom-center).
    #[arg(long, value_enum, default_value_t = NumberPosArg::BottomCenter)]
    pub position: NumberPosArg,
    /// First page number to print (default: 1).
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub start: u32,
    /// 1-based page ranges to number (default: all pages; e.g. "2-" to skip cover).
    #[arg(long, value_name = "RANGE")]
    pub pages: Option<String>,
    /// Font size in PDF points (default: 10).
    #[arg(long, value_name = "PT", default_value_t = 10.0)]
    pub size: f32,
    /// Distance from the page edge in PDF points (default: 24).
    #[arg(long, value_name = "PT", default_value_t = 24.0)]
    pub margin: f32,
    /// Hex fill color (default: #000000).
    #[arg(long, value_name = "HEX", default_value = "#000000")]
    pub color: String,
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
struct NumberJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: NumberArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;
    let color = Color::from_hex(&args.color).ok_or_else(|| {
        CliError::new(
            "invalid_options",
            format!("invalid hex color '{}' (expected #RRGGBB)", args.color),
        )
    })?;

    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("number", vec![input_abs.clone()], 1);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        let pages = parse_optional_pages(&args.input, pw, args.pages.as_deref())?;
        let options = Numbering {
            position: args.position.into(),
            template: args.template.clone(),
            start_number: args.start,
            pages,
            size: args.size,
            margin: args.margin,
            color,
        };
        let on_progress = |progress: EditProgress| {
            live.job_progress("number", Vec::new(), Vec::new(), progress.done, progress.total);
            if show_progress {
                print_edit_progress("number", progress);
            }
        };
        folio_pdf::number_pages(
            &args.input,
            pw,
            &options,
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
            live.job_failed("number", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "number",
        vec![input_abs],
        vec![output_abs.clone()],
        report.pages,
        report.pages,
        None,
    );

    if args.json {
        print_json(&NumberJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            " numbered  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "           warning: the digital signature of {} is not valid in the numbered file",
                args.input.display()
            );
        }
    }
    Ok(())
}
