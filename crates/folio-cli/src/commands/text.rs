use crate::commands::common::{map_tool_error, with_password_retry, PasswordArgs};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::Args;
use folio_pdf::{parse_ranges, PdfView, ToolError};
use serde::Serialize;
use std::path::PathBuf;

/// Default maximum character count returned across all pages so huge PDFs do
/// not flood an AI agent's context window.
pub const DEFAULT_MAX_CHARS: usize = 50_000;

#[derive(Args)]
pub struct TextArgs {
    /// PDF file to read.
    pub input: PathBuf,
    /// 1-based page ranges to extract (e.g. "1-3, 5, 8-"; default: all pages).
    #[arg(long, value_name = "RANGE")]
    pub pages: Option<String>,
    /// Maximum total characters to emit before truncating (default: 50000).
    #[arg(long, value_name = "N", default_value_t = DEFAULT_MAX_CHARS)]
    pub max_chars: usize,
    #[command(flatten)]
    pub password: PasswordArgs,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct PageTextJson {
    page: u32,
    text: String,
}

#[derive(Serialize)]
struct TextJsonOutput {
    ok: bool,
    path: String,
    total_pages: u32,
    pages: Vec<PageTextJson>,
    truncated: bool,
}

pub fn run(args: TextArgs) -> Result<(), CliError> {
    if args.max_chars == 0 {
        return Err(CliError::new(
            "invalid_options",
            "--max-chars must be at least 1",
        ));
    }

    let initial_pw = args.password.read()?;
    let explicit_pw = args.password.is_provided();

    let (total_pages, extracted, truncated) = with_password_retry(initial_pw, explicit_pw, |pw| {
        let view = PdfView::open(&args.input, pw)?;
        let total = view.page_count();
        let page_numbers = resolve_pages(args.pages.as_deref(), total)?;
        let (pages, truncated) = extract_pages(&view, &page_numbers, args.max_chars)?;
        Ok((total, pages, truncated))
    })
    .map_err(map_tool_error)?;

    if args.json {
        print_json(&TextJsonOutput {
            ok: true,
            path: abs_path_string(&args.input),
            total_pages,
            pages: extracted,
            truncated,
        })?;
    } else {
        for (i, item) in extracted.iter().enumerate() {
            if i > 0 {
                println!();
            }
            println!("--- Page {} ---", item.page);
            println!("{}", item.text);
        }
        if truncated {
            eprintln!("(output truncated at {} character(s))", args.max_chars);
        }
    }
    Ok(())
}

fn resolve_pages(spec: Option<&str>, total_pages: u32) -> Result<Vec<u32>, ToolError> {
    match spec {
        None => Ok((1..=total_pages).collect()),
        Some(spec) => {
            let ranges = parse_ranges(spec, total_pages)?;
            let mut pages = Vec::new();
            for range in ranges {
                pages.extend(range.pages());
            }
            Ok(pages)
        }
    }
}

fn extract_pages(
    view: &PdfView,
    page_numbers: &[u32],
    max_chars: usize,
) -> Result<(Vec<PageTextJson>, bool), ToolError> {
    let mut out = Vec::new();
    let mut used = 0usize;
    let mut truncated = false;

    for &page in page_numbers {
        let lines = view.text(page)?;
        let full: String = lines
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n");
        let len = full.chars().count();

        if used + len <= max_chars {
            used += len;
            out.push(PageTextJson { page, text: full });
        } else {
            let remaining = max_chars.saturating_sub(used);
            if remaining > 0 {
                let slice: String = full.chars().take(remaining).collect();
                out.push(PageTextJson { page, text: slice });
            }
            truncated = true;
            break;
        }
    }

    Ok((out, truncated))
}
