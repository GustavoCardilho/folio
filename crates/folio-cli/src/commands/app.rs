use crate::commands::{abs_path_string, print_json, CliError};
use clap::{Args, Subcommand};
use folio_cli::live::{LivePayload, LiveWriter, VALID_SHOW_TOOLS};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct AppArgs {
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: AppCommand,
}

#[derive(Subcommand)]
pub enum AppCommand {
    /// Open an existing PDF or Markdown file in the running Folio app.
    Open {
        file: PathBuf,
        /// 1-based page number to jump to (for PDFs).
        #[arg(long)]
        page: Option<u32>,
    },
    /// Switch the running Folio app to a tool, optionally preloading files.
    Show {
        tool: String,
        files: Vec<PathBuf>,
    },
}

#[derive(Serialize)]
struct OpenJsonOutput {
    ok: bool,
    path: String,
    page: Option<u32>,
}

#[derive(Serialize)]
struct ShowJsonOutput {
    ok: bool,
    tool: String,
    files: Vec<String>,
}

pub fn run(args: AppArgs) -> Result<(), CliError> {
    let json = args.json;
    match args.command {
        AppCommand::Open { file, page } => run_open(file, page, json),
        AppCommand::Show { tool, files } => run_show(tool, files, json),
    }
}

fn is_openable_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("md"))
}

fn validate_openable_file(file: &Path) -> Result<String, CliError> {
    let abs = std::path::absolute(file).map_err(|e| {
        CliError::new(
            "invalid_args",
            format!("cannot resolve path {}: {e}", file.display()),
        )
    })?;
    let canonical = match std::fs::canonicalize(&abs) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::new(
                "not_found",
                format!("file does not exist: {}", file.display()),
            ));
        }
        Err(e) => {
            return Err(CliError::new(
                "io_error",
                format!("cannot read {}: {e}", file.display()),
            ));
        }
    };
    if !canonical.is_file() || !is_openable_ext(&abs) || !is_openable_ext(&canonical) {
        return Err(CliError::new(
            "invalid_args",
            format!("only existing .pdf or .md files can be opened: {}", file.display()),
        ));
    }
    Ok(abs.to_string_lossy().into_owned())
}

fn run_open(file: PathBuf, page: Option<u32>, json: bool) -> Result<(), CliError> {
    if page == Some(0) {
        return Err(CliError::new("invalid_args", "page number must be 1 or greater"));
    }
    let path = validate_openable_file(&file)?;
    let writer = LiveWriter::new();
    let delivered = writer.emit(LivePayload::Open {
        path: path.clone(),
        page,
    });
    if delivered == 0 {
        return Err(CliError::new(
            "no_app",
            "no open Folio app found; start Folio first",
        ));
    }
    if json {
        print_json(&OpenJsonOutput {
            ok: true,
            path,
            page,
        })?;
    } else if let Some(p) = page {
        println!("  opened  {path} (page {p})");
    } else {
        println!("  opened  {path}");
    }
    Ok(())
}

fn run_show(tool: String, files: Vec<PathBuf>, json: bool) -> Result<(), CliError> {
    if !VALID_SHOW_TOOLS.contains(&tool.as_str()) {
        return Err(CliError::new(
            "invalid_args",
            format!(
                "unknown tool '{tool}'; expected one of: {}",
                VALID_SHOW_TOOLS.join(", ")
            ),
        ));
    }
    let mut abs_files = Vec::with_capacity(files.len());
    for file in &files {
        match std::fs::metadata(file) {
            Ok(meta) if meta.is_file() => abs_files.push(abs_path_string(file)),
            Ok(_) => {
                return Err(CliError::new(
                    "invalid_args",
                    format!("not a file: {}", file.display()),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CliError::new(
                    "not_found",
                    format!("file does not exist: {}", file.display()),
                ));
            }
            Err(e) => {
                return Err(CliError::new(
                    "io_error",
                    format!("cannot read {}: {e}", file.display()),
                ));
            }
        }
    }

    let writer = LiveWriter::new();
    let delivered = writer.emit(LivePayload::Show {
        tool: tool.clone(),
        files: abs_files.clone(),
    });
    if delivered == 0 {
        return Err(CliError::new(
            "no_app",
            "no open Folio app found; start Folio first",
        ));
    }
    if json {
        print_json(&ShowJsonOutput {
            ok: true,
            tool,
            files: abs_files,
        })?;
    } else {
        println!("   shown  {tool}");
    }
    Ok(())
}
