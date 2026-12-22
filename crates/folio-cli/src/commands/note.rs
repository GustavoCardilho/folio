use crate::commands::{abs_path_string, common, print_json, CliError};
use clap::Args;
use folio_cli::config;
use folio_cli::live::LiveWriter;
use folio_cli::note_safety;
use folio_cli::note_writer::{create_unique_note, render_note, safe_note_stem};
use serde::Serialize;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Args)]
pub struct NoteArgs {
    /// Note title (used in frontmatter and to derive a safe `.md` file name).
    #[arg(long, value_name = "TITLE", allow_hyphen_values = true)]
    pub title: String,
    /// Markdown body paragraph (repeat `--text` for multiple paragraphs).
    #[arg(long, value_name = "MARKDOWN", required = true, allow_hyphen_values = true)]
    pub text: Vec<String>,
    /// Obsidian vault root (default: `vault` in ~/.config/folio/config.toml).
    #[arg(long)]
    pub vault: Option<PathBuf>,
    /// Folder inside the vault (default: config `folder`, else "Articles").
    #[arg(long)]
    pub folder: Option<String>,
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct NoteJsonOutput {
    ok: bool,
    path: String,
    title: String,
    bytes: u64,
}

pub fn run(args: NoteArgs) -> Result<(), CliError> {
    if common::is_agent_session() && (args.vault.is_some() || args.folder.is_some()) {
        return Err(CliError::new(
            "needs_user",
            "agents cannot override --vault or --folder on note; notes go to the configured destination",
        ));
    }
    if args.title.trim().is_empty() {
        return Err(CliError::new("invalid_args", "--title cannot be empty"));
    }
    let title = note_safety::clean_note_title(&args.title);
    let body = args.text.join("\n\n");
    if body.trim().is_empty() {
        return Err(CliError::new("invalid_args", "--text cannot be empty"));
    }

    let cfg = config::load();
    let vault = args.vault.or(cfg.vault).ok_or_else(|| {
        CliError::new(
            "no_vault",
            "no vault: pass --vault or set `vault` in ~/.config/folio/config.toml",
        )
    })?;
    let folder = args
        .folder
        .or(cfg.folder)
        .unwrap_or_else(|| "Articles".into());
    validate_folder_segment(&folder)?;
    let note_dir = vault.join(&folder);
    common::check_agent_output_path(&note_dir)?;
    fs::create_dir_all(&note_dir).map_err(|err| {
        CliError::new(
            "write_failed",
            format!("cannot create destination folder {}: {err}", note_dir.display()),
        )
    })?;

    let stem = safe_note_stem(&title);
    let content = render_note(&title, &body, "agent");

    let live = LiveWriter::new();
    live.job_started("note", Vec::new(), 1);

    let (path, bytes) = match create_unique_note(&note_dir, &stem, &content)
        .map_err(|err| CliError::new("write_failed", err))
    {
        Ok(res) => res,
        Err(err) => {
            live.job_failed("note", Vec::new(), Vec::new(), 0, 1, &err.message);
            return Err(err);
        }
    };

    let path_abs = abs_path_string(&path);
    live.job_done("note", Vec::new(), vec![path_abs.clone()], 1, 1, None);

    if args.json {
        print_json(&NoteJsonOutput {
            ok: true,
            path: path_abs,
            title,
            bytes,
        })?;
    } else {
        println!("  written  {}", path.display());
    }
    Ok(())
}

fn validate_folder_segment(folder: &str) -> Result<(), CliError> {
    let path = Path::new(folder);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir))
    {
        return Err(CliError::new(
            "invalid_args",
            format!("--folder must be a relative path inside the vault: {folder}"),
        ));
    }
    Ok(())
}
