use std::path::{Path, PathBuf};

use folio_core::model::TextRun;
use folio_text::{extract, TextError};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join(name)
}

fn find_run<'a>(runs: &'a [TextRun], needle: &str) -> &'a TextRun {
    runs.iter()
        .find(|r| r.text.contains(needle))
        .unwrap_or_else(|| {
            let texts: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
            panic!("expected a run containing {needle:?}, got: {texts:?}");
        })
}

fn assert_approx(actual: f32, expected: f32, tol: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: expected {expected} ± {tol}, got {actual}"
    );
}

#[test]
fn extracts_styles_sizes_colors_unicode_ligatures_metadata_and_multipage() {
    let doc = extract(&fixture("styles_and_unicode.pdf")).expect("extract styles_and_unicode.pdf");

    // Multi-page with distinct dimensions (Letter + A4)
    assert_eq!(doc.pages.len(), 2);
    assert_eq!(doc.pages[0].number, 1);
    assert_approx(doc.pages[0].width, 612.0, 0.5, "page 1 width");
    assert_approx(doc.pages[0].height, 792.0, 0.5, "page 1 height");

    assert_eq!(doc.pages[1].number, 2);
    assert_approx(doc.pages[1].width, 595.0, 0.5, "page 2 width");
    assert_approx(doc.pages[1].height, 842.0, 0.5, "page 2 height");

    // Info dictionary including Portuguese accents and ISO-8601 creation date
    assert_eq!(
        doc.info.title.as_deref(),
        Some("Ação e Análise: Folio Test Article")
    );
    assert_eq!(
        doc.info.author.as_deref(),
        Some("João Silva; Maria Conceição")
    );
    assert_eq!(
        doc.info.subject.as_deref(),
        Some("Text extraction & typography")
    );
    assert_eq!(
        doc.info.keywords.as_deref(),
        Some("PDF, Rust, acadêmico, tipografia")
    );
    assert_eq!(
        doc.info.creator.as_deref(),
        Some("folio-text test generator")
    );
    assert_eq!(doc.info.producer.as_deref(), Some("PyMuPDF"));
    assert_eq!(
        doc.info.creation_date.as_deref(),
        Some("2026-12-21T10:30:00-03:00")
    );

    let p1 = &doc.pages[0].runs;

    // Heading: 18pt bold, dark navy #1A2B3C, known baseline and x0
    let heading = find_run(p1, "Article Heading");
    assert_eq!(heading.font, "Helvetica-Bold");
    assert_approx(heading.size, 18.0, 0.1, "heading size");
    assert!(heading.bold);
    assert!(!heading.italic);
    assert!(!heading.monospace);
    assert_eq!(heading.color, 0x1A2B3C);
    assert_approx(heading.bbox.x0, 72.0, 0.5, "heading x0");
    assert_approx(heading.baseline, 90.0, 0.5, "heading baseline");
    assert!(heading.bbox.y0 < heading.baseline && heading.bbox.y1 > heading.baseline);

    // Mixed inline styles on one baseline must split into separate runs
    let normal = find_run(p1, "Normal");
    assert_eq!(normal.text, "Normal");
    assert!(!normal.bold && !normal.italic && !normal.monospace);
    assert_approx(normal.size, 11.0, 0.1, "normal size");
    assert_approx(normal.baseline, 130.0, 0.5, "normal baseline");

    let bold = find_run(p1, "BoldWord");
    assert_eq!(bold.text, "BoldWord");
    assert!(bold.bold && !bold.italic && !bold.monospace);
    assert!(bold.bbox.x0 > normal.bbox.x1);

    let italic = find_run(p1, "ItalicWord");
    assert_eq!(italic.text, "ItalicWord");
    assert!(!italic.bold && italic.italic && !italic.monospace);

    let bold_italic = find_run(p1, "BoldItalic");
    assert_eq!(bold_italic.text, "BoldItalic");
    assert!(bold_italic.bold && bold_italic.italic && !bold_italic.monospace);

    let mono = find_run(p1, "mono_code");
    assert_eq!(mono.text, "mono_code");
    assert!(!mono.bold && !mono.italic && mono.monospace);

    // Distinct colors on one baseline split into separate runs
    let red = find_run(p1, "RedText");
    assert_eq!(red.text, "RedText");
    assert_eq!(red.color, 0xCC0000);

    let green = find_run(p1, "GreenText");
    assert_eq!(green.text, "GreenText");
    assert_eq!(green.color, 0x008040);

    // Superscript footnote marker splits on size & baseline
    let claim = find_run(p1, "Claim");
    let sup = find_run(p1, "1");
    assert_eq!(claim.text, "Claim");
    assert_eq!(sup.text, "1");
    assert_approx(claim.size, 11.0, 0.1, "claim size");
    assert_approx(sup.size, 7.0, 0.1, "superscript size");
    assert!(
        sup.baseline < claim.baseline,
        "superscript baseline should be higher"
    );

    // Two-column fragments on the same baseline must not merge across the gutter
    let left_col = find_run(p1, "Left column text");
    let right_col = find_run(p1, "Right column text");
    assert_eq!(left_col.text, "Left column text");
    assert_eq!(right_col.text, "Right column text");
    assert_approx(left_col.bbox.x0, 72.0, 0.5, "left col x0");
    assert_approx(right_col.bbox.x0, 320.0, 0.5, "right col x0");

    // Embedded subset fonts: subset prefix stripped, Portuguese Unicode preserved
    let pt = find_run(p1, "Atenção:");
    assert_eq!(
        pt.text,
        "Atenção: não é possível usar ônibus, café, coração, áéíóú, âêô, ãõ, ç."
    );
    assert!(
        !pt.font.contains('+'),
        "subset prefix should be stripped from {:?}",
        pt.font
    );

    let pt_bold = find_run(p1, "Negrito Português");
    assert!(pt_bold.bold && !pt_bold.italic);
    assert!(!pt_bold.font.contains('+'));

    let pt_italic = find_run(p1, "Itálico Científico");
    assert!(!pt_italic.bold && pt_italic.italic);
    assert!(!pt_italic.font.contains('+'));

    let emb_mono = find_run(p1, "fn main() -> u32");
    assert!(emb_mono.monospace);
    assert!(!emb_mono.font.contains('+'));

    // Ligatures (ﬁ, ﬂ) expanded to plain ASCII letters
    let ligatures = find_run(p1, "figure flow profile reflect");
    assert_eq!(ligatures.text, "figure flow profile reflect");

    // Page 2 assertions
    let p2 = &doc.pages[1].runs;
    let p2_title = find_run(p2, "Second Page Title");
    assert!(p2_title.bold);
    assert_approx(p2_title.size, 16.0, 0.1, "page 2 title size");
    assert_approx(p2_title.bbox.x0, 72.0, 0.5, "page 2 title x0");
    assert_approx(p2_title.baseline, 100.0, 0.5, "page 2 title baseline");

    let p2_body = find_run(p2, "Body on page two.");
    assert!(!p2_body.bold);
    assert_approx(p2_body.size, 11.0, 0.1, "page 2 body size");
    assert_approx(p2_body.baseline, 130.0, 0.5, "page 2 body baseline");
}

#[test]
fn normalizes_cropbox_and_page_rotations() {
    let doc = extract(&fixture("crop_and_rotate.pdf")).expect("extract crop_and_rotate.pdf");
    assert_eq!(doc.pages.len(), 4);

    // Page 1: CropBox [50, 100, 550, 700] -> 500 x 600, top-left shifted by (-50, -100)
    let p1 = &doc.pages[0];
    assert_approx(p1.width, 500.0, 0.5, "crop width");
    assert_approx(p1.height, 600.0, 0.5, "crop height");
    let inside = find_run(&p1.runs, "InsideCrop");
    assert_approx(inside.bbox.x0, 50.0, 0.5, "crop-relative x0");
    assert_approx(inside.baseline, 100.0, 0.5, "crop-relative baseline");
    assert!(
        p1.runs.iter().all(|r| !r.text.contains("OutsideCrop")),
        "text outside CropBox should be clipped"
    );

    // Page 2: /Rotate 90 on 612 x 792 -> 792 x 612
    let p2 = &doc.pages[1];
    assert_approx(p2.width, 792.0, 0.5, "rot90 width");
    assert_approx(p2.height, 612.0, 0.5, "rot90 height");
    let r90 = find_run(&p2.runs, "Rotated90");
    assert_eq!(r90.text, "Rotated90");
    assert_approx(r90.bbox.x0, 120.0, 0.5, "rot90 x0");
    assert_approx(r90.baseline, 180.0, 0.5, "rot90 baseline");

    // Page 3: /Rotate 180 on 612 x 792 -> 612 x 792
    let p3 = &doc.pages[2];
    assert_approx(p3.width, 612.0, 0.5, "rot180 width");
    assert_approx(p3.height, 792.0, 0.5, "rot180 height");
    let r180 = find_run(&p3.runs, "Rotated180");
    assert_eq!(r180.text, "Rotated180");
    assert_approx(r180.bbox.x0, 80.0, 0.5, "rot180 x0");
    assert_approx(r180.baseline, 150.0, 0.5, "rot180 baseline");

    // Page 4: /Rotate 270 on 612 x 792 -> 792 x 612
    let p4 = &doc.pages[3];
    assert_approx(p4.width, 792.0, 0.5, "rot270 width");
    assert_approx(p4.height, 612.0, 0.5, "rot270 height");
    let r270 = find_run(&p4.runs, "Rotated270");
    assert_eq!(r270.text, "Rotated270");
    assert_approx(r270.bbox.x0, 120.0, 0.5, "rot270 x0");
    assert_approx(r270.baseline, 180.0, 0.5, "rot270 baseline");
}

#[test]
fn detects_font_descriptor_flags_weight_and_scaled_text_matrix() {
    let doc =
        extract(&fixture("font_descriptor_flags.pdf")).expect("extract font_descriptor_flags.pdf");
    assert_eq!(doc.pages.len(), 1);
    let runs = &doc.pages[0].runs;

    let weight_bold = find_run(runs, "WeightBold");
    assert_eq!(weight_bold.font, "CustomAlpha");
    assert!(weight_bold.bold, "/FontWeight 700 should set bold");
    assert!(!weight_bold.italic);
    assert!(!weight_bold.monospace);

    let force_bold = find_run(runs, "ForceBold");
    assert_eq!(force_bold.font, "CustomBeta");
    assert!(force_bold.bold, "/Flags ForceBold should set bold");
    assert!(!force_bold.italic);
    assert!(!force_bold.monospace);

    let flag_italic = find_run(runs, "FlagItalic");
    assert_eq!(flag_italic.font, "CustomGamma");
    assert!(flag_italic.italic, "/Flags Italic should set italic");
    assert!(!flag_italic.bold);
    assert!(!flag_italic.monospace);

    let flag_mono = find_run(runs, "FlagMono");
    assert_eq!(flag_mono.font, "CustomDelta");
    assert!(
        flag_mono.monospace,
        "/Flags FixedPitch should set monospace"
    );
    assert!(!flag_mono.bold);
    assert!(!flag_mono.italic);

    let scaled = find_run(runs, "Scaled20pt");
    assert_approx(
        scaled.size,
        20.0,
        0.2,
        "effective font size after 2x Tm scaling",
    );
}

#[test]
fn handles_encrypted_pdfs() {
    let unlocked = extract(&fixture("encrypted_empty_user.pdf"))
        .expect("empty user password PDF should extract");
    assert_eq!(unlocked.pages.len(), 1);
    let run = find_run(&unlocked.pages[0].runs, "Readable with empty user password");
    assert_eq!(run.text, "Readable with empty user password");

    let err =
        extract(&fixture("encrypted_locked.pdf")).expect_err("password-protected PDF must fail");
    assert!(
        matches!(err, TextError::Encrypted),
        "expected TextError::Encrypted, got {err:?}"
    );
}

#[test]
fn never_panics_on_malformed_or_missing_input() {
    let malformed = extract(&fixture("malformed.pdf"));
    assert!(
        matches!(malformed, Err(TextError::Open(_))),
        "non-PDF garbage should return TextError::Open, got {malformed:?}"
    );

    // Damaged PDF with broken xref/Pages: must not panic (either Err or repaired empty doc).
    if let Ok(repaired) = extract(&fixture("damaged_xref.pdf")) {
        assert!(repaired.pages.is_empty());
    }

    let missing = extract(&fixture("does_not_exist.pdf"));
    assert!(
        matches!(missing, Err(TextError::Open(_))),
        "missing file should return TextError::Open, got {missing:?}"
    );

    let dir = extract(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(
        matches!(dir, Err(TextError::Open(_))),
        "directory path should return TextError::Open, got {dir:?}"
    );
}

#[test]
fn reads_ruling_lines_and_word_breaks_in_every_rotation() {
    let doc = extract(&fixture("rules.pdf")).expect("extract rules.pdf");
    assert_eq!(doc.pages.len(), 4);
    for page in &doc.pages {
        // Rotation moves the word, but lines must stay where they are around it.
        let word = page.runs.iter().map(|r| r.bbox).reduce(|a, b| a.union(&b)).expect("text");
        assert_eq!(page.rules.len(), 2, "page {}: {:?}", page.number, page.rules);
        let touches = |r: &folio_core::model::Rect| {
            r.x0 < word.x1 + 1.0
                && r.x1 > word.x0 - 1.0
                && r.y0 < word.y1 + 1.0
                && r.y1 > word.y0 - 1.0
        };
        let long = |r: &folio_core::model::Rect| r.width().max(r.height());
        let underline = page.rules.iter().find(|r| touches(r)).expect("underline next to its word");
        let word_length = word.width().max(word.height());
        assert_approx(long(underline), word_length, 1.0, "underline length");
        let other = page.rules.iter().find(|r| !touches(r)).expect("filled hairline");
        assert_approx(long(other), 20.0, 0.5, "hairline length");
        assert!(page.rules.iter().all(|r| r.width().min(r.height()) <= 1.0));
        assert!(page.rules.iter().all(|r| r.x0 >= 0.0 && r.x1 <= page.width && r.y1 <= page.height));
    }

    let word = find_run(&doc.pages[0].runs, "12.5");
    assert_eq!(word.text, "12.5 0.7");
    assert_eq!(word.breaks.len(), 1);
    assert_eq!(word.breaks[0].at, 4);
    assert!(word.breaks[0].x0 > word.bbox.x0 && word.breaks[0].x1 < word.bbox.x1);
    assert_approx(word.breaks[0].x1 - word.breaks[0].x0, 2.78, 0.3, "space width");
}

#[test]
fn reads_ruling_lines_drawn_as_image_masks() {
    let doc = extract(&fixture("mask_rules.pdf")).expect("extract mask_rules.pdf");
    let rules = &doc.pages[0].rules;
    assert_eq!(rules.len(), 2, "{rules:?}");
    let horizontal = rules.iter().find(|r| r.width() > r.height()).expect("horizontal rule");
    assert_approx(horizontal.x0, 100.0, 0.1, "x0");
    assert_approx(horizontal.x1, 300.0, 0.1, "x1");
    assert_approx(horizontal.y1, 192.0, 0.1, "y1");
    let vertical = rules.iter().find(|r| r.height() > r.width()).expect("vertical rule");
    assert_approx(vertical.height(), 40.0, 0.1, "height");
}

#[test]
fn only_visible_lines_are_rules() {
    let doc = extract(&fixture("clipped_rules.pdf")).expect("extract clipped_rules.pdf");
    let mut rules: Vec<(i32, i32, i32)> = doc.pages[0]
        .rules
        .iter()
        .map(|r| (r.y0.round() as i32, r.x0.round() as i32, r.x1.round() as i32))
        .collect();
    rules.sort_unstable();
    assert_eq!(
        rules,
        [
            (92, 50, 100),  // cut by its clip
            (192, 50, 350), // drawn after the clips
            (292, 50, 350), // thin across, though the pen is wide along it
            (341, 50, 250), // a black pixel; the white one is not a line
        ]
    );
}

#[test]
fn colors_show_white_lines_and_the_end_of_a_header() {
    let doc = extract(&fixture("colored_table.pdf")).expect("extract colored_table.pdf");
    let page = &doc.pages[0];
    let mut rules: Vec<[i32; 4]> = page
        .rules
        .iter()
        .map(|r| [r.x0, r.y0, r.x1, r.y1].map(|v| v.round() as i32))
        .collect();
    rules.sort_unstable();
    assert_eq!(
        rules,
        [
            [100, 130, 400, 130], // where the color changes
            [100, 160, 400, 160],
            [200, 100, 200, 190],
            [300, 100, 300, 190],
        ]
    );
    let text: Vec<&str> = page.runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text, ["automatic informa\u{AD}"]);
}
