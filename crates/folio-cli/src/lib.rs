//! Conversion pipeline shared by the `folio` binary and the desktop app.
//!
//! ```text
//! pdf ──┬─ folio-images (Python, subprocess) ──► figures ─┐
//!       └─ folio_text::extract (Rust) ──► raw runs ───────┴► layout ► markdown ► note
//! ```

pub mod config;
mod crossref;
mod engine;
pub mod flows;
pub mod inputs;
mod library;
pub mod live;
pub mod note_safety;
pub mod note_writer;

pub use library::{Library, SkipReason};

/// Embedded agent skill document (`skills/folio/SKILL.md`).
pub const SKILL_MD: &str = include_str!("../../../skills/folio/SKILL.md");

use folio_core::layout::{self, LayoutOptions};
use folio_core::markdown::{self, RenderOptions};
use library::{AssetMarker, OwnedAssetFolder, ASSET_MARKER_FILE, RESTORE_TARGET_FILE};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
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
    /// Note already existed and `overwrite` was false, the same PDF was
    /// already converted earlier in this batch, or multiple notes matched.
    Skipped,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConvertReport {
    pub source: PathBuf,
    /// Absolute path of the note (written or the existing one when skipped).
    pub note: PathBuf,
    pub status: ConvertStatus,
    pub skip_reason: Option<SkipReason>,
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
        library::JobStart::Skip {
            note,
            reason,
            warning,
        } => {
            return Ok(ConvertReport {
                source: pdf.to_path_buf(),
                note: absolute_note_path(note),
                status: ConvertStatus::Skipped,
                skip_reason: Some(reason),
                title: None,
                figures: 0,
                warnings: vec![warning],
            });
        }
        library::JobStart::Proceed(guard) => guard,
    };

    // Reading the text would take the whole process down with a PDF made to
    // overflow the stack, which `folio-pdf` recognizes.
    if let Some(folio_pdf::PdfProblem::Unreadable(detail)) = folio_pdf::inspect(pdf).problem {
        anyhow::bail!("cannot read {}: {detail}", pdf.display());
    }

    let note_dir = library.dir().to_path_buf();
    fs::create_dir_all(&note_dir)?;

    let mut warnings = Vec::new();
    let mut engine_failure: Option<String> = None;

    // Keep temp assets in `note_dir` (same filesystem as `assets/`) so
    // `assets/` is never created until a conversion actually has figures.
    let tmp_assets = note_dir.join(format!(
        ".folio-tmp-assets-{}-{}",
        std::process::id(),
        next_id()
    ));
    let _tmp_assets_guard = TempPathGuard::dir(tmp_assets.clone());

    // Start the image engine first so it runs while Rust reads the text.
    let pending = if opts.no_images {
        None
    } else {
        let cfg = config::load();
        match engine::locate(cfg.python_engine.as_deref()) {
            None => {
                engine_failure = Some("image engine not found; set FOLIO_PY_ENGINE".into());
                warnings.push("image engine not found; set FOLIO_PY_ENGINE (images skipped)".into());
                None
            }
            Some(dir) => {
                fs::create_dir_all(&tmp_assets)?;
                match engine::spawn(&dir, pdf, &tmp_assets) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        let msg = format!("could not start image engine via uv: {e}");
                        warnings.push(format!("{msg} (images skipped)"));
                        engine_failure = Some(msg);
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
            engine_failure = Some(e);
            Vec::new()
        }
    };

    // Proven asset-folder ownership for overwrite: marker-verified folders first
    // (O(1) via Library), plus at most one unambiguous legacy unmarked folder.
    let assets_root = note_dir.join("assets");
    let mut owned_folders = if job.existing_note().is_some() {
        job.owned_marked_asset_folders()
    } else {
        Vec::new()
    };
    if let Some(existing_path) = job.existing_note() {
        if let Some(legacy_owned) = find_legacy_owned_folder(&note_dir, existing_path) {
            if !owned_folders
                .iter()
                .any(|f| f.slug.to_lowercase() == legacy_owned.slug.to_lowercase())
            {
                owned_folders.push(legacy_owned);
            }
        }
    }

    // Never replace a note that has figures with a figureless note when images
    // were requested and the image engine failed or was unavailable.
    if let (Some(reason), Some(existing_path)) = (&engine_failure, job.existing_note()) {
        let existing_has_figures = !owned_folders.is_empty()
            || fs::read_to_string(existing_path)
                .map(|text| has_any_asset_embed(&text))
                .unwrap_or(false);
        if existing_has_figures {
            anyhow::bail!(
                "refusing to overwrite note with existing figures because image extraction failed: {reason}"
            );
        }
    }

    let mut doc = layout::analyze(&raw, &figures, &LayoutOptions { source: source_name.clone() });
    if opts.crossref {
        if let Err(e) = crossref::enrich(&mut doc.meta) {
            warnings.push(e);
        }
    }

    let new_asset_files = if !figures.is_empty() {
        let files = list_generated_asset_files(&tmp_assets)?;
        library::write_asset_marker(
            &tmp_assets,
            &AssetMarker {
                source_id: source_id.clone(),
                files: files.clone(),
            },
        )?;
        files
    } else {
        Vec::new()
    };

    // Only reuse an owned folder in-place if none of the new generated figure
    // names collide with a user-added file inside that folder.
    let reusable_owned_slugs: Vec<String> = owned_folders
        .iter()
        .filter(|owned| {
            !has_user_file_collision(
                &assets_root.join(&owned.slug),
                &owned.generated_files,
                &new_asset_files,
            )
        })
        .map(|owned| owned.slug.clone())
        .collect();

    // Reserve a unique note path and (only when figures were extracted) a
    // unique asset folder under the library lock.
    let base_name = note_safety::guard_note_filename(&markdown::note_file_name(
        doc.meta.title.as_deref(),
        &source_name,
    ));
    let reserved = job.reserve_output(&base_name, !figures.is_empty(), &reusable_owned_slugs);
    let mut note_path = reserved.note_path;

    let mut staged_in_place: Option<(StagedInPlaceAssets, Vec<String>)> = None;
    let mut installed_new_folder: Option<PathBuf> = None;
    let mut active_asset_slug: Option<String> = None;

    // Claim and populate the asset folder before rendering the note so that if
    // another process claimed the initial slug via `AlreadyExists`, the note's
    // embeds point to the exact folder we atomically created.
    if let Some(mut slug) = reserved.asset_slug {
        let reused_owned = owned_folders
            .iter()
            .find(|f| f.slug.to_lowercase() == slug.to_lowercase());

        if let Some(owned) = reused_owned.filter(|_| assets_root.join(&slug).is_dir()) {
            let final_assets = assets_root.join(&slug);
            let backup_dir = note_dir.join(format!(
                ".folio-old-assets-{}-{}",
                std::process::id(),
                next_id()
            ));
            let staged = StagedInPlaceAssets::install(
                &final_assets,
                &slug,
                &tmp_assets,
                &backup_dir,
                &new_asset_files,
            )?;
            staged_in_place = Some((staged, owned.generated_files.clone()));
            active_asset_slug = Some(slug);
        } else {
            let base_slug = {
                let stem = note_path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                let raw = markdown::slug(&stem);
                if raw.is_empty() {
                    "note".to_string()
                } else {
                    raw
                }
            };
            let final_assets = loop {
                let candidate = assets_root.join(&slug);
                let created = {
                    let _assets_lock = library.lock_assets_dir();
                    fs::create_dir_all(&assets_root)?;
                    fs::create_dir(&candidate)
                };
                match created {
                    Ok(()) => break candidate,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        slug = job.advance_asset_slug(&base_slug, &slug);
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            if let Err(e) = move_staged_asset_files(&tmp_assets, &final_assets, &new_asset_files) {
                let _assets_lock = library.lock_assets_dir();
                let _ = fs::remove_dir_all(&final_assets);
                let _ = fs::remove_dir(&assets_root);
                return Err(e.into());
            }
            installed_new_folder = Some(final_assets);
            active_asset_slug = Some(slug);
        }
    }

    let assets_rel = active_asset_slug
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
    let tmp_note = note_dir.join(format!(
        ".folio-tmp-note-{}-{}.tmp",
        std::process::id(),
        next_id()
    ));
    let mut tmp_note_guard = TempPathGuard::file(tmp_note.clone());
    let write_and_publish: io::Result<()> = (|| {
        fs::write(&tmp_note, &text)?;
        if job.existing_note().is_some() {
            fs::rename(&tmp_note, &note_path)?;
            tmp_note_guard.disarm();
        } else {
            loop {
                match publish_new_note_atomically(&tmp_note, &note_path, &text) {
                    Ok(()) => {
                        let _ = fs::remove_file(&tmp_note);
                        tmp_note_guard.disarm();
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        note_path = job.advance_note_name(&base_name, &note_path);
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    })();

    if let Err(e) = write_and_publish {
        if let Some((staged, _)) = staged_in_place {
            staged.rollback();
        }
        if let Some(ref final_assets) = installed_new_folder {
            let _assets_lock = library.lock_assets_dir();
            let _ = fs::remove_dir_all(final_assets);
            let _ = fs::remove_dir(&assets_root);
        }
        return Err(e.into());
    }

    // The new note and its new assets are safely in place; remove obsolete
    // Folio-generated files now while keeping any user-added files intact.
    if let Some((staged, old_generated_files)) = staged_in_place {
        staged.commit(&old_generated_files, &new_asset_files);
    }

    // With `--no-images` and `--overwrite`, keep existing generated figures on
    // disk so nothing is lost if the user skipped images temporarily.
    let mut retired_asset_folders = Vec::new();
    let mut unmarked_asset_folders = Vec::new();
    if !opts.no_images {
        for owned in &owned_folders {
            let reused = active_asset_slug
                .as_deref()
                .is_some_and(|s| s.to_lowercase() == owned.slug.to_lowercase());
            if !reused {
                match cleanup_unused_owned_folder(&assets_root, owned) {
                    FolderCleanup::Removed => retired_asset_folders.push(owned.slug.clone()),
                    FolderCleanup::KeptUserFiles => unmarked_asset_folders.push(owned.slug.clone()),
                }
            }
        }
        if !retired_asset_folders.is_empty() {
            let _assets_lock = library.lock_assets_dir();
            let _ = fs::remove_dir(&assets_root);
        }
    }

    job.commit(
        note_path.clone(),
        active_asset_slug.as_deref(),
        &retired_asset_folders,
        &unmarked_asset_folders,
    );

    Ok(ConvertReport {
        source: pdf.to_path_buf(),
        note: absolute_note_path(note_path),
        status: ConvertStatus::Written,
        skip_reason: None,
        title: doc.meta.title.clone(),
        figures: figures.len(),
        warnings,
    })
}

/// Publish a brand-new note without replacing any existing file, even one
/// created concurrently by another process.
///
/// Prefers `hard_link` from the already-written temporary file (zero empty-file
/// window, atomic on POSIX and Windows NTFS) and falls back to `create_new` on
/// filesystems without hard-link support (removing the file if writing fails).
fn publish_new_note_atomically(tmp_note: &Path, note_path: &Path, content: &str) -> io::Result<()> {
    match fs::hard_link(tmp_note, note_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => write_new_note_create_new(note_path, content),
    }
}

fn write_new_note_create_new(note_path: &Path, content: &str) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(note_path)?;
    if let Err(e) = file.write_all(content.as_bytes()).and_then(|()| file.flush()) {
        drop(file);
        let _ = fs::remove_file(note_path);
        return Err(e);
    }
    Ok(())
}

fn move_staged_asset_files(
    tmp_assets: &Path,
    final_assets: &Path,
    new_files: &[String],
) -> io::Result<()> {
    for name in new_files {
        fs::rename(tmp_assets.join(name), final_assets.join(name))?;
    }
    fs::rename(
        tmp_assets.join(ASSET_MARKER_FILE),
        final_assets.join(ASSET_MARKER_FILE),
    )?;
    Ok(())
}

fn list_generated_asset_files(dir: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            if library::is_safe_asset_file_name(name) {
                files.push(name.to_owned());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn has_user_file_collision(
    folder_path: &Path,
    old_generated_files: &[String],
    new_files: &[String],
) -> bool {
    let old_set: HashSet<String> = old_generated_files
        .iter()
        .map(|f| f.to_lowercase())
        .collect();
    new_files.iter().any(|name| {
        !old_set.contains(&name.to_lowercase()) && folder_path.join(name).exists()
    })
}

/// Safely installs new Folio-generated files + `.folio-source` into an existing
/// owned asset folder without touching user files, with full rollback on error.
struct StagedInPlaceAssets {
    final_dir: PathBuf,
    backup_dir: PathBuf,
    backed_up: Vec<String>,
    installed: Vec<String>,
}

impl StagedInPlaceAssets {
    fn install(
        final_dir: &Path,
        target_slug: &str,
        tmp_assets: &Path,
        backup_dir: &Path,
        new_files: &[String],
    ) -> io::Result<Self> {
        fs::create_dir_all(backup_dir)?;
        // Record the target folder slug first so a killed run can restore
        // missing files on the next `Library::open`.
        fs::write(backup_dir.join(RESTORE_TARGET_FILE), target_slug)?;
        let mut staged = Self {
            final_dir: final_dir.to_path_buf(),
            backup_dir: backup_dir.to_path_buf(),
            backed_up: Vec::new(),
            installed: Vec::new(),
        };

        let result: io::Result<()> = (|| {
            let old_marker = final_dir.join(ASSET_MARKER_FILE);
            if old_marker.exists() {
                fs::rename(&old_marker, backup_dir.join(ASSET_MARKER_FILE))?;
                staged.backed_up.push(ASSET_MARKER_FILE.to_owned());
            }

            for name in new_files {
                let dst = final_dir.join(name);
                if dst.exists() {
                    fs::rename(&dst, backup_dir.join(name))?;
                    staged.backed_up.push(name.clone());
                }
                fs::rename(tmp_assets.join(name), &dst)?;
                staged.installed.push(name.clone());
            }

            fs::rename(
                tmp_assets.join(ASSET_MARKER_FILE),
                final_dir.join(ASSET_MARKER_FILE),
            )?;
            staged.installed.push(ASSET_MARKER_FILE.to_owned());
            Ok(())
        })();

        match result {
            Ok(()) => Ok(staged),
            Err(e) => {
                staged.rollback();
                Err(e)
            }
        }
    }

    fn rollback(self) {
        for name in &self.installed {
            let _ = fs::remove_file(self.final_dir.join(name));
        }
        for name in &self.backed_up {
            let _ = fs::rename(self.backup_dir.join(name), self.final_dir.join(name));
        }
        let _ = fs::remove_dir_all(&self.backup_dir);
    }

    fn commit(self, old_generated_files: &[String], new_files: &[String]) {
        let _ = fs::remove_dir_all(&self.backup_dir);
        let new_lower: HashSet<String> = new_files.iter().map(|f| f.to_lowercase()).collect();
        for old in old_generated_files {
            if library::is_safe_asset_file_name(old) && !new_lower.contains(&old.to_lowercase()) {
                let _ = fs::remove_file(self.final_dir.join(old));
            }
        }
    }
}

enum FolderCleanup {
    Removed,
    KeptUserFiles,
}

fn cleanup_unused_owned_folder(assets_root: &Path, owned: &OwnedAssetFolder) -> FolderCleanup {
    let folder = assets_root.join(&owned.slug);
    for file in &owned.generated_files {
        if library::is_safe_asset_file_name(file) {
            let _ = fs::remove_file(folder.join(file));
        }
    }
    let _ = fs::remove_file(folder.join(ASSET_MARKER_FILE));
    match fs::remove_dir(&folder) {
        Ok(()) => FolderCleanup::Removed,
        Err(e) if e.kind() == io::ErrorKind::NotFound => FolderCleanup::Removed,
        Err(_) => FolderCleanup::KeptUserFiles,
    }
}

/// Legacy ownership fallback for unmarked folders (created by older Folio
/// versions without `.folio-source`).
///
/// A folder without a marker counts as owned ONLY if:
/// 1. Its name equals `slug(existing_note stem)` (non-empty),
/// 2. It has no `.folio-source` marker file,
/// 3. `existing_note` embeds at least one file inside `assets/<slug>/`, and
/// 4. No other `.md` note in `note_dir` embeds `assets/<slug>/` (when in doubt
///    or on read error, leave it alone).
fn find_legacy_owned_folder(note_dir: &Path, existing_note: &Path) -> Option<OwnedAssetFolder> {
    let stem = existing_note.file_stem()?.to_string_lossy();
    let expected_slug = markdown::slug(&stem);
    if expected_slug.is_empty() {
        return None;
    }

    let folder = note_dir.join("assets").join(&expected_slug);
    if !folder.is_dir() || folder.join(ASSET_MARKER_FILE).exists() {
        return None;
    }

    let existing_text = fs::read_to_string(existing_note).ok()?;
    let generated_files = extract_embedded_files_for_folder(&existing_text, &expected_slug);
    if generated_files.is_empty() {
        return None;
    }

    let existing_key = fs::canonicalize(existing_note).unwrap_or_else(|_| existing_note.to_path_buf());
    let entries = fs::read_dir(note_dir).ok()?;
    for entry in entries {
        let Ok(entry) = entry else { return None };
        let path = entry.path();
        let is_md = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        if !is_md || !path.is_file() {
            continue;
        }
        let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if key == existing_key {
            continue;
        }
        // When in doubt (unreadable sibling note), refuse to claim the unmarked folder.
        let Ok(other_text) = fs::read_to_string(&path) else {
            return None;
        };
        if embeds_asset_folder(&other_text, &expected_slug) {
            return None;
        }
    }

    Some(OwnedAssetFolder {
        slug: expected_slug,
        generated_files,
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

/// Iterate `(folder, rest_after_folder)` pairs for `![[assets/<folder>/<rest>]]` embeds.
fn visit_asset_embeds(note_text: &str, mut f: impl FnMut(&str, &str)) {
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
        f(folder, file);
    }
}

fn has_any_asset_embed(note_text: &str) -> bool {
    let mut found = false;
    visit_asset_embeds(note_text, |_, _| found = true);
    found
}

fn embeds_asset_folder(note_text: &str, slug: &str) -> bool {
    let target = slug.to_lowercase();
    let mut found = false;
    visit_asset_embeds(note_text, |folder, _| {
        if folder.to_lowercase() == target {
            found = true;
        }
    });
    found
}

fn extract_embedded_files_for_folder(note_text: &str, slug: &str) -> Vec<String> {
    let target = slug.to_lowercase();
    let mut files = Vec::new();
    visit_asset_embeds(note_text, |folder, file| {
        if folder.to_lowercase() == target
            && library::is_safe_asset_file_name(file)
            && !files
                .iter()
                .any(|existing: &String| existing.to_lowercase() == file.to_lowercase())
        {
            files.push(file.to_owned());
        }
    });
    files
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
    fn extracts_only_safe_embedded_files_for_matching_folder() {
        let note = "\
---
title: Demo
---

![[assets/my-paper/fig-01.png]]
![[assets/my-paper/fig-02.png|400]]
![[assets/my-paper/sub/nested.png]]
![[assets/my-paper/.folio-source]]
![[assets/other-slug/fig-03.png]]
![[assets/../escape/evil.png]]
![[assets/.hidden/x.png]]
![[other/folder/img.png]]
";
        assert_eq!(
            extract_embedded_files_for_folder(note, "my-paper"),
            vec!["fig-01.png", "fig-02.png"]
        );
        assert!(embeds_asset_folder(note, "other-slug"));
        assert!(!embeds_asset_folder(note, "escape"));
        assert!(has_any_asset_embed(note));
    }

    #[test]
    fn create_new_fallback_never_overwrites_existing_file() {
        let root = std::env::temp_dir().join(format!(
            "folio-create-new-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let target = root.join("Paper.md");

        write_new_note_create_new(&target, "first").unwrap();
        let err = write_new_note_create_new(&target, "second").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&target).unwrap(), "first");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn staged_in_place_assets_rollback_restores_old_files_and_keeps_user_files() {
        let root = std::env::temp_dir().join(format!(
            "folio-staged-rollback-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let final_dir = root.join("final");
        let tmp_dir = root.join("tmp");
        let backup_dir = root.join("backup");
        fs::create_dir_all(&final_dir).unwrap();
        fs::create_dir_all(&tmp_dir).unwrap();

        fs::write(final_dir.join("fig-1.png"), b"old fig 1").unwrap();
        fs::write(final_dir.join("fig-obsolete.png"), b"old obsolete").unwrap();
        fs::write(final_dir.join("user.png"), b"user bytes").unwrap();
        library::write_asset_marker(
            &final_dir,
            &AssetMarker {
                source_id: "h1".into(),
                files: vec!["fig-1.png".into(), "fig-obsolete.png".into()],
            },
        )
        .unwrap();

        fs::write(tmp_dir.join("fig-1.png"), b"new fig 1").unwrap();
        fs::write(tmp_dir.join("fig-2.png"), b"new fig 2").unwrap();
        library::write_asset_marker(
            &tmp_dir,
            &AssetMarker {
                source_id: "h1".into(),
                files: vec!["fig-1.png".into(), "fig-2.png".into()],
            },
        )
        .unwrap();

        let staged = StagedInPlaceAssets::install(
            &final_dir,
            "final",
            &tmp_dir,
            &backup_dir,
            &["fig-1.png".to_string(), "fig-2.png".to_string()],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(backup_dir.join(RESTORE_TARGET_FILE)).unwrap(),
            "final"
        );
        staged.rollback();

        assert_eq!(fs::read(final_dir.join("fig-1.png")).unwrap(), b"old fig 1");
        assert_eq!(
            fs::read(final_dir.join("fig-obsolete.png")).unwrap(),
            b"old obsolete"
        );
        assert_eq!(fs::read(final_dir.join("user.png")).unwrap(), b"user bytes");
        assert!(!final_dir.join("fig-2.png").exists());
        assert!(!backup_dir.exists());
        let restored = library::read_asset_marker(&final_dir).unwrap();
        assert_eq!(restored.files, vec!["fig-1.png", "fig-obsolete.png"]);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn timestamp_shape() {
        let t = now_iso8601();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
    }
}
