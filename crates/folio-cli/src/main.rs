use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "folio", version, about = "Convert digital PDF articles into Obsidian Markdown notes")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert a PDF (or every PDF in a directory) into Obsidian notes.
    Convert {
        input: PathBuf,
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long, default_value = "Articles")]
        folder: String,
        #[arg(long)]
        keep_alignment: bool,
        #[arg(long)]
        no_images: bool,
        #[arg(long)]
        overwrite: bool,
        #[arg(long)]
        crossref: bool,
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Dump raw extracted runs as JSON, for debugging heuristics.
    Inspect { input: PathBuf },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Inspect { input } => {
            let raw = folio_text::extract(&input)?;
            println!("{}", serde_json::to_string_pretty(&raw)?);
        }
        Command::Convert { .. } => anyhow::bail!("convert is not wired yet"),
    }
    Ok(())
}
