//! Integration tests for [`folio_pdf::watermark`], [`folio_pdf::number_pages`],
//! and [`folio_pdf::preview`].

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use folio_pdf::{
    inspect_with, number_pages, preview, protect, watermark, Color, EditPhase, Layer,
    NumberPosition, Numbering, PageRange, PdfProblem, PdfView, Stamp, ToolError, Watermark,
    WatermarkContent, WatermarkPosition, MAX_WATERMARK_IMAGE_BYTES,
};
use mupdf::pdf::PdfDocument;
use mupdf::{Colorspace, Image, ImageFormat, Pixel, Pixmap};
use tempfile::TempDir;

fn text_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../folio-text/tests/data")
        .join(name)
}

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

fn open(path: &Path) -> PdfDocument {
    PdfDocument::open(path.to_str().unwrap()).unwrap()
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

fn make_png_bytes(width: i32, height: i32, color: (u8, u8, u8, u8)) -> Vec<u8> {
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), width, height, true).unwrap();
    pixmap.clear().unwrap();
    // MuPDF pixmaps store premultiplied alpha when alpha=true.
    let a = u16::from(color.3);
    let premul = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
    let px = Pixel::rgba(premul(color.0), premul(color.1), premul(color.2), color.3);
    for y in 0..height {
        for x in 0..width {
            pixmap.set_pixel(x, y, px.clone()).unwrap();
        }
    }
    let mut png = Vec::new();
    pixmap.write_to(&mut png, ImageFormat::PNG).unwrap();
    png
}

/// Minimal valid 1x1 baseline JPEG (SOF0 1x1 grayscale).
fn minimal_jpeg_bytes() -> &'static [u8] {
    &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06,
        0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D, 0x0C, 0x0B, 0x0B,
        0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D, 0x1A, 0x1C, 0x1C, 0x20,
        0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28, 0x37, 0x29, 0x2C, 0x30, 0x31,
        0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32, 0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF,
        0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00,
        0x1F, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B,
        0xFF, 0xC4, 0x00, 0xB5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05,
        0x04, 0x04, 0x00, 0x00, 0x01, 0x7D, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
        0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08,
        0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A,
        0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37,
        0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56,
        0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75,
        0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93,
        0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9,
        0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6,
        0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2,
        0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7,
        0xF8, 0xF9, 0xFA, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xFB, 0xD5,
        0xDB, 0x20, 0xA8, 0xF1, 0x7E, 0xFF, 0xD9,
    ]
}

fn png_mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
    let pa = Image::from_bytes(a).unwrap().to_pixmap().unwrap();
    let pb = Image::from_bytes(b).unwrap().to_pixmap().unwrap();
    assert_eq!((pa.width(), pa.height()), (pb.width(), pb.height()));
    let sa = pa.samples();
    let sb = pb.samples();
    let sum: u64 = sa.iter().zip(sb).map(|(&x, &y)| u64::from(x.abs_diff(y))).sum();
    sum as f64 / sa.len().max(1) as f64
}

fn pixel_rgb_at(png: &[u8], x: i32, y: i32) -> (u8, u8, u8) {
    let pix = Image::from_bytes(png).unwrap().to_pixmap().unwrap();
    let p = pix.pixel(x, y).unwrap();
    let c = p.components();
    (c[0], c[1], c[2])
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
fn watermark_and_numbering_work_on_cropbox_and_rotations_with_portuguese_accents() {
    let case = Case::new();
    let input = text_fixture("crop_and_rotate.pdf");
    let never = AtomicBool::new(false);

    // 1. Diagonal Portuguese watermark across all 4 pages (CropBox offset + Rotate 90/180/270)
    let wm = Watermark {
        content: WatermarkContent::Text("CONFIDENCIAL — Ação & Revisão".into()),
        opacity: 0.35,
        angle: 30.0,
        size: 32.0,
        color: Color::from_hex("#d74a21").unwrap(),
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    let wm_out = case.path("watermarked.pdf");
    let report = watermark(&input, None, &wm, &wm_out, false, |_| {}, &never).unwrap();
    assert_eq!(report.pages, 4);
    assert_qpdf_valid(&wm_out);

    let view_in = PdfView::open(&input, None).unwrap();
    let view_wm = PdfView::open(&wm_out, None).unwrap();
    for page in 1..=4 {
        let lines = view_wm.text(page).unwrap();
        let found = lines
            .iter()
            .find(|l| l.text.contains("Ação") && l.text.contains("Revisão"))
            .unwrap_or_else(|| panic!("page {page}: Portuguese watermark text missing in {lines:?}"));
        let size = view_wm.pages()[(page - 1) as usize];
        // Centered within the visible CropBox!
        let cx = (found.bbox.x0 + found.bbox.x1) / 2.0;
        let cy = (found.bbox.y0 + found.bbox.y1) / 2.0;
        assert!(
            (cx - size.width / 2.0).abs() < 25.0 && (cy - size.height / 2.0).abs() < 25.0,
            "page {page}: watermark center ({cx}, {cy}) far from page center ({}, {})",
            size.width / 2.0,
            size.height / 2.0
        );

        // Preview PNG matches the saved+rendered PNG closely!
        let prev_png = preview(&view_in, page, 1.0, &Stamp::Watermark(wm.clone())).unwrap();
        let saved_png = view_wm.render(page, 1.0).unwrap();
        let diff = png_mean_abs_diff(&prev_png, &saved_png);
        assert!(diff < 1.5, "page {page}: preview vs saved mean diff too large: {diff}");
    }

    // Verify all 4 pages share ONE single font object and ONE single ExtGState object!
    let doc = open(&wm_out);
    let mut font_nums = HashSet::new();
    let mut gs_nums = HashSet::new();
    for i in 0..4 {
        let res = doc.find_page(i).unwrap().get_dict("Resources").unwrap().unwrap();
        let font = res.get_dict("Font").unwrap().unwrap().get_dict("FolioF").unwrap().unwrap();
        let gs = res.get_dict("ExtGState").unwrap().unwrap().get_dict("FolioGS").unwrap().unwrap();
        font_nums.insert(font.as_indirect().unwrap());
        gs_nums.insert(gs.as_indirect().unwrap());
    }
    assert_eq!(font_nums.len(), 1, "expected 1 shared font object across all pages");
    assert_eq!(gs_nums.len(), 1, "expected 1 shared ExtGState object across all pages");

    // 2. Page numbers at BottomRight on all 4 rotated/cropped pages
    let num_opts = Numbering {
        position: NumberPosition::BottomRight,
        template: "Página {n} de {total}".into(),
        start_number: 1,
        pages: None,
        size: 12.0,
        margin: 24.0,
        color: Color::BLACK,
    };
    let num_out = case.path("numbered.pdf");
    number_pages(&input, None, &num_opts, &num_out, false, |_| {}, &never).unwrap();
    assert_qpdf_valid(&num_out);
    let view_num = PdfView::open(&num_out, None).unwrap();
    for page in 1..=4 {
        let expected = format!("Página {page} de 4");
        let lines = view_num.text(page).unwrap();
        let found = lines
            .iter()
            .find(|l| l.text.contains(&expected))
            .unwrap_or_else(|| panic!("page {page}: missing {expected:?} in {lines:?}"));
        let size = view_num.pages()[(page - 1) as usize];
        // Upright horizontal text near bottom-right corner of visible CropBox
        assert!(found.bbox.width() > found.bbox.height());
        assert!(
            (size.width - found.bbox.x1 - 24.0).abs() < 6.0,
            "page {page}: right margin mismatch {:?}",
            found.bbox
        );
        assert!(
            (size.height - found.bbox.y1 - 24.0).abs() < 6.0,
            "page {page}: bottom margin mismatch {:?}",
            found.bbox
        );
    }
    assert_no_tmp_files(case.dir.path());
}

#[test]
fn unbalanced_graphics_state_cannot_distort_overlay_stamps() {
    let case = Case::new();
    let input = case.path("unbalanced.pdf");
    // Page 1: unclosed `q`, tiny scale (0.1x), translated, AND clipped to 0..10!
    // Page 2: extra `Q Q Q`, tiny scale (0.1x), translated, AND clipped to 0..10!
    // Page 3: inherited /MediaBox, inherited /Rotate 90, inherited /Resources!
    write_pdf(
        &input,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 \
             /MediaBox [0 0 400 600] /Resources << /Font << /F1 3 0 R >> >> >>"
                .into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".into(),
            stream("q q 0.1 0 0 0.1 5 5 cm 0 0 10 10 re W n BT /F1 12 Tf 10 10 Td (Tiny1) Tj ET"),
            "<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>".into(),
            stream("Q Q Q 0.1 0 0 0.1 5 5 cm 0 0 10 10 re W n BT /F1 12 Tf 10 10 Td (Tiny2) Tj ET"),
            "<< /Type /Page /Parent 2 0 R /Rotate 90 /Contents 9 0 R >>".into(),
            stream("BT /F1 12 Tf 40 300 Td (InheritedOk) Tj ET"),
        ],
    );

    let out = case.path("stamped.pdf");
    let opts = Numbering {
        position: NumberPosition::TopCenter,
        template: "Page {n}".into(),
        start_number: 1,
        pages: None,
        size: 16.0,
        margin: 20.0,
        color: Color::BLACK,
    };
    number_pages(&input, None, &opts, &out, false, |_| {}, &AtomicBool::new(false)).unwrap();
    assert_qpdf_valid(&out);

    let view = PdfView::open(&out, None).unwrap();
    for page in 1..=3 {
        let lines = view.text(page).unwrap();
        let expected = format!("Page {page}");
        let found = lines
            .iter()
            .find(|l| l.text.contains(&expected))
            .unwrap_or_else(|| panic!("page {page}: stamp distorted or clipped! lines={lines:?}"));
        let size = view.pages()[(page - 1) as usize];
        let cx = (found.bbox.x0 + found.bbox.x1) / 2.0;
        // Full 16pt height (not 1.6pt from 0.1x CTM!) and centered near top margin 20pt.
        assert!(found.bbox.height() > 10.0, "page {page}: height shrunk to {:?}", found.bbox);
        assert!((cx - size.width / 2.0).abs() < 10.0, "page {page}: shifted off-center {:?}", found.bbox);
        assert!((found.bbox.y0 - 20.0).abs() < 8.0, "page {page}: top margin wrong {:?}", found.bbox);
    }
    // Page 3's inherited font resource was preserved, so original text still extracts!
    assert!(view.text(3).unwrap().iter().any(|l| l.text.contains("InheritedOk")));
}

#[test]
fn total_with_skipped_pages_and_preview_match_exactly() {
    let case = Case::new();
    let input = case.path("five.pdf");
    let kids = "4 0 R 6 0 R 8 0 R 10 0 R 12 0 R";
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Kids [{kids}] /Count 5 /MediaBox [0 0 400 600] >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for i in 1..=5 {
        let c = 3 + 2 * i;
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /Contents {c} 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
        ));
        objs.push(stream(&format!("BT /F1 12 Tf 40 500 Td (Body {i}) Tj ET")));
    }
    write_pdf(&input, &objs);

    // Skip cover (page 1): number pages 2-5 starting at 1 -> "1 de 4" .. "4 de 4".
    let opts = Numbering {
        position: NumberPosition::BottomCenter,
        template: "{n} de {total}".into(),
        start_number: 1,
        pages: Some(vec![PageRange { start: 2, end: 5 }]),
        size: 12.0,
        margin: 24.0,
        color: Color::BLACK,
    };
    let out = case.path("numbered.pdf");
    number_pages(&input, None, &opts, &out, false, |_| {}, &AtomicBool::new(false)).unwrap();
    assert_qpdf_valid(&out);

    let view_in = PdfView::open(&input, None).unwrap();
    let view_out = PdfView::open(&out, None).unwrap();

    // Page 1 (cover) has NO number stamped
    let p1_text: String = view_out.text(1).unwrap().into_iter().map(|l| l.text).collect();
    assert!(!p1_text.contains(" de "), "cover should not be numbered: {p1_text}");

    // Pages 2..=5 have "1 de 4" .. "4 de 4"
    for (idx, page) in (2..=5u32).enumerate() {
        let expected = format!("{} de 4", idx + 1);
        assert!(
            view_out.text(page).unwrap().iter().any(|l| l.text.contains(&expected)),
            "page {page}: missing {expected:?}"
        );
    }

    // Preview on skipped cover page 1 equals raw render; preview on page 2 matches saved page 2!
    let prev1 = preview(&view_in, 1, 1.0, &Stamp::Numbering(opts.clone())).unwrap();
    let raw1 = view_in.render(1, 1.0).unwrap();
    assert_eq!(png_mean_abs_diff(&prev1, &raw1), 0.0);

    let prev2 = preview(&view_in, 2, 1.0, &Stamp::Numbering(opts)).unwrap();
    let saved2 = view_out.render(2, 1.0).unwrap();
    assert!(png_mean_abs_diff(&prev2, &saved2) < 1.5);
}

#[test]
fn image_watermark_shares_one_xobject_validates_format_and_respects_over_vs_under() {
    let case = Case::new();
    let input = case.path("two_pages.pdf");
    // Draw a solid opaque blue box covering the center of page 1 (150..250, 250..350)
    write_pdf(
        &input,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 400 600] >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".into(),
            stream("0 0 1 rg 150 250 100 100 re f"),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".into(),
            stream("0 0 1 rg 150 250 100 100 re f"),
        ],
    );

    let png_path = case.path("stamp.png");
    fs::write(&png_path, make_png_bytes(40, 40, (255, 0, 0, 255))).unwrap();
    let never = AtomicBool::new(false);

    // 1. Over layer: opaque red stamp covers the blue center box!
    let wm_over = Watermark {
        content: WatermarkContent::ImagePath(png_path.clone()),
        opacity: 1.0,
        angle: 0.0,
        size: 60.0,
        color: Color::BLACK,
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    let over_out = case.path("over.pdf");
    watermark(&input, None, &wm_over, &over_out, false, |_| {}, &never).unwrap();
    assert_qpdf_valid(&over_out);

    // Verify ONE shared image XObject across both pages
    let doc = open(&over_out);
    let mut img_nums = HashSet::new();
    for i in 0..2 {
        let xobj = doc
            .find_page(i)
            .unwrap()
            .get_dict("Resources")
            .unwrap()
            .unwrap()
            .get_dict("XObject")
            .unwrap()
            .unwrap()
            .get_dict("FolioIm")
            .unwrap()
            .unwrap();
        img_nums.insert(xobj.as_indirect().unwrap());
    }
    assert_eq!(img_nums.len(), 1, "image XObject must be shared across all pages");

    let over_png = PdfView::open(&over_out, None).unwrap().render(1, 1.0).unwrap();
    let (r, _, b) = pixel_rgb_at(&over_png, 200, 300);
    assert!(r > 200 && b < 50, "Over stamp should be red at center, got ({r}, _, {b})");

    // 2. Under layer: blue center box stays on top of the red stamp!
    let mut wm_under = wm_over.clone();
    wm_under.layer = Layer::Under;
    let under_out = case.path("under.pdf");
    watermark(&input, None, &wm_under, &under_out, false, |_| {}, &never).unwrap();
    let under_png = PdfView::open(&under_out, None).unwrap().render(1, 1.0).unwrap();
    let (r, _, b) = pixel_rgb_at(&under_png, 200, 300);
    assert!(b > 200 && r < 50, "Under stamp should stay behind blue box, got ({r}, _, {b})");

    // Preview also respects Over vs Under!
    let view_in = PdfView::open(&input, None).unwrap();
    let prev_over = preview(&view_in, 1, 1.0, &Stamp::Watermark(wm_over)).unwrap();
    let prev_under = preview(&view_in, 1, 1.0, &Stamp::Watermark(wm_under)).unwrap();
    assert!(pixel_rgb_at(&prev_over, 200, 300).0 > 200);
    assert!(pixel_rgb_at(&prev_under, 200, 300).2 > 200);

    // 3. JPEG image watermark accepted
    let wm_jpeg = Watermark {
        content: WatermarkContent::ImageBytes(minimal_jpeg_bytes().to_vec()),
        opacity: 0.5,
        angle: 0.0,
        size: 50.0,
        color: Color::BLACK,
        position: WatermarkPosition::TopRight,
        layer: Layer::Over,
        pages: None,
    };
    let jpeg_out = case.path("jpeg.pdf");
    watermark(&input, None, &wm_jpeg, &jpeg_out, false, |_| {}, &never).unwrap();
    assert_qpdf_valid(&jpeg_out);

    // 4. Non-PNG/JPEG and oversized images rejected before decoding
    let gif_path = case.path("bad.gif");
    fs::write(&gif_path, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    let wm_gif = Watermark {
        content: WatermarkContent::ImagePath(gif_path),
        opacity: 0.5,
        angle: 0.0,
        size: 50.0,
        color: Color::BLACK,
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    let bad_out = case.path("bad.pdf");
    assert!(matches!(
        watermark(&input, None, &wm_gif, &bad_out, false, |_| {}, &never),
        Err(ToolError::InvalidImage(_))
    ));
    assert!(!bad_out.exists());

    // Oversized file checked via metadata before reading
    let huge_path = case.path("huge.png");
    let huge = fs::File::create(&huge_path).unwrap();
    huge.set_len(MAX_WATERMARK_IMAGE_BYTES + 1).unwrap();
    drop(huge);
    let wm_huge = Watermark {
        content: WatermarkContent::ImagePath(huge_path),
        opacity: 0.5,
        angle: 0.0,
        size: 50.0,
        color: Color::BLACK,
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    assert!(matches!(
        watermark(&input, None, &wm_huge, &bad_out, false, |_| {}, &never),
        Err(ToolError::InvalidImage(_))
    ));
}

#[test]
fn unsupported_text_locked_input_tiled_and_cancellation() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    write_pdf(
        &plain,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 400 600] >>".into(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".into(),
            stream(""),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".into(),
            stream(""),
        ],
    );
    let never = AtomicBool::new(false);

    // UnsupportedText names bad chars in watermark, number_pages and preview
    let bad_wm = Watermark {
        content: WatermarkContent::Text("Ação 日本 🎉".into()),
        opacity: 0.3,
        angle: 45.0,
        size: 40.0,
        color: Color::GRAY,
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    let out = case.path("bad_text.pdf");
    let err = watermark(&plain, None, &bad_wm, &out, false, |_| {}, &never).unwrap_err();
    assert!(matches!(err, ToolError::UnsupportedText { ref chars } if chars == "日本🎉"));
    assert!(!out.exists());

    let bad_num = Numbering {
        position: NumberPosition::BottomCenter,
        template: "頁 {n}".into(),
        start_number: 1,
        pages: None,
        size: 10.0,
        margin: 20.0,
        color: Color::BLACK,
    };
    let err = number_pages(&plain, None, &bad_num, &out, false, |_| {}, &never).unwrap_err();
    assert!(matches!(err, ToolError::UnsupportedText { ref chars } if chars == "頁"));

    let view_plain = PdfView::open(&plain, None).unwrap();
    assert!(matches!(
        preview(&view_plain, 1, 1.0, &Stamp::Watermark(bad_wm)),
        Err(ToolError::UnsupportedText { ref chars }) if chars == "日本🎉"
    ));

    // Locked input stays AES-256 protected with same non-ASCII password
    let locked = case.path("locked.pdf");
    let secret = "marca-dágua-🔑";
    protect(&plain, None, secret, &locked, false, &never).unwrap();

    let tiled = Watermark {
        content: WatermarkContent::Text("RASCUNHO".into()),
        opacity: 0.25,
        angle: 45.0,
        size: 28.0,
        color: Color::GRAY,
        position: WatermarkPosition::Tiled,
        layer: Layer::Over,
        pages: None,
    };
    let tiled_locked_out = case.path("tiled_locked.pdf");
    watermark(&locked, Some(secret), &tiled, &tiled_locked_out, false, |_| {}, &never).unwrap();
    assert_eq!(inspect_with(&tiled_locked_out, None).problem, Some(PdfProblem::Encrypted));
    assert_eq!(inspect_with(&tiled_locked_out, Some(secret)).pages, Some(2));
    let view_tiled = PdfView::open(&tiled_locked_out, Some(secret)).unwrap();
    let lines1 = view_tiled.text(1).unwrap();
    let lines2 = view_tiled.text(2).unwrap();
    let count1 = lines1.iter().filter(|l| l.text.contains("RASCUNHO")).count();
    let count2 = lines2.iter().filter(|l| l.text.contains("RASCUNHO")).count();
    assert!(count1 >= 3, "expected tiled repeats on page 1, got {count1}: {lines1:?}");
    assert!(count2 >= 3, "expected tiled repeats on page 2, got {count2}: {lines2:?}");
    let hits = view_tiled.search("RASCUNHO").unwrap();
    assert_eq!(hits.len(), 2, "search hits={hits:?}, lines1={lines1:?}");
    assert!(hits[0].hits.len() >= 3, "expected tiled repeats, got {}", hits[0].hits.len());

    // Cancel during Processing leaves nothing behind
    let cancel_out = case.path("cancelled.pdf");
    let cancel = AtomicBool::new(false);
    let err = watermark(
        &plain,
        None,
        &tiled,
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

#[test]
fn renders_realistic_stamps_and_previews_cleanly() {
    let case = Case::new();
    let dump_dir = std::env::var_os("FOLIO_VISUAL_OUT").map(PathBuf::from);
    if let Some(ref dir) = dump_dir {
        fs::create_dir_all(dir).unwrap();
    }
    let save_png = |name: &str, bytes: &[u8]| {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        if let Some(ref dir) = dump_dir {
            fs::write(dir.join(name), bytes).unwrap();
        }
    };

    let pt_article = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pt-one-column.pdf");
    let crop_rot = text_fixture("crop_and_rotate.pdf");
    let never = AtomicBool::new(false);

    // 1. Diagonal Portuguese watermark + page number on real article fixture
    let wm_diag = Watermark {
        content: WatermarkContent::Text("CONFIDENCIAL — Ação & Revisão".into()),
        opacity: 0.25,
        angle: 35.0,
        size: 38.0,
        color: Color::from_hex("#d74a21").unwrap(),
        position: WatermarkPosition::Center,
        layer: Layer::Over,
        pages: None,
    };
    let diag_pdf = case.path("diag.pdf");
    watermark(&pt_article, None, &wm_diag, &diag_pdf, false, |_| {}, &never).unwrap();
    let diag_num_pdf = case.path("diag_num.pdf");
    let num_footer = Numbering {
        position: NumberPosition::BottomRight,
        template: "Página {n} de {total}".into(),
        start_number: 1,
        pages: None,
        size: 11.0,
        margin: 28.0,
        color: Color::from_hex("#2f2b25").unwrap(),
    };
    number_pages(&diag_pdf, None, &num_footer, &diag_num_pdf, false, |_| {}, &never).unwrap();
    let png1 = PdfView::open(&diag_num_pdf, None).unwrap().render(1, 1.5).unwrap();
    save_png("01-watermark-pt-diagonal.png", &png1);

    // 2. Tiled watermark on real article fixture
    let wm_tiled = Watermark {
        content: WatermarkContent::Text("RASCUNHO".into()),
        opacity: 0.18,
        angle: 45.0,
        size: 30.0,
        color: Color::from_hex("#78746e").unwrap(),
        position: WatermarkPosition::Tiled,
        layer: Layer::Over,
        pages: None,
    };
    let tiled_pdf = case.path("tiled.pdf");
    watermark(&pt_article, None, &wm_tiled, &tiled_pdf, false, |_| {}, &never).unwrap();
    let png2 = PdfView::open(&tiled_pdf, None).unwrap().render(1, 1.5).unwrap();
    save_png("02-watermark-tiled.png", &png2);

    // 3 & 4. Watermark + page number on CropBox-offset page 1 and /Rotate 90 page 2
    let cr_wm = case.path("cr_wm.pdf");
    let cr_num = case.path("cr_num.pdf");
    watermark(&crop_rot, None, &wm_diag, &cr_wm, false, |_| {}, &never).unwrap();
    number_pages(&cr_wm, None, &num_footer, &cr_num, false, |_| {}, &never).unwrap();
    let view_cr = PdfView::open(&cr_num, None).unwrap();
    save_png("03-watermark-rotated90.png", &view_cr.render(2, 1.5).unwrap());
    save_png("04-watermark-cropbox-offset.png", &view_cr.render(1, 1.5).unwrap());

    // 5. Live preview of a PNG image badge at TopRight on real article fixture
    let badge = make_png_bytes(80, 40, (215, 74, 33, 210));
    let wm_img = Watermark {
        content: WatermarkContent::ImageBytes(badge),
        opacity: 0.7,
        angle: -12.0,
        size: 110.0,
        color: Color::BLACK,
        position: WatermarkPosition::TopRight,
        layer: Layer::Over,
        pages: None,
    };
    let view_pt = PdfView::open(&pt_article, None).unwrap();
    let png5 = preview(&view_pt, 1, 1.5, &Stamp::Watermark(wm_img)).unwrap();
    save_png("05-preview-image-topright.png", &png5);
}
