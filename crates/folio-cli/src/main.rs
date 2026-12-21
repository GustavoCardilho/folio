use anyhow::Context;
use clap::{Parser, Subcommand};
use folio_cli::{config, convert_file, ConvertOptions, ConvertStatus};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Parser)]
#[command(name = "folio", version, about = "Convert digital PDF articles into Obsidian Markdown notes")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert a PDF (or every PDF under a directory) into Obsidian notes.
    Convert {
        input: PathBuf,
        /// Obsidian vault root (default: `vault` in ~/.config/folio/config.toml).
        #[arg(long)]
        vault: Option<PathBuf>,
        /// Folder inside the vault (default: config `folder`, else "Articles").
        #[arg(long)]
        folder: Option<String>,
        /// Keep centered/right-aligned paragraphs as `<p align>` HTML.
        #[arg(long)]
        keep_alignment: bool,
        /// Skip figure extraction.
        #[arg(long)]
        no_images: bool,
        /// Replace notes previously converted from the same PDF.
        #[arg(long)]
        overwrite: bool,
        /// Fill missing title/authors/year from CrossRef (sends only the DOI).
        #[arg(long)]
        crossref: bool,
        /// Files converted in parallel (default: CPU count, max 4).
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
            Ok(())
        }
        Command::Convert { input, vault, folder, keep_alignment, no_images, overwrite, crossref, jobs } => {
            let cfg = config::load();
            let vault = vault
                .or(cfg.vault)
                .context("no vault: pass --vault or set `vault` in ~/.config/folio/config.toml")?;
            let opts = ConvertOptions {
                vault,
                folder: folder.or(cfg.folder).unwrap_or_else(|| "Articles".into()),
                keep_alignment,
                no_images,
                overwrite,
                crossref,
            };
            let files = collect_pdfs(&input)?;
            anyhow::ensure!(!files.is_empty(), "no PDF files found in {}", input.display());
            let jobs = jobs
                .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)))
                .max(1);
            let failed = run_batch(&files, &opts, jobs);
            if failed > 0 {
                anyhow::bail!("{failed} of {} file(s) failed", files.len());
            }
            Ok(())
        }
    }
}

fn collect_pdfs(input: &Path) -> anyhow::Result<Vec<PathBuf>> {
    if input.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    let mut out = Vec::new();
    let mut stack = vec![input.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).with_context(|| format!("cannot read {}", dir.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Convert files on `jobs` threads; prints one line per file. Returns failures.
fn run_batch(files: &[PathBuf], opts: &ConvertOptions, jobs: usize) -> usize {
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let stdout = Mutex::new(());
    std::thread::scope(|s| {
        for _ in 0..jobs.min(files.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(pdf) = files.get(i) else { break };
                let result = convert_file(pdf, opts);
                let _lock = stdout.lock();
                match result {
                    Ok(r) => {
                        let tag = match r.status {
                            ConvertStatus::Written => "written",
                            ConvertStatus::Skipped => "skipped",
                        };
                        println!("{tag:>8}  {} -> {} ({} figures)", pdf.display(), r.note.display(), r.figures);
                        for w in &r.warnings {
                            eprintln!("          warning: {w}");
                        }
                    }
                    Err(e) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        eprintln!("  failed  {}: {e:#}", pdf.display());
                    }
                }
            });
        }
    });
    failed.into_inner()
}
