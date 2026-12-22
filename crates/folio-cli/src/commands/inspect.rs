use crate::commands::{print_json, CliError};
use clap::Args;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct InspectArgs {
    pub input: PathBuf,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct InspectJsonOutput<T: Serialize> {
    ok: bool,
    document: T,
}

pub fn run(args: InspectArgs) -> Result<(), CliError> {
    let raw = folio_text::extract(&args.input)
        .map_err(|e| CliError::new("unreadable", e.to_string()))?;
    if args.json {
        print_json(&InspectJsonOutput {
            ok: true,
            document: raw,
        })?;
    } else {
        let pretty = serde_json::to_string_pretty(&raw)
            .map_err(|e| CliError::new("internal", format!("failed to serialize output: {e}")))?;
        println!("{pretty}");
    }
    Ok(())
}
