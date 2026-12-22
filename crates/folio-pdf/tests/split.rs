//! Integration tests for [`folio_pdf::split`] and [`folio_pdf::plan_split`].

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use folio_pdf::{
    inspect_with, parse_ranges, plan_split, split, PageRange, PdfProblem, SplitPhase, SplitPlan,
    ToolError,
};
use mupdf::pdf::{Encryption, PdfDocument, PdfObject, PdfWriteOptions};
use tempfile::TempDir;

/// Writes a PDF whose object `n` is `objects[n - 1]`; object 1 is the catalog.
fn write_pdf(path: &Path, objects: &[String]) {
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let xref = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    let size = objects.len() + 1;
    data.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    fs::write(path, data).unwrap();
}

fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn text_stream(words: &str) -> String {
    stream(&format!("BT /F1 12 Tf 72 700 Td ({words}) Tj ET"))
}

/// Builds a multi-page PDF where page `i` (0-based) is object `4 + 2*i` and its
/// content stream is `5 + 2*i`. Object 1 is Catalog, 2 is Pages, 3 is Font `/F1`.
/// Additional objects start at `4 + 2 * labels.len()`.
fn multi_page(
    path: &Path,
    labels: &[&str],
    catalog_extra: &str,
    page_extras: &[&str],
    more: &[&str],
) {
    let n = labels.len();
    let kids: String = (0..n).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog_extra} >>"),
        format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (i, label) in labels.iter().enumerate() {
        let extra = page_extras.get(i).copied().unwrap_or("");
        let content_obj = 5 + 2 * i;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_obj} 0 R \
             /Resources << /Font << /F1 3 0 R >> >> {extra} >>"
        ));
        objects.push(text_stream(label));
    }
    objects.extend(more.iter().map(|s| s.to_string()));
    write_pdf(path, &objects);
}

fn open(path: &Path) -> PdfDocument {
    PdfDocument::open(path.to_str().unwrap()).unwrap()
}

fn page_text(doc: &PdfDocument, index: i32) -> String {
    let page = doc.load_pdf_page(index).unwrap();
    page.to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
}

fn find(object: &PdfObject, path: &str) -> Option<PdfObject> {
    let mut current = object.resolve().unwrap()?;
    for step in path.split('/') {
        current = match step.parse() {
            Ok(index) => current.get_array(index).unwrap()?,
            Err(_) => current.get_dict(step).unwrap()?,
        };
    }
    Some(current)
}

fn at(object: &PdfObject, path: &str) -> PdfObject {
    find(object, path).unwrap_or_else(|| panic!("no {path} in {object}"))
}

fn target(doc: &PdfDocument, reference: &PdfObject) -> i32 {
    doc.lookup_page_number(reference).unwrap()
}

fn string(object: &PdfObject) -> String {
    object.as_string().unwrap()
}

fn assert_no_tmp_files(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(!name.ends_with(".tmp"), "temporary file left behind: {name}");
    }
}

fn assert_qpdf_valid(path: &Path) {
    let output = Command::new("qpdf").arg("--check").arg(path).output();
    if let Ok(output) = output {
        // qpdf returns 0 on clean, 3 on warnings only; 2 means errors.
        let code = output.status.code().unwrap_or(-1);
        assert!(
            code == 0 || code == 3,
            "qpdf --check failed (exit {code}) for {}:\nstdout: {}\nstderr: {}",
            path.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

struct Case {
    dir: TempDir,
}

impl Case {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn out_dir(&self, name: &str) -> PathBuf {
        let dir = self.path(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}

#[test]
fn splits_all_four_modes_and_matches_plan_split_names() {
    let case = Case::new();
    let input = case.path("Relatório.pdf");
    multi_page(&input, &["P1", "P2", "P3", "P4", "P5"], "", &[], &[]);
    let never = AtomicBool::new(false);

    // 1. Ranges
    let ranges = parse_ranges("1-2, 4, 5-", 5).unwrap();
    let plan = SplitPlan::Ranges(ranges);
    let planned = plan_split("Relatório", 5, &plan).unwrap();
    let out = case.out_dir("ranges");
    let mut phases = Vec::new();
    let report = split(&input, None, &plan, &out, false, |p| phases.push((p.phase, p.done, p.total)), &never).unwrap();
    assert_no_tmp_files(&out);
    assert_eq!(report.parts.len(), planned.len());
    assert_eq!(report.total_pages, 4);
    for (part, expected) in report.parts.iter().zip(&planned) {
        assert_eq!(part.output, out.join(&expected.name));
        assert_eq!(part.bytes, fs::metadata(&part.output).unwrap().len());
        assert_qpdf_valid(&part.output);
    }
    let d0 = open(&report.parts[0].output);
    assert_eq!(d0.page_count().unwrap(), 2);
    assert!(page_text(&d0, 0).contains("P1"));
    assert!(page_text(&d0, 1).contains("P2"));
    assert!(page_text(&open(&report.parts[1].output), 0).contains("P4"));
    assert!(page_text(&open(&report.parts[2].output), 0).contains("P5"));
    assert_eq!(phases.first().copied(), Some((SplitPhase::Writing, 0, 3)));
    assert_eq!(phases.last().copied(), Some((SplitPhase::Finalizing, 3, 3)));

    // 2. Every(2)
    let out = case.out_dir("every");
    let report = split(&input, None, &SplitPlan::Every(2), &out, false, |_| {}, &never).unwrap();
    assert_eq!(report.parts.len(), 3);
    assert_eq!(report.parts[0].pages, 2);
    assert_eq!(report.parts[1].pages, 2);
    assert_eq!(report.parts[2].pages, 1);
    assert_eq!(report.parts[2].output.file_name().unwrap(), "Relatório - página 5.pdf");

    // 3. EachPage
    let out = case.out_dir("each");
    let report = split(&input, None, &SplitPlan::EachPage, &out, false, |_| {}, &never).unwrap();
    assert_eq!(report.parts.len(), 5);
    for (i, part) in report.parts.iter().enumerate() {
        let doc = open(&part.output);
        assert_eq!(doc.page_count().unwrap(), 1);
        assert!(page_text(&doc, 0).contains(&format!("P{}", i + 1)));
    }

    // 4. Extract (reordered and repeated page)
    let out = case.out_dir("extract");
    let extract_plan = SplitPlan::Extract(vec![
        PageRange { start: 5, end: 5 },
        PageRange { start: 1, end: 2 },
        PageRange { start: 5, end: 5 },
    ]);
    let report = split(&input, None, &extract_plan, &out, false, |_| {}, &never).unwrap();
    assert_eq!(report.parts.len(), 1);
    assert_eq!(report.parts[0].pages, 4);
    let doc = open(&report.parts[0].output);
    assert!(page_text(&doc, 0).contains("P5"));
    assert!(page_text(&doc, 1).contains("P1"));
    assert!(page_text(&doc, 2).contains("P2"));
    assert!(page_text(&doc, 3).contains("P5"));
    assert_qpdf_valid(&report.parts[0].output);
}

#[test]
fn links_inside_part_survive_and_outside_links_do_not_break() {
    // 4 pages: page objects are 4, 6, 8, 10; extras start at 12.
    let case = Case::new();
    let input = case.path("links.pdf");
    multi_page(
        &input,
        &["P1", "P2", "P3", "P4"],
        "/Names << /Dests << /Names [(to_p3) [8 0 R /XYZ 0 500 null] (to_p4) [10 0 R /Fit]] >> >>",
        &[
            "",
            // Page 2 (obj 6): links to P3 (in part), P1 (outside), named to_p3 (in), named to_p4 (outside),
            // integer page 2 -> P3 (in), integer page 0 -> P1 (outside), external URI.
            "/Annots [12 0 R 13 0 R 14 0 R 15 0 R 16 0 R 17 0 R 18 0 R]",
            "",
            "",
        ],
        &[
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [8 0 R /Fit] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [4 0 R /Fit] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /GoTo /D (to_p3) >> >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /GoTo /D (to_p4) >> >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [2 /Fit] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [0 /Fit] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (https://folio.example) >> >>",
        ],
    );

    let out = case.out_dir("out");
    let plan = SplitPlan::Extract(vec![PageRange { start: 2, end: 3 }]);
    let report = split(&input, None, &plan, &out, false, |_| {}, &AtomicBool::new(false)).unwrap();
    let out_path = &report.parts[0].output;
    assert_qpdf_valid(out_path);

    let doc = open(out_path);
    assert_eq!(doc.page_count().unwrap(), 2);
    let annots = at(&doc.find_page(0).unwrap(), "Annots");

    // Link 0: P3 -> now page index 1 in part
    assert_eq!(target(&doc, &at(&annots, "0/Dest/0")), 1);
    // Link 1: P1 (outside) -> null, valid file
    assert!(at(&annots, "1/Dest/0").is_null().unwrap());
    // Link 2: named to_p3 -> explicit [page1 /XYZ 0 500 null]
    assert_eq!(target(&doc, &at(&annots, "2/A/D/0")), 1);
    assert_eq!(at(&annots, "2/A/D/3").as_float().unwrap(), 500.0);
    // Link 3: named to_p4 (outside) -> null
    assert!(at(&annots, "3/A/D/0").is_null().unwrap());
    // Link 4: integer index 2 (P3) -> remapped to page index 1 in part
    assert_eq!(target(&doc, &at(&annots, "4/Dest/0")), 1);
    // Link 5: integer index 0 (P1, outside) -> direct null
    assert!(find(&annots, "5/Dest/0").is_none_or(|o| o.is_null().unwrap()));
    // Link 6: external URI survives
    assert_eq!(string(&at(&annots, "6/A/URI")), "https://folio.example");
}

#[test]
fn bookmarks_inside_part_survive_and_outside_ones_are_pruned_safely() {
    // 4 pages: page objects 4, 6, 8, 10; outline starts at 12.
    let case = Case::new();
    let input = case.path("bookmarks.pdf");
    multi_page(
        &input,
        &["P1", "P2", "P3", "P4"],
        "/Outlines 12 0 R",
        &[],
        &[
            // 12: Outlines root -> Intro (13), Middle (15), End (17)
            "<< /Type /Outlines /First 13 0 R /Last 17 0 R /Count 3 >>",
            // 13: Intro -> P1 (outside), has child 14 -> P2 (inside!)
            "<< /Title (Intro) /Parent 12 0 R /Next 15 0 R /First 14 0 R /Last 14 0 R /Count 1 /Dest [4 0 R /Fit] >>",
            // 14: Intro child -> P2 (inside)
            "<< /Title (Intro Detail) /Parent 13 0 R /Dest [6 0 R /Fit] >>",
            // 15: Middle -> P3 (inside), color red, bold, child 16 external URI
            "<< /Title (Middle) /Parent 12 0 R /Prev 13 0 R /Next 17 0 R /First 16 0 R /Last 16 0 R /Count 1 \
             /A << /S /GoTo /D [8 0 R /Fit] >> /C [1 0 0] /F 2 >>",
            // 16: External link child
            "<< /Title (Docs) /Parent 15 0 R /A << /S /URI /URI (https://example.org) >> >>",
            // 17: End -> P4 (outside), no children in 2-3
            "<< /Title (End) /Parent 12 0 R /Prev 15 0 R /Dest [10 0 R /Fit] >>",
        ],
    );

    let out = case.out_dir("out");
    let plan = SplitPlan::Ranges(vec![
        PageRange { start: 2, end: 3 },
        PageRange { start: 1, end: 1 },
    ]);
    let report = split(&input, None, &plan, &out, false, |_| {}, &AtomicBool::new(false)).unwrap();

    // Part 1 (pages 2-3): "Intro" dropped, its child "Intro Detail" promoted -> page 0;
    // "Middle" -> page 1 with child "Docs"; "End" dropped.
    let part1 = &report.parts[0].output;
    assert_qpdf_valid(part1);
    let doc1 = open(part1);
    let root = at(&doc1.catalog().unwrap(), "Outlines");
    let first = at(&root, "First");
    assert_eq!(string(&at(&first, "Title")), "Intro Detail");
    assert_eq!(target(&doc1, &at(&first, "Dest/0")), 0);

    let second = at(&first, "Next");
    assert_eq!(string(&at(&second, "Title")), "Middle");
    assert_eq!(target(&doc1, &at(&second, "A/D/0")), 1);
    assert_eq!(at(&second, "F").as_int().unwrap(), 2);
    let child = at(&second, "First");
    assert_eq!(string(&at(&child, "Title")), "Docs");
    assert_eq!(string(&at(&child, "A/URI")), "https://example.org");
    assert!(find(&second, "Next").is_none());

    // Part 2 (page 1 only): only "Intro" survives (without child "Intro Detail").
    let part2 = &report.parts[1].output;
    assert_qpdf_valid(part2);
    let doc2 = open(part2);
    let root2 = at(&doc2.catalog().unwrap(), "Outlines");
    let only = at(&root2, "First");
    assert_eq!(string(&at(&only, "Title")), "Intro");
    assert_eq!(target(&doc2, &at(&only, "Dest/0")), 0);
    assert!(find(&only, "First").is_none());
    assert!(find(&only, "Next").is_none());

    // Part with no bookmarks (page 2 of a PDF whose only bookmark is on page 1) omits /Outlines.
    let no_bm_input = case.path("one_bm.pdf");
    multi_page(
        &no_bm_input,
        &["A", "B"],
        "/Outlines 8 0 R",
        &[],
        &[
            "<< /Type /Outlines /First 9 0 R /Last 9 0 R /Count 1 >>",
            "<< /Title (Only A) /Parent 8 0 R /Dest [4 0 R /Fit] >>",
        ],
    );
    let out_none = case.out_dir("out_none");
    let r = split(
        &no_bm_input,
        None,
        &SplitPlan::Extract(vec![PageRange { start: 2, end: 2 }]),
        &out_none,
        false,
        |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let doc_none = open(&r.parts[0].output);
    assert!(find(&doc_none.catalog().unwrap(), "Outlines").is_none());
    assert_qpdf_valid(&r.parts[0].output);
}

#[test]
fn forms_inside_part_survive_and_outside_widgets_are_filtered() {
    // 3 pages: page objects 4, 6, 8; extras start at 10.
    // - obj 10: standalone widget field "p1_field" on page 1 (obj 4)
    // - obj 11: standalone widget field "p3_field" on page 3 (obj 8)
    // - obj 12: parent group "shared_group" with Kids [13 0 R (page 1), 14 0 R (page 2)]
    // - obj 13: widget child on page 1 (obj 4)
    // - obj 14: widget child on page 2 (obj 6)
    let case = Case::new();
    let input = case.path("forms.pdf");
    multi_page(
        &input,
        &["P1", "P2", "P3"],
        "/AcroForm << /Fields [10 0 R 11 0 R 12 0 R] /CO [10 0 R 11 0 R] /DA (/Helv 10 Tf) \
         /DR << /Font << /Helv 3 0 R >> >> >>",
        &["/Annots [10 0 R 13 0 R]", "/Annots [14 0 R]", "/Annots [11 0 R]"],
        &[
            "<< /FT /Tx /T (p1_field) /V (hello) /Type /Annot /Subtype /Widget /Rect [10 10 100 30] /P 4 0 R >>",
            "<< /FT /Tx /T (p3_field) /V (bye) /Type /Annot /Subtype /Widget /Rect [10 10 100 30] /P 8 0 R >>",
            "<< /FT /Tx /T (shared_group) /Kids [13 0 R 14 0 R] >>",
            "<< /Parent 12 0 R /Type /Annot /Subtype /Widget /Rect [10 40 100 60] /P 4 0 R >>",
            "<< /Parent 12 0 R /Type /Annot /Subtype /Widget /Rect [10 40 100 60] /P 6 0 R >>",
        ],
    );

    let out = case.out_dir("out");
    let report = split(
        &input,
        None,
        &SplitPlan::Extract(vec![PageRange { start: 1, end: 1 }]),
        &out,
        false,
        |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let part = &report.parts[0].output;
    assert_qpdf_valid(part);

    let doc = open(part);
    let form = at(&doc.catalog().unwrap(), "AcroForm");
    let fields = at(&form, "Fields");
    assert_eq!(fields.len().unwrap(), 2);
    assert_eq!(string(&at(&fields, "0/T")), "p1_field");
    assert_eq!(string(&at(&fields, "0/V")), "hello");
    assert_eq!(target(&doc, &at(&fields, "0/P")), 0);

    // Parent group survives with only its page-1 kid!
    assert_eq!(string(&at(&fields, "1/T")), "shared_group");
    assert_eq!(at(&fields, "1/Kids").len().unwrap(), 1);
    let kid = at(&fields, "1/Kids/0");
    assert_eq!(target(&doc, &at(&kid, "P")), 0);
    assert_eq!(at(&kid, "Parent").as_indirect().unwrap(), at(&fields, "1").as_indirect().unwrap());

    // Widget in page's /Annots matches the field in /AcroForm/Fields.
    let annots = at(&doc.find_page(0).unwrap(), "Annots");
    assert_eq!(annots.len().unwrap(), 2);
    assert_eq!(at(&annots, "0").as_indirect().unwrap(), at(&fields, "0").as_indirect().unwrap());
    assert_eq!(at(&annots, "1").as_indirect().unwrap(), kid.as_indirect().unwrap());

    // Calculation order only retains p1_field (p3_field excluded).
    assert_eq!(at(&form, "CO").len().unwrap(), 1);
    assert_eq!(at(&form, "CO/0").as_indirect().unwrap(), at(&fields, "0").as_indirect().unwrap());
}

#[test]
fn splits_encrypted_pdf_and_never_leaks_wrong_password() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    multi_page(&plain, &["Um", "Dois", "Tres"], "", &[], &[]);

    let locked = case.path("locked.pdf");
    let secret = "café-senha-🔑";
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256)
        .set_user_password(secret)
        .set_owner_password(secret);
    open(&plain).save_with_options(locked.to_str().unwrap(), opts).unwrap();

    // inspect_with
    assert_eq!(inspect_with(&locked, None).problem, Some(PdfProblem::Encrypted));
    assert_eq!(inspect_with(&locked, Some("errada-xyz")).problem, Some(PdfProblem::WrongPassword));
    let ok = inspect_with(&locked, Some(secret));
    assert_eq!((ok.pages, ok.problem), (Some(3), None));

    let out = case.out_dir("out");
    let never = AtomicBool::new(false);

    // No password -> Encrypted
    let err = split(&locked, None, &SplitPlan::EachPage, &out, false, |_| {}, &never).unwrap_err();
    assert!(matches!(err, ToolError::Encrypted(ref p) if p == &locked));

    // Wrong password -> WrongPassword and password never appears in error text
    let wrong = "super-secret-wrong-pass-98765";
    let err = split(&locked, Some(wrong), &SplitPlan::EachPage, &out, false, |_| {}, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(ref p) if p == &locked));
    assert!(!err.to_string().contains(wrong));
    assert!(!format!("{err:?}").contains(wrong));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);

    // Correct non-ASCII password -> succeeds, and every split part stays AES-256 protected with the same password!
    let report = split(&locked, Some(secret), &SplitPlan::EachPage, &out, false, |_| {}, &never).unwrap();
    assert_eq!(report.parts.len(), 3);
    for (index, label) in ["Um", "Dois", "Tres"].iter().enumerate() {
        let part_path = &report.parts[index].output;
        assert_eq!(inspect_with(part_path, None).problem, Some(PdfProblem::Encrypted));
        assert_eq!(inspect_with(part_path, Some(wrong)).problem, Some(PdfProblem::WrongPassword));
        assert_eq!(inspect_with(part_path, Some(secret)).pages, Some(1));

        let mut doc = open(part_path);
        assert!(doc.needs_password().unwrap());
        assert!(!doc.authenticate("").unwrap());
        assert!(doc.authenticate(secret).unwrap());
        let encrypt = doc.trailer().unwrap().get_dict("Encrypt").unwrap().unwrap();
        assert_eq!(encrypt.get_dict("V").unwrap().unwrap().as_int().unwrap(), 5);
        assert_eq!(encrypt.get_dict("R").unwrap().unwrap().as_int().unwrap(), 6);
        assert!(page_text(&doc, 0).contains(label));
    }
    assert_no_tmp_files(&out);
}

#[test]
fn cancel_and_failure_leave_no_files_behind() {
    let case = Case::new();
    let input = case.path("doc.pdf");
    multi_page(&input, &["P1", "P2", "P3", "P4"], "", &[], &[]);

    // Cancel during Writing (part 0, part 2) and right before Finalizing
    for stop_at in [
        (SplitPhase::Writing, 0),
        (SplitPhase::Writing, 2),
        (SplitPhase::Writing, 4),
    ] {
        let out = case.out_dir(&format!("cancel_{}_{}", stop_at.0 as u8, stop_at.1));
        let cancel = AtomicBool::new(false);
        let err = split(
            &input,
            None,
            &SplitPlan::EachPage,
            &out,
            false,
            |p| {
                if (p.phase, p.done) == stop_at {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(err, ToolError::Cancelled), "expected Cancelled, got {err:?}");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "files left behind in {}", out.display());
    }

    // Existing file with replace=false -> OutputExists and no other files written
    let out = case.out_dir("exists");
    let blocker = out.join("doc - página 3.pdf");
    fs::write(&blocker, b"existing").unwrap();
    let err = split(&input, None, &SplitPlan::EachPage, &out, false, |_| {}, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, ToolError::OutputExists(ref p) if p == &blocker));
    assert_eq!(fs::read(&blocker).unwrap(), b"existing");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);

    // File appearing during Writing with replace=false -> rolls back earlier parts!
    let out_race = case.out_dir("race");
    let race_blocker = out_race.join("doc - página 3.pdf");
    let err = split(
        &input,
        None,
        &SplitPlan::EachPage,
        &out_race,
        false,
        |p| {
            if p.phase == SplitPhase::Writing && p.done == 2 {
                fs::write(&race_blocker, b"appeared").unwrap();
            }
        },
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, ToolError::OutputExists(ref p) if p == &race_blocker));
    assert_eq!(fs::read(&race_blocker).unwrap(), b"appeared");
    // Only the pre-existing race_blocker remains; parts 1 and 2 were rolled back and no .tmp files remain.
    assert_eq!(fs::read_dir(&out_race).unwrap().count(), 1);

    // Non-existent output directory fails cleanly
    let missing_dir = case.path("no/such/folder");
    let err = split(&input, None, &SplitPlan::EachPage, &missing_dir, false, |_| {}, &AtomicBool::new(false))
        .unwrap_err();
    assert!(matches!(err, ToolError::WriteFailed { .. }));
}
