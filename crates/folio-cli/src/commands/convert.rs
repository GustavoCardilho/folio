use crate::commands::{abs_path_string, print_json, resolve_cli_inputs, CliError};
use clap::Args;
use folio_cli::live::LiveWriter;
use folio_cli::{config, convert_file_in, ConvertOptions, ConvertReport, ConvertStatus, Library};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Args)]
pub struct ConvertArgs {
    pub input: PathBuf,
    /// Obsidian vault root (default: `vault` in ~/.config/folio/config.toml).
    #[arg(long)]
    pub vault: Option<PathBuf>,
    /// Folder inside the vault (default: config `folder`, else "Articles").
    #[arg(long)]
    pub folder: Option<String>,
    /// Keep centered/right-aligned paragraphs as `<p align>` HTML.
    #[arg(long)]
    pub keep_alignment: bool,
    /// Skip figure extraction.
    #[arg(long)]
    pub no_images: bool,
    /// Replace notes previously converted from the same PDF.
    #[arg(long)]
    pub overwrite: bool,
    /// Fill missing title/authors/year from CrossRef (sends only the DOI).
    #[arg(long)]
    pub crossref: bool,
    /// Files converted in parallel (default: CPU count, max 4).
    #[arg(long)]
    pub jobs: Option<usize>,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct ConvertJsonOutput {
    ok: bool,
    written: usize,
    skipped: usize,
    failed: usize,
    results: Vec<ConvertReport>,
}

struct BatchOutcome {
    written: usize,
    skipped: usize,
    failed: usize,
    results: Vec<ConvertReport>,
    outputs: Vec<String>,
}

pub fn run(args: ConvertArgs) -> Result<(), CliError> {
    let cfg = config::load();
    let vault = args.vault.or(cfg.vault).ok_or_else(|| {
        CliError::new(
            "no_vault",
            "no vault: pass --vault or set `vault` in ~/.config/folio/config.toml",
        )
    })?;
    let opts = ConvertOptions {
        vault,
        folder: args.folder.or(cfg.folder).unwrap_or_else(|| "Articles".into()),
        keep_alignment: args.keep_alignment,
        no_images: args.no_images,
        overwrite: args.overwrite,
        crossref: args.crossref,
    };
    let dest_dir = opts.vault.join(&opts.folder);
    crate::commands::common::check_agent_output_path(&dest_dir)?;
    let files = resolve_cli_inputs(&args.input)?;
    let jobs = args
        .jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)))
        .max(1);
    let library = Library::open(&dest_dir)
        .map_err(|e| CliError::from_anyhow("io_error", e))?;

    let input_strings: Vec<String> = files.iter().map(|p| abs_path_string(p)).collect();
    let total = files.len();
    let live = LiveWriter::new();
    live.job_started("convert", input_strings.clone(), total);

    let outcome = run_batch(&files, &opts, &library, jobs, args.json, &live);

    if outcome.failed > 0 {
        let msg = format!("{} of {} file(s) failed", outcome.failed, total);
        live.job_failed(
            "convert",
            input_strings,
            outcome.outputs,
            total - outcome.failed,
            total,
            &msg,
        );
        return Err(CliError::new("failed", msg));
    }

    live.job_done("convert", input_strings, outcome.outputs, total, total, None);

    if args.json {
        print_json(&ConvertJsonOutput {
            ok: true,
            written: outcome.written,
            skipped: outcome.skipped,
            failed: 0,
            results: outcome.results,
        })?;
    }
    Ok(())
}

/// Convert files on `jobs` threads; prints one line per file unless `quiet_human`.
fn run_batch(
    files: &[PathBuf],
    opts: &ConvertOptions,
    library: &Library,
    jobs: usize,
    quiet_human: bool,
    live: &LiveWriter,
) -> BatchOutcome {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let written = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let total = files.len();

    let stdout = Mutex::new(());
    let collected: Mutex<Vec<(usize, ConvertReport)>> = Mutex::new(Vec::new());

    std::thread::scope(|s| {
        for _ in 0..jobs.min(files.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(pdf) = files.get(i) else { break };
                let result = convert_file_in(pdf, opts, library);
                let finished = done.fetch_add(1, Ordering::Relaxed) + 1;

                match result {
                    Ok(r) => {
                        match r.status {
                            ConvertStatus::Written => {
                                written.fetch_add(1, Ordering::Relaxed);
                            }
                            ConvertStatus::Skipped => {
                                skipped.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        if !quiet_human {
                            let _lock = stdout.lock();
                            let tag = match r.status {
                                ConvertStatus::Written => "written",
                                ConvertStatus::Skipped => "skipped",
                            };
                            println!(
                                "{tag:>8}  {} -> {} ({} figures)",
                                pdf.display(),
                                r.note.display(),
                                r.figures
                            );
                            for w in &r.warnings {
                                eprintln!("          warning: {w}");
                            }
                        }
                        collected.lock().unwrap().push((i, r));
                    }
                    Err(e) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        if !quiet_human {
                            let _lock = stdout.lock();
                            eprintln!("  failed  {}: {e:#}", pdf.display());
                        }
                    }
                }
                live.job_progress("convert", Vec::new(), Vec::new(), finished, total);
            });
        }
    });

    let mut pairs = collected.into_inner().unwrap();
    pairs.sort_by_key(|(i, _)| *i);
    let results: Vec<ConvertReport> = pairs.into_iter().map(|(_, r)| r).collect();
    let outputs: Vec<String> = results.iter().map(|r| abs_path_string(&r.note)).collect();
    BatchOutcome {
        written: written.into_inner(),
        skipped: skipped.into_inner(),
        failed: failed.into_inner(),
        results,
        outputs,
    }
}
