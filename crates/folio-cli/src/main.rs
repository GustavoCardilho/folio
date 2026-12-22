use anyhow::Context;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use folio_cli::{config, convert_file_in, inputs, ConvertOptions, ConvertStatus, Library};
use folio_pdf::{MergePhase, MergeProgress};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// Merge PDFs into one, in the order given. The originals are not changed.
    Merge {
        /// PDF files, or folders whose PDFs are added in natural order.
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// The PDF to create.
        #[arg(long, short)]
        output: PathBuf,
        /// Replace the output if it already exists.
        #[arg(long)]
        force: bool,
    },
    /// Dump raw extracted runs as JSON, for debugging heuristics.
    Inspect { input: PathBuf },
}

fn build_command() -> clap::Command {
    let mut cmd = Cli::command();
    if let Some(name) = std::env::var_os("FOLIO_BIN_NAME").filter(|v| !v.is_empty()) {
        if let Some(name) = name.to_str() {
            cmd = cmd.bin_name(name.to_owned());
        }
    }
    cmd
}

fn parse_cli() -> Cli {
    let matches = build_command().get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
}

fn main() -> anyhow::Result<()> {
    match parse_cli().command {
        Command::Inspect { input } => {
            let raw = folio_text::extract(&input)?;
            println!("{}", serde_json::to_string_pretty(&raw)?);
            Ok(())
        }
        Command::Merge { inputs, output, force } => merge(&inputs, &output, force),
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
            let files = resolve_cli_inputs(&input)?;
            let jobs = jobs
                .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)))
                .max(1);
            let library = Library::open(&opts.vault.join(&opts.folder))?;
            let failed = run_batch(&files, &opts, &library, jobs);
            if failed > 0 {
                anyhow::bail!("{failed} of {} file(s) failed", files.len());
            }
            Ok(())
        }
    }
}

/// Merge `inputs` into `output`, keeping the order of the arguments.
fn merge(inputs: &[PathBuf], output: &Path, force: bool) -> anyhow::Result<()> {
    let mut files = Vec::new();
    for input in inputs {
        // One argument at a time: sorting is only for what is inside a folder.
        let mut found = resolve_cli_inputs(input)?;
        found.sort_by(|a, b| inputs::natural_cmp(a, b));
        files.append(&mut found);
    }
    // A dangling link counts as existing: do not write through it unasked.
    if !force && output.symlink_metadata().is_ok() {
        anyhow::bail!("{} already exists (pass --force to replace it)", output.display());
    }

    let show_progress = std::io::stderr().is_terminal();
    let on_progress = |progress: MergeProgress| {
        if show_progress {
            let _ = match progress.phase {
                MergePhase::Reading => write!(std::io::stderr(), "\r reading  {}/{}", progress.done, progress.total),
                MergePhase::Saving => write!(std::io::stderr(), "\r\x1b[K  saving"),
            };
        }
    };
    let result = folio_pdf::merge(&files, output, force, on_progress, &AtomicBool::new(false));
    if show_progress {
        eprint!("\r\x1b[K");
    }
    let report = result?;
    println!("  merged  {} file(s), {} page(s) -> {}", report.files, report.pages, report.output.display());
    for input in &report.signed_inputs {
        eprintln!("          warning: the digital signature of {} is not valid in the merged file", input.display());
    }
    Ok(())
}

/// Resolve a CLI input path: missing paths fail explicitly, an explicitly named
/// single file is tried regardless of extension, and directories expand
/// recursively through `inputs::expand`.
fn resolve_cli_inputs(input: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let meta = match std::fs::metadata(input) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!("path does not exist: {}", input.display());
        }
        Err(e) => {
            return Err(e).with_context(|| format!("cannot read {}", input.display()));
        }
    };
    if meta.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if meta.is_dir() {
        let _ = std::fs::read_dir(input)
            .with_context(|| format!("cannot read {}", input.display()))?;
        let dir = input.to_path_buf();
        let files = inputs::expand(std::slice::from_ref(&dir)).pdfs;
        anyhow::ensure!(!files.is_empty(), "no PDF files found in {}", input.display());
        return Ok(files);
    }
    Ok(vec![input.to_path_buf()])
}

/// Convert files on `jobs` threads; prints one line per file. Returns failures.
fn run_batch(files: &[PathBuf], opts: &ConvertOptions, library: &Library, jobs: usize) -> usize {
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let stdout = Mutex::new(());
    std::thread::scope(|s| {
        for _ in 0..jobs.min(files.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(pdf) = files.get(i) else { break };
                let result = convert_file_in(pdf, opts, library);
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

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    #[test]
    fn version_keeps_folio_prefix_for_all_invoked_names() {
        let expected = format!("folio {}\n", env!("CARGO_PKG_VERSION"));

        for (bin_override, argv0) in [(None, "folio-pdf"), (None, "folio"), (Some("folio-pdf"), "folio.exe")] {
            let mut cmd = Cli::command();
            if let Some(name) = bin_override {
                cmd = cmd.bin_name(name);
            }
            let err = cmd.try_get_matches_from([argv0, "--version"]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::DisplayVersion);
            assert_eq!(err.to_string(), expected);
        }
    }

    #[test]
    fn help_usage_reflects_invoked_command_name() {
        let err = Cli::command().try_get_matches_from(["folio-pdf", "--help"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf <COMMAND>"));

        let err = Cli::command().try_get_matches_from(["folio-pdf", "convert", "--help"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf convert"));

        let err = Cli::command().try_get_matches_from(["folio", "--help"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio <COMMAND>"));

        let err = Cli::command()
            .bin_name("folio-pdf")
            .try_get_matches_from(["folio.exe", "--help"])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf <COMMAND>"));

        let err = Cli::command()
            .bin_name("folio-pdf")
            .try_get_matches_from(["folio.exe", "convert", "--help"])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf convert"));
    }
}
