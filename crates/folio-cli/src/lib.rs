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
    /// Note already existed and `overwrite` was false.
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
    let note_dir = library.dir().to_path_buf();
    fs::create_dir_all(&note_dir)?;

    // A note made from the same source file counts as "this article": never
    // touch it unless asked to (the owner edits notes after conversion).
    let existing = find_note_by_source(&note_dir, &source_name);
    if let (Some(note), false) = (&existing, opts.overwrite) {
        return Ok(ConvertReport {
            source: pdf.to_path_buf(),
            note: note.clone(),
            status: ConvertStatus::Skipped,
            title: None,
            figures: 0,
            warnings: vec!["note already exists; use --overwrite to replace it".into()],
        });
    }

    let mut warnings = Vec::new();

    // Start the image engine first so it runs while Rust reads the text.
    let assets_root = note_dir.join("assets");
    let tmp_assets = assets_root.join(format!(".folio-tmp-{}-{}", std::process::id(), next_id()));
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
            let _ = fs::remove_dir_all(&tmp_assets);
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

    // Choose the note path: replace our own note, otherwise avoid clobbering
    // another article that happens to share the title.
    let note_path = match existing {
        Some(path) => path,
        None => unique_note_path(&note_dir, &markdown::note_file_name(doc.meta.title.as_deref(), &source_name)),
    };
    let stem = note_path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let slug = markdown::slug(&stem);
    let assets_rel = format!("assets/{slug}");

    let final_assets = assets_root.join(&slug);
    if final_assets.exists() {
        fs::remove_dir_all(&final_assets)?;
    }
    if !figures.is_empty() {
        fs::rename(&tmp_assets, &final_assets)?;
    } else if tmp_assets.exists() {
        let _ = fs::remove_dir_all(&tmp_assets);
    }
    // Do not leave an empty `assets/` behind.
    let _ = fs::remove_dir(&assets_root);

    let text = markdown::render(
        &doc,
        &RenderOptions {
            assets_dir: assets_rel,
            keep_alignment: opts.keep_alignment,
            converted_at: now_iso8601(),
            source_id: String::new(),
        },
    );
    fs::write(&note_path, text)?;

    Ok(ConvertReport {
        source: pdf.to_path_buf(),
        // Not canonicalize(): on Windows it yields `\\?\C:\...` paths, which
        // Obsidian's `open?path=` URI does not understand.
        note: std::path::absolute(&note_path).unwrap_or(note_path),
        status: ConvertStatus::Written,
        title: doc.meta.title.clone(),
        figures: figures.len(),
        warnings,
    })
}

fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Find a note in `dir` whose frontmatter `source:` equals `source`.
fn find_note_by_source(dir: &Path, source: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        if frontmatter_source(&text).as_deref() == Some(source) {
            return Some(path);
        }
    }
    None
}

fn frontmatter_source(text: &str) -> Option<String> {
    let body = text.strip_prefix("---\n")?;
    let end = body.find("\n---")?;
    body[..end].lines().find_map(|line| {
        let v = line.strip_prefix("source:")?.trim();
        let v = if v.len() >= 2 && (v.starts_with('"') && v.ends_with('"')) {
            v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
        } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
            v[1..v.len() - 1].replace("''", "'")
        } else {
            v.to_owned()
        };
        Some(v)
    })
}

/// `Title.md`, or `Title (2).md`, `Title (3).md`... if taken.
fn unique_note_path(dir: &Path, file_name: &str) -> PathBuf {
    let first = dir.join(file_name);
    if !first.exists() {
        return first;
    }
    let stem = file_name.strip_suffix(".md").unwrap_or(file_name);
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).md")))
        .find(|p| !p.exists())
        .expect("unbounded range")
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
    fn reads_source_from_frontmatter() {
        let note = "---\ntitle: X\nsource: \"a: b.pdf\"\n---\n\nbody\nsource: nope\n";
        assert_eq!(frontmatter_source(note).as_deref(), Some("a: b.pdf"));
        assert_eq!(frontmatter_source("---\nsource: plain.pdf\n---\n").as_deref(), Some("plain.pdf"));
        assert_eq!(frontmatter_source("no frontmatter"), None);
    }

    #[test]
    fn suffixes_taken_names() {
        let dir = std::env::temp_dir().join(format!("folio-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Paper.md"), "").unwrap();
        fs::write(dir.join("Paper (2).md"), "").unwrap();
        assert_eq!(unique_note_path(&dir, "Paper.md"), dir.join("Paper (3).md"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn timestamp_shape() {
        let t = now_iso8601();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
    }
}
