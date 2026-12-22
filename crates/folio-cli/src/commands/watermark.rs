use crate::commands::common::{
    check_not_exists, clear_progress, map_tool_error, print_edit_progress, with_password_retry,
    PasswordArgs,
};
use crate::commands::rotate::parse_optional_pages;
use crate::commands::{abs_path_string, print_json, CliError};
use clap::{ArgGroup, Args, ValueEnum};
use folio_cli::live::LiveWriter;
use folio_pdf::{
    Color, EditProgress, Layer, Watermark, WatermarkContent, WatermarkPosition,
};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum WatermarkPosArg {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Tiled,
}

impl From<WatermarkPosArg> for WatermarkPosition {
    fn from(value: WatermarkPosArg) -> Self {
        match value {
            WatermarkPosArg::TopLeft => WatermarkPosition::TopLeft,
            WatermarkPosArg::TopCenter => WatermarkPosition::TopCenter,
            WatermarkPosArg::TopRight => WatermarkPosition::TopRight,
            WatermarkPosArg::MiddleLeft => WatermarkPosition::MiddleLeft,
            WatermarkPosArg::Center => WatermarkPosition::Center,
            WatermarkPosArg::MiddleRight => WatermarkPosition::MiddleRight,
            WatermarkPosArg::BottomLeft => WatermarkPosition::BottomLeft,
            WatermarkPosArg::BottomCenter => WatermarkPosition::BottomCenter,
            WatermarkPosArg::BottomRight => WatermarkPosition::BottomRight,
            WatermarkPosArg::Tiled => WatermarkPosition::Tiled,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum LayerArg {
    Over,
    Under,
}

impl From<LayerArg> for Layer {
    fn from(value: LayerArg) -> Self {
        match value {
            LayerArg::Over => Layer::Over,
            LayerArg::Under => Layer::Under,
        }
    }
}

#[derive(Args)]
#[command(group(
    ArgGroup::new("content")
        .required(true)
        .args(["text", "image"])
))]
pub struct WatermarkArgs {
    /// Input PDF file.
    pub input: PathBuf,
    /// Text watermark label (Latin characters; supports newlines).
    #[arg(long, value_name = "LABEL", allow_hyphen_values = true)]
    pub text: Option<String>,
    /// PNG or JPEG image file to stamp as a watermark.
    #[arg(long, value_name = "FILE")]
    pub image: Option<PathBuf>,
    /// Output PDF file (must differ from input).
    #[arg(long, short)]
    pub output: PathBuf,
    /// 1-based page ranges to watermark (default: all pages).
    #[arg(long, value_name = "RANGE")]
    pub pages: Option<String>,
    /// Placement on the page (default: center).
    #[arg(long, value_enum, default_value_t = WatermarkPosArg::Center)]
    pub position: WatermarkPosArg,
    /// Opacity between 0.0 and 1.0 (default: 0.25).
    #[arg(long, default_value_t = 0.25)]
    pub opacity: f32,
    /// Counter-clockwise rotation angle in degrees (default: 45 for text, 0 for image).
    #[arg(long, value_name = "DEG", allow_hyphen_values = true)]
    pub angle: Option<f32>,
    /// Font size in PDF points for text (default: 48), or longest side in PDF points for image (default: 180).
    #[arg(long, value_name = "PT")]
    pub size: Option<f32>,
    /// Hex fill color for text watermarks (default: #666666).
    #[arg(long, value_name = "HEX", default_value = "#666666")]
    pub color: String,
    /// Draw over or under existing page content (default: over).
    #[arg(long, value_enum, default_value_t = LayerArg::Over)]
    pub layer: LayerArg,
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
struct WatermarkJsonOutput {
    ok: bool,
    output: String,
    pages: usize,
    bytes: u64,
    signed_input: bool,
}

pub fn run(args: WatermarkArgs) -> Result<(), CliError> {
    check_not_exists(&args.output, args.force)?;
    let color = Color::from_hex(&args.color).ok_or_else(|| {
        CliError::new(
            "invalid_options",
            format!("invalid hex color '{}' (expected #RRGGBB)", args.color),
        )
    })?;
    let is_image = args.image.is_some();
    let content = match (args.text, args.image) {
        (Some(label), None) => WatermarkContent::Text(label),
        (None, Some(path)) => WatermarkContent::ImagePath(path),
        _ => return Err(CliError::new("invalid_args", "pass either --text or --image")),
    };
    let angle = args.angle.unwrap_or(if is_image { 0.0 } else { 45.0 });
    let size = args.size.unwrap_or(if is_image { 180.0 } else { 48.0 });

    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let input_abs = abs_path_string(&args.input);
    let live = LiveWriter::new();
    live.job_started("watermark", vec![input_abs.clone()], 1);

    let show_progress = !args.json && std::io::stderr().is_terminal();
    let result = with_password_retry(initial_pw, explicit_pw, |pw| {
        let pages = parse_optional_pages(&args.input, pw, args.pages.as_deref())?;
        let options = Watermark {
            content: content.clone(),
            opacity: args.opacity,
            angle,
            size,
            color,
            position: args.position.into(),
            layer: args.layer.into(),
            pages,
        };
        let on_progress = |progress: EditProgress| {
            live.job_progress(
                "watermark",
                Vec::new(),
                Vec::new(),
                progress.done,
                progress.total,
            );
            if show_progress {
                print_edit_progress("stamp", progress);
            }
        };
        folio_pdf::watermark(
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
            live.job_failed("watermark", vec![input_abs], Vec::new(), 0, 1, &cli_err.message);
            return Err(cli_err);
        }
    };

    let output_abs = abs_path_string(&report.output);
    live.job_done(
        "watermark",
        vec![input_abs],
        vec![output_abs.clone()],
        report.pages,
        report.pages,
        None,
    );

    if args.json {
        print_json(&WatermarkJsonOutput {
            ok: true,
            output: output_abs,
            pages: report.pages,
            bytes: report.bytes,
            signed_input: report.signed_input,
        })?;
    } else {
        println!(
            " stamped  {} page(s) -> {}",
            report.pages,
            report.output.display()
        );
        if report.signed_input {
            eprintln!(
                "          warning: the digital signature of {} is not valid in the watermarked file",
                args.input.display()
            );
        }
    }
    Ok(())
}
