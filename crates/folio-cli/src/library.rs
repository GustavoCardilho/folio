//! The destination folder, shared by every conversion of a batch.
//!
//! `Library::open` scans the destination once (reading only note frontmatter
//! and `.folio-source` asset markers), cleans stale `.folio-tmp-*` entries,
//! restores missing files from `.folio-old-assets-*` backups without deleting
//! them, and coordinates identity matching, duplicate suppression, and
//! case-insensitive note / asset-folder reservation across parallel conversions.

use anyhow::Context;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// Cap on bytes read from a single note's frontmatter so malformed files
/// starting with `---` and lacking a closing delimiter never read megabytes.
const MAX_FRONTMATTER_BYTES: usize = 64 * 1024;

/// Hidden marker placed inside each asset folder Folio creates, recording
/// which PDF (`source_id`) owns the folder and which file names Folio generated.
pub(crate) const ASSET_MARKER_FILE: &str = ".folio-source";

/// Metadata file inside `.folio-old-assets-*` naming the asset folder slug the
/// backup belongs to, so a killed run can be recovered on the next `Library::open`.
pub(crate) const RESTORE_TARGET_FILE: &str = ".folio-restore-target";

/// Age threshold after which orphaned temporary entries are considered stale
/// even on platforms where process liveness cannot be checked without FFI.
const STALE_TEMP_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    AlreadyExists,
    DuplicateInBatch,
    AmbiguousNote,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct AssetMarker {
    pub source_id: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedAssetFolder {
    pub slug: String,
    pub generated_files: Vec<String>,
}

#[derive(Debug)]
struct LibraryShared {
    dir: PathBuf,
    state: Mutex<LibraryState>,
    condvar: Condvar,
    assets_dir_lock: Mutex<()>,
    next_batch_id: AtomicU64,
}

/// Handle to an indexed destination folder for one conversion batch.
///
/// Use [`Library::new_batch`] to create a cheap handle for a new batch that
/// shares the index, in-flight locks, and name reservations while getting its
/// own duplicate-in-batch settled set.
#[derive(Debug)]
pub struct Library {
    shared: Arc<LibraryShared>,
    batch_id: u64,
}

impl Drop for Library {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.settled_by_batch.remove(&self.batch_id);
    }
}

#[derive(Debug, Default)]
struct LibraryState {
    /// Notes indexed by content hash (`source_id`). Stored as a `Vec` so
    /// multiple matching notes are detected instead of silently guessing.
    by_source_id: HashMap<String, Vec<PathBuf>>,
    /// Legacy notes (no `source_id`) indexed by frontmatter `source`.
    /// At most one PDF per batch may claim a given entry.
    legacy_by_source: HashMap<String, PathBuf>,
    /// Per-batch `source_id`s already settled (written or skipped).
    /// A second copy of the same PDF in the *same* batch is always skipped,
    /// even when `overwrite` is true, while later batches get a fresh set.
    settled_by_batch: HashMap<u64, HashMap<String, PathBuf>>,
    /// `source_id`s currently being converted by any thread or batch.
    in_flight: HashSet<String>,
    /// Case-folded (`to_lowercase()`) file names taken in `dir`.
    taken_notes: HashSet<String>,
    /// Case-folded (`to_lowercase()`) folder names taken in `dir/assets`.
    taken_asset_dirs: HashSet<String>,
    /// Marked asset folders indexed by `source_id` from `.folio-source`.
    asset_dirs_by_source_id: HashMap<String, Vec<String>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteIdentity {
    pub source: Option<String>,
    pub source_id: Option<String>,
}

pub(crate) enum JobStart<'a> {
    Skip {
        note: PathBuf,
        reason: SkipReason,
        warning: String,
    },
    Proceed(JobGuard<'a>),
}

#[derive(Debug)]
pub(crate) struct ReservedOutput {
    pub note_path: PathBuf,
    pub asset_slug: Option<String>,
}

/// RAII guard for an in-flight conversion. Dropping without calling `commit`
/// releases the `in_flight` marker, any newly reserved note/asset names, and
/// any claimed legacy note, then wakes waiters.
#[derive(Debug)]
pub(crate) struct JobGuard<'a> {
    library: &'a Library,
    source_id: String,
    existing: Option<PathBuf>,
    claimed_legacy_source: Option<String>,
    reserved_note_key: Option<String>,
    reserved_asset_key: Option<String>,
    committed: bool,
}

impl Library {
    /// Scan `dir` once and index existing notes by frontmatter identity and
    /// existing asset folders by their `.folio-source` marker.
    ///
    /// Also cleans stale `.folio-tmp-*` entries (older than 24 h or belonging
    /// to a provably dead process) and restores missing files from stale
    /// `.folio-old-assets-*` backups without deleting those backups.
    /// A missing directory yields an empty library without creating it.
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        let mut state = LibraryState::default();
        let assets_root = dir.join("assets");

        match fs::read_dir(dir) {
            Ok(entries) => {
                let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                paths.sort();

                let mut line_buf = Vec::with_capacity(256);
                for path in paths {
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.starts_with(".folio-tmp-") {
                        cleanup_if_stale_temp(&path, name);
                        continue;
                    }
                    if name.starts_with(".folio-old-assets-") {
                        recover_old_assets_backup(&assets_root, &path, name);
                        continue;
                    }
                    state.taken_notes.insert(name.to_lowercase());

                    let is_md = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
                    if !is_md || !path.is_file() {
                        continue;
                    }

                    let identity = read_note_identity(&path, &mut line_buf);
                    if let Some(id) = identity.source_id {
                        // A note with `source_id` only ever matches by `source_id`,
                        // never by file name. Keep every match so ambiguous notes
                        // are never guessed on overwrite.
                        state.by_source_id.entry(id).or_default().push(path);
                    } else if let Some(src) = identity.source {
                        state.legacy_by_source.entry(src).or_insert(path);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("cannot read destination {}", dir.display()));
            }
        }

        if let Ok(entries) = fs::read_dir(&assets_root) {
            let mut asset_entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            asset_entries.sort();
            for entry_path in asset_entries {
                let Some(name) = entry_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.starts_with(".folio-tmp-") {
                    cleanup_if_stale_temp(&entry_path, name);
                    continue;
                }
                if name.starts_with(".folio-old-") {
                    continue;
                }
                state.taken_asset_dirs.insert(name.to_lowercase());
                if entry_path.is_dir() {
                    if let Some(marker) = read_asset_marker(&entry_path) {
                        state
                            .asset_dirs_by_source_id
                            .entry(marker.source_id)
                            .or_default()
                            .push(name.to_owned());
                    }
                }
            }
        }

        let shared = Arc::new(LibraryShared {
            dir: dir.to_path_buf(),
            state: Mutex::new(state),
            condvar: Condvar::new(),
            assets_dir_lock: Mutex::new(()),
            next_batch_id: AtomicU64::new(2),
        });

        Ok(Self {
            shared,
            batch_id: 1,
        })
    }

    /// Create a cheap handle sharing the index, in-flight serialization, and
    /// name/asset reservations, with its own per-batch settled set.
    pub fn new_batch(&self) -> Library {
        let batch_id = self.shared.next_batch_id.fetch_add(1, Ordering::Relaxed);
        Library {
            shared: Arc::clone(&self.shared),
            batch_id,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.shared.dir
    }

    /// Coordinate matching and duplicate suppression for one PDF.
    ///
    /// If another worker (in this or any overlapping batch) is currently
    /// converting the exact same `source_id`, waits for it to settle so two
    /// batches never convert the same PDF simultaneously and duplicates within
    /// the same batch receive the written note's path.
    pub(crate) fn begin_job(
        &self,
        source_id: &str,
        source_name: &str,
        overwrite: bool,
    ) -> JobStart<'_> {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if state.in_flight.contains(source_id) {
                state = self
                    .shared
                    .condvar
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            }

            // 1. Check whether this exact PDF already settled in THIS batch.
            let settled_note = state
                .settled_by_batch
                .get(&self.batch_id)
                .and_then(|m| m.get(source_id))
                .cloned();
            if let Some(note) = settled_note {
                if note.exists() {
                    return JobStart::Skip {
                        note,
                        reason: SkipReason::DuplicateInBatch,
                        warning: "duplicate PDF in this batch; already converted".into(),
                    };
                }
                // Note was deleted from disk since it settled: forget it and convert.
                if let Some(batch) = state.settled_by_batch.get_mut(&self.batch_id) {
                    batch.remove(source_id);
                }
                forget_missing_note(&mut state, source_id, &note);
            }

            // 2. Check existing notes matching `source_id`, pruning any that vanished from disk.
            let live_matches = prune_and_get_live_matches(&mut state, source_id);
            if live_matches.len() > 1 {
                let first = live_matches[0].clone();
                if overwrite {
                    let names: Vec<String> = live_matches
                        .iter()
                        .map(|p| {
                            p.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| p.display().to_string())
                        })
                        .collect();
                    return JobStart::Skip {
                        note: first,
                        reason: SkipReason::AmbiguousNote,
                        warning: format!(
                            "multiple notes match this PDF; left all untouched: {}",
                            names.join(", ")
                        ),
                    };
                }
                state
                    .settled_by_batch
                    .entry(self.batch_id)
                    .or_default()
                    .insert(source_id.to_owned(), first.clone());
                return JobStart::Skip {
                    note: first,
                    reason: SkipReason::AlreadyExists,
                    warning: "note already exists; use --overwrite to replace it".into(),
                };
            } else if live_matches.len() == 1 {
                let existing = live_matches[0].clone();
                if !overwrite {
                    state
                        .settled_by_batch
                        .entry(self.batch_id)
                        .or_default()
                        .insert(source_id.to_owned(), existing.clone());
                    return JobStart::Skip {
                        note: existing,
                        reason: SkipReason::AlreadyExists,
                        warning: "note already exists; use --overwrite to replace it".into(),
                    };
                }
                state.in_flight.insert(source_id.to_owned());
                return JobStart::Proceed(JobGuard {
                    library: self,
                    source_id: source_id.to_owned(),
                    existing: Some(existing),
                    claimed_legacy_source: None,
                    reserved_note_key: None,
                    reserved_asset_key: None,
                    committed: false,
                });
            }

            // 3. Check unclaimed legacy note (no `source_id`, matching `source:`).
            if let Some(legacy_note) = state.legacy_by_source.remove(source_name) {
                if !legacy_note.exists() {
                    if let Some(name) = legacy_note.file_name().and_then(|n| n.to_str()) {
                        state.taken_notes.remove(&name.to_lowercase());
                    }
                } else if !overwrite {
                    state
                        .by_source_id
                        .entry(source_id.to_owned())
                        .or_default()
                        .push(legacy_note.clone());
                    state
                        .settled_by_batch
                        .entry(self.batch_id)
                        .or_default()
                        .insert(source_id.to_owned(), legacy_note.clone());
                    return JobStart::Skip {
                        note: legacy_note,
                        reason: SkipReason::AlreadyExists,
                        warning: "note already exists; use --overwrite to replace it".into(),
                    };
                } else {
                    state.in_flight.insert(source_id.to_owned());
                    return JobStart::Proceed(JobGuard {
                        library: self,
                        source_id: source_id.to_owned(),
                        existing: Some(legacy_note),
                        claimed_legacy_source: Some(source_name.to_owned()),
                        reserved_note_key: None,
                        reserved_asset_key: None,
                        committed: false,
                    });
                }
            }

            // 4. New PDF.
            state.in_flight.insert(source_id.to_owned());
            return JobStart::Proceed(JobGuard {
                library: self,
                source_id: source_id.to_owned(),
                existing: None,
                claimed_legacy_source: None,
                reserved_note_key: None,
                reserved_asset_key: None,
                committed: false,
            });
        }
    }

    /// Synchronizes creation and empty-directory removal of `<dir>/assets`
    /// so concurrent conversions never race on creating/deleting `assets/`.
    pub(crate) fn lock_assets_dir(&self) -> MutexGuard<'_, ()> {
        self.shared
            .assets_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

fn forget_missing_note(state: &mut LibraryState, source_id: &str, missing: &Path) {
    if let Some(name) = missing.file_name().and_then(|n| n.to_str()) {
        state.taken_notes.remove(&name.to_lowercase());
    }
    if let Some(list) = state.by_source_id.get_mut(source_id) {
        list.retain(|p| p != missing && p.exists());
        if list.is_empty() {
            state.by_source_id.remove(source_id);
        }
    }
}

fn prune_and_get_live_matches(state: &mut LibraryState, source_id: &str) -> Vec<PathBuf> {
    let Some(list) = state.by_source_id.get_mut(source_id) else {
        return Vec::new();
    };
    let mut removed_names = Vec::new();
    list.retain(|p| {
        if p.exists() {
            true
        } else {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                removed_names.push(name.to_lowercase());
            }
            false
        }
    });
    let live = list.clone();
    if live.is_empty() {
        state.by_source_id.remove(source_id);
    }
    for name in removed_names {
        state.taken_notes.remove(&name);
    }
    live
}

impl JobGuard<'_> {
    pub(crate) fn existing_note(&self) -> Option<&Path> {
        self.existing.as_deref()
    }

    /// Return asset folders whose `.folio-source` marker proves ownership by
    /// this PDF's `source_id`.
    pub(crate) fn owned_marked_asset_folders(&self) -> Vec<OwnedAssetFolder> {
        let candidates = {
            let state = self
                .library
                .shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state
                .asset_dirs_by_source_id
                .get(&self.source_id)
                .cloned()
                .unwrap_or_default()
        };

        let assets_root = self.library.dir().join("assets");
        let mut owned = Vec::new();
        for slug in candidates {
            let folder = assets_root.join(&slug);
            if let Some(marker) = read_asset_marker(&folder) {
                if marker.source_id == self.source_id {
                    owned.push(OwnedAssetFolder {
                        slug,
                        generated_files: marker.files,
                    });
                }
            }
        }
        owned
    }

    /// Reserve a case-insensitively unique note path (for new notes) and,
    /// when `need_assets` is true, a unique asset folder slug.
    ///
    /// `reusable_owned_slugs` must contain ONLY folders whose ownership by
    /// this PDF has already been proven and that have no user-file filename
    /// collision with the new figures.
    pub(crate) fn reserve_output(
        &mut self,
        base_note_file_name: &str,
        need_assets: bool,
        reusable_owned_slugs: &[String],
    ) -> ReservedOutput {
        let mut state = self
            .library
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let note_path = if let Some(existing) = &self.existing {
            existing.clone()
        } else {
            let file_name = pick_unique_note_name(
                self.library.dir(),
                &state.taken_notes,
                base_note_file_name,
            );
            let key = file_name.to_lowercase();
            state.taken_notes.insert(key.clone());
            self.reserved_note_key = Some(key);
            self.library.dir().join(file_name)
        };

        let asset_slug = if need_assets {
            let stem = note_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            let raw_slug = folio_core::markdown::slug(&stem);
            let base_slug = if raw_slug.is_empty() {
                "note".to_string()
            } else {
                raw_slug
            };
            let base_key = base_slug.to_lowercase();
            let assets_root = self.library.dir().join("assets");

            let chosen = if let Some(reused) = reusable_owned_slugs
                .iter()
                .find(|o| o.to_lowercase() == base_key)
                .cloned()
            {
                state.taken_asset_dirs.insert(reused.to_lowercase());
                reused
            } else if !state.taken_asset_dirs.contains(&base_key)
                && !assets_root.join(&base_slug).exists()
            {
                state.taken_asset_dirs.insert(base_key.clone());
                self.reserved_asset_key = Some(base_key);
                base_slug
            } else if let Some(reused) = reusable_owned_slugs.first().cloned() {
                state.taken_asset_dirs.insert(reused.to_lowercase());
                reused
            } else {
                let slug = pick_unique_asset_slug(
                    &assets_root,
                    &state.taken_asset_dirs,
                    &base_slug,
                );
                let key = slug.to_lowercase();
                state.taken_asset_dirs.insert(key.clone());
                self.reserved_asset_key = Some(key);
                slug
            };
            Some(chosen)
        } else {
            None
        };

        ReservedOutput {
            note_path,
            asset_slug,
        }
    }

    /// Called when an atomic cross-process note creation gets `AlreadyExists`.
    /// Leaves the colliding name marked as taken in `Library` and reserves the
    /// next free candidate for this job.
    pub(crate) fn advance_note_name(&mut self, base_note_file_name: &str, colliding: &Path) -> PathBuf {
        let mut state = self
            .library
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(name) = colliding.file_name().and_then(|n| n.to_str()) {
            state.taken_notes.insert(name.to_lowercase());
        }
        let next = pick_unique_note_name(
            self.library.dir(),
            &state.taken_notes,
            base_note_file_name,
        );
        let key = next.to_lowercase();
        state.taken_notes.insert(key.clone());
        self.reserved_note_key = Some(key);
        self.library.dir().join(next)
    }

    /// Called when an atomic cross-process `fs::create_dir` for a new asset
    /// folder gets `AlreadyExists`. Leaves the colliding slug marked as taken
    /// and reserves the next free slug.
    pub(crate) fn advance_asset_slug(&mut self, base_slug: &str, colliding_slug: &str) -> String {
        let mut state = self
            .library
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.taken_asset_dirs.insert(colliding_slug.to_lowercase());
        let assets_root = self.library.dir().join("assets");
        let next = pick_unique_asset_slug(&assets_root, &state.taken_asset_dirs, base_slug);
        let key = next.to_lowercase();
        state.taken_asset_dirs.insert(key.clone());
        self.reserved_asset_key = Some(key);
        next
    }

    /// Record the finished conversion and wake any duplicate waiters.
    ///
    /// - `retired_asset_folders`: owned folders that were deleted from disk.
    /// - `unmarked_asset_folders`: owned folders whose `.folio-source` marker
    ///   was removed, but which stayed on disk because user files remain inside.
    pub(crate) fn commit(
        mut self,
        note_path: PathBuf,
        active_asset_slug: Option<&str>,
        retired_asset_folders: &[String],
        unmarked_asset_folders: &[String],
    ) {
        let mut state = self
            .library
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.in_flight.remove(&self.source_id);
        let list = state
            .by_source_id
            .entry(self.source_id.clone())
            .or_default();
        if !list.iter().any(|p| p == &note_path) {
            list.push(note_path.clone());
        }
        state
            .settled_by_batch
            .entry(self.library.batch_id)
            .or_default()
            .insert(self.source_id.clone(), note_path);

        for folder in retired_asset_folders {
            state.taken_asset_dirs.remove(&folder.to_lowercase());
        }

        let owned = state
            .asset_dirs_by_source_id
            .entry(self.source_id.clone())
            .or_default();
        owned.retain(|existing| {
            let low = existing.to_lowercase();
            !retired_asset_folders
                .iter()
                .any(|f| f.to_lowercase() == low)
                && !unmarked_asset_folders
                    .iter()
                    .any(|f| f.to_lowercase() == low)
        });
        if let Some(active) = active_asset_slug {
            if !owned
                .iter()
                .any(|existing| existing.to_lowercase() == active.to_lowercase())
            {
                owned.push(active.to_owned());
            }
        }
        if owned.is_empty() {
            state.asset_dirs_by_source_id.remove(&self.source_id);
        }

        self.committed = true;
        self.library.shared.condvar.notify_all();
    }
}

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self
            .library
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.in_flight.remove(&self.source_id);
        if let Some(key) = self.reserved_note_key.take() {
            state.taken_notes.remove(&key);
        }
        if let Some(key) = self.reserved_asset_key.take() {
            state.taken_asset_dirs.remove(&key);
        }
        if let (Some(src), Some(existing)) =
            (self.claimed_legacy_source.take(), self.existing.take())
        {
            state.legacy_by_source.entry(src).or_insert(existing);
        }
        self.library.shared.condvar.notify_all();
    }
}

/// Remove a `.folio-tmp-*` entry if it is older than 24 h or belongs to a
/// provably dead process. Never removes entries belonging to this process.
fn cleanup_if_stale_temp(path: &Path, name: &str) {
    if !is_stale_folio_entry(path, name) {
        return;
    }
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

/// Restore missing files from a stale `.folio-old-assets-*` backup into its
/// target asset folder. Never overwrites existing files and never deletes the
/// backup folder automatically.
fn recover_old_assets_backup(assets_root: &Path, backup_dir: &Path, name: &str) {
    if !backup_dir.is_dir() || !is_stale_folio_entry(backup_dir, name) {
        return;
    }
    let Ok(raw_target) = fs::read_to_string(backup_dir.join(RESTORE_TARGET_FILE)) else {
        return;
    };
    let target_slug = raw_target.trim();
    if !is_safe_asset_file_name(target_slug) || target_slug.starts_with('.') {
        return;
    }
    let target_dir = assets_root.join(target_slug);

    let Ok(entries) = fs::read_dir(backup_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let src = entry.path();
        if !src.is_file() {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if file_name == RESTORE_TARGET_FILE {
            continue;
        }
        if file_name != ASSET_MARKER_FILE && !is_safe_asset_file_name(&file_name) {
            continue;
        }
        let dst = target_dir.join(&file_name);
        if dst.exists() {
            continue;
        }
        if fs::create_dir_all(&target_dir).is_err() {
            continue;
        }
        let _ = copy_create_new(&src, &dst);
    }
}

fn copy_create_new(src: &Path, dst: &Path) -> io::Result<()> {
    let mut reader = fs::File::open(src)?;
    let mut writer = OpenOptions::new().write(true).create_new(true).open(dst)?;
    if let Err(e) = io::copy(&mut reader, &mut writer) {
        drop(writer);
        let _ = fs::remove_file(dst);
        return Err(e);
    }
    Ok(())
}

fn is_stale_folio_entry(path: &Path, name: &str) -> bool {
    if let Some(pid) = parse_folio_temp_pid(name) {
        if pid == std::process::id() {
            return false;
        }
        if is_pid_provably_dead(pid) {
            return true;
        }
    }
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
        .is_some_and(|age| age >= STALE_TEMP_AGE)
}

fn parse_folio_temp_pid(name: &str) -> Option<u32> {
    let rest = name
        .strip_prefix(".folio-tmp-assets-")
        .or_else(|| name.strip_prefix(".folio-tmp-note-"))
        .or_else(|| name.strip_prefix(".folio-old-assets-"))
        .or_else(|| name.strip_prefix(".folio-tmp-"))?;
    let pid_part = rest.split('-').next()?;
    pid_part.parse::<u32>().ok()
}

#[cfg(target_os = "linux")]
fn is_pid_provably_dead(pid: u32) -> bool {
    // Only trust `/proc/<pid>` absence when `/proc` is actually mounted.
    Path::new("/proc").is_dir() && !Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn is_pid_provably_dead(_pid: u32) -> bool {
    false
}

pub(crate) fn is_safe_asset_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name != ASSET_MARKER_FILE
        && name != RESTORE_TARGET_FILE
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

pub(crate) fn read_asset_marker(folder: &Path) -> Option<AssetMarker> {
    let text = fs::read_to_string(folder.join(ASSET_MARKER_FILE)).ok()?;
    let mut marker: AssetMarker = serde_json::from_str(&text).ok()?;
    if marker.source_id.trim().is_empty() {
        return None;
    }
    marker.files.retain(|name| is_safe_asset_file_name(name));
    Some(marker)
}

pub(crate) fn write_asset_marker(folder: &Path, marker: &AssetMarker) -> io::Result<()> {
    let json = serde_json::to_string_pretty(marker)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(folder.join(ASSET_MARKER_FILE), json)
}

/// Compute the lowercase hex SHA-256 digest of a file by streaming.
pub(crate) fn hash_file(path: &Path) -> anyhow::Result<String> {
    let mut file = fs::File::open(path)
        .with_context(|| format!("cannot open {} for hashing", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

fn pick_unique_note_name(dir: &Path, taken: &HashSet<String>, base_file_name: &str) -> String {
    if !taken.contains(&base_file_name.to_lowercase()) && !dir.join(base_file_name).exists() {
        return base_file_name.to_owned();
    }
    let stem = base_file_name.strip_suffix(".md").unwrap_or(base_file_name);
    (2..)
        .map(|n| format!("{stem} ({n}).md"))
        .find(|cand| !taken.contains(&cand.to_lowercase()) && !dir.join(cand).exists())
        .expect("unbounded range")
}

fn pick_unique_asset_slug(
    assets_root: &Path,
    taken: &HashSet<String>,
    base_slug: &str,
) -> String {
    if !taken.contains(&base_slug.to_lowercase()) && !assets_root.join(base_slug).exists() {
        return base_slug.to_owned();
    }
    (2..)
        .map(|n| format!("{base_slug}-{n}"))
        .find(|cand| !taken.contains(&cand.to_lowercase()) && !assets_root.join(cand).exists())
        .expect("unbounded range")
}

fn read_note_identity(path: &Path, buf: &mut Vec<u8>) -> NoteIdentity {
    let Ok(file) = fs::File::open(path) else {
        return NoteIdentity::default();
    };
    let mut reader = BufReader::with_capacity(1024, file);
    read_frontmatter_identity(&mut reader, buf)
}

/// Read only the YAML frontmatter block (`---\n...\n---`) from `reader`,
/// stopping as soon as the closing delimiter is seen (or on line 1 if the file
/// does not begin with `---`).
pub(crate) fn read_frontmatter_identity<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> NoteIdentity {
    let Some(first) = read_line_capped(reader, buf, MAX_FRONTMATTER_BYTES) else {
        return NoteIdentity::default();
    };
    let mut bytes_read = first.len();
    let first_line = first.strip_prefix('\u{feff}').unwrap_or(&first);
    if trim_line_end(first_line).trim_end() != "---" {
        return NoteIdentity::default();
    }

    let mut identity = NoteIdentity::default();
    while bytes_read < MAX_FRONTMATTER_BYTES {
        let Some(raw_line) = read_line_capped(reader, buf, MAX_FRONTMATTER_BYTES - bytes_read)
        else {
            // Reached EOF without a closing delimiter: not valid frontmatter.
            return NoteIdentity::default();
        };
        bytes_read += raw_line.len();
        let line = trim_line_end(&raw_line);
        let delimiter = line.trim_end();
        if delimiter == "---" || delimiter == "..." {
            return identity;
        }
        if let Some(val) = line.strip_prefix("source_id:") {
            identity.source_id = parse_yaml_scalar(val);
        } else if let Some(val) = line.strip_prefix("source:") {
            identity.source = parse_yaml_scalar(val);
        }
    }

    // Exceeded cap without finding closing delimiter.
    NoteIdentity::default()
}

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> Option<String> {
    buf.clear();
    let n = reader
        .by_ref()
        .take(max_bytes as u64)
        .read_until(b'\n', buf)
        .ok()?;
    if n == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(buf).into_owned())
}

fn trim_line_end(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

fn parse_yaml_scalar(raw: &str) -> Option<String> {
    let v = raw.trim();
    if v.is_empty() {
        return None;
    }
    let unquoted = if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        unescape_double_quoted(&v[1..v.len() - 1])
    } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].replace("''", "'")
    } else {
        v.to_owned()
    };
    if unquoted.trim().is_empty() {
        None
    } else {
        Some(unquoted)
    }
}

fn unescape_double_quoted(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "folio-lib-{label}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn library_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Library>();
    }

    #[test]
    fn missing_dir_opens_as_empty_library_without_creating_it() {
        let missing = std::env::temp_dir().join(format!(
            "folio-lib-missing-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&missing);
        let lib = Library::open(&missing).unwrap();
        assert_eq!(lib.dir(), missing.as_path());
        assert!(!missing.exists());
    }

    #[test]
    fn hash_file_streams_and_matches_known_sha256() {
        let dir = temp_dir("hash");
        let empty = dir.join("empty.pdf");
        fs::write(&empty, b"").unwrap();
        assert_eq!(
            hash_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let large = dir.join("large.pdf");
        let payload = vec![b'a'; 200_000];
        fs::write(&large, &payload).unwrap();
        let digest = hash_file(&large).unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn frontmatter_reader_stops_before_body_and_handles_crlf_bom_and_escapes() {
        struct GuardedReader<'a> {
            data: &'a [u8],
            pos: usize,
            limit: usize,
        }
        impl Read for GuardedReader<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.pos >= self.limit {
                    panic!("read past frontmatter into note body at byte {}", self.pos);
                }
                let max = (self.limit - self.pos).min(out.len());
                let n = max.min(self.data.len() - self.pos);
                out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let mut note = String::from(
            "\u{feff}---\r\ntitle: \"X\"\r\nsource: \"a: \\\"b\\\"\\\\c.pdf\"\r\nsource_id: abc123\r\n---\r\n\r\n",
        );
        let frontmatter_end = note.len();
        note.push_str(&"body line\nsource: wrong.pdf\nsource_id: wrong\n".repeat(1000));

        let mut buf = Vec::new();
        let mut reader = BufReader::with_capacity(
            64,
            GuardedReader {
                data: note.as_bytes(),
                pos: 0,
                limit: frontmatter_end + 128,
            },
        );
        let id = read_frontmatter_identity(&mut reader, &mut buf);
        assert_eq!(id.source.as_deref(), Some("a: \"b\"\\c.pdf"));
        assert_eq!(id.source_id.as_deref(), Some("abc123"));

        let mut unclosed = BufReader::new("---\nsource: orphan.pdf\n".as_bytes());
        assert_eq!(
            read_frontmatter_identity(&mut unclosed, &mut buf),
            NoteIdentity::default()
        );
    }

    #[test]
    fn parses_temp_entry_pids_across_all_prefixes() {
        assert_eq!(parse_folio_temp_pid(".folio-tmp-assets-12345-0"), Some(12345));
        assert_eq!(parse_folio_temp_pid(".folio-tmp-note-678-9.tmp"), Some(678));
        assert_eq!(parse_folio_temp_pid(".folio-old-assets-42-1"), Some(42));
        assert_eq!(parse_folio_temp_pid(".folio-tmp-99-0"), Some(99));
        assert_eq!(parse_folio_temp_pid("regular.md"), None);
    }

    #[test]
    fn asset_marker_roundtrip_and_sanitization() {
        let dir = temp_dir("marker");
        let marker = AssetMarker {
            source_id: "abc123".to_string(),
            files: vec![
                "fig-01.png".to_string(),
                "../evil.png".to_string(),
                "nested/bad.png".to_string(),
                ASSET_MARKER_FILE.to_string(),
                RESTORE_TARGET_FILE.to_string(),
            ],
        };
        write_asset_marker(&dir, &marker).unwrap();
        let loaded = read_asset_marker(&dir).unwrap();
        assert_eq!(loaded.source_id, "abc123");
        assert_eq!(loaded.files, vec!["fig-01.png"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reservation_is_case_insensitive_and_separates_colliding_slugs() {
        let dir = temp_dir("case-and-slug");
        let lib = Library::open(&dir).unwrap();

        let JobStart::Proceed(mut g1) = lib.begin_job("h1", "a.pdf", false) else {
            panic!("expected proceed");
        };
        let r1 = g1.reserve_output("Paper.md", true, &[]);
        assert_eq!(r1.note_path, dir.join("Paper.md"));
        assert_eq!(r1.asset_slug.as_deref(), Some("paper"));

        let JobStart::Proceed(mut g2) = lib.begin_job("h2", "b.pdf", false) else {
            panic!("expected proceed");
        };
        let r2 = g2.reserve_output("paper.md", true, &[]);
        assert_eq!(r2.note_path, dir.join("paper (2).md"));
        assert_eq!(r2.asset_slug.as_deref(), Some("paper-2"));

        let JobStart::Proceed(mut g3) = lib.begin_job("h3", "c.pdf", false) else {
            panic!("expected proceed");
        };
        let r3 = g3.reserve_output("Análise.md", true, &[]);
        assert_eq!(r3.note_path, dir.join("Análise.md"));
        assert_eq!(r3.asset_slug.as_deref(), Some("analise"));

        let JobStart::Proceed(mut g4) = lib.begin_job("h4", "d.pdf", false) else {
            panic!("expected proceed");
        };
        let r4 = g4.reserve_output("Analise.md", true, &[]);
        assert_eq!(r4.note_path, dir.join("Analise.md"));
        assert_eq!(r4.asset_slug.as_deref(), Some("analise-2"));
        g3.commit(r3.note_path, r3.asset_slug.as_deref(), &[], &[]);
        g4.commit(r4.note_path.clone(), r4.asset_slug.as_deref(), &[], &[]);

        fs::write(dir.join("Análise.md"), "---\nsource_id: h3\n---\n").unwrap();
        fs::write(dir.join("Analise.md"), "---\nsource_id: h4\n---\n").unwrap();
        let a1 = dir.join("assets/analise");
        let a2 = dir.join("assets/analise-2");
        fs::create_dir_all(&a1).unwrap();
        fs::create_dir_all(&a2).unwrap();
        write_asset_marker(&a1, &AssetMarker { source_id: "h3".into(), files: vec![] }).unwrap();
        write_asset_marker(&a2, &AssetMarker { source_id: "h4".into(), files: vec![] }).unwrap();

        let lib2 = Library::open(&dir).unwrap();
        let JobStart::Proceed(mut g5) = lib2.begin_job("h4", "d.pdf", true) else {
            panic!("expected overwrite proceed");
        };
        let owned: Vec<String> = g5
            .owned_marked_asset_folders()
            .into_iter()
            .map(|o| o.slug)
            .collect();
        assert_eq!(owned, vec!["analise-2"]);
        let r5 = g5.reserve_output("Analise.md", true, &owned);
        assert_eq!(r5.note_path, dir.join("Analise.md"));
        assert_eq!(r5.asset_slug.as_deref(), Some("analise-2"));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dropping_uncommitted_guard_releases_note_name_asset_slug_and_legacy_claim() {
        let dir = temp_dir("rollback");
        fs::write(
            dir.join("Legacy.md"),
            "---\nsource: old.pdf\n---\n\nlegacy body\n",
        )
        .unwrap();
        let lib = Library::open(&dir).unwrap();

        {
            let JobStart::Proceed(mut g) = lib.begin_job("h-new", "new.pdf", false) else {
                panic!("expected proceed");
            };
            let r = g.reserve_output("Fresh.md", true, &[]);
            assert_eq!(r.note_path, dir.join("Fresh.md"));
            assert_eq!(r.asset_slug.as_deref(), Some("fresh"));
        }
        {
            let JobStart::Proceed(mut g) = lib.begin_job("h-new-2", "new2.pdf", false) else {
                panic!("expected proceed");
            };
            let r = g.reserve_output("Fresh.md", true, &[]);
            assert_eq!(r.note_path, dir.join("Fresh.md"));
            assert_eq!(r.asset_slug.as_deref(), Some("fresh"));
        }

        {
            let JobStart::Proceed(g) = lib.begin_job("h-leg-1", "old.pdf", true) else {
                panic!("expected proceed");
            };
            assert_eq!(g.existing_note(), Some(dir.join("Legacy.md").as_path()));
        }
        match lib.begin_job("h-leg-2", "old.pdf", false) {
            JobStart::Skip { note, reason, .. } => {
                assert_eq!(note, dir.join("Legacy.md"));
                assert_eq!(reason, SkipReason::AlreadyExists);
            }
            JobStart::Proceed(_) => panic!("expected legacy note to be restored after rollback"),
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parallel_duplicate_source_id_waits_and_skips_with_written_path() {
        let dir = temp_dir("parallel-dup");
        let lib = Arc::new(Library::open(&dir).unwrap());

        let JobStart::Proceed(mut g1) = lib.begin_job("same-hash", "a.pdf", true) else {
            panic!("first worker must proceed");
        };
        let r1 = g1.reserve_output("Same.md", false, &[]);

        let lib2 = Arc::clone(&lib);
        let waiter = std::thread::spawn(move || match lib2.begin_job("same-hash", "b.pdf", true) {
            JobStart::Skip { note, reason, .. } => Some((note, reason)),
            JobStart::Proceed(_) => None,
        });

        std::thread::sleep(std::time::Duration::from_millis(20));
        // Create the note file on disk before commit so the existence check passes.
        fs::write(&r1.note_path, "---\nsource_id: same-hash\n---\n").unwrap();
        g1.commit(r1.note_path.clone(), None, &[], &[]);

        assert_eq!(
            waiter.join().unwrap(),
            Some((r1.note_path, SkipReason::DuplicateInBatch)),
            "second copy in same batch must skip even with overwrite"
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn new_batch_waits_for_in_flight_in_other_batch_before_overwriting() {
        let dir = temp_dir("cross-batch-inflight");
        let base = Library::open(&dir).unwrap();
        let batch1 = base.new_batch();
        let batch2 = base.new_batch();

        let JobStart::Proceed(mut g1) = batch1.begin_job("same-hash", "a.pdf", false) else {
            panic!("batch1 must proceed");
        };
        let r1 = g1.reserve_output("Paper.md", false, &[]);

        let started_wait = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let entered = Arc::clone(&started_wait);
        let waiter = std::thread::spawn(move || {
            entered.store(true, Ordering::SeqCst);
            match batch2.begin_job("same-hash", "a.pdf", true) {
                JobStart::Proceed(g2) => g2.existing_note().map(Path::to_path_buf),
                JobStart::Skip { .. } => None,
            }
        });

        while !started_wait.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&r1.note_path, "---\nsource_id: same-hash\n---\n").unwrap();
        g1.commit(r1.note_path.clone(), None, &[], &[]);

        assert_eq!(
            waiter.join().unwrap(),
            Some(r1.note_path),
            "batch2 with overwrite=true must wait for batch1 then overwrite, not run concurrently or skip"
        );

        fs::remove_dir_all(&dir).unwrap();
    }
}
