//! Integration tests for [`folio_pdf::PdfView`].

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use folio_pdf::{protect, OutlineItem, PdfView, Rect, ToolError, MAX_RENDER_PIXELS};
use mupdf::Image;

fn assert_send<T: Send>() {}

fn text_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../folio-text/tests/data")
        .join(name)
}

fn png_dimensions(png: &[u8]) -> (u32, u32) {
    assert!(png.len() >= 24, "PNG too short: {} bytes", png.len());
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "missing PNG signature");
    assert_eq!(&png[12..16], b"IHDR", "missing IHDR chunk");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    (width, height)
}

/// Checks whether the rendered PNG contains non-white ink pixels inside `bbox`
/// (in PDF points scaled by `scale`).
fn has_dark_pixels_in_rect(png: &[u8], rect: Rect, scale: f32) -> bool {
    let image = Image::from_bytes(png).expect("decode PNG via MuPDF");
    let pixmap = image.to_pixmap().expect("PNG to pixmap");
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let x0 = ((rect.x0 * scale).floor() as i32 - 2).clamp(0, w.saturating_sub(1));
    let y0 = ((rect.y0 * scale).floor() as i32 - 2).clamp(0, h.saturating_sub(1));
    let x1 = ((rect.x1 * scale).ceil() as i32 + 2).clamp(0, w);
    let y1 = ((rect.y1 * scale).ceil() as i32 + 2).clamp(0, h);
    for y in y0..y1 {
        for x in x0..x1 {
            let pixel = pixmap.pixel(x, y).unwrap();
            let c = pixel.components();
            if c.len() >= 3 && (c[0] < 200 || c[1] < 200 || c[2] < 200) {
                return true;
            }
        }
    }
    false
}

fn assert_approx(actual: f32, expected: f32, tol: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: expected {expected} ± {tol}, got {actual}"
    );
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

#[test]
fn pdf_view_is_send_and_usable_across_threads() {
    assert_send::<PdfView>();

    let view = PdfView::open(&text_fixture("crop_and_rotate.pdf"), None).unwrap();
    let handle = std::thread::spawn(move || {
        assert_eq!(view.page_count(), 4);
        let png = view.render(1, 1.0).unwrap();
        let (w, h) = png_dimensions(&png);
        assert_eq!((w, h), (500, 600));
        let lines = view.text(1).unwrap();
        assert!(lines.iter().any(|l| l.text.contains("InsideCrop")));
    });
    handle.join().unwrap();
}

#[test]
fn cropbox_and_rotations_render_and_align_text_boxes_right_way_up() {
    let view = PdfView::open(&text_fixture("crop_and_rotate.pdf"), None).unwrap();
    assert_eq!(view.page_count(), 4);

    let pages = view.pages();
    // Page 1: CropBox [50, 100, 550, 700] -> 500 x 600
    assert_approx(pages[0].width, 500.0, 0.5, "p1 width");
    assert_approx(pages[0].height, 600.0, 0.5, "p1 height");
    // Page 2: /Rotate 90 on 612 x 792 -> 792 x 612
    assert_approx(pages[1].width, 792.0, 0.5, "p2 width");
    assert_approx(pages[1].height, 612.0, 0.5, "p2 height");
    // Page 3: /Rotate 180 on 612 x 792 -> 612 x 792
    assert_approx(pages[2].width, 612.0, 0.5, "p3 width");
    assert_approx(pages[2].height, 792.0, 0.5, "p3 height");
    // Page 4: /Rotate 270 on 612 x 792 -> 792 x 612
    assert_approx(pages[3].width, 792.0, 0.5, "p4 width");
    assert_approx(pages[3].height, 612.0, 0.5, "p4 height");

    let expected = [
        (1, 500, 600, "InsideCrop", 50.0, 100.0),
        (2, 792, 612, "Rotated90", 120.0, 180.0),
        (3, 612, 792, "Rotated180", 80.0, 150.0),
        (4, 792, 612, "Rotated270", 120.0, 180.0),
    ];
    for (page, exp_w, exp_h, label, exp_x0, exp_baseline_y) in expected {
        let scale = 1.5;
        let png = view.render(page, scale).unwrap();
        let (pw, ph) = png_dimensions(&png);
        assert_eq!(pw, (exp_w as f32 * scale).round() as u32, "page {page} PNG width");
        assert_eq!(ph, (exp_h as f32 * scale).round() as u32, "page {page} PNG height");

        let lines = view.text(page).unwrap();
        let found = lines
            .iter()
            .find(|line| line.text.contains(label))
            .unwrap_or_else(|| panic!("page {page}: missing {label:?} in {lines:?}"));
        // Box is upright, inside page bounds, and matches the CropBox-relative position.
        assert!(found.bbox.x0 >= 0.0 && found.bbox.x1 <= pages[(page - 1) as usize].width);
        assert!(found.bbox.y0 >= 0.0 && found.bbox.y1 <= pages[(page - 1) as usize].height);
        assert!(found.bbox.width() > found.bbox.height(), "horizontal line should be wider than tall: {:?}", found.bbox);
        assert_approx(found.bbox.x0, exp_x0, 1.0, &format!("page {page} x0"));
        assert!(
            found.bbox.y0 < exp_baseline_y && found.bbox.y1 > exp_baseline_y - 4.0,
            "page {page}: baseline {exp_baseline_y} not near bbox {:?}",
            found.bbox
        );
        // Rendered ink pixels actually sit at the reported text box coordinates!
        assert!(
            has_dark_pixels_in_rect(&png, found.bbox, scale),
            "page {page}: expected rendered ink inside {:?}",
            found.bbox
        );
    }

    // Text outside CropBox on page 1 is clipped from both text() and search().
    let p1_lines = view.text(1).unwrap();
    assert!(p1_lines.iter().all(|l| !l.text.contains("OutsideCrop")));
    assert!(view.search("OutsideCrop").unwrap().is_empty());
    let hits = view.search("InsideCrop").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, 1);
    assert_eq!(hits[0].hits.len(), 1);
    assert_approx(hits[0].hits[0].boxes[0].x0, 50.0, 1.0, "search hit x0");
}

#[test]
fn render_is_bounded_to_16_megapixels_and_validates_inputs() {
    let view = PdfView::open(&text_fixture("styles_and_unicode.pdf"), None).unwrap();

    // Requesting a huge scale clamps output pixels to <= 16 megapixels.
    let png = view.render(1, 50.0).unwrap();
    let (w, h) = png_dimensions(&png);
    let pixels = u64::from(w) * u64::from(h);
    assert!(pixels <= MAX_RENDER_PIXELS, "rendered {w}x{h} = {pixels} > {MAX_RENDER_PIXELS}");
    assert!(pixels > 14_000_000, "clamped too aggressively: {w}x{h} = {pixels}");

    // Out-of-range pages and invalid scales return clean errors.
    assert!(matches!(view.render(0, 1.0), Err(ToolError::PageOutOfRange { page: 0, pages: 2 })));
    assert!(matches!(view.render(3, 1.0), Err(ToolError::PageOutOfRange { page: 3, pages: 2 })));
    assert!(matches!(view.text(0), Err(ToolError::PageOutOfRange { page: 0, pages: 2 })));
    assert!(matches!(view.text(3), Err(ToolError::PageOutOfRange { page: 3, pages: 2 })));
    assert!(view.render(1, 0.0).is_err());
    assert!(view.render(1, -2.0).is_err());
    assert!(view.render(1, f32::NAN).is_err());
}

#[test]
fn reads_outline_searches_multipage_and_opens_encrypted_with_non_ascii_password() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("book.pdf");
    let stream1 = "BT /F1 12 Tf 72 700 Td (Alpha Folio keyword) Tj ET";
    let stream2 = "BT /F1 12 Tf 72 700 Td (Beta keyword again keyword) Tj ET";
    write_pdf(
        &plain,
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R >>".into(),
            "<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>"
                .into(),
            format!("<< /Length {} >>\nstream\n{stream1}\nendstream", stream1.len()),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 7 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>"
                .into(),
            format!("<< /Length {} >>\nstream\n{stream2}\nendstream", stream2.len()),
            "<< /Type /Outlines /First 9 0 R /Last 11 0 R /Count 2 >>".into(),
            "<< /Title (Chapter 1) /Parent 8 0 R /Next 11 0 R /First 10 0 R /Last 10 0 R /Count 1 \
             /Dest [4 0 R /Fit] >>"
                .into(),
            "<< /Title (Section 1.1) /Parent 9 0 R /Dest [6 0 R /Fit] >>".into(),
            "<< /Title (Website) /Parent 8 0 R /Prev 9 0 R /A << /S /URI /URI (https://example.com) >> >>"
                .into(),
        ],
    );

    // Protect with non-ASCII password and open through PdfView
    let locked = dir.path().join("book-locked.pdf");
    let password = "leitura-coração-📖";
    protect(&plain, None, password, &locked, false, &AtomicBool::new(false)).unwrap();

    // Missing password -> Encrypted
    assert!(matches!(PdfView::open(&locked, None), Err(ToolError::Encrypted(_))));

    // Wrong password -> WrongPassword and password never appears in error
    let wrong = "senha-errada-secreta-777";
    let err = PdfView::open(&locked, Some(wrong)).err().unwrap();
    assert!(matches!(err, ToolError::WrongPassword(_)));
    assert!(!err.to_string().contains(wrong));
    assert!(!format!("{err:?}").contains(wrong));

    // Correct password -> outline, search, render and text all work
    let view = PdfView::open(&locked, Some(password)).unwrap();
    assert_eq!(view.page_count(), 2);

    let outline = view.outline().unwrap();
    assert_eq!(
        outline,
        vec![
            OutlineItem {
                title: "Chapter 1".into(),
                page: Some(1),
                children: vec![OutlineItem {
                    title: "Section 1.1".into(),
                    page: Some(2),
                    children: Vec::new(),
                }],
            },
            OutlineItem { title: "Website".into(), page: None, children: Vec::new() },
        ]
    );

    let hits = view.search("keyword").unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].page, hits[0].hits.len()), (1, 1));
    assert_eq!((hits[1].page, hits[1].hits.len()), (2, 2));
    assert!(view.search("   ").unwrap().is_empty());
    assert!(view.search("not-in-document").unwrap().is_empty());

    let png = view.render(2, 1.0).unwrap();
    assert_eq!(png_dimensions(&png), (612, 792));
}

#[test]
fn a_very_deep_outline_does_not_overflow_the_stack() {
    const DEPTH: usize = 50_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.pdf");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_string(),
        "<< /Type /Outlines /First 5 0 R /Last 5 0 R /Count 1 >>".to_string(),
    ];
    for index in 0..DEPTH {
        let number = 5 + index;
        let child = if index + 1 < DEPTH {
            format!(" /First {0} 0 R /Last {0} 0 R /Count 1", number + 1)
        } else {
            String::new()
        };
        objects.push(format!("<< /Title (t) /Parent {} 0 R /Dest [3 0 R /Fit]{child} >>", number - 1));
    }
    write_pdf(&path, &objects);

    // The stack of the threads that serve the app.
    let read = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let view = PdfView::open(&path, None).unwrap();
            let outline = view.outline().unwrap_or_default();
            let (mut depth, mut level) = (0, outline.first());
            while let Some(item) = level {
                depth += 1;
                level = item.children.first();
            }
            depth
        })
        .unwrap();
    assert!(read.join().unwrap() <= 1_000);
}

#[test]
fn a_very_deep_page_tree_is_refused_instead_of_overflowing_the_stack() {
    const DEPTH: usize = 50_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.pdf");
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
    for index in 0..DEPTH {
        let number = 2 + index;
        let parent = if index > 0 { format!(" /Parent {} 0 R", number - 1) } else { String::new() };
        objects.push(format!("<< /Type /Pages /Kids [{} 0 R] /Count 1{parent} >>", number + 1));
    }
    objects.push(format!("<< /Type /Page /Parent {} 0 R /MediaBox [0 0 200 200] >>", DEPTH + 1));
    write_pdf(&path, &objects);

    // The stack of the threads that serve the app.
    let read = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || (PdfView::open(&path, None).err(), folio_pdf::info(&path, None).err()))
        .unwrap();
    let (view, info) = read.join().unwrap();
    assert!(matches!(view, Some(ToolError::Unreadable { .. })), "{view:?}");
    assert!(matches!(info, Some(ToolError::Unreadable { .. })), "{info:?}");
}
