use folio_cli::{convert_file_in, ConvertOptions, ConvertStatus, Library};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// On Windows, an image engine started by a test running in parallel can
/// inherit files that MuPDF had open, and holds them until it ends.
fn remove_dir(dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Err(err) = fs::remove_dir_all(dir) {
        assert!(cfg!(windows) && Instant::now() < deadline, "cannot remove {}: {err}", dir.display());
        std::thread::sleep(Duration::from_millis(100));
    }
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

        remove_dir(&root);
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

    remove_dir(&root);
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

        remove_dir(&root);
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

        remove_dir(&root);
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

    remove_dir(&root);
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
    // Register `old-sentinel.png` in `.folio-source` as a previously generated Folio figure.
    let marker_path = asset_dir.join(".folio-source");
    let mut marker_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&marker_path).unwrap()).unwrap();
    marker_json["files"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::Value::String("old-sentinel.png".to_string()));
    fs::write(&marker_path, serde_json::to_string_pretty(&marker_json).unwrap()).unwrap();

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
    //    while keeping existing generated figures on disk so nothing is lost.
    let lib4 = Library::open(&note_dir).unwrap();
    let r4 = convert_file_in(&pdf, &opts(&vault, true, true), &lib4).unwrap();
    assert_eq!(r4.status, ConvertStatus::Written);
    assert_eq!(r4.figures, 0);
    assert!(
        note_dir.join(target).is_file(),
        "existing generated figures must stay on disk when overwriting with --no-images"
    );
    assert!(legacy_fig.is_file(), "unrelated note's assets must remain untouched");

    // Clean up legacy assets and verify no empty `assets/` is created when converting with no_images.
    let clean_vault = root.join("clean-vault");
    let clean_dir = clean_vault.join("Articles");
    let clean_lib = Library::open(&clean_dir).unwrap();
    let r_no_img = convert_file_in(&pdf, &opts(&clean_vault, false, true), &clean_lib).unwrap();
    assert_eq!(r_no_img.status, ConvertStatus::Written);
    assert_eq!(r_no_img.figures, 0);
    assert!(!clean_dir.join("assets").exists());

    remove_dir(&root);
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

    remove_dir(&root);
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

    remove_dir(&root);
}

#[test]
fn overwriting_note_that_embeds_another_notes_figure_preserves_foreign_assets() {
    let root = temp_dir("foreign-embed");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");

    let pdf_a = root.join("paper-a.pdf");
    let pdf_b = root.join("paper-b.pdf");
    copy_pdf_with_tag(&fixture_path("en-figures.pdf"), &pdf_a, "a");
    write_minimal_pdf(&pdf_b, "Note B", "Original body of B.");

    let lib1 = Library::open(&note_dir).unwrap();
    let ra = convert_file_in(&pdf_a, &opts(&vault, false, false), &lib1).unwrap();
    let rb = convert_file_in(&pdf_b, &opts(&vault, false, true), &lib1).unwrap();
    assert!(ra.figures > 0);

    // Find Note A's asset folder and figure file.
    let text_a = fs::read_to_string(&ra.note).unwrap();
    let start = text_a.find("![[assets/").unwrap();
    let after = &text_a[start + 3..];
    let target_a = &after[..after.find("]]").unwrap()];
    let foreign_file = note_dir.join(target_a);
    assert!(foreign_file.is_file());

    // User edits Note B to embed Note A's figure.
    let mut text_b = fs::read_to_string(&rb.note).unwrap();
    text_b.push_str(&format!("\n![[{target_a}]]\n"));
    fs::write(&rb.note, &text_b).unwrap();

    // Overwrite Note B (no_images = true) -> Note A's figure MUST survive.
    let lib2 = Library::open(&note_dir).unwrap();
    let rb2 = convert_file_in(&pdf_b, &opts(&vault, true, true), &lib2).unwrap();
    assert_eq!(rb2.status, ConvertStatus::Written);
    assert!(
        foreign_file.is_file(),
        "overwriting Note B must never delete Note A's embedded figure"
    );

    // Also test overwriting a PDF WITH figures whose note embeds Note A's figure.
    let pdf_c = root.join("paper-c.pdf");
    copy_pdf_with_tag(&fixture_path("pt-figures-two-column.pdf"), &pdf_c, "c");
    let lib3 = Library::open(&note_dir).unwrap();
    let rc = convert_file_in(&pdf_c, &opts(&vault, false, false), &lib3).unwrap();
    let mut text_c = fs::read_to_string(&rc.note).unwrap();
    text_c.push_str(&format!("\n![[{target_a}]]\n"));
    fs::write(&rc.note, &text_c).unwrap();

    let lib4 = Library::open(&note_dir).unwrap();
    let rc2 = convert_file_in(&pdf_c, &opts(&vault, true, false), &lib4).unwrap();
    assert_eq!(rc2.status, ConvertStatus::Written);
    assert!(
        foreign_file.is_file(),
        "overwriting Note C with figures must never delete Note A's figure"
    );

    remove_dir(&root);
}

#[test]
fn user_file_inside_owned_asset_folder_survives_overwrite() {
    let root = temp_dir("user-file-survives");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("en-figures.pdf");
    fs::copy(fixture_path("en-figures.pdf"), &pdf).unwrap();

    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, false), &lib1).unwrap();
    assert!(r1.figures > 0);

    let text1 = fs::read_to_string(&r1.note).unwrap();
    let start = text1.find("![[assets/").unwrap();
    let after = &text1[start + 3..];
    let target = &after[..after.find("]]").unwrap()];
    let slug = target.split('/').nth(1).unwrap().to_string();
    let asset_dir = note_dir.join("assets").join(&slug);
    let generated_fig = note_dir.join(target);

    // User adds their own file to Folio's asset folder.
    let user_file = asset_dir.join("my-hand-drawn-diagram.png");
    fs::write(&user_file, b"precious user file").unwrap();

    // Overwrite with figures: user file must survive, same folder reused.
    let lib2 = Library::open(&note_dir).unwrap();
    let r2 = convert_file_in(&pdf, &opts(&vault, true, false), &lib2).unwrap();
    assert_eq!(r2.status, ConvertStatus::Written);
    assert_eq!(
        fs::read(&user_file).expect("user file must survive overwrite with figures"),
        b"precious user file"
    );
    assert!(generated_fig.is_file());

    // Overwrite with figures skipped: existing figures and user file both stay on disk.
    let lib3 = Library::open(&note_dir).unwrap();
    let r3 = convert_file_in(&pdf, &opts(&vault, true, true), &lib3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Written);
    assert_eq!(r3.figures, 0);
    assert!(
        generated_fig.is_file(),
        "existing generated figures must stay on disk when overwritten with --no-images"
    );
    assert_eq!(
        fs::read(&user_file).expect("user file must survive overwrite with --no-images"),
        b"precious user file"
    );

    remove_dir(&root);
}

#[test]
fn legacy_asset_folder_without_marker_ownership_rules() {
    let root = temp_dir("legacy-assets");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    fs::create_dir_all(&note_dir).unwrap();

    // Case A: Unambiguous legacy folder (matches slug(note stem), embedded by note,
    // not embedded by any other note) -> reused, old embedded file cleaned, user file kept.
    let legacy_pdf = root.join("legacy.pdf");
    copy_pdf_with_tag(&fixture_path("en-figures.pdf"), &legacy_pdf, "legacy");
    let legacy_note = note_dir.join("Legacy Study.md");
    let legacy_dir = note_dir.join("assets").join("legacy-study");
    fs::create_dir_all(&legacy_dir).unwrap();
    let old_fig = legacy_dir.join("old-legacy-fig.png");
    let legacy_user_file = legacy_dir.join("user-sketch.png");
    fs::write(&old_fig, b"old folio figure").unwrap();
    fs::write(&legacy_user_file, b"keep user sketch").unwrap();
    fs::write(
        &legacy_note,
        "---\ntitle: Legacy Study\nsource: legacy.pdf\n---\n\n![[assets/legacy-study/old-legacy-fig.png]]\n",
    )
    .unwrap();

    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&legacy_pdf, &opts(&vault, true, false), &lib1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);
    assert_eq!(r1.note, std::path::absolute(&legacy_note).unwrap());
    let upgraded = fs::read_to_string(&legacy_note).unwrap();
    assert!(
        upgraded.contains("![[assets/legacy-study/"),
        "unambiguous legacy folder should be reused: {upgraded}"
    );
    assert!(!old_fig.exists(), "old embedded legacy figure should be cleaned up");
    assert_eq!(
        fs::read(&legacy_user_file).expect("user file in legacy folder must survive"),
        b"keep user sketch"
    );

    // Case B: Ambiguous legacy folder (another note also embeds it) -> leave untouched
    // and allocate a new folder name.
    let shared_pdf = root.join("shared.pdf");
    copy_pdf_with_tag(&fixture_path("en-figures.pdf"), &shared_pdf, "shared");
    let shared_note = note_dir.join("Shared Study.md");
    let bystander_note = note_dir.join("Bystander.md");
    let shared_dir = note_dir.join("assets").join("shared-study");
    fs::create_dir_all(&shared_dir).unwrap();
    let shared_fig = shared_dir.join("keep-shared.png");
    fs::write(&shared_fig, b"shared bytes").unwrap();
    fs::write(
        &shared_note,
        "---\ntitle: Shared Study\nsource: shared.pdf\n---\n\n![[assets/shared-study/keep-shared.png]]\n",
    )
    .unwrap();
    fs::write(
        &bystander_note,
        "---\ntitle: Bystander\n---\n\n![[assets/shared-study/keep-shared.png]]\n",
    )
    .unwrap();

    let lib2 = Library::open(&note_dir).unwrap();
    let r2 = convert_file_in(&shared_pdf, &opts(&vault, true, false), &lib2).unwrap();
    assert_eq!(r2.status, ConvertStatus::Written);
    assert_eq!(
        fs::read(&shared_fig).expect("shared legacy folder must be left untouched"),
        b"shared bytes"
    );
    let shared_updated = fs::read_to_string(&shared_note).unwrap();
    assert!(
        shared_updated.contains("![[assets/shared-study-2/"),
        "ambiguous legacy folder must trigger a fresh folder name: {shared_updated}"
    );

    // Case C: Unmarked folder whose name != slug(note stem) -> leave untouched.
    let renamed_pdf = root.join("renamed-leg.pdf");
    copy_pdf_with_tag(&fixture_path("en-figures.pdf"), &renamed_pdf, "renamed-leg");
    let renamed_note = note_dir.join("Renamed Legacy.md");
    let other_unmarked = note_dir.join("assets").join("different-slug");
    fs::create_dir_all(&other_unmarked).unwrap();
    let other_fig = other_unmarked.join("keep.png");
    fs::write(&other_fig, b"do not touch").unwrap();
    fs::write(
        &renamed_note,
        "---\ntitle: Renamed Legacy\nsource: renamed-leg.pdf\n---\n\n![[assets/different-slug/keep.png]]\n",
    )
    .unwrap();

    let lib3 = Library::open(&note_dir).unwrap();
    let r3 = convert_file_in(&renamed_pdf, &opts(&vault, true, false), &lib3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Written);
    assert_eq!(
        fs::read(&other_fig).expect("unmarked folder with mismatched slug must stay untouched"),
        b"do not touch"
    );

    remove_dir(&root);
}

#[test]
fn repeated_overwrite_reuses_owned_folder_without_piling_up() {
    let root = temp_dir("repeated-overwrite");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("en-figures.pdf");
    fs::copy(fixture_path("en-figures.pdf"), &pdf).unwrap();

    // First write + 3 repeated overwrites across fresh Library instances.
    let mut first_slug = None;
    for attempt in 0..4 {
        let lib = Library::open(&note_dir).unwrap();
        let report = convert_file_in(&pdf, &opts(&vault, attempt > 0, false), &lib).unwrap();
        assert_eq!(report.status, ConvertStatus::Written);
        assert!(report.figures > 0);

        let text = fs::read_to_string(&report.note).unwrap();
        let start = text.find("![[assets/").unwrap();
        let after = &text[start + 3..];
        let slug = after[..after.find("]]").unwrap()]
            .split('/')
            .nth(1)
            .unwrap()
            .to_string();
        if let Some(ref expected) = first_slug {
            assert_eq!(&slug, expected, "overwrite #{attempt} created a new folder instead of reusing");
        } else {
            first_slug = Some(slug);
        }
    }

    let asset_dirs: Vec<_> = fs::read_dir(note_dir.join("assets"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(asset_dirs.len(), 1, "repeated overwrites must not pile up asset folders");

    remove_dir(&root);
}

#[test]
fn cli_reports_missing_path_and_accepts_explicit_file_without_pdf_extension() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_folio");
    let root = temp_dir("cli-inputs");
    let vault = root.join("vault");

    // 1. Missing .pdf file must clearly say the path does not exist.
    let missing = root.join("missing.pdf");
    let out_missing = Command::new(bin)
        .args(["convert", missing.to_str().unwrap(), "--vault", vault.to_str().unwrap(), "--no-images"])
        .output()
        .unwrap();
    assert!(!out_missing.status.success());
    let stderr_missing = String::from_utf8_lossy(&out_missing.stderr).to_lowercase();
    assert!(
        stderr_missing.contains("does not exist"),
        "expected 'does not exist' for missing.pdf, got: {stderr_missing}"
    );

    // 2. Explicit single file without a .pdf extension must still be tried and converted.
    let no_ext = root.join("article_without_extension");
    write_minimal_pdf(&no_ext, "Extensionless Paper", "Converted without .pdf extension.");
    let out_no_ext = Command::new(bin)
        .args(["convert", no_ext.to_str().unwrap(), "--vault", vault.to_str().unwrap(), "--no-images"])
        .output()
        .unwrap();
    assert!(
        out_no_ext.status.success(),
        "expected explicit non-.pdf file to convert, stderr: {}",
        String::from_utf8_lossy(&out_no_ext.stderr)
    );
    let notes = note_files(&vault.join("Articles"));
    assert_eq!(notes.len(), 1);
    assert!(fs::read_to_string(&notes[0])
        .unwrap()
        .contains("Converted without .pdf extension."));

    remove_dir(&root);
}

#[test]
fn finding_1_ambiguous_notes_with_same_source_id_never_overwrite() {
    let root = temp_dir("finding-1-ambiguous");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("paper.pdf");
    write_minimal_pdf(&pdf, "Paper", "Original paper body.");

    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, true), &lib1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);

    // User duplicates Paper.md as "Paper - minhas anotacoes.md" (which sorts BEFORE "Paper.md"!)
    // and writes notes in the copy, keeping `source_id`.
    let copy_path = note_dir.join("Paper - minhas anotacoes.md");
    let mut copy_text = fs::read_to_string(&r1.note).unwrap();
    copy_text.push_str("\nMinhas anotacoes importantes.\n");
    fs::write(&copy_path, &copy_text).unwrap();

    // With overwrite ON: MUST leave BOTH notes untouched and skip with ambiguous_note naming them.
    let lib2 = Library::open(&note_dir).unwrap();
    let r2 = convert_file_in(&pdf, &opts(&vault, true, true), &lib2).unwrap();
    assert_eq!(r2.status, ConvertStatus::Skipped);
    assert_eq!(r2.skip_reason, Some(folio_cli::SkipReason::AmbiguousNote));
    let joined_warnings = r2.warnings.join("\n");
    assert!(
        joined_warnings.contains("Paper - minhas anotacoes.md")
            && joined_warnings.contains("Paper.md"),
        "ambiguous skip warning must name both notes, got: {joined_warnings}"
    );
    assert!(fs::read_to_string(&copy_path)
        .unwrap()
        .contains("Minhas anotacoes importantes."));

    // With overwrite OFF: skip as already_exists.
    let lib3 = Library::open(&note_dir).unwrap();
    let r3 = convert_file_in(&pdf, &opts(&vault, false, true), &lib3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Skipped);
    assert_eq!(r3.skip_reason, Some(folio_cli::SkipReason::AlreadyExists));

    remove_dir(&root);
}

#[test]
fn finding_2_overwrite_fails_instead_of_deleting_figures_when_engine_fails() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_folio");
    let root = temp_dir("finding-2-engine-fail");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("en-figures.pdf");
    fs::copy(fixture_path("en-figures.pdf"), &pdf).unwrap();

    // 1. Initial conversion WITH real figures.
    let lib1 = Library::open(&note_dir).unwrap();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, false), &lib1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);
    assert!(r1.figures > 0);
    let original_note = fs::read_to_string(&r1.note).unwrap();
    let embed_start = original_note.find("![[assets/").unwrap();
    let after = &original_note[embed_start + 3..];
    let target = &after[..after.find("]]").unwrap()];
    let fig_file = note_dir.join(target);
    assert!(fig_file.is_file());

    // 2. Overwrite with images requested, but FOLIO_PY_ENGINE points to a nonexistent path.
    //    Must FAIL non-zero and leave note + assets completely untouched!
    let out_ow = Command::new(bin)
        .env("FOLIO_PY_ENGINE", root.join("nonexistent-engine"))
        .args([
            "convert",
            pdf.to_str().unwrap(),
            "--vault",
            vault.to_str().unwrap(),
            "--overwrite",
        ])
        .output()
        .unwrap();
    assert!(
        !out_ow.status.success(),
        "overwrite of note with figures must fail when image engine fails"
    );
    assert_eq!(
        fs::read_to_string(&r1.note).unwrap(),
        original_note,
        "existing note must stay untouched when engine fails"
    );
    assert!(
        fig_file.is_file(),
        "existing figures must stay untouched when engine fails"
    );

    // 3. New note with broken engine still succeeds with text + warning.
    let new_vault = root.join("new-vault");
    let out_new = Command::new(bin)
        .env("FOLIO_PY_ENGINE", root.join("nonexistent-engine"))
        .args([
            "convert",
            pdf.to_str().unwrap(),
            "--vault",
            new_vault.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out_new.status.success(),
        "new note with missing/failing engine should still write text + warning, stderr: {}",
        String::from_utf8_lossy(&out_new.stderr)
    );
    assert_eq!(note_files(&new_vault.join("Articles")).len(), 1);

    remove_dir(&root);
}

#[test]
fn finding_3_new_batch_separates_settled_set_and_forgets_deleted_notes() {
    let root = temp_dir("finding-3-new-batch");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    let pdf = root.join("paper.pdf");
    write_minimal_pdf(&pdf, "Batch Paper", "Body text.");

    let base_lib = Library::open(&note_dir).unwrap();

    // Batch 1 converts the PDF; duplicate in Batch 1 skips as duplicate_in_batch.
    let batch1 = base_lib.new_batch();
    let r1 = convert_file_in(&pdf, &opts(&vault, false, true), &batch1).unwrap();
    assert_eq!(r1.status, ConvertStatus::Written);
    let r1_dup = convert_file_in(&pdf, &opts(&vault, true, true), &batch1).unwrap();
    assert_eq!(r1_dup.status, ConvertStatus::Skipped);
    assert_eq!(r1_dup.skip_reason, Some(folio_cli::SkipReason::DuplicateInBatch));

    // Batch 2 (from the SAME base Library!) with overwrite ON must overwrite, NOT skip as duplicate.
    let batch2 = base_lib.new_batch();
    let r2 = convert_file_in(&pdf, &opts(&vault, true, true), &batch2).unwrap();
    assert_eq!(r2.status, ConvertStatus::Written);
    assert_eq!(r2.note, r1.note);

    // User deletes the note on disk; Batch 3 (even with overwrite OFF) must notice it's gone
    // and recreate it instead of skipping to a missing file!
    fs::remove_file(&r1.note).unwrap();
    let batch3 = base_lib.new_batch();
    let r3 = convert_file_in(&pdf, &opts(&vault, false, true), &batch3).unwrap();
    assert_eq!(r3.status, ConvertStatus::Written);
    assert!(r3.note.is_file());

    remove_dir(&root);
}

#[test]
fn finding_4_concurrent_separate_libraries_never_overwrite_each_others_new_notes() {
    use std::sync::Barrier;

    let root = temp_dir("finding-4-cross-process");
    let vault = root.join("vault");
    let note_dir = vault.join("Articles");
    fs::create_dir_all(&note_dir).unwrap();

    for round in 0..20 {
        let round_dir = note_dir.join(format!("r{round}"));
        fs::create_dir_all(&round_dir).unwrap();
        let pdf_a = root.join(format!("a-{round}.pdf"));
        let pdf_b = root.join(format!("b-{round}.pdf"));
        write_minimal_pdf(&pdf_a, "Same Title", &format!("Unique body A {round}"));
        write_minimal_pdf(&pdf_b, "Same Title", &format!("Unique body B {round}"));

        // Two completely independent Library instances simulating two OS processes.
        let lib_a = Library::open(&round_dir).unwrap();
        let lib_b = Library::open(&round_dir).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let opts_a = opts(&vault, false, true);
        let opts_b = opts(&vault, false, true);

        let t1 = std::thread::spawn(move || {
            b1.wait();
            convert_file_in(&pdf_a, &opts_a, &lib_a).unwrap()
        });
        let t2 = std::thread::spawn(move || {
            b2.wait();
            convert_file_in(&pdf_b, &opts_b, &lib_b).unwrap()
        });

        let ra = t1.join().unwrap();
        let rb = t2.join().unwrap();
        assert_eq!(ra.status, ConvertStatus::Written);
        assert_eq!(rb.status, ConvertStatus::Written);
        assert_ne!(ra.note, rb.note, "round {round}: two processes overwrote each other's new note");
        assert_eq!(note_files(&round_dir).len(), 2, "round {round}: lost a note");
    }

    remove_dir(&root);
}

#[test]
fn finding_11_open_cleans_stale_tmp_and_restores_missing_old_assets_without_deleting_backup() {
    let root = temp_dir("finding-11-stale-cleanup");
    let note_dir = root.join("Articles");
    let assets_dir = note_dir.join("assets");
    fs::create_dir_all(&assets_dir).unwrap();

    // 1. Live current-process temp dir MUST NOT be deleted.
    let live_tmp = note_dir.join(format!(".folio-tmp-assets-{}-1", std::process::id()));
    fs::create_dir_all(&live_tmp).unwrap();
    fs::write(live_tmp.join("in-progress.png"), b"live").unwrap();

    // 2. Dead-PID temp dir & temp note file MUST be cleaned on Linux (/proc).
    let dead_pid = 4_000_000u32;
    let dead_tmp_dir = note_dir.join(format!(".folio-tmp-assets-{dead_pid}-1"));
    fs::create_dir_all(&dead_tmp_dir).unwrap();
    fs::write(dead_tmp_dir.join("junk.png"), b"stale").unwrap();
    let dead_tmp_note = note_dir.join(format!(".folio-tmp-note-{dead_pid}-2.tmp"));
    fs::write(&dead_tmp_note, b"half note").unwrap();

    // 3. `.folio-old-assets-*` whose target folder is MISSING its files:
    //    must restore the missing files AND never delete the backup dir itself.
    let restore_backup = note_dir.join(format!(".folio-old-assets-{dead_pid}-3"));
    fs::create_dir_all(&restore_backup).unwrap();
    fs::write(restore_backup.join(".folio-restore-target"), "recover-me").unwrap();
    fs::write(restore_backup.join("fig-1.png"), b"rescued figure").unwrap();
    fs::write(
        restore_backup.join(".folio-source"),
        r#"{"source_id":"hash-recover","files":["fig-1.png"]}"#,
    )
    .unwrap();

    // 4. `.folio-old-assets-*` whose target folder ALREADY has the files:
    //    must leave both the target folder and the backup dir untouched.
    let intact_target = assets_dir.join("already-ok");
    fs::create_dir_all(&intact_target).unwrap();
    fs::write(intact_target.join("fig-1.png"), b"newer good figure").unwrap();
    let intact_backup = note_dir.join(format!(".folio-old-assets-{dead_pid}-4"));
    fs::create_dir_all(&intact_backup).unwrap();
    fs::write(intact_backup.join(".folio-restore-target"), "already-ok").unwrap();
    fs::write(intact_backup.join("fig-1.png"), b"older backup figure").unwrap();

    let _lib = Library::open(&note_dir).unwrap();

    assert!(live_tmp.is_dir(), "live process temp folder must stay");

    #[cfg(target_os = "linux")]
    {
        assert!(!dead_tmp_dir.exists(), "dead-PID .folio-tmp-assets-* must be removed");
        assert!(!dead_tmp_note.exists(), "dead-PID .folio-tmp-note-* must be removed");
        assert_eq!(
            fs::read(assets_dir.join("recover-me").join("fig-1.png"))
                .expect("missing figure must be restored from .folio-old-assets-*"),
            b"rescued figure"
        );
        assert!(
            assets_dir.join("recover-me").join(".folio-source").is_file(),
            ".folio-source must also be restored"
        );
        assert!(
            restore_backup.is_dir(),
            ".folio-old-assets-* must never be deleted automatically"
        );
        assert_eq!(
            fs::read(intact_target.join("fig-1.png")).unwrap(),
            b"newer good figure",
            "existing good figure must not be overwritten by backup"
        );
        assert_eq!(
            fs::read(intact_backup.join("fig-1.png")).unwrap(),
            b"older backup figure",
            "intact backup file must be left alone"
        );
    }

    remove_dir(&root);
}
