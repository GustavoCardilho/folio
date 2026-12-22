use crate::commands::{abs_path_string, common, print_json, CliError};
use clap::Args;
use folio_cli::config;
use folio_cli::live::LiveWriter;
use folio_cli::note_safety;
use folio_core::markdown::note_file_name;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_NOTE_COLLISIONS: usize = 10_000;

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
    let content = render_agent_note(&title, &body);

    let live = LiveWriter::new();
    live.job_started("note", Vec::new(), 1);

    let (path, bytes) = match create_unique_note(&note_dir, &stem, &content) {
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

/// Derives a safe filename stem from `title` that is valid on Linux, macOS and
/// Windows and can never escape the destination folder.
fn safe_note_stem(title: &str) -> String {
    let raw = note_file_name(Some(title), "Nota");
    let stem = raw.strip_suffix(".md").unwrap_or(&raw);
    let stem = stem.trim().trim_matches('.');
    let stem = if stem.is_empty() || stem.contains('/') || stem.contains('\\') {
        "Nota"
    } else {
        stem
    };
    let stem = if is_windows_reserved(stem) {
        format!("_{stem}")
    } else {
        stem.to_string()
    };
    note_safety::guard_note_stem(&stem)
}

fn is_windows_reserved(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or("").trim_end();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    RESERVED.iter().any(|r| base.eq_ignore_ascii_case(r))
}

fn create_unique_note(dir: &Path, stem: &str, content: &str) -> Result<(PathBuf, u64), CliError> {
    for attempt in 1..=MAX_NOTE_COLLISIONS {
        let filename = if attempt == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} ({attempt}).md")
        };
        // Defense in depth: ensure filename is strictly one normal path component.
        let mut comps = Path::new(&filename).components();
        if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
            return Err(CliError::new("invalid_args", "derived note filename is unsafe"));
        }
        let path = dir.join(&filename);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(content.as_bytes()).and_then(|_| file.sync_all()) {
                    let _ = fs::remove_file(&path);
                    return Err(CliError::new(
                        "write_failed",
                        format!("cannot write {}: {err}", path.display()),
                    ));
                }
                return Ok((path, content.len() as u64));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(CliError::new(
                    "write_failed",
                    format!("cannot create {}: {err}", path.display()),
                ));
            }
        }
    }
    Err(CliError::new(
        "write_failed",
        format!("too many existing notes named '{stem}'"),
    ))
}

fn render_agent_note(title: &str, body: &str) -> String {
    let created_at = iso8601_utc_now();
    let title_yaml = format_yaml_scalar(title);
    let body_trimmed = body.trim_end();
    format!(
        "---\ntitle: {title_yaml}\ncreated_at: {created_at}\ncreated_by: agent\ntags: [note, agent]\n---\n\n{body_trimmed}\n"
    )
}

fn format_yaml_scalar(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => continue,
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn iso8601_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_traversal_windows_reserved_and_leading_hyphen_titles() {
        assert_eq!(safe_note_stem("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_note_stem("CON"), "_CON");
        assert_eq!(safe_note_stem("NUL.txt"), "_NUL.txt");
        assert_eq!(safe_note_stem("..."), "Nota");
        assert_eq!(safe_note_stem("Resumo: Ação & Revisão"), "Resumo Ação & Revisão");
        assert_eq!(safe_note_stem("-resumo"), "-resumo");
    }
}
