use crate::commands::common::{map_tool_error, PasswordArgs};
use crate::commands::{abs_path_string, print_json, CliError};
use clap::Args;
use folio_pdf::EncryptionState;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct InfoArgs {
    /// PDF file to inspect (works on locked PDFs even without a password).
    pub input: PathBuf,
    #[command(flatten)]
    pub password: PasswordArgs,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct PageSizeJson {
    width: f32,
    height: f32,
}

#[derive(Serialize)]
struct InfoJsonOutput {
    ok: bool,
    path: String,
    bytes: u64,
    encryption: &'static str,
    pages: Option<u32>,
    page_sizes: Vec<PageSizeJson>,
    title: Option<String>,
    author: Option<String>,
    signed: Option<bool>,
}

pub fn run(args: InfoArgs) -> Result<(), CliError> {
    let password = args.password.read()?;
    let info = folio_pdf::info(&args.input, password.as_deref()).map_err(map_tool_error)?;

    let encryption = match info.encryption {
        EncryptionState::None => "none",
        EncryptionState::Locked => "locked",
        EncryptionState::Restricted => "restricted",
    };
    let path_abs = abs_path_string(&info.path);

    if args.json {
        print_json(&InfoJsonOutput {
            ok: true,
            path: path_abs,
            bytes: info.bytes,
            encryption,
            pages: info.pages,
            page_sizes: info
                .page_sizes
                .iter()
                .map(|s| PageSizeJson {
                    width: s.width,
                    height: s.height,
                })
                .collect(),
            title: info.title,
            author: info.author,
            signed: info.signed,
        })?;
    } else {
        println!("      path: {}", info.path.display());
        println!("     bytes: {}", info.bytes);
        println!("encryption: {encryption}");
        if let Some(pages) = info.pages {
            println!("     pages: {pages}");
        }
        if let Some(first) = info.page_sizes.first() {
            let uniform = info.page_sizes.iter().all(|s| {
                (s.width - first.width).abs() < 0.5 && (s.height - first.height).abs() < 0.5
            });
            if uniform {
                println!("      size: {:.1} x {:.1} pt", first.width, first.height);
            } else {
                println!(
                    "      size: mixed (page 1: {:.1} x {:.1} pt)",
                    first.width, first.height
                );
            }
        }
        if let Some(ref title) = info.title {
            println!("     title: {title}");
        }
        if let Some(ref author) = info.author {
            println!("    author: {author}");
        }
        if let Some(signed) = info.signed {
            println!("    signed: {}", if signed { "yes" } else { "no" });
        }
    }
    Ok(())
}
