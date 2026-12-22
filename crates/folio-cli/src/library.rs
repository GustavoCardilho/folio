//! The destination folder, shared by every conversion of a batch.
//!
//! `Library::open` scans the destination once (reading only note frontmatter
//! and `.folio-source` asset markers) and coordinates identity matching,
//! duplicate suppression, and case-insensitive note / asset-folder reservation
//! across parallel conversions.

use anyhow::Context;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};

/// Cap on bytes read from a single note's frontmatter so malformed files
/// starting with `---` and lacking a closing delimiter never read megabytes.
const MAX_FRONTMATTER_BYTES: usize = 64 * 1024;

/// Hidden marker placed inside each asset folder Folio creates, recording
/// which PDF (`source_id`) owns the folder and which file names Folio generated.
pub(crate) const ASSET_MARKER_FILE: &str = ".folio-source";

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
pub struct Library {
    dir: PathBuf,
    state: Mutex<LibraryState>,
    condvar: Condvar,
    assets_dir_lock: Mutex<()>,
}

#[derive(Debug, Default)]
struct LibraryState {
    /// Notes indexed by content hash (`source_id`).
    by_source_id: HashMap<String, PathBuf>,
    /// Legacy notes (no `source_id`) indexed by frontmatter `source`.
    /// At most one PDF per batch may claim a given entry.
    legacy_by_source: HashMap<String, PathBuf>,
    /// `source_id`s already settled (written or skipped) in this batch.
    /// A second copy of the same PDF in the same batch is always skipped,
    /// even when `overwrite` is true.
    settled_in_batch: HashMap<String, PathBuf>,
    /// `source_id`s currently being converted by another thread in this batch.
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
        reason: &'static str,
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
    /// A missing directory yields an empty library without creating it.
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        let mut state = LibraryState::default();

        match fs::read_dir(dir) {
            Ok(entries) => {
                let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                paths.sort();

                let mut line_buf = Vec::with_capacity(256);
                for path in paths {
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if is_folio_temp_name(name) {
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
                        // never by file name.
                        state.by_source_id.entry(id).or_insert(path);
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

        if let Ok(entries) = fs::read_dir(dir.join("assets")) {
            let mut asset_entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            asset_entries.sort();
            for entry_path in asset_entries {
                let Some(name) = entry_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if is_folio_temp_name(name) {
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

        Ok(Self {
            dir: dir.to_path_buf(),
            state: Mutex::new(state),
            condvar: Condvar::new(),
            assets_dir_lock: Mutex::new(()),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Coordinate matching and duplicate suppression for one PDF.
    ///
    /// If another worker in this batch is currently converting the exact same
    /// `source_id`, waits for that worker to settle so duplicates receive the
    /// written note's path and are skipped even with `overwrite = true`.
    pub(crate) fn begin_job(
        &self,
        source_id: &str,
        source_name: &str,
        overwrite: bool,
    ) -> JobStart<'_> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.in_flight.contains(source_id) {
                state = self.condvar.wait(state).unwrap_or_else(|e| e.into_inner());
                continue;
            }

            if let Some(note) = state.settled_in_batch.get(source_id) {
                return JobStart::Skip {
                    note: note.clone(),
                    reason: "duplicate PDF in this batch; already converted",
                };
            }

            if let Some(existing) = state.by_source_id.get(source_id).cloned() {
                if !overwrite {
                    state
                        .settled_in_batch
                        .insert(source_id.to_owned(), existing.clone());
                    return JobStart::Skip {
                        note: existing,
                        reason: "note already exists; use --overwrite to replace it",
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

            if let Some(legacy_note) = state.legacy_by_source.remove(source_name) {
                if !overwrite {
                    state
                        .by_source_id
                        .insert(source_id.to_owned(), legacy_note.clone());
                    state
                        .settled_in_batch
                        .insert(source_id.to_owned(), legacy_note.clone());
                    return JobStart::Skip {
                        note: legacy_note,
                        reason: "note already exists; use --overwrite to replace it",
                    };
                }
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
        self.assets_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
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
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state
                .asset_dirs_by_source_id
                .get(&self.source_id)
                .cloned()
                .unwrap_or_default()
        };

        let assets_root = self.library.dir.join("assets");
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
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let note_path = if let Some(existing) = &self.existing {
            existing.clone()
        } else {
            let file_name = pick_unique_note_name(
                &self.library.dir,
                &state.taken_notes,
                base_note_file_name,
            );
            let key = file_name.to_lowercase();
            state.taken_notes.insert(key.clone());
            self.reserved_note_key = Some(key);
            self.library.dir.join(file_name)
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
            let assets_root = self.library.dir.join("assets");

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
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.in_flight.remove(&self.source_id);
        state
            .by_source_id
            .insert(self.source_id.clone(), note_path.clone());
        state
            .settled_in_batch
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
        self.library.condvar.notify_all();
    }
}

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self
            .library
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
        self.library.condvar.notify_all();
    }
}

pub(crate) fn is_safe_asset_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name != ASSET_MARKER_FILE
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

fn is_folio_temp_name(name: &str) -> bool {
    name.starts_with(".folio-tmp-") || name.starts_with(".folio-old-")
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
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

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
        // Custom reader that panics if the caller reads past the frontmatter.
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

        // Unclosed frontmatter returns empty identity.
        let mut unclosed = BufReader::new("---\nsource: orphan.pdf\n".as_bytes());
        assert_eq!(
            read_frontmatter_identity(&mut unclosed, &mut buf),
            NoteIdentity::default()
        );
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

        // Different case of the same note name must not collide (Windows).
        let JobStart::Proceed(mut g2) = lib.begin_job("h2", "b.pdf", false) else {
            panic!("expected proceed");
        };
        let r2 = g2.reserve_output("paper.md", true, &[]);
        assert_eq!(r2.note_path, dir.join("paper (2).md"));
        assert_eq!(r2.asset_slug.as_deref(), Some("paper-2"));

        // Two distinct note filenames that fold to the same slug get distinct asset dirs.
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

        // Overwriting Analise.md in a fresh Library reuses its marker-owned `analise-2`
        // and never touches Análise.md's `analise`.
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

        // New note fails before commit -> releases both note name and asset slug.
        {
            let JobStart::Proceed(mut g) = lib.begin_job("h-new", "new.pdf", false) else {
                panic!("expected proceed");
            };
            let r = g.reserve_output("Fresh.md", true, &[]);
            assert_eq!(r.note_path, dir.join("Fresh.md"));
            assert_eq!(r.asset_slug.as_deref(), Some("fresh"));
            // Dropped without commit!
        }
        {
            let JobStart::Proceed(mut g) = lib.begin_job("h-new-2", "new2.pdf", false) else {
                panic!("expected proceed");
            };
            let r = g.reserve_output("Fresh.md", true, &[]);
            assert_eq!(r.note_path, dir.join("Fresh.md"));
            assert_eq!(r.asset_slug.as_deref(), Some("fresh"));
        }

        // Legacy overwrite fails before commit -> restores legacy claim.
        {
            let JobStart::Proceed(g) = lib.begin_job("h-leg-1", "old.pdf", true) else {
                panic!("expected proceed");
            };
            assert_eq!(g.existing_note(), Some(dir.join("Legacy.md").as_path()));
            // Dropped without commit!
        }
        match lib.begin_job("h-leg-2", "old.pdf", false) {
            JobStart::Skip { note, .. } => assert_eq!(note, dir.join("Legacy.md")),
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
            JobStart::Skip { note, .. } => Some(note),
            JobStart::Proceed(_) => None,
        });

        // Give the second thread a moment to block on the condvar, then commit.
        std::thread::sleep(std::time::Duration::from_millis(20));
        g1.commit(r1.note_path.clone(), None, &[], &[]);

        assert_eq!(
            waiter.join().unwrap(),
            Some(r1.note_path),
            "second copy in batch must skip even with overwrite"
        );

        fs::remove_dir_all(&dir).unwrap();
    }
}
