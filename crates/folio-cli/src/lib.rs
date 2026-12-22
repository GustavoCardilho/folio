//! Conversion pipeline shared by the `folio` binary and the desktop app.
//!
//! ```text
//! pdf ──┬─ folio-images (Python, subprocess) ──► figures ─┐
//!       └─ folio_text::extract (Rust) ──► raw runs ───────┴► layout ► markdown ► note
//! ```

pub mod config;
mod crossref;
mod engine;
pub mod inputs;
mod library;

pub use library::Library;

use folio_core::layout::{self, LayoutOptions};
use folio_core::markdown::{self, RenderOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    /// Vault root. Notes go to `<vault>/<folder>/`.
    pub vault: PathBuf,
    pub folder: String,
    pub keep_alignment: bool,
    pub no_images: bool,
    pub overwrite: bool,
    pub crossref: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConvertStatus {
    Written,
    /// Note already existed and `overwrite` was false, or the same PDF was
    /// already converted earlier in this batch.
    Skipped,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConvertReport {
    pub source: PathBuf,
    /// Absolute path of the note (written or the existing one when skipped).
    pub note: PathBuf,
    pub status: ConvertStatus,
    pub title: Option<String>,
    pub figures: usize,
    pub warnings: Vec<String>,
}

/// Convert one PDF into a Markdown note.
pub fn convert_file(pdf: &Path, opts: &ConvertOptions) -> anyhow::Result<ConvertReport> {
    let library = Library::open(&opts.vault.join(&opts.folder))?;
    convert_file_in(pdf, opts, &library)
}

/// Convert one PDF of a batch. `library` is opened once on the batch's
/// destination and shared by all of its conversions.
pub fn convert_file_in(
    pdf: &Path,
    opts: &ConvertOptions,
    library: &Library,
) -> anyhow::Result<ConvertReport> {
    let source_name = pdf
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".into());

    let source_id = library::hash_file(pdf)?;

    let mut job = match library.begin_job(&source_id, &source_name, opts.overwrite) {
        library::JobStart::Skip { note, reason } => {
            return Ok(ConvertReport {
                source: pdf.to_path_buf(),
                note: absolute_note_path(note),
                status: ConvertStatus::Skipped,
                title: None,
                figures: 0,
                warnings: vec![reason.into()],
            });
        }
        library::JobStart::Proceed(guard) => guard,
    };

    let note_dir = library.dir().to_path_buf();
    fs::create_dir_all(&note_dir)?;

    let old_asset_folders = match job.existing_note() {
        Some(path) => fs::read_to_string(path)
            .map(|text| extract_asset_folders(&text))
            .unwrap_or_default(),
        None => Vec::new(),
    };

    let mut warnings = Vec::new();

    // Keep temp assets in `note_dir` (same filesystem as `assets/`) so
    // `assets/` is never created until a conversion actually has figures.
    let tmp_assets = note_dir.join(format!(".folio-tmp-assets-{}-{}", std::process::id(), next_id()));
    let mut tmp_assets_guard = TempPathGuard::dir(tmp_assets.clone());

    // Start the image engine first so it runs while Rust reads the text.
    let pending = if opts.no_images {
        None
    } else {
        let cfg = config::load();
        match engine::locate(cfg.python_engine.as_deref()) {
            None => {
                warnings.push("image engine not found; set FOLIO_PY_ENGINE (images skipped)".into());
                None
            }
            Some(dir) => {
                fs::create_dir_all(&tmp_assets)?;
                match engine::spawn(&dir, pdf, &tmp_assets) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        warnings.push(format!("could not start image engine via uv: {e} (images skipped)"));
                        None
                    }
                }
            }
        }
    };

    let raw = match folio_text::extract(pdf) {
        Ok(raw) => raw,
        Err(e) => {
            if let Some(p) = pending {
                let _ = p.wait();
            }
            return Err(e.into());
        }
    };

    let figures = match pending.map(engine::Pending::wait) {
        None => Vec::new(),
        Some(Ok(report)) => {
            warnings.extend(report.warnings);
            report.figures
        }
        Some(Err(e)) => {
            warnings.push(format!("{e} (images skipped)"));
            Vec::new()
        }
    };

    let mut doc = layout::analyze(&raw, &figures, &LayoutOptions { source: source_name.clone() });
    if opts.crossref {
        if let Err(e) = crossref::enrich(&mut doc.meta) {
            warnings.push(e);
        }
    }

    // Reserve a unique note path and (only when figures were extracted) a
    // unique asset folder under the library lock.
    let base_name = markdown::note_file_name(doc.meta.title.as_deref(), &source_name);
    let reserved = job.reserve_output(&base_name, !figures.is_empty(), &old_asset_folders);
    let note_path = reserved.note_path;
    let assets_rel = reserved
        .asset_slug
        .as_deref()
        .map(|slug| format!("assets/{slug}"))
        .unwrap_or_default();

    let text = markdown::render(
        &doc,
        &RenderOptions {
            assets_dir: assets_rel,
            keep_alignment: opts.keep_alignment,
            converted_at: now_iso8601(),
            source_id,
        },
    );

    // Stage the note in a non-.md temporary file so failures never leave a
    // half-written note behind.
    let tmp_note = note_dir.join(format!(".folio-tmp-note-{}-{}.tmp", std::process::id(), next_id()));
    let mut tmp_note_guard = TempPathGuard::file(tmp_note.clone());
    fs::write(&tmp_note, &text)?;

    let assets_root = note_dir.join("assets");
    let mut backup_assets: Option<PathBuf> = None;
    let mut installed_final_assets: Option<PathBuf> = None;

    if let Some(ref slug) = reserved.asset_slug {
        let final_assets = assets_root.join(slug);
        let _assets_lock = library.lock_assets_dir();
        fs::create_dir_all(&assets_root)?;
        if final_assets.exists() {
            // Overwriting our own asset folder: move it aside instead of
            // deleting it before the new note is safely renamed into place.
            let backup = note_dir.join(format!(
                ".folio-old-assets-{}-{}",
                std::process::id(),
                next_id()
            ));
            fs::rename(&final_assets, &backup)?;
            backup_assets = Some(backup);
        }
        if let Err(e) = fs::rename(&tmp_assets, &final_assets) {
            if let Some(ref backup) = backup_assets {
                let _ = fs::rename(backup, &final_assets);
            }
            return Err(e.into());
        }
        tmp_assets_guard.disarm();
        installed_final_assets = Some(final_assets);
    }

    if let Err(e) = fs::rename(&tmp_note, &note_path) {
        if let Some(ref final_assets) = installed_final_assets {
            let _assets_lock = library.lock_assets_dir();
            let _ = fs::remove_dir_all(final_assets);
            if let Some(ref backup) = backup_assets {
                let _ = fs::rename(backup, final_assets);
            } else {
                let _ = fs::remove_dir(&assets_root);
            }
        }
        return Err(e.into());
    }
    tmp_note_guard.disarm();

    // The new note and its new assets are safely in place; remove old assets now.
    if let Some(backup) = backup_assets {
        let _ = fs::remove_dir_all(&backup);
    }
    let mut retired_asset_folders = Vec::new();
    for old in &old_asset_folders {
        let reused = reserved
            .asset_slug
            .as_deref()
            .is_some_and(|s| s.to_lowercase() == old.to_lowercase());
        if !reused {
            let _ = fs::remove_dir_all(assets_root.join(old));
            retired_asset_folders.push(old.clone());
        }
    }
    if !retired_asset_folders.is_empty() {
        let _assets_lock = library.lock_assets_dir();
        let _ = fs::remove_dir(&assets_root);
    }

    job.commit(note_path.clone(), &retired_asset_folders);

    Ok(ConvertReport {
        source: pdf.to_path_buf(),
        note: absolute_note_path(note_path),
        status: ConvertStatus::Written,
        title: doc.meta.title.clone(),
        figures: figures.len(),
        warnings,
    })
}

fn absolute_note_path(note_path: PathBuf) -> PathBuf {
    // Not canonicalize(): on Windows it yields `\\?\C:\...` paths, which
    // Obsidian's `open?path=` URI does not understand.
    std::path::absolute(&note_path).unwrap_or(note_path)
}

fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Removes a temporary file or directory on drop unless disarmed.
struct TempPathGuard {
    path: Option<PathBuf>,
    is_dir: bool,
}

impl TempPathGuard {
    fn file(path: PathBuf) -> Self {
        Self { path: Some(path), is_dir: false }
    }

    fn dir(path: PathBuf) -> Self {
        Self { path: Some(path), is_dir: true }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if self.is_dir {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// Extract single-level folder names referenced by `![[assets/<folder>/<file>]]`
/// embeds in an existing note so an overwrite cleans up only its own old assets.
fn extract_asset_folders(note_text: &str) -> Vec<String> {
    let mut folders = Vec::new();
    let mut rest = note_text;
    while let Some(start) = rest.find("![[") {
        rest = &rest[start + 3..];
        let Some(end) = rest.find("]]") else { break };
        let inner = &rest[..end];
        rest = &rest[end + 2..];

        let target = inner.split('|').next().unwrap_or("").trim();
        let normalized = target.replace('\\', "/");
        let Some(after_assets) = normalized.strip_prefix("assets/") else {
            continue;
        };
        let Some((folder, file)) = after_assets.split_once('/') else {
            continue;
        };
        if folder.is_empty()
            || file.is_empty()
            || folder == "."
            || folder == ".."
            || folder.starts_with('.')
            || folder.contains('\0')
        {
            continue;
        }
        if !folders
            .iter()
            .any(|existing: &String| existing.to_lowercase() == folder.to_lowercase())
        {
            folders.push(folder.to_owned());
        }
    }
    folders
}

/// Current UTC time as `YYYY-MM-DDTHH:MM:SSZ`, without a date crate.
fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_only_safe_asset_folders_from_embeds() {
        let note = "\
---
title: Demo
---

![[assets/my-paper/fig-01.png]]
![[assets/my-paper/fig-02.png|400]]
![[assets/other-slug/fig-03.png]]
![[assets/../escape/evil.png]]
![[assets/.hidden/x.png]]
![[other/folder/img.png]]
";
        assert_eq!(extract_asset_folders(note), vec!["my-paper", "other-slug"]);
    }

    #[test]
    fn timestamp_shape() {
        let t = now_iso8601();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
    }
}
