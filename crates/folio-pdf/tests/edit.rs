//! Integration tests for [`folio_pdf::rotate`] and [`folio_pdf::organize`].

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use folio_pdf::{
    inspect_with, organize, protect, rotate, EditPhase, PageEdit, PageRange, PdfProblem, PdfView,
    ToolError, Turn,
};
use mupdf::pdf::{PdfDocument, PdfObject};
use tempfile::TempDir;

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
    data.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    fs::write(path, data).unwrap();
}

fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn text_stream(words: &str) -> String {
    stream(&format!("BT /F1 12 Tf 72 500 Td ({words}) Tj ET"))
}

fn open(path: &Path) -> PdfDocument {
    PdfDocument::open(path.to_str().unwrap()).unwrap()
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

fn page_text(doc: &PdfDocument, index: i32) -> String {
    let page = doc.load_pdf_page(index).unwrap();
    page.to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
}

fn assert_no_tmp_files(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(!name.ends_with(".tmp"), "temporary file left behind: {name}");
    }
}

fn assert_qpdf_valid(path: &Path) {
    if let Ok(output) = Command::new("qpdf").arg("--check").arg(path).output() {
        let code = output.status.code().unwrap_or(-1);
        assert!(
            code == 0 || code == 3,
            "qpdf --check failed (exit {code}) for {}:\n{}",
            path.display(),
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
}

#[test]
fn rotate_respects_existing_and_inherited_rotate_and_mediabox() {
    let case = Case::new();
    let input = case.path("inherited.pdf");
    // Parent /Pages has inherited /MediaBox [0 0 400 600] and inherited /Rotate 90.
    // Page 1 inherits /Rotate 90.
    // Page 2 overrides /Rotate 180.
    // Page 3 overrides /Rotate 270.
    // Page 4 inherits /Rotate 90 (will be left untouched when rotating pages 1-3).
    write_pdf(
        &input,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R 10 0 R] /Count 4 \
             /MediaBox [0 0 400 600] /Rotate 90 >>"
                .into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".into(),
            text_stream("Page1"),
            "<< /Type /Page /Parent 2 0 R /Rotate 180 /Contents 7 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
                .into(),
            text_stream("Page2"),
            "<< /Type /Page /Parent 2 0 R /Rotate 270 /Contents 9 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
                .into(),
            text_stream("Page3"),
            "<< /Type /Page /Parent 2 0 R /Contents 11 0 R /Resources << /Font << /F1 3 0 R >> >> >>".into(),
            text_stream("Page4"),
        ],
    );

    let out = case.path("rotated.pdf");
    let never = AtomicBool::new(false);
    let mut phases = Vec::new();
    // Turn Right (+90°):
    // Page 1: 90 -> 180 (portrait 400x600)
    // Page 2: 180 -> 270 (landscape 600x400)
    // Page 3: 270 -> 0 (portrait 400x600; MUST write explicit /Rotate 0 to override inherited 90!)
    // Page 4: untouched -> stays 90 (landscape 600x400)
    let report = rotate(
        &input,
        None,
        Some(&[PageRange { start: 1, end: 3 }]),
        Turn::Right,
        &out,
        false,
        |p| phases.push((p.phase, p.done, p.total)),
        &never,
    )
    .unwrap();
    assert_eq!(report.pages, 4);
    assert!(!report.signed_input);
    assert_qpdf_valid(&out);
    assert_no_tmp_files(case.dir.path());
    assert_eq!(phases.first().copied(), Some((EditPhase::Processing, 0, 3)));
    assert_eq!(phases.last().copied(), Some((EditPhase::Saving, 1, 1)));

    let doc = open(&out);
    assert_eq!(at(&doc.find_page(0).unwrap(), "Rotate").as_int().unwrap(), 180);
    assert_eq!(at(&doc.find_page(1).unwrap(), "Rotate").as_int().unwrap(), 270);
    assert_eq!(at(&doc.find_page(2).unwrap(), "Rotate").as_int().unwrap(), 0);
    assert!(find(&doc.find_page(3).unwrap(), "Rotate").is_none()); // still inherits 90

    let view = PdfView::open(&out, None).unwrap();
    let sizes = view.pages();
    assert_eq!((sizes[0].width, sizes[0].height), (400.0, 600.0));
    assert_eq!((sizes[1].width, sizes[1].height), (600.0, 400.0));
    assert_eq!((sizes[2].width, sizes[2].height), (400.0, 600.0));
    assert_eq!((sizes[3].width, sizes[3].height), (600.0, 400.0));

    // Turn Left (-90° / +270°) on all pages rotates Page 3 from 0 -> 270.
    let out2 = case.path("rotated2.pdf");
    rotate(&out, None, None, Turn::Left, &out2, false, |_| {}, &never).unwrap();
    let doc2 = open(&out2);
    assert_eq!(at(&doc2.find_page(0).unwrap(), "Rotate").as_int().unwrap(), 90);
    assert_eq!(at(&doc2.find_page(1).unwrap(), "Rotate").as_int().unwrap(), 180);
    assert_eq!(at(&doc2.find_page(2).unwrap(), "Rotate").as_int().unwrap(), 270);
    assert_eq!(at(&doc2.find_page(3).unwrap(), "Rotate").as_int().unwrap(), 0);
    assert_qpdf_valid(&out2);
}

#[test]
fn organize_reorders_duplicates_deletes_and_filters_links_bookmarks_and_forms() {
    let case = Case::new();
    let input = case.path("rich.pdf");
    // 3 pages: page objects 4, 6, 8; streams 5, 7, 9; extras from 10.
    // Page 1 (obj 4): link to Page 3 (survives, obj 10), link to Page 2 (deleted, obj 11),
    //                 form field "keep_field" (obj 12).
    // Page 2 (obj 6): form field "drop_field" (obj 13) -> DELETED.
    // Page 3 (obj 8): plain.
    // Outlines (14): Bm1 -> P1 (15), Bm2 -> P2 (16, deleted) with child Bm2_child -> P3 (17, promoted!).
    write_pdf(
        &input,
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 14 0 R \
             /AcroForm << /Fields [12 0 R 13 0 R] /CO [12 0 R 13 0 R] /DR << /Font << /Helv 3 0 R >> >> >> >>"
                .into(),
            "<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 /MediaBox [0 0 400 600] >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> \
             /Annots [10 0 R 11 0 R 12 0 R] >>"
                .into(),
            text_stream("First"),
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Resources << /Font << /F1 3 0 R >> >> \
             /Annots [13 0 R] >>"
                .into(),
            text_stream("Second"),
            "<< /Type /Page /Parent 2 0 R /Contents 9 0 R /Resources << /Font << /F1 3 0 R >> >> >>".into(),
            text_stream("Third"),
            // 10: link to P3 (obj 8)
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [8 0 R /Fit] >>".into(),
            // 11: link to P2 (obj 6, deleted)
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [6 0 R /Fit] >>".into(),
            // 12: form widget on P1
            "<< /FT /Tx /T (keep_field) /V (ok) /Type /Annot /Subtype /Widget /Rect [10 10 80 30] /P 4 0 R >>"
                .into(),
            // 13: form widget on P2 (deleted)
            "<< /FT /Tx /T (drop_field) /V (gone) /Type /Annot /Subtype /Widget /Rect [10 10 80 30] /P 6 0 R >>"
                .into(),
            // 14..17: Outlines
            "<< /Type /Outlines /First 15 0 R /Last 16 0 R /Count 2 >>".into(),
            "<< /Title (Bm1) /Parent 14 0 R /Next 16 0 R /Dest [4 0 R /Fit] >>".into(),
            "<< /Title (Bm2) /Parent 14 0 R /Prev 15 0 R /First 17 0 R /Last 17 0 R /Count 1 /Dest [6 0 R /Fit] >>"
                .into(),
            "<< /Title (Bm3) /Parent 16 0 R /Dest [8 0 R /Fit] >>".into(),
        ],
    );

    let out = case.path("organized.pdf");
    let never = AtomicBool::new(false);

    // Empty edits refused.
    assert!(matches!(
        organize(&input, None, &[], &out, false, |_| {}, &never),
        Err(ToolError::InvalidOptions(_))
    ));
    assert!(!out.exists());

    // Output order: [Page 3, Page 1 (unrotated), Page 1 (duplicate, turned Right 90°)]. Page 2 deleted!
    let edits = vec![
        PageEdit { source: 3, turn: None },
        PageEdit { source: 1, turn: None },
        PageEdit { source: 1, turn: Some(Turn::Right) },
    ];
    let report = organize(&input, None, &edits, &out, false, |_| {}, &never).unwrap();
    assert_eq!(report.pages, 3);
    assert_qpdf_valid(&out);
    assert_no_tmp_files(case.dir.path());

    let doc = open(&out);
    assert!(page_text(&doc, 0).contains("Third"));
    assert!(page_text(&doc, 1).contains("First"));
    assert!(page_text(&doc, 2).contains("First"));

    // Duplicate of page 1 has independent rotation (page index 1 is 0°, page index 2 is 90°).
    let view = PdfView::open(&out, None).unwrap();
    assert_eq!((view.pages()[1].width, view.pages()[1].height), (400.0, 600.0));
    assert_eq!((view.pages()[2].width, view.pages()[2].height), (600.0, 400.0));

    // Links on page 1 (now output page index 1): link to Third points to index 0; deleted link to Second is null.
    let annots = at(&doc.find_page(1).unwrap(), "Annots");
    assert_eq!(target(&doc, &at(&annots, "0/Dest/0")), 0);
    assert!(at(&annots, "1/Dest/0").is_null().unwrap());

    // Bookmarks: Bm1 -> index 1 (first copy of Page 1), Bm2 dropped, Bm3 promoted -> index 0 (Third).
    let outline = view.outline().unwrap();
    assert_eq!(outline.len(), 2);
    assert_eq!((outline[0].title.as_str(), outline[0].page), ("Bm1", Some(2)));
    assert_eq!((outline[1].title.as_str(), outline[1].page), ("Bm3", Some(1)));

    // Forms: keep_field survives pointing to page index 1; drop_field on deleted Page 2 is gone!
    let form = at(&doc.catalog().unwrap(), "AcroForm");
    let fields = at(&form, "Fields");
    assert_eq!(fields.len().unwrap(), 1);
    assert_eq!(string(&at(&fields, "0/T")), "keep_field");
    assert_eq!(target(&doc, &at(&fields, "0/P")), 1);
    assert_eq!(at(&form, "CO").len().unwrap(), 1);
}

#[test]
fn rotate_and_organize_keep_locked_protection_and_respect_cancellation() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    write_pdf(
        &plain,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 /MediaBox [0 0 400 600] >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".into(),
            text_stream("One"),
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Resources << /Font << /F1 3 0 R >> >> >>".into(),
            text_stream("Two"),
        ],
    );

    let locked = case.path("locked.pdf");
    let secret = "segredo-edição-🔑";
    let never = AtomicBool::new(false);
    protect(&plain, None, secret, &locked, false, &never).unwrap();

    // Wrong password never appears in error
    let wrong = "wrong-pw-never-show-123";
    let rot_out = case.path("rot_locked.pdf");
    let err = rotate(&locked, Some(wrong), None, Turn::Half, &rot_out, false, |_| {}, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(_)));
    assert!(!err.to_string().contains(wrong));
    assert!(!rot_out.exists());

    // Correct password -> result stays AES-256 protected with the same password
    rotate(&locked, Some(secret), None, Turn::Right, &rot_out, false, |_| {}, &never).unwrap();
    assert_eq!(inspect_with(&rot_out, None).problem, Some(PdfProblem::Encrypted));
    assert_eq!(inspect_with(&rot_out, Some(secret)).pages, Some(2));
    let view = PdfView::open(&rot_out, Some(secret)).unwrap();
    assert_eq!((view.pages()[0].width, view.pages()[0].height), (600.0, 400.0));

    let org_out = case.path("org_locked.pdf");
    organize(
        &locked,
        Some(secret),
        &[PageEdit { source: 2, turn: None }],
        &org_out,
        false,
        |_| {},
        &never,
    )
    .unwrap();
    assert_eq!(inspect_with(&org_out, None).problem, Some(PdfProblem::Encrypted));
    assert_eq!(inspect_with(&org_out, Some(secret)).pages, Some(1));
    let view_org = PdfView::open(&org_out, Some(secret)).unwrap();
    assert!(view_org.text(1).unwrap().iter().any(|l| l.text.contains("Two")));

    // Cancel during Processing leaves no output or temp files behind
    let cancel_out = case.path("cancelled.pdf");
    let cancel = AtomicBool::new(false);
    let err = rotate(
        &plain,
        None,
        None,
        Turn::Right,
        &cancel_out,
        false,
        |p| {
            if p.phase == EditPhase::Processing && p.done == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(err, ToolError::Cancelled));
    assert!(!cancel_out.exists());
    assert_no_tmp_files(case.dir.path());
}
