//! Files as flows see them: folders being watched, what Folio itself made, the
//! run folders, and putting results in place without replacing anything.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use folio_cli::inputs::is_pdf;
use folio_cli::note_safety::guard_note_filename;
use folio_flow::{cleanup_leftover_run_dirs, copy_without_overwrite};

use crate::agent::scope::home_dir;

/// What tells one version of a file from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self { len: meta.len(), modified: meta.modified().ok() }
    }
}

/// The folders flows watch, behind a trait so that tests are exact.
pub trait FileSystem: Send + Sync {
    /// The PDFs directly in `dir`.
    fn pdfs(&self, dir: &Path) -> io::Result<Vec<(PathBuf, Stamp)>>;
}

pub struct Disk;

impl FileSystem for Disk {
    fn pdfs(&self, dir: &Path) -> io::Result<Vec<(PathBuf, Stamp)>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let hidden = path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
            if hidden || !is_pdf(&path) {
                continue;
            }
            // A file that went away in the meantime is not an error.
            if let Some(meta) = fs::metadata(&path).ok().filter(fs::Metadata::is_file) {
                found.push((path, Stamp::of(&meta)));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }
}

struct Made {
    stamp: Option<Stamp>,
    by_flow: bool,
}

/// What Folio made since the app opened, so that it never starts a flow.
#[derive(Default)]
pub struct MadeFiles(Mutex<HashMap<PathBuf, Made>>);

/// Above this, files that no longer exist are forgotten.
const PRUNE_ABOVE: usize = 50_000;

impl MadeFiles {
    pub fn record(&self, path: &Path, by_flow: bool) {
        self.record_as(path, fs::metadata(path).ok().map(|meta| Stamp::of(&meta)), by_flow);
    }

    pub fn record_as(&self, path: &Path, stamp: Option<Stamp>, by_flow: bool) {
        let mut made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if made.len() >= PRUNE_ABOVE {
            made.retain(|path, _| path.exists());
        }
        let entry = made.entry(key(path)).or_insert(Made { stamp, by_flow });
        entry.stamp = stamp;
        entry.by_flow |= by_flow;
    }

    /// Whether Folio made this version of the file. One that came later under
    /// the same name is the user's.
    pub fn contains(&self, path: &Path, stamp: Stamp) -> bool {
        let made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        made.get(&key(path)).is_some_and(|m| m.stamp.is_none_or(|s| s == stamp))
    }

    pub fn by_flow(&self, path: &Path) -> bool {
        let made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        made.get(&key(path)).is_some_and(|m| m.by_flow)
    }
}

/// The same for every way of writing a path, also when the file is gone.
fn key(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let folder = path.parent().and_then(|dir| dir.canonicalize().ok());
    let key = match (folder, path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path,
    };
    if cfg!(windows) {
        PathBuf::from(key.to_string_lossy().to_lowercase())
    } else {
        key
    }
}

/// `~` and `~/x` in the home folder; anything else as it is.
pub fn expand_home(raw: &str) -> PathBuf {
    let raw = raw.trim();
    let rest = match raw.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix(['/', '\\']),
        None => None,
    };
    match (rest, home_dir()) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(raw),
    }
}

const TEST_DIR_PREFIX: &str = "folio-flow-test-";

/// Where runs work: a folder of this user and this configuration only, so that
/// leftovers in it can be removed without touching anything else.
pub struct RunFolders {
    parent: PathBuf,
    ours: bool,
}

impl RunFolders {
    /// `key` tells apart Folios with different configurations.
    pub fn new(temp: &Path, key: &Path) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        let parent = temp.join(format!("folio-flows-{:016x}", hasher.finish()));
        let ours = make_private(&parent);
        // Without a safe place of its own, each run still gets a private folder.
        Self { parent: if ours { parent } else { temp.to_path_buf() }, ours }
    }

    pub fn parent(&self) -> &Path {
        &self.parent
    }

    /// A new folder for the results of a test. It stays until the next start.
    pub fn for_test(&self) -> io::Result<PathBuf> {
        let dir = self.parent.join(format!("{TEST_DIR_PREFIX}{}", folio_cli::live::generate_id()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(dir)
    }

    /// Whether `dir` is one that [`Self::for_test`] made.
    pub fn is_test(&self, dir: &Path) -> bool {
        dir.parent() == Some(self.parent())
            && dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with(TEST_DIR_PREFIX))
    }

    /// Removes what earlier runs and tests left. Only when none is running.
    pub fn clean(&self) {
        if !self.ours {
            return;
        }
        let _ = cleanup_leftover_run_dirs(&self.parent);
        for entry in fs::read_dir(&self.parent).into_iter().flatten().flatten() {
            if self.is_test(&entry.path()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Makes `dir` for this user only. `false` if someone else could be in it:
/// the temporary folder may be shared, and the name can be guessed.
#[cfg(unix)]
fn make_private(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let _ = fs::DirBuilder::new().mode(0o700).create(dir);
    // SAFETY: geteuid only returns a number.
    let user = unsafe { libc::geteuid() };
    fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == user && m.mode() & 0o077 == 0)
}

/// On Windows the temporary folder already belongs to the user.
#[cfg(not(unix))]
fn make_private(dir: &Path) -> bool {
    fs::create_dir_all(dir).is_ok()
}

/// Copies a result into `folder` as `name` (or its own), adding a number when
/// the name is taken. A note takes its figures along and never gets a name that
/// AI tools read as instructions. The extension is always the one of `src`.
pub fn deliver(src: &Path, folder: &Path, name: Option<&str>, scratch: &Path) -> io::Result<PathBuf> {
    let own = src.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut name = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&own).to_string();
    if !name.to_lowercase().ends_with(&ext.to_lowercase()) {
        name.push_str(&ext);
    }
    if !ext.eq_ignore_ascii_case(".md") {
        return copy_without_overwrite(src, folder, Some(&name));
    }
    let name = guard_note_filename(&name);
    let text = fs::read_to_string(src)?;
    let moved = copy_figures(src, folder, &text)?;
    if moved.is_empty() {
        return copy_without_overwrite(src, folder, Some(&name));
    }
    let text = moved.iter().fold(text, |text, (from, to)| {
        text.replace(&format!("assets/{from}/"), &format!("assets/{to}/"))
    });
    let staged = scratch.join(format!("note-{}.md", folio_cli::live::generate_id()));
    fs::write(&staged, text)?;
    let copied = copy_without_overwrite(&staged, folder, Some(&name));
    let _ = fs::remove_file(&staged);
    copied
}

/// Copies the figure folders `text` uses, giving new names to those taken.
/// Returns the old and new name of each.
fn copy_figures(note: &Path, folder: &Path, text: &str) -> io::Result<Vec<(String, String)>> {
    let mut moved = Vec::new();
    let Some(assets) = note.parent().map(|dir| dir.join("assets")) else {
        return Ok(moved);
    };
    for entry in fs::read_dir(assets).into_iter().flatten().flatten() {
        let slug = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_dir() || !text.contains(&format!("assets/{slug}/")) {
            continue;
        }
        let target = folder.join("assets");
        fs::create_dir_all(&target)?;
        let mut name = slug.clone();
        let mut number = 1;
        while let Err(err) = fs::create_dir(target.join(&name)) {
            if err.kind() != io::ErrorKind::AlreadyExists || number > 10_000 {
                return Err(err);
            }
            number += 1;
            name = format!("{slug}-{number}");
        }
        for file in fs::read_dir(entry.path())?.flatten().filter(|f| f.path().is_file()) {
            fs::copy(file.path(), target.join(&name).join(file.file_name()))?;
        }
        moved.push((slug, name));
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_note_keeps_its_figures_and_nothing_is_replaced() {
        let dir = tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::create_dir_all(from.join("assets/paper")).unwrap();
        fs::create_dir_all(from.join("assets/other")).unwrap();
        fs::create_dir_all(to.join("assets/paper")).unwrap();
        fs::write(from.join("assets/paper/fig1.png"), "png").unwrap();
        fs::write(from.join("n.md"), "![[assets/paper/fig1.png]]").unwrap();
        fs::write(to.join("CLAUDE.md"), "mine").unwrap();

        let first = deliver(&from.join("n.md"), &to, Some("CLAUDE"), dir.path()).unwrap();
        let second = deliver(&from.join("n.md"), &to, Some("CLAUDE.md"), dir.path()).unwrap();
        assert_eq!(first, to.join("Nota - CLAUDE.md"));
        assert_eq!(second, to.join("Nota - CLAUDE (2).md"));
        assert_eq!(fs::read_to_string(&first).unwrap(), "![[assets/paper-2/fig1.png]]");
        assert_eq!(fs::read_to_string(to.join("assets/paper-3/fig1.png")).unwrap(), "png");
        assert_eq!(fs::read_to_string(to.join("CLAUDE.md")).unwrap(), "mine");
        assert!(fs::read_dir(to.join("assets/paper")).unwrap().next().is_none());
        assert!(!to.join("assets/other").exists());

        fs::write(from.join("a.pdf"), "x").unwrap();
        let pdf = deliver(&from.join("a.pdf"), &to, Some("../run.desktop"), dir.path()).unwrap();
        assert_eq!(pdf, to.join("run.desktop.pdf"));
    }

    #[test]
    fn run_folders_are_private_and_only_their_leftovers_are_removed() {
        let temp = tempdir().unwrap();
        let folders = RunFolders::new(temp.path(), Path::new("/cfg"));
        let test = folders.for_test().unwrap();
        fs::create_dir(folders.parent().join("folio-flow-run-old")).unwrap();
        fs::write(folders.parent().join("other"), "x").unwrap();
        assert!(folders.is_test(&test));
        assert!(!folders.is_test(temp.path()));
        folders.clean();
        assert_eq!(fs::read_dir(folders.parent()).unwrap().count(), 1);
        assert_ne!(RunFolders::new(temp.path(), Path::new("/other")).parent(), folders.parent());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Open to others: not trusted, and never cleaned.
            fs::set_permissions(folders.parent(), fs::Permissions::from_mode(0o777)).unwrap();
            let open = RunFolders::new(temp.path(), Path::new("/cfg"));
            assert_eq!(open.parent(), temp.path());
        }
    }

    #[test]
    fn made_files_are_known_by_any_path_until_they_change() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("a.pdf");
        fs::write(&file, "one").unwrap();
        let made = MadeFiles::default();
        made.record(&file, false);
        let stamp = |path: &Path| Stamp::of(&fs::metadata(path).unwrap());
        assert!(made.contains(&dir.path().join("./a.pdf"), stamp(&file)));
        assert!(!made.by_flow(&file));
        fs::write(&file, "another one").unwrap();
        assert!(!made.contains(&file, stamp(&file)));
    }
}
