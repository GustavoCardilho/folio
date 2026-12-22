//! Merges PDFs written by the tests themselves and looks into the results.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use folio_pdf::{inspect, inspect_all, merge, MergeError, MergePhase, MergeReport, PdfProblem};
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
    data.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    fs::write(path, data).unwrap();
}

fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn text(words: &str) -> String {
    stream(&format!("BT /F1 12 Tf 72 700 Td ({words}) Tj ET"))
}

/// One page (object 3) saying `words`, with more entries and objects (from 6).
fn one_page(path: &Path, words: &str, catalog: &str, page: &str, more: &[&str]) {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R \
             /Resources << /Font << /F1 4 0 R >> >> {page} >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        text(words),
    ];
    objects.extend(more.iter().map(|object| object.to_string()));
    write_pdf(path, &objects);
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

    fn simple(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        one_page(&path, name, "", "", &[]);
        path
    }

    fn merge(&self, inputs: &[PathBuf]) -> (MergeReport, PdfDocument) {
        let output = self.path("merged.pdf");
        let report = merge(inputs, &output, true, |_| {}, &AtomicBool::new(false)).unwrap();
        self.assert_no_leftovers();
        (report, open(&output))
    }

    fn assert_no_leftovers(&self) {
        for entry in fs::read_dir(self.dir.path()).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(!name.ends_with(".tmp"), "left behind: {name}");
        }
    }
}

fn open(path: &Path) -> PdfDocument {
    PdfDocument::open(path.to_str().unwrap()).unwrap()
}

fn try_merge(inputs: &[PathBuf], output: &Path) -> Result<MergeReport, MergeError> {
    merge(inputs, output, true, |_| {}, &AtomicBool::new(false))
}

/// Follows keys and indexes (`"Annots/0/A"`).
fn at(object: &PdfObject, path: &str) -> PdfObject {
    find(object, path).unwrap_or_else(|| panic!("no {path} in {object}"))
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

fn page(doc: &PdfDocument, index: i32) -> PdfObject {
    doc.find_page(index).unwrap()
}

fn page_text(doc: &PdfDocument, index: i32) -> String {
    let page = doc.load_pdf_page(index).unwrap();
    page.to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
}

/// Index of the page a reference points to.
fn target(doc: &PdfDocument, reference: &PdfObject) -> i32 {
    doc.lookup_page_number(reference).unwrap()
}

fn string(object: &PdfObject) -> String {
    object.as_string().unwrap()
}

fn numbers(array: &PdfObject) -> Vec<f32> {
    array.array_iter().unwrap().map(|item| item.unwrap().as_float().unwrap()).collect()
}

#[test]
fn keeps_order_text_and_repeated_files() {
    let case = Case::new();
    let (a, b) = (case.simple("a.pdf"), case.simple("b.pdf"));
    let before = fs::read(&a).unwrap();
    let mut seen = Vec::new();
    let output = case.path("out.pdf");
    let inputs = [b.clone(), a.clone(), b.clone()];
    let report = merge(&inputs, &output, true, |p| seen.push((p.phase, p.done, p.total)), &AtomicBool::new(false)).unwrap();

    assert_eq!((report.files, report.pages, report.signed_inputs.len()), (3, 3, 0));
    assert_eq!(report.bytes, fs::metadata(&output).unwrap().len());
    let doc = open(&output);
    for (index, name) in ["b.pdf", "a.pdf", "b.pdf"].iter().enumerate() {
        assert!(page_text(&doc, index as i32).contains(name));
    }
    assert_eq!(fs::read(&a).unwrap(), before);
    use MergePhase::{Reading, Saving};
    assert_eq!(
        seen,
        [(Reading, 0, 3), (Reading, 1, 3), (Reading, 2, 3), (Reading, 3, 3), (Saving, 0, 1), (Saving, 1, 1)]
    );
}

#[test]
fn survives_a_link_chain_through_2000_pages() {
    const PAGES: usize = 2000;
    let case = Case::new();
    let path = case.path("chain.pdf");
    let kids: String = (0..PAGES).map(|i| format!("{} 0 R ", 3 + 2 * i)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Count {PAGES} /MediaBox [0 0 100 100] /Kids [{kids}] >>"),
    ];
    for i in 0..PAGES {
        let next = 3 + 2 * ((i + 1) % PAGES);
        objects.push(format!("<< /Type /Page /Parent 2 0 R /Annots [{} 0 R] >>", 4 + 2 * i));
        objects.push(format!("<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest [{next} 0 R /Fit] >>"));
    }
    write_pdf(&path, &objects);

    let (report, doc) = case.merge(&[case.simple("first.pdf"), path]);
    assert_eq!(report.pages, PAGES + 1);
    for i in [0, 1, 1000, PAGES - 1] {
        let dest = at(&page(&doc, 1 + i as i32), "Annots/0/Dest/0");
        assert_eq!(target(&doc, &dest) as usize, 1 + (i + 1) % PAGES);
    }
}

#[test]
fn stores_shared_and_inherited_resources_once() {
    let case = Case::new();
    let path = case.path("shared.pdf");
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Shared-Font >>";
    write_pdf(
        &path,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] /Resources << /Font << /F1 6 0 R >> >> \
             /MediaBox [0 0 300 400] /CropBox [10 10 200 300] /Rotate 90 >>"
                .to_string(),
            "<< /Type /Page /Parent 2 0 R >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Rotate 0 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 50 60] >>".to_string(),
            font.to_string(),
        ],
    );
    let (_, doc) = case.merge(&[path]);
    let first = page(&doc, 0);
    assert_eq!(numbers(&at(&first, "MediaBox")), [0.0, 0.0, 300.0, 400.0]);
    assert_eq!(numbers(&at(&first, "CropBox")), [10.0, 10.0, 200.0, 300.0]);
    assert_eq!(at(&first, "Rotate").as_int().unwrap(), 90);
    assert_eq!(at(&page(&doc, 1), "Rotate").as_int().unwrap(), 0);
    assert_eq!(numbers(&at(&page(&doc, 2), "MediaBox")), [0.0, 0.0, 50.0, 60.0]);

    let resources: HashSet<i32> =
        (0..3).map(|i| at(&page(&doc, i), "Resources").as_indirect().unwrap()).collect();
    assert_eq!(resources.len(), 1);
    let data = String::from_utf8_lossy(&fs::read(case.path("merged.pdf")).unwrap()).into_owned();
    assert_eq!(data.matches("Shared-Font").count(), 1);
}

#[test]
fn equal_named_destinations_stay_apart() {
    let case = Case::new();
    let make = |name: &str, top: i32| {
        let path = case.path(name);
        one_page(
            &path,
            name,
            "/Names << /Dests << /Kids [6 0 R] >> >> /Dests << /old << /D [3 0 R /XYZ 1 2 3] >> >>",
            "/Annots [7 0 R 8 0 R 9 0 R 10 0 R 11 0 R 12 0 R]",
            &[
                &format!("<< /Limits [(intro) (intro)] /Names [(intro) [3 0 R /XYZ 0 {top} null]] >>"),
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (intro) >>",
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A << /S /GoTo /D (intro) >> >>",
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest /old >>",
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest [0 /Fit] >>",
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A << /S /URI /URI (https://example.com/x) >> >>",
                "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (nowhere) >>",
            ],
        );
        path
    };
    let (_, doc) = case.merge(&[make("a.pdf", 100), make("b.pdf", 200)]);
    for (index, top) in [(0, 100.0), (1, 200.0)] {
        let annots = at(&page(&doc, index), "Annots");
        for dest in ["0/Dest", "1/A/D"] {
            let dest = at(&annots, dest);
            assert_eq!(target(&doc, &at(&dest, "0")), index);
            assert_eq!(at(&dest, "3").as_float().unwrap(), top);
        }
        assert_eq!(target(&doc, &at(&annots, "2/Dest/0")), index);
        assert_eq!(target(&doc, &at(&annots, "3/Dest/0")), index);
        assert_eq!(string(&at(&annots, "4/A/URI")), "https://example.com/x");
        assert_eq!(string(&at(&annots, "5/Dest")), "nowhere");
    }
}

#[test]
fn nests_bookmarks_below_one_per_file() {
    let case = Case::new();
    let path = case.path("Introdução 🎉.pdf");
    one_page(
        &path,
        "x",
        "/Outlines 6 0 R",
        "",
        &[
            "<< /Type /Outlines /First 7 0 R /Last 9 0 R /Count 3 >>",
            "<< /Title <FEFF00C700E3006F> /Parent 6 0 R /Next 9 0 R /First 8 0 R /Last 8 0 R /Count 1 \
             /Dest [3 0 R /XYZ 5 6 null] /C [1 0 0] /F 2 >>",
            "<< /Title (Child) /Parent 7 0 R /A << /S /URI /URI (https://example.com) >> >>",
            // The chain goes back to an item that was already listed.
            "<< /Title (Last) /Parent 6 0 R /Prev 7 0 R /Next 7 0 R /A << /S /GoTo /D [0 /Fit] >> >>",
        ],
    );
    let (_, doc) = case.merge(&[case.simple("plain.pdf"), path]);

    let root = at(&doc.catalog().unwrap(), "Outlines");
    assert_eq!(at(&root, "Count").as_int().unwrap(), 2);
    let plain = at(&root, "First");
    assert_eq!(string(&at(&plain, "Title")), "plain");
    assert_eq!(target(&doc, &at(&plain, "Dest/0")), 0);
    assert_eq!(at(&plain, "Dest/3").as_float().unwrap(), 792.0);
    assert!(find(&plain, "First").is_none());

    let file = at(&plain, "Next");
    assert_eq!(string(&at(&file, "Title")), "Introdução 🎉");
    assert_eq!(target(&doc, &at(&file, "Dest/0")), 1);
    assert_eq!(at(&file, "Count").as_int().unwrap(), -3);
    let chapter = at(&file, "First");
    assert_eq!(string(&at(&chapter, "Title")), "Ção");
    assert_eq!(target(&doc, &at(&chapter, "Dest/0")), 1);
    assert_eq!(at(&chapter, "F").as_int().unwrap(), 2);
    assert_eq!(numbers(&at(&chapter, "C")), [1.0, 0.0, 0.0]);
    assert_eq!(string(&at(&chapter, "First/A/URI")), "https://example.com");
    let last = at(&chapter, "Next");
    assert_eq!(string(&at(&last, "Title")), "Last");
    assert_eq!(target(&doc, &at(&last, "A/D/0")), 1);
    assert!(find(&last, "Next").is_none());
    assert_eq!(at(&last, "Parent").as_indirect().unwrap(), at(&plain, "Next").as_indirect().unwrap());
}

#[test]
fn equal_field_names_stay_separate_fields() {
    let case = Case::new();
    let make = |name: &str, font: &str| {
        let path = case.path(name);
        one_page(
            &path,
            name,
            "/AcroForm << /Fields [6 0 R 7 0 R] /DA (/FX 10 Tf) /Q 1 /CO [6 0 R] \
             /DR << /Font << /FX 9 0 R /Helv 4 0 R >> >> >>",
            "/Annots [6 0 R 8 0 R]",
            &[
                &format!(
                    "<< /FT /Tx /T (name) /V ({name}) /Type /Annot /Subtype /Widget /Rect [0 0 9 9] /P 3 0 R >>"
                ),
                "<< /T (group) /Kids [8 0 R] /DA (/Helv 9 Tf) /Q 0 >>",
                "<< /FT /Tx /T (name) /Parent 7 0 R /Type /Annot /Subtype /Widget /Rect [0 0 9 9] \
                 /DA (0 g /FX 8 Tf) /P 3 0 R >>",
                &format!("<< /Type /Font /Subtype /TrueType /BaseFont /{font} >>"),
            ],
        );
        path
    };
    let (_, doc) = case.merge(&[make("a.pdf", "One"), make("b.pdf", "Two")]);
    let form = at(&doc.catalog().unwrap(), "AcroForm");
    let fields = at(&form, "Fields");
    let names: Vec<String> = (0..4).map(|i| string(&at(&fields, &format!("{i}/T")))).collect();
    assert_eq!(names, ["name", "group", "name_2", "group_2"]);
    assert_eq!(string(&at(&fields, "0/V")), "a.pdf");
    assert_eq!(string(&at(&fields, "2/V")), "b.pdf");
    assert_eq!(at(&form, "CO").len().unwrap(), 2);

    // Each file keeps the font it had, under a name of its own.
    assert_eq!(string(&at(&fields, "0/DA")), "/FX 10 Tf");
    assert_eq!(string(&at(&fields, "2/DA")), "/FolioF1 10 Tf");
    assert_eq!(string(&at(&fields, "3/DA")), "/Helv 9 Tf");
    assert_eq!(string(&at(&fields, "3/Kids/0/DA")), "0 g /FolioF1 8 Tf");
    assert_eq!(at(&fields, "2/Q").as_int().unwrap(), 1);
    assert_eq!(at(&fields, "3/Q").as_int().unwrap(), 0);
    assert_eq!(at(&form, "DR/Font/FX/BaseFont").as_name().unwrap(), b"One");
    assert_eq!(at(&form, "DR/Font/FolioF1/BaseFont").as_name().unwrap(), b"Two");
    assert_eq!(at(&form, "DR/Font").dict_len().unwrap(), 3);

    // The widget on the page and the field in the form are the same object.
    let widget = at(&page(&doc, 1), "Annots/0");
    assert_eq!(widget.as_indirect().unwrap(), at(&fields, "2").as_indirect().unwrap());
    assert_eq!(target(&doc, &at(&widget, "P")), 1);
}

#[test]
fn drops_dead_signatures_and_reports_them() {
    let case = Case::new();
    let signed = case.path("signed.pdf");
    one_page(
        &signed,
        "x",
        "/AcroForm << /Fields [6 0 R] /SigFlags 3 >>",
        "/Annots [6 0 R]",
        &[
            "<< /FT /Sig /T (sig) /V 7 0 R /Type /Annot /Subtype /Widget /Rect [0 0 9 9] >>",
            "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 1 2 3] /Contents <00> >>",
        ],
    );
    let (report, doc) = case.merge(&[signed.clone(), case.simple("a.pdf"), signed.clone()]);
    assert_eq!(report.signed_inputs, [signed]);
    let form = at(&doc.catalog().unwrap(), "AcroForm");
    assert!(find(&form, "Fields/0/V").is_none());
    assert!(find(&form, "SigFlags").is_none());
}

#[test]
fn hidden_layers_stay_hidden() {
    let case = Case::new();
    let make = |name: &str, config: &str| {
        let path = case.path(name);
        let catalog = format!("/OCProperties << /OCGs [6 0 R 7 0 R] /D << {config} >> >>");
        let group = "<< /Type /OCG /Name (Layer) >>";
        one_page(&path, name, &catalog, "", &[group, group]);
        path
    };
    let a = make("a.pdf", "/OFF [7 0 R] /Order [6 0 R [(Label) 7 0 R]]");
    let b = make("b.pdf", "/BaseState /OFF /ON [7 0 R]");
    let (_, doc) = case.merge(&[a, b]);
    let layers = at(&doc.catalog().unwrap(), "OCProperties");
    let group = |i: i32| at(&layers, &format!("OCGs/{i}")).as_indirect().unwrap();
    assert_eq!(at(&layers, "OCGs").len().unwrap(), 4);
    let off = at(&layers, "D/OFF");
    let off: Vec<i32> = off.array_iter().unwrap().map(|item| item.unwrap().as_indirect().unwrap()).collect();
    assert_eq!(off, [group(1), group(2)]);
    assert_eq!(at(&layers, "D/Order/1/1").as_indirect().unwrap(), group(1));
}

#[test]
fn broken_references_become_null() {
    let case = Case::new();
    let path = case.path("broken-refs.pdf");
    // 99 does not exist, 6 leads to the page tree, 7 is a page outside of it.
    one_page(
        &path,
        "still here",
        "",
        "/Annots [99 0 R << /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest [7 0 R /Fit] >>] /Odd 6 0 R",
        &["<< /Up 2 0 R >>", "<< /Type /Page /Parent 2 0 R >>"],
    );
    let (_, doc) = case.merge(&[path]);
    assert!(page_text(&doc, 0).contains("still here"));
    let page = page(&doc, 0);
    assert!(at(&page, "Annots/0").is_null().unwrap());
    assert!(at(&page, "Annots/1/Dest/0").is_null().unwrap());
    assert!(at(&page, "Odd/Up").is_null().unwrap());
}

#[test]
fn reads_what_a_damaged_object_stream_still_holds() {
    let case = Case::new();
    let path = case.path("damaged.pdf");
    // The page tree (2) is in a compressed stream that breaks right after it,
    // where another object (6) should be.
    let tree = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
    let index = format!("2 0 6 {} ", tree.len() + 1);
    let readable = format!("{index}{tree} ");
    let size = readable.len() as u16;
    // Deflate: one block stored as is, then a block of a type that does not exist.
    let mut deflated = vec![0x78, 0x01, 0x00];
    deflated.extend(size.to_le_bytes());
    deflated.extend((!size).to_le_bytes());
    deflated.extend(readable.bytes());
    deflated.push(0x07);
    let content: String = deflated.iter().map(|byte| format!("{byte:02X}")).chain([">".into()]).collect();
    let objects = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>".to_string()),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>".to_string()),
        (
            4,
            format!(
                "<< /Type /ObjStm /N 2 /First {} /Filter [/ASCIIHexDecode /FlateDecode] /Length {} >>\n\
                 stream\n{content}\nendstream",
                index.len(),
                content.len()
            ),
        ),
    ];
    let mut data = "%PDF-1.7\n".to_string();
    let mut rows = ["00 0000 00", "", "02 0004 00", "", "", "", "02 0004 01"].map(String::from);
    for (num, object) in objects {
        rows[num] = format!("01 {:04X} 00", data.len());
        data += &format!("{num} 0 obj\n{object}\nendobj\n");
    }
    let xref = data.len();
    rows[5] = format!("01 {xref:04X} 00");
    let table = rows.join(" ") + ">";
    data += &format!(
        "5 0 obj\n<< /Type /XRef /Size 7 /W [1 2 1] /Root 1 0 R /Filter /ASCIIHexDecode /Length {} >>\n\
         stream\n{table}\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n",
        table.len()
    );
    fs::write(&path, data).unwrap();

    assert_eq!(inspect(&path).pages, Some(1));
    assert_eq!(case.merge(&[path]).0.pages, 1);
}

#[test]
fn passwords_damage_and_missing_files_are_told_apart() {
    let case = Case::new();
    let good = case.simple("good.pdf");
    let encrypt = |name: &str, user: &str| {
        let path = case.path(name);
        let mut options = PdfWriteOptions::default();
        options.set_encryption(Encryption::Aes256).set_owner_password("owner").set_user_password(user);
        open(&good).save_with_options(path.to_str().unwrap(), options).unwrap();
        path
    };
    let locked = encrypt("locked.pdf", "secret");
    let restricted = encrypt("restricted.pdf", "");
    let broken = case.path("broken.pdf");
    fs::write(&broken, "this is not a PDF").unwrap();
    let empty = case.path("empty.pdf");
    write_pdf(&empty, &["<< /Type /Catalog /Pages 2 0 R >>".into(), "<< /Type /Pages /Kids [] /Count 0 >>".into()]);
    let missing = case.path("missing.pdf");

    let paths = [&good, &locked, &restricted, &broken, &empty, &missing].map(Clone::clone);
    let summaries = inspect_all(&paths);
    assert!(summaries.iter().map(|summary| &summary.path).eq(&paths));
    assert_eq!(summaries[0], inspect(&good));
    assert_eq!(summaries[0].pages, Some(1));
    assert_eq!(summaries[0].bytes, fs::metadata(&good).unwrap().len());
    assert_eq!(summaries[1].problem, Some(PdfProblem::Encrypted));
    assert_eq!((summaries[2].pages, &summaries[2].problem), (Some(1), &None));
    assert!(matches!(summaries[3].problem, Some(PdfProblem::Unreadable(_))));
    assert!(matches!(summaries[4].problem, Some(PdfProblem::Unreadable(_))));
    assert_eq!((summaries[5].bytes, &summaries[5].problem), (0, &Some(PdfProblem::Missing)));

    let output = case.path("out.pdf");
    let fails = |input: &PathBuf| try_merge(&[good.clone(), input.clone()], &output).unwrap_err();
    assert!(matches!(fails(&locked), MergeError::Encrypted(path) if path == locked));
    assert!(matches!(fails(&broken), MergeError::Unreadable { path, .. } if path == broken));
    assert!(matches!(fails(&empty), MergeError::Unreadable { path, .. } if path == empty));
    assert!(matches!(fails(&missing), MergeError::Missing(path) if path == missing));
    assert!(matches!(try_merge(&[], &output), Err(MergeError::NoInputs)));
    assert!(!output.exists());
    case.assert_no_leftovers();

    let (_, doc) = case.merge(&[restricted]);
    assert!(!doc.needs_password().unwrap());
    assert!(doc.trailer().unwrap().get_dict("Encrypt").unwrap().is_none());
    assert!(page_text(&doc, 0).contains("good.pdf"));
}

#[test]
fn the_output_cannot_be_an_input() {
    let case = Case::new();
    let (a, b) = (case.simple("a.pdf"), case.simple("b.pdf"));
    let before = fs::read(&a).unwrap();
    let mut outputs = vec![a.clone(), case.dir.path().join(".").join("a.pdf")];
    let hard = case.path("hard.pdf");
    fs::hard_link(&a, &hard).unwrap();
    outputs.push(hard);
    #[cfg(unix)]
    {
        let link = case.path("link.pdf");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        outputs.push(link);
    }
    for output in outputs {
        let result = try_merge(&[b.clone(), a.clone()], &output);
        assert!(matches!(result, Err(MergeError::OutputIsInput(path)) if path == a), "{}", output.display());
    }
    assert_eq!(fs::read(&a).unwrap(), before);
    case.assert_no_leftovers();
}

#[cfg(unix)]
#[test]
fn replaces_what_a_link_points_to_and_keeps_it_private() {
    use std::os::unix::fs::PermissionsExt;
    let case = Case::new();
    let (real, link) = (case.path("real.pdf"), case.path("link.pdf"));
    fs::write(&real, "old").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    try_merge(&[case.simple("a.pdf")], &link).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(open(&real).page_count().unwrap(), 1);
    assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
}

#[cfg(target_os = "linux")]
#[test]
fn takes_paths_that_are_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let case = Case::new();
    let folder = case.path("").join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    fs::create_dir(&folder).unwrap();
    let input = folder.join("a.pdf");
    one_page(&input, "x", "", "", &[]);
    let output = folder.join("out.pdf");
    try_merge(&[input], &output).unwrap();
    assert_eq!(inspect(&output).pages, Some(1));
}

#[test]
fn write_failures_name_the_output() {
    let case = Case::new();
    let a = case.simple("a.pdf");
    for output in [case.path("no/such/folder/out.pdf"), case.dir.path().to_path_buf()] {
        let result = try_merge(std::slice::from_ref(&a), &output);
        assert!(matches!(result, Err(MergeError::WriteFailed { path, .. }) if path == output));
    }
    case.assert_no_leftovers();
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let case = Case::new();
    let inputs = [case.simple("a.pdf"), case.simple("b.pdf")];
    let output = case.path("out.pdf");
    fs::write(&output, "the previous result").unwrap();
    for stop_at in [(MergePhase::Reading, 0), (MergePhase::Reading, 1), (MergePhase::Saving, 0)] {
        let cancel = AtomicBool::new(false);
        let on_progress = |progress: folio_pdf::MergeProgress| {
            if (progress.phase, progress.done) == stop_at {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        assert!(matches!(merge(&inputs, &output, true, on_progress, &cancel), Err(MergeError::Cancelled)));
        assert_eq!(fs::read(&output).unwrap(), b"the previous result");
        case.assert_no_leftovers();
    }
}

#[test]
fn merges_500_small_files() {
    let case = Case::new();
    let inputs: Vec<PathBuf> = (0..500).map(|i| case.simple(&format!("{i}.pdf"))).collect();
    let (report, doc) = case.merge(&inputs);
    assert_eq!((report.files, report.pages), (500, 500));
    assert_eq!(doc.page_count().unwrap(), 500);
    for index in [0, 63, 64, 499] {
        assert!(page_text(&doc, index).contains(&format!("{index}.pdf")));
    }
    assert_eq!(at(&doc.catalog().unwrap(), "Outlines/Count").as_int().unwrap(), 500);
}

/// A form with one text field `name`, whose font is `font`, and a free text
/// annotation. Both ask for `/F1`, which on the page is another font.
fn form_with_font(path: &Path, name: &str, font: &str) {
    one_page(
        path,
        "x",
        "/AcroForm << /Fields [6 0 R] /DR << /Font << /F1 8 0 R >> >> >>",
        "/Annots [6 0 R 7 0 R]",
        &[
            &format!("<< /FT /Tx /T {name} /DA (/F1 9 Tf) /Type /Annot /Subtype /Widget /Rect [0 0 9 9] >>"),
            "<< /Type /Annot /Subtype /FreeText /DA (/F1 14 Tf) /Rect [0 0 9 9] >>",
            font,
        ],
    );
}

#[test]
fn renamed_form_fonts_leave_other_annotations_alone() {
    let case = Case::new();
    let (a, b) = (case.path("a.pdf"), case.path("b.pdf"));
    form_with_font(&a, "(a)", "<< /Type /Font /Subtype /TrueType /BaseFont /One >>");
    form_with_font(&b, "(b)", "<< /Type /Font /Subtype /TrueType /BaseFont /Two >>");
    let (_, doc) = case.merge(&[a, b]);
    let annots = at(&page(&doc, 1), "Annots");
    assert_eq!(string(&at(&annots, "0/DA")), "/FolioF1 9 Tf");
    assert_eq!(string(&at(&annots, "1/DA")), "/F1 14 Tf");
}

#[test]
fn standard_form_fonts_are_shared_only_when_equal() {
    let case = Case::new();
    let accents = "/Encoding << /Type /Encoding /Differences [24 /breve /caron] >>";
    let fonts = ["/Encoding /WinAnsiEncoding", accents, "/Encoding /WinAnsiEncoding", "/FirstChar 32 /Widths [500]"];
    let inputs: Vec<PathBuf> = fonts
        .iter()
        .enumerate()
        .map(|(index, extra)| {
            let path = case.path(&format!("{index}.pdf"));
            let font = format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica {extra} >>");
            form_with_font(&path, &format!("(field{index})"), &font);
            path
        })
        .collect();
    let (_, doc) = case.merge(&inputs);
    let form = at(&doc.catalog().unwrap(), "AcroForm");
    let used: Vec<String> = (0..4).map(|i| string(&at(&form, &format!("Fields/{i}/DA")))).collect();
    assert_eq!(used, ["/F1 9 Tf", "/FolioF1 9 Tf", "/F1 9 Tf", "/FolioF2 9 Tf"]);
    assert_eq!(at(&form, "DR/Font/FolioF1/Encoding/Differences/1").as_name().unwrap(), b"breve");
}

#[test]
fn clashing_field_names_may_hold_any_character() {
    let case = Case::new();
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    // Zero bytes, in both encodings, and text outside of ASCII.
    for (index, name) in ["<FF006162>", "<FEFF006100000062>", "<FEFF00E7D83CDF89>"].iter().enumerate() {
        let path = case.path(&format!("{index}.pdf"));
        form_with_font(&path, name, font);
        let (_, doc) = case.merge(&[path.clone(), path]);
        let fields = at(&doc.catalog().unwrap(), "AcroForm/Fields");
        let names = [0, 1].map(|i| at(&fields, &format!("{i}/T")).as_bytes().unwrap());
        assert_ne!(names[0], names[1]);
        assert!(names[1].ends_with(b"\0_\x002"), "{:?}", names[1]);
        if index == 2 {
            assert_eq!(string(&at(&fields, "1/T")), "ç🎉_2");
        }
    }
}

#[test]
fn references_to_references_are_followed_or_dropped() {
    let case = Case::new();
    let path = case.path("alias.pdf");
    one_page(
        &path,
        "x",
        "",
        "/Alias 6 0 R /Page 8 0 R /Loop 9 0 R /Pair 10 0 R",
        &["7 0 R", "<< /Found true >>", "3 0 R", "9 0 R", "11 0 R", "10 0 R"],
    );
    let (_, doc) = case.merge(&[path]);
    let page = page(&doc, 0);
    assert!(at(&page, "Alias/Found").as_bool().unwrap());
    assert_eq!(at(&page, "Page").as_indirect().unwrap(), page.as_indirect().unwrap());
    // A null entry is the same as none.
    assert!(find(&page, "Loop").is_none());
    assert!(find(&page, "Pair").is_none());
    // An object whose content is a reference is not valid PDF.
    let data = String::from_utf8_lossy(&fs::read(case.path("merged.pdf")).unwrap()).into_owned();
    let lines: Vec<&str> = data.lines().collect();
    assert!(!lines.windows(2).any(|pair| pair[0].ends_with(" 0 obj") && pair[1].ends_with(" 0 R")));
}

#[cfg(unix)]
#[test]
fn an_output_that_is_not_a_file_fails_at_once() {
    let case = Case::new();
    let (input, pipe) = (case.simple("a.pdf"), case.path("pipe.pdf"));
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let (send, receive) = std::sync::mpsc::channel();
    let output = pipe.clone();
    // Opening a pipe waits for the other end, which never comes.
    std::thread::spawn(move || send.send(try_merge(&[input], &output)));
    let result = receive.recv_timeout(std::time::Duration::from_secs(10)).expect("the merge hangs");
    assert!(matches!(result, Err(MergeError::WriteFailed { path, .. }) if path == pipe));
}

#[test]
fn a_merge_cancelled_before_it_starts_does_nothing() {
    let case = Case::new();
    let mut events = 0;
    let inputs = [case.path("missing.pdf")];
    let output = case.path("no/such/folder/out.pdf");
    let result = merge(&inputs, &output, true, |_| events += 1, &AtomicBool::new(true));
    assert!(matches!(result, Err(MergeError::Cancelled)));
    assert_eq!(events, 0);
}

#[test]
fn keeps_an_output_that_appears_during_the_merge() {
    let case = Case::new();
    let inputs = [case.simple("a.pdf")];
    let output = case.path("out.pdf");
    let on_progress = |progress: folio_pdf::MergeProgress| {
        if progress.phase == MergePhase::Saving {
            fs::write(&output, "mine").unwrap();
        }
    };
    let never = AtomicBool::new(false);
    for _ in 0..2 {
        // The second time it is there from the start.
        let result = merge(&inputs, &output, false, on_progress, &never);
        assert!(matches!(result, Err(MergeError::WriteFailed { path, .. }) if path == output));
        assert_eq!(fs::read(&output).unwrap(), b"mine");
        case.assert_no_leftovers();
    }
    fs::remove_file(&output).unwrap();
    assert_eq!(merge(&inputs, &output, false, |_| {}, &never).unwrap().pages, 1);
}
