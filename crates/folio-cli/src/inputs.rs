//! Expands what the user picked (files and folders) into PDFs to convert.

use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Expansion {
    pub pdfs: Vec<PathBuf>,
    /// Explicitly picked files that are not PDFs.
    pub ignored: usize,
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Every PDF in `paths`, looking inside folders recursively.
///
/// Results are sorted and de-duplicated. Symlink cycles are skipped via
/// canonical directory tracking, and unreadable folders are ignored without
/// failing the batch. Explicit non-PDF paths increment `ignored`; non-PDF
/// files found inside folders do not.
pub fn expand(paths: &[PathBuf]) -> Expansion {
    let mut candidates = Vec::new();
    let mut ignored = 0usize;
    let mut dirs = VecDeque::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();

    for path in paths {
        if path.is_dir() {
            dirs.push_back(path.clone());
        } else if is_pdf(path) {
            candidates.push(path.clone());
        } else {
            ignored += 1;
        }
    }

    while let Some(dir) = dirs.pop_front() {
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !visited_dirs.insert(canonical) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut child_paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        child_paths.sort();
        for path in child_paths {
            // Follow symlinks via `metadata`; broken links and symlink loops
            // return `Err` and are skipped cleanly.
            let Ok(meta) = fs::metadata(&path) else { continue };
            if meta.is_dir() {
                dirs.push_back(path);
            } else if meta.is_file() && is_pdf(&path) {
                candidates.push(path);
            }
        }
    }

    candidates.sort();
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut pdfs = Vec::with_capacity(candidates.len());
    for path in candidates {
        let key = fs::canonicalize(&path)
            .or_else(|_| std::path::absolute(&path))
            .unwrap_or_else(|_| path.clone());
        if seen_files.insert(key) {
            pdfs.push(path);
        }
    }

    Expansion { pdfs, ignored }
}

/// Compares paths the way people number files: "cap 2" before "cap 10".
pub fn natural_cmp(a: &Path, b: &Path) -> Ordering {
    let (left, right) = (a.to_string_lossy().to_lowercase(), b.to_string_lossy().to_lowercase());
    let (mut x, mut y) = (left.as_str(), right.as_str());
    loop {
        let (Some(first), Some(second)) = (x.chars().next(), y.chars().next()) else {
            // Equal but for case or zeros: any order, as long as it is stable.
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        let order = if first.is_ascii_digit() && second.is_ascii_digit() {
            let (n, m) = (take_number(&mut x), take_number(&mut y));
            n.len().cmp(&m.len()).then_with(|| n.cmp(m))
        } else {
            x = &x[first.len_utf8()..];
            y = &y[second.len_utf8()..];
            // A folder's files come before those of "folder 2".
            let rank = |c: char| if std::path::is_separator(c) { '\0' } else { c };
            rank(first).cmp(&rank(second))
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// Takes the digits `text` starts with, without leading zeros.
fn take_number<'a>(text: &mut &'a str) -> &'a str {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    *text = rest;
    digits.trim_start_matches('0')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn temp_dir(label: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "folio-inputs-{label}-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sorts_numbers_by_value() {
        let sorted = ["a/cap 1.pdf", "a/Cap 2.pdf", "a/cap 010.pdf", "a/cap 10b.pdf", "a 2/x.pdf", "é.pdf"];
        let mut paths: Vec<PathBuf> = sorted.iter().rev().map(PathBuf::from).collect();
        paths.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(paths, sorted.map(PathBuf::from));
    }

    #[test]
    fn expands_recursively_sorted_deduplicated_and_counts_only_explicit_ignored() {
        let root = temp_dir("basic");
        let sub = root.join("nested");
        fs::create_dir_all(&sub).unwrap();

        let a = root.join("b.PDF");
        let b = sub.join("a.pdf");
        let nested_txt = sub.join("notes.txt");
        let explicit_txt = root.join("readme.md");
        fs::write(&a, b"%PDF-1.4").unwrap();
        fs::write(&b, b"%PDF-1.4").unwrap();
        fs::write(&nested_txt, b"ignore me silently").unwrap();
        fs::write(&explicit_txt, b"explicitly ignored").unwrap();

        // Pass folder, a duplicate explicit PDF inside it, an explicit non-PDF,
        // and a duplicate path spelling with `.`.
        let alias_a = root.join(".").join("b.PDF");
        let result = expand(&[root.clone(), b.clone(), alias_a, explicit_txt.clone()]);

        assert_eq!(result.ignored, 1);
        assert_eq!(result.pdfs, vec![a, b]);

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn survives_symlink_cycles_and_broken_symlinks() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("symlinks");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();

        let pdf = sub.join("paper.pdf");
        fs::write(&pdf, b"%PDF-1.4").unwrap();

        // Ancestor cycle: sub/back -> root
        symlink(&root, sub.join("back")).unwrap();
        // Self-loop symlink
        symlink(root.join("self_loop"), root.join("self_loop")).unwrap();
        // Broken symlink ending in .pdf
        symlink(root.join("missing.pdf"), root.join("broken.pdf")).unwrap();

        let result = expand(std::slice::from_ref(&root));
        assert_eq!(result.ignored, 0);
        assert_eq!(result.pdfs, vec![pdf]);

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn skips_unreadable_folders_without_failing() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("unreadable");
        let good = root.join("good");
        let blocked = root.join("blocked");
        fs::create_dir_all(&good).unwrap();
        fs::create_dir_all(&blocked).unwrap();

        let good_pdf = good.join("ok.pdf");
        let blocked_pdf = blocked.join("secret.pdf");
        fs::write(&good_pdf, b"%PDF-1.4").unwrap();
        fs::write(&blocked_pdf, b"%PDF-1.4").unwrap();

        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = expand(std::slice::from_ref(&root));
        // Restore permissions so cleanup always succeeds (note: root user ignores chmod 000).
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(result.ignored, 0);
        assert!(result.pdfs.contains(&good_pdf));

        fs::remove_dir_all(&root).unwrap();
    }
}
