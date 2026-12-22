//! What an agent may read in one turn: its own directory and the folders of
//! the turn's context, compared after resolving links and `..`.

use std::path::{Path, PathBuf};

/// Folders and single files an agent may read. All paths are resolved.
#[derive(Debug, Clone)]
pub struct ReadScope {
    cwd: PathBuf,
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl ReadScope {
    /// `context` holds the files and folders of the turn. A file opens the
    /// folder it is in, unless that folder is the home folder or contains it:
    /// then only the file itself can be read.
    pub fn new(cwd: &Path, context: Vec<PathBuf>, home: Option<&Path>) -> Self {
        let home = home.and_then(|h| h.canonicalize().ok());
        let too_broad = |dir: &Path| {
            dir.parent().is_none() || home.as_ref().is_some_and(|home| home.starts_with(dir))
        };
        let mut scope = Self {
            cwd: cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf()),
            dirs: Vec::new(),
            files: Vec::new(),
        };
        for path in context.into_iter().filter(|p| p.is_absolute()) {
            let is_dir = path.is_dir();
            // The folder the user sees, even when the file in it is a link.
            let folder = if is_dir { Some(path.as_path()) } else { path.parent() };
            let folder = folder.and_then(|f| f.canonicalize().ok()).filter(|f| !too_broad(f));
            let (list, item) = match folder {
                Some(folder) => (&mut scope.dirs, Some(folder)),
                None if is_dir => continue,
                None => (&mut scope.files, path.canonicalize().ok()),
            };
            if let Some(item) = item.filter(|item| !list.contains(item)) {
                list.push(item);
            }
        }
        scope
    }

    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Whether `raw`, as an agent wrote it, is an existing path in the scope.
    pub fn allows(&self, raw: &str) -> bool {
        if raw.is_empty() {
            return false;
        }
        let Ok(path) = self.cwd.join(raw).canonicalize() else {
            return false;
        };
        path.starts_with(&self.cwd)
            || self.dirs.iter().any(|dir| path.starts_with(dir))
            || self.files.contains(&path)
    }
}

/// The user's home folder.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn allows_inside_and_denies_outside_and_dot_dot() {
        let dir = tempdir().unwrap();
        let (cwd, docs, other) = (dir.path().join("cwd"), dir.path().join("docs"), dir.path().join("docs-private"));
        for d in [&cwd, &docs, &other] {
            fs::create_dir(d).unwrap();
            fs::write(d.join("f.txt"), "x").unwrap();
        }
        let scope = ReadScope::new(&cwd, vec![docs.clone()], None);
        assert!(scope.allows("f.txt"));
        assert!(scope.allows(docs.to_str().unwrap()));
        assert!(scope.allows(docs.join("f.txt").to_str().unwrap()));
        assert!(!scope.allows(other.join("f.txt").to_str().unwrap()));
        assert!(!scope.allows(docs.join("../docs-private/f.txt").to_str().unwrap()));
        assert!(!scope.allows("../docs-private/f.txt"));
        assert!(!scope.allows(docs.join("missing.txt").to_str().unwrap()));
        for odd in ["", "~/.ssh/id_rsa", "file:///etc/passwd", "f.txt\0"] {
            assert!(!scope.allows(odd), "allowed {odd:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn follows_links_before_deciding() {
        let dir = tempdir().unwrap();
        let (cwd, docs, secret) = (dir.path().join("cwd"), dir.path().join("docs"), dir.path().join("secret"));
        for d in [&cwd, &docs, &secret] {
            fs::create_dir(d).unwrap();
        }
        fs::write(secret.join("id"), "x").unwrap();
        fs::write(docs.join("real.txt"), "x").unwrap();
        std::os::unix::fs::symlink(secret.join("id"), docs.join("link")).unwrap();
        std::os::unix::fs::symlink(&secret, docs.join("linkdir")).unwrap();
        std::os::unix::fs::symlink(&docs, dir.path().join("alias")).unwrap();
        let scope = ReadScope::new(&cwd, vec![dir.path().join("alias")], None);
        assert!(!scope.allows(docs.join("link").to_str().unwrap()));
        assert!(!scope.allows(docs.join("linkdir/id").to_str().unwrap()));
        assert!(scope.allows(docs.join("real.txt").to_str().unwrap()));
    }

    #[test]
    fn a_file_directly_in_the_home_folder_does_not_open_the_whole_home() {
        let dir = tempdir().unwrap();
        let home = dir.path().join("home");
        let cwd = home.join("data");
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(home.join("Docs")).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        for f in ["paper.pdf", ".ssh/id", "Docs/a.pdf"] {
            fs::write(home.join(f), "x").unwrap();
        }
        let scope = ReadScope::new(
            &cwd,
            vec![home.join("paper.pdf"), home.join("Docs/a.pdf"), home.clone(), dir.path().to_path_buf()],
            Some(&home),
        );
        assert!(scope.allows(home.join("paper.pdf").to_str().unwrap()));
        assert!(scope.allows(home.join("Docs/a.pdf").to_str().unwrap()));
        assert!(!scope.allows(home.join(".ssh/id").to_str().unwrap()));
        assert_eq!(scope.dirs(), [home.join("Docs").canonicalize().unwrap()]);
        assert_eq!(scope.files(), [home.join("paper.pdf").canonicalize().unwrap()]);
    }

    #[test]
    fn ignores_relative_context_paths() {
        let dir = tempdir().unwrap();
        assert!(ReadScope::new(dir.path(), vec![PathBuf::from("--flag"), PathBuf::from(".")], None).dirs().is_empty());
    }
}
