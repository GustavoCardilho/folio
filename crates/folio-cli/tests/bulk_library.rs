use folio_cli::{convert_file_in, ConvertOptions, ConvertStatus, Library};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

fn temp_dir(label: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "folio-bulk-it-{label}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn opts(vault: &Path, overwrite: bool, no_images: bool) -> ConvertOptions {
    ConvertOptions {
        vault: vault.to_path_buf(),
        folder: "Articles".to_string(),
        keep_alignment: false,
        no_images,
        overwrite,
        crossref: false,
    }
}

/// Write a valid single-page PDF with a distinct title and body text.
fn write_minimal_pdf(path: &Path, title: &str, body: &str) {
    fn esc(s: &str) -> String {
        s.replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)")
    }
    let stream = format!(
        "BT\n/F1 20 Tf\n72 720 Td\n({}) Tj\n/F1 11 Tf\n0 -36 Td\n({}) Tj\nET\n",
        esc(title),
        esc(body)
    );
    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
        "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            stream.len(),
            stream
        ),
    ];

    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for obj in &objects {
        offsets.push(pdf.len());
        pdf.push_str(obj);
    }
    let xref_offset = pdf.len();
    pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for off in offsets {
        pdf.push_str(&format!("{off:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        objects.len() + 1
    ));
    fs::write(path, pdf.as_bytes()).unwrap();
}

/// Copy a fixture PDF and append a trailing PDF comment so its SHA-256
/// `source_id` differs while keeping the PDF valid for MuPDF and PyMuPDF.
fn copy_pdf_with_tag(src: &Path, dst: &Path, tag: &str) {
    let mut bytes = fs::read(src).unwrap();
    bytes.extend_from_slice(format!("\n% variant-{tag}\n").as_bytes());
    fs::write(dst, bytes).unwrap();
}

fn note_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    out.sort();
    out
}

#[test]
fn same_filename_in_two_folders_produces_two_notes_with_overwrite_off_and_on() {
    for overwrite in [false, true] {
        let root = temp_dir(&format!("same-name-ow-{overwrite}"));
        let dir_a = root.join("folder-a");
        let dir_b = root.join("folder-b");
        let vault = root.join("vault");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let pdf_a = dir_a.join("paper.pdf");
        let pdf_b = dir_b.join("paper.pdf");
        write_minimal_pdf(&pdf_a, "First Study", "Content from folder A.");
        write_minimal_pdf(&pdf_b, "Second Study", "Content from folder B.");

        let options = opts(&vault, overwrite, true);
        let note_dir = vault.join("Articles");
        let lib = Library::open(&note_dir).unwrap();

        let r1 = convert_file_in(&pdf_a, &options, &lib).unwrap();
        let r2 = convert_file_in(&pdf_b, &options, &lib).unwrap();

        assert_eq!(r1.status, ConvertStatus::Written);
        assert_eq!(r2.status, ConvertStatus::Written);
        assert_ne!(r1.note, r2.note);
        assert_eq!(note_files(&note_dir).len(), 2);

        // Re-opening a fresh library and converting a third distinct PDF with the
        // same filename must NEVER match or overwrite either existing note.
        let dir_c = root.join("folder-c");
        fs::create_dir_all(&dir_c).unwrap();
        let pdf_c = dir_c.join("paper.pdf");
        write_minimal_pdf(&pdf_c, "First Study", "Different content from folder C.");

        let lib2 = Library::open(&note_dir).unwrap();
        let r3 = convert_file_in(&pdf_c, &options, &lib2).unwrap();
        assert_eq!(r3.status, ConvertStatus::Written);
        assert_ne!(r3.note, r1.note);
        assert_ne!(r3.note, r2.note);
        assert_eq!(note_files(&note_dir).len(), 3);

        // Original first note still has folder A's content untouched.
        let first_text = fs::read_to_string(&r1.note).unwrap();
        assert!(first_text.contains("Content from folder A."));
        assert!(first_text.contains("source_id:"));

        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn renamed_user_note_still_matches_by_source_id() {
    let root = temp_dir("renamed-note");
    let vault = root.join("vault");
    let pdf = root.join("article.pdf");
    write_minimal_pdf(&pdf, "Original Title", "Body text.");

    let note_dir = vault.join("Articles");
    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, true), &lib1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);

    // User renames the note and edits its body.
    let renamed = note_dir.join("My Custom Name.md");
    fs::rename(&r1.note, &renamed).unwrap();
    let mut edited = fs::read_to_string(&renamed).unwrap();
    edited.push_str("\nMy personal annotation.\n");
    fs::write(&renamed, &edited).unwrap();

    // Without overwrite: matched by source_id, skipped, edits preserved.
    let lib2 = Library::open(&note_dir).unwrap();
    let r2 = convert_file_in(&pdf, &opts(&vault, false, true), &lib2).unwrap();
    assert_eq!(r2.status, ConvertStatus::Skipped);
    assert_eq!(r2.note, std::path::absolute(&renamed).unwrap());
    assert!(fs::read_to_string(&renamed).unwrap().contains("My personal annotation."));

    // With overwrite: replaces the renamed note in place instead of making a second note.
    let lib3 = Library::open(&note_dir).unwrap();
    let r3 = convert_file_in(&pdf, &opts(&vault, true, true), &lib3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Written);
    assert_eq!(r3.note, std::path::absolute(&renamed).unwrap());
    assert_eq!(note_files(&note_dir).len(), 1);
    assert!(!fs::read_to_string(&renamed).unwrap().contains("My personal annotation."));

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn duplicate_content_in_one_batch_writes_once_and_skips_copies_even_with_overwrite() {
    for (overwrite, parallel) in [(false, false), (true, false), (true, true)] {
        let root = temp_dir(&format!("dup-ow-{overwrite}-par-{parallel}"));
        let vault = root.join("vault");
        let a = root.join("copy-a.pdf");
        let b = root.join("copy-b.pdf");
        write_minimal_pdf(&a, "Identical Paper", "Same bytes in two files.");
        fs::copy(&a, &b).unwrap();

        let note_dir = vault.join("Articles");
        let lib = Arc::new(Library::open(&note_dir).unwrap());
        let options = opts(&vault, overwrite, true);

        let reports = if parallel {
            let lib_a = Arc::clone(&lib);
            let lib_b = Arc::clone(&lib);
            let opts_a = options.clone();
            let opts_b = options.clone();
            let t1 = std::thread::spawn(move || convert_file_in(&a, &opts_a, &lib_a).unwrap());
            let t2 = std::thread::spawn(move || convert_file_in(&b, &opts_b, &lib_b).unwrap());
            vec![t1.join().unwrap(), t2.join().unwrap()]
        } else {
            vec![
                convert_file_in(&a, &options, &lib).unwrap(),
                convert_file_in(&b, &options, &lib).unwrap(),
            ]
        };

        let written: Vec<_> = reports
            .iter()
            .filter(|r| r.status == ConvertStatus::Written)
            .collect();
        let skipped: Vec<_> = reports
            .iter()
            .filter(|r| r.status == ConvertStatus::Skipped)
            .collect();

        assert_eq!(written.len(), 1, "expected 1 written, got {reports:?}");
        assert_eq!(skipped.len(), 1, "expected 1 skipped, got {reports:?}");
        assert_eq!(skipped[0].note, written[0].note);
        assert_eq!(note_files(&note_dir).len(), 1);

        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn legacy_note_without_source_id_matches_by_name_and_is_claimed_at_most_once() {
    for overwrite in [false, true] {
        let root = temp_dir(&format!("legacy-ow-{overwrite}"));
        let vault = root.join("vault");
        let note_dir = vault.join("Articles");
        fs::create_dir_all(&note_dir).unwrap();

        let legacy_path = note_dir.join("Legacy Paper.md");
        fs::write(
            &legacy_path,
            "---\ntitle: Legacy Paper\nsource: shared.pdf\n---\n\nOld legacy body.\n",
        )
        .unwrap();

        let dir1 = root.join("d1");
        let dir2 = root.join("d2");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();
        let pdf1 = dir1.join("shared.pdf");
        let pdf2 = dir2.join("shared.pdf");
        write_minimal_pdf(&pdf1, "New Version One", "PDF one body.");
        write_minimal_pdf(&pdf2, "New Version Two", "PDF two body.");

        let lib = Library::open(&note_dir).unwrap();
        let options = opts(&vault, overwrite, true);

        let r1 = convert_file_in(&pdf1, &options, &lib).unwrap();
        let r2 = convert_file_in(&pdf2, &options, &lib).unwrap();

        assert_eq!(r1.note, std::path::absolute(&legacy_path).unwrap());
        if overwrite {
            assert_eq!(r1.status, ConvertStatus::Written);
            let upgraded = fs::read_to_string(&legacy_path).unwrap();
            assert!(upgraded.contains("source_id:"));
            assert!(upgraded.contains("PDF one body."));
        } else {
            assert_eq!(r1.status, ConvertStatus::Skipped);
            assert!(fs::read_to_string(&legacy_path).unwrap().contains("Old legacy body."));
        }

        // Second distinct PDF with the same filename cannot also claim the legacy note.
        assert_eq!(r2.status, ConvertStatus::Written);
        assert_ne!(r2.note, r1.note);
        assert_eq!(note_files(&note_dir).len(), 2);

        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn same_title_converted_in_parallel_produces_distinct_notes_and_asset_folders() {
    let root = temp_dir("parallel-same-title");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let src = fixture_path("en-figures.pdf");

    // Create 3 distinct PDFs with identical title and real figures.
    let pdfs: Vec<PathBuf> = (1..=3)
        .map(|i| {
            let p = root.join(format!("copy-{i}.pdf"));
            copy_pdf_with_tag(&src, &p, &i.to_string());
            p
        })
        .collect();

    let lib = Arc::new(Library::open(&note_dir).unwrap());
    let options = opts(&vault, false, false);

    let handles: Vec<_> = pdfs
        .into_iter()
        .map(|pdf| {
            let lib = Arc::clone(&lib);
            let options = options.clone();
            std::thread::spawn(move || convert_file_in(&pdf, &options, &lib).unwrap())
        })
        .collect();

    let reports: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();

    let mut unique_notes = HashSet::new();
    let mut unique_asset_dirs = HashSet::new();
    for report in &reports {
        assert_eq!(report.status, ConvertStatus::Written);
        assert!(
            report.figures > 0,
            "expected extracted figures for en-figures.pdf, warnings: {:?}",
            report.warnings
        );
        assert!(unique_notes.insert(report.note.clone()));

        let text = fs::read_to_string(&report.note).unwrap();
        let embed_start = text.find("![[assets/").expect("note must embed figures");
        let after = &text[embed_start + 3..];
        let embed_end = after.find("]]").unwrap();
        let target = &after[..embed_end];
        let folder = target.split('/').nth(1).unwrap().to_string();
        assert!(
            unique_asset_dirs.insert(folder.clone()),
            "asset folder {folder} collided across parallel notes"
        );
        assert!(
            note_dir.join(target).is_file(),
            "embedded figure {} must exist on disk",
            target
        );
    }

    assert_eq!(unique_notes.len(), 3);
    assert_eq!(unique_asset_dirs.len(), 3);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn failed_overwrite_preserves_old_note_and_old_assets_and_successful_overwrite_cleans_up() {
    let root = temp_dir("overwrite-assets-safety");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("en-figures.pdf");
    fs::copy(fixture_path("en-figures.pdf"), &pdf).unwrap();

    // 1. Convert with figures so note + asset folder exist.
    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, false), &lib1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);
    assert!(r1.figures > 0);

    let text1 = fs::read_to_string(&r1.note).unwrap();
    let embed_start = text1.find("![[assets/").unwrap();
    let after = &text1[embed_start + 3..];
    let target = &after[..after.find("]]").unwrap()];
    let slug = target.split('/').nth(1).unwrap().to_string();
    let asset_dir = note_dir.join("assets").join(&slug);
    let sentinel = asset_dir.join("old-sentinel.png");
    fs::write(&sentinel, b"old asset bytes").unwrap();

    // 2. Corrupt PDF overwriting a legacy note must fail without touching old assets.
    let legacy_note = note_dir.join("Legacy With Assets.md");
    let legacy_assets = note_dir.join("assets").join("legacy-with-assets");
    fs::create_dir_all(&legacy_assets).unwrap();
    let legacy_fig = legacy_assets.join("fig-1.png");
    fs::write(&legacy_fig, b"keep me").unwrap();
    fs::write(
        &legacy_note,
        "---\ntitle: Legacy With Assets\nsource: broken.pdf\n---\n\n![[assets/legacy-with-assets/fig-1.png]]\n",
    )
    .unwrap();
    let broken_pdf = root.join("broken.pdf");
    fs::write(&broken_pdf, b"not a valid pdf at all").unwrap();

    let lib2 = Library::open(&note_dir).unwrap();
    assert!(convert_file_in(&broken_pdf, &opts(&vault, true, true), &lib2).is_err());
    assert!(legacy_fig.is_file(), "old assets must survive failed overwrite");
    assert!(fs::read_to_string(&legacy_note)
        .unwrap()
        .contains("legacy-with-assets/fig-1.png"));

    // 3. Successful overwrite with figures replaces old assets only after note is safe.
    let lib3 = Library::open(&note_dir).unwrap();
    let r3 = convert_file_in(&pdf, &opts(&vault, true, false), &lib3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Written);
    assert_eq!(r3.note, r1.note);
    assert!(r3.figures > 0);
    assert!(!sentinel.exists(), "old sentinel asset must be removed after overwrite");
    assert!(note_dir.join(target).is_file(), "new figure asset must exist");

    // 4. Successful overwrite with figures skipped (`no_images: true`) updates note
    //    and removes its old asset folder without breaking other notes' assets.
    let lib4 = Library::open(&note_dir).unwrap();
    let r4 = convert_file_in(&pdf, &opts(&vault, true, true), &lib4).unwrap();
    assert_eq!(r4.status, ConvertStatus::Written);
    assert_eq!(r4.figures, 0);
    assert!(!asset_dir.exists(), "old asset folder must be cleaned up when overwritten without figures");
    assert!(legacy_fig.is_file(), "unrelated note's assets must remain untouched");

    // Clean up legacy assets and verify no empty `assets/` is created when converting with no_images.
    let clean_vault = root.join("clean-vault");
    let clean_dir = clean_vault.join("Articles");
    let clean_lib = Library::open(&clean_dir).unwrap();
    let r_no_img = convert_file_in(&pdf, &opts(&clean_vault, false, true), &clean_lib).unwrap();
    assert_eq!(r_no_img.status, ConvertStatus::Written);
    assert_eq!(r_no_img.figures, 0);
    assert!(!clean_dir.join("assets").exists());

    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn failed_conversion_after_reservation_releases_note_name() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("failed-releases-name");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    fs::create_dir_all(&note_dir).unwrap();

    let pdf = root.join("paper.pdf");
    write_minimal_pdf(&pdf, "Recovered Title", "Valid PDF text.");

    let lib = Library::open(&note_dir).unwrap();
    let options = opts(&vault, false, true);

    // Make destination read-only so staging the temporary note fails AFTER
    // `Recovered Title.md` has been reserved in `lib`.
    fs::set_permissions(&note_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let first_attempt = convert_file_in(&pdf, &options, &lib);
    fs::set_permissions(&note_dir, fs::Permissions::from_mode(0o755)).unwrap();

    // Only assert the failure path when not running as root (root bypasses chmod 555).
    if first_attempt.is_err() {
        let retry = convert_file_in(&pdf, &options, &lib).unwrap();
        assert_eq!(retry.status, ConvertStatus::Written);
        assert_eq!(
            retry.note.file_name().and_then(|n| n.to_str()),
            Some("Recovered Title.md"),
            "failed attempt must have released the reserved note name"
        );
    }

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn five_thousand_note_library_opens_and_converts_efficiently() {
    let root = temp_dir("5000-notes");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    fs::create_dir_all(&note_dir).unwrap();

    let pdf_existing = root.join("existing.pdf");
    let pdf_new = root.join("fresh.pdf");
    write_minimal_pdf(&pdf_existing, "Already Indexed", "Indexed body.");
    write_minimal_pdf(&pdf_new, "Brand New Paper", "New body.");

    // Seed one real converted note so we get its exact `source_id`.
    let seed_lib = Library::open(&note_dir).unwrap();
    let seeded = convert_file_in(&pdf_existing, &opts(&vault, false, true), &seed_lib).unwrap();
    assert_eq!(seeded.status, ConvertStatus::Written);

    // Populate 4,999 additional notes (5,000 total) with multi-KB bodies.
    let body_padding = "Lorem ipsum dolor sit amet, consectetur adipiscing elit.\n".repeat(40);
    for i in 0..4_999 {
        let content = format!(
            "---\ntitle: Note {i}\nsource: doc-{i}.pdf\nsource_id: {:064x}\n---\n\n{body_padding}",
            i + 1
        );
        fs::write(note_dir.join(format!("Note {i:04}.md")), content).unwrap();
    }

    let lib = Library::open(&note_dir).unwrap();
    let options = opts(&vault, false, true);

    let r_existing = convert_file_in(&pdf_existing, &options, &lib).unwrap();
    assert_eq!(r_existing.status, ConvertStatus::Skipped);
    assert_eq!(r_existing.note, seeded.note);

    let r_new = convert_file_in(&pdf_new, &options, &lib).unwrap();
    assert_eq!(r_new.status, ConvertStatus::Written);
    assert_eq!(
        r_new.note.file_name().and_then(|n| n.to_str()),
        Some("Brand New Paper.md")
    );

    fs::remove_dir_all(&root).unwrap();
}
