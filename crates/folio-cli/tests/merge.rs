//! Runs the real `folio merge`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(name)
}

fn folio_merge(args: &[&Path], output: &Path, force: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_folio"));
    command.arg("merge").args(args).arg("--output").arg(output);
    if force {
        command.arg("--force");
    }
    command.output().unwrap()
}

fn bookmarks(path: &Path) -> Vec<String> {
    let doc = mupdf::Document::open(path.to_str().unwrap()).unwrap();
    doc.outlines().unwrap().into_iter().map(|outline| outline.title).collect()
}

#[test]
fn keeps_argument_order_and_sorts_inside_folders() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("book");
    fs::create_dir(&folder).unwrap();
    for name in ["cap 10.pdf", "cap 2.pdf"] {
        fs::copy(fixture("pt-one-column.pdf"), folder.join(name)).unwrap();
    }
    let single = fixture("en-two-column.pdf");
    let output = dir.path().join("out.pdf");

    let run = folio_merge(&[&single, &folder, &single], &output, false);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stdout).contains("4 file(s)"));
    assert_eq!(bookmarks(&output), ["en-two-column", "cap 2", "cap 10", "en-two-column"]);
}

#[test]
fn replaces_the_output_only_with_force() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.pdf");
    fs::write(&output, "mine").unwrap();
    let input = fixture("pt-one-column.pdf");

    let refused = folio_merge(&[&input], &output, false);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--force"));
    assert_eq!(fs::read(&output).unwrap(), b"mine");

    assert!(folio_merge(&[&input], &output, true).status.success());
    assert_eq!(bookmarks(&output), ["pt-one-column"]);
    // Not even --force may write over an input.
    let own_input = folio_merge(&[&input, &output], &output, true);
    assert!(!own_input.status.success());
    assert_eq!(bookmarks(&output), ["pt-one-column"]);
}

#[test]
fn a_missing_input_fails_without_output() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.pdf");
    let run = folio_merge(&[&fixture("pt-one-column.pdf"), &dir.path().join("no.pdf")], &output, false);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("no.pdf"));
    assert!(!output.exists());
}

#[test]
fn only_one_of_many_simultaneous_merges_creates_the_output() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.pdf");
    let input = fixture("en-figures.pdf");
    let created = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..8).map(|_| scope.spawn(|| folio_merge(&[&input], &output, false))).collect();
        runs.into_iter().map(|run| run.join().unwrap().status.success()).filter(|ok| *ok).count()
    });
    assert_eq!(created, 1);
    assert_eq!(bookmarks(&output), ["en-figures"]);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
