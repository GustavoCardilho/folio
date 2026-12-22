//! Integration tests for `folio_core::layout::analyze` using realistic
//! `RawDocument` JSON fixtures generated from PyMuPDF.

use std::path::PathBuf;

use folio_core::layout::{analyze, LayoutOptions};
use folio_core::model::{Align, Block, Figure, Lang, Page, PdfInfo, RawDocument, Rect, Span, TextRun};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
}

fn load_raw(name: &str) -> RawDocument {
    let path = data_dir().join(name);
    let content = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&content)
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()))
}

fn load_figures(name: &str) -> Vec<Figure> {
    let path = data_dir().join(name);
    let content = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&content)
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()))
}

fn spans_text(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

fn all_document_text(blocks: &[Block]) -> String {
    let mut parts = Vec::new();
    for b in blocks {
        match b {
            Block::Heading { spans, .. }
            | Block::Paragraph { spans, .. }
            | Block::Abstract { spans }
            | Block::Footnote { spans, .. }
            | Block::Reference { spans } => parts.push(spans_text(spans)),
            Block::List { items, .. } => {
                for item in items {
                    parts.push(spans_text(item));
                }
            }
            Block::Table { header, rows, .. } => {
                for row in std::iter::once(header).chain(rows) {
                    parts.push(row.iter().map(|c| spans_text(c)).collect::<Vec<_>>().join(" "));
                }
            }
            Block::Preformatted { text } => parts.push(text.clone()),
            Block::Figure(f) => {
                if let Some(c) = &f.caption {
                    parts.push(c.clone());
                }
            }
        }
    }
    parts.join("\n")
}

#[test]
fn en_two_column_article_full_pipeline() {
    let raw = load_raw("layout_en_two_column.json");
    let figures = load_figures("layout_en_two_column_figures.json");
    let doc = analyze(
        &raw,
        &figures,
        &LayoutOptions {
            source: "en_two_column.pdf".into(),
        },
    );

    // --- Metadata ---
    assert_eq!(doc.meta.source, "en_two_column.pdf");
    assert_eq!(doc.meta.pages, 3);
    assert_eq!(doc.meta.lang, Lang::En);
    assert_eq!(
        doc.meta.title.as_deref(),
        Some("Structured Layout Recovery for Academic PDFs")
    );
    assert_eq!(doc.meta.authors, vec!["Alice Smith", "Bob Jones", "Carol Lee"]);
    assert_eq!(doc.meta.year, Some(2024));
    assert_eq!(
        doc.meta.doi.as_deref(),
        Some("10.1145/3600001.3600042")
    );
    assert_eq!(
        doc.meta.keywords,
        vec![
            "layout analysis",
            "document understanding",
            "two-column PDF",
            "Obsidian"
        ]
    );
    assert!(!doc.meta.fonts.is_empty());

    let full_text = all_document_text(&doc.blocks);

    // --- Running headers, footers, page numbers removed ---
    assert!(
        !full_text.contains("Journal of Layout Research"),
        "running header leaked into body:\n{full_text}"
    );
    assert!(
        !full_text.contains("- 1 -")
            && !full_text.contains("- 2 -")
            && !full_text.contains("- 3 -"),
        "page numbers leaked into body:\n{full_text}"
    );

    // --- Keywords line NOT emitted as a Block ---
    assert!(
        !full_text.contains("Keywords:"),
        "Keywords line should be in Meta.keywords, not in body blocks:\n{full_text}"
    );

    // --- Headings and hierarchy ---
    let headings: Vec<(u8, String)> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level, spans } => Some((*level, spans_text(spans))),
            _ => None,
        })
        .collect();
    assert!(
        headings.contains(&(1, "Structured Layout Recovery for Academic PDFs".into())),
        "missing level-1 title heading in {headings:?}"
    );
    let intro_lvl = headings
        .iter()
        .find(|(_, t)| t == "1 Introduction")
        .map(|(l, _)| *l)
        .expect("missing 1 Introduction");
    let motiv_lvl = headings
        .iter()
        .find(|(_, t)| t == "1.1 Motivation")
        .map(|(l, _)| *l)
        .expect("missing 1.1 Motivation");
    let order_lvl = headings
        .iter()
        .find(|(_, t)| t == "1.1.1 Reading Order")
        .map(|(l, _)| *l)
        .expect("missing 1.1.1 Reading Order");
    assert_eq!(intro_lvl, 2);
    assert!(motiv_lvl > intro_lvl, "1.1 should be deeper than 1: {headings:?}");
    assert!(order_lvl > motiv_lvl, "1.1.1 should be deeper than 1.1: {headings:?}");
    assert!(headings.iter().all(|(l, _)| (1..=6).contains(l)));

    // --- Abstract ---
    let abstract_blocks: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Abstract { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .collect();
    assert_eq!(abstract_blocks.len(), 1, "expected 1 Abstract block, got {abstract_blocks:?}");
    assert!(abstract_blocks[0].contains("modular layout analysis pipeline"));
    assert!(abstract_blocks[0].contains("English and Portuguese publications."));

    // --- De-hyphenation (EN) & compound retention ---
    assert!(
        full_text.contains("information flow"),
        "expected 'informa-' + 'tion' -> 'information':\n{full_text}"
    );
    assert!(
        full_text.contains("well-known"),
        "expected compound 'well-known' to keep hyphen:\n{full_text}"
    );
    assert!(
        full_text.contains("real-time"),
        "expected compound 'real-time' to keep hyphen:\n{full_text}"
    );

    // --- Reading order (column 1 before column 2, seamless continuation) ---
    let pos_intro = full_text.find("1 Introduction").unwrap();
    let pos_motiv = full_text.find("1.1 Motivation").unwrap();
    let pos_reading = full_text.find("1.1.1 Reading Order").unwrap();
    let pos_method = full_text.find("2 Methodology").unwrap();
    let pos_results = full_text.find("3 Results").unwrap();
    let pos_concl = full_text.find("4 Conclusion").unwrap();
    let pos_refs = full_text.find("References").unwrap();
    assert!(
        pos_intro < pos_motiv
            && pos_motiv < pos_reading
            && pos_reading < pos_method
            && pos_method < pos_results
            && pos_results < pos_concl
            && pos_concl < pos_refs,
        "sections out of reading order!"
    );
    assert!(
        full_text.contains("across the column boundary into the top of the right column"),
        "expected paragraph continuation across column 1 -> column 2:\n{full_text}"
    );

    // --- Inline styles: bold, italic, monospace, superscript, subscript ---
    let all_spans: Vec<&Span> = doc
        .blocks
        .iter()
        .flat_map(|b| match b {
            Block::Paragraph { spans, .. } => spans.iter().collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(all_spans.iter().any(|s| s.bold && s.text.contains("bold")));
    assert!(all_spans.iter().any(|s| s.italic && s.text.contains("italic")));
    assert!(all_spans.iter().any(|s| s.monospace && s.text.contains("code")));
    assert!(all_spans.iter().any(|s| s.subscript && s.text == "2"));
    assert!(all_spans.iter().any(|s| s.superscript && s.text == "2"));

    // --- Lists (bullet & ordered) ---
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::List { ordered: false, items } if items.len() == 3)),
        "expected unordered list with 3 items in {:#?}",
        doc.blocks
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::List { ordered: true, items } if items.len() == 3)),
        "expected ordered list with 3 items in {:#?}",
        doc.blocks
    );

    // --- Preformatted display math, and a table ---
    let pre_blocks: Vec<&str> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Preformatted { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        pre_blocks.iter().any(|t| t.contains("E =")),
        "expected display math Preformatted block, got {pre_blocks:?}"
    );
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table { header, rows, .. } => Some((header, rows)),
        _ => None,
    });
    let (header, rows) = table.expect("table without rules");
    let texts = |row: &Vec<Vec<Span>>| row.iter().map(|c| spans_text(c)).collect::<Vec<_>>();
    assert_eq!(texts(header), ["Method", "Prec", "Rec"]);
    assert_eq!(
        rows.iter().map(texts).collect::<Vec<_>>(),
        [["Naive", "0.62", "0.58"], ["Heuristic", "0.84", "0.81"], ["Folio", "0.96", "0.95"]]
    );

    // --- Figure placement & dropping axis labels / duplicate caption ---
    let fig_idx = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Figure(f) if f.id == "fig-1"))
        .expect("missing fig-1 in blocks");
    let before_fig_idx = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Paragraph { spans, .. } if spans_text(spans).contains("Figure 1 illustrates")))
        .expect("missing paragraph before fig-1");
    let after_fig_idx = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Paragraph { spans, .. } if spans_text(spans).contains("As shown above")))
        .expect("missing paragraph after fig-1");
    assert!(
        before_fig_idx < fig_idx && fig_idx < after_fig_idx,
        "figure not placed between surrounding paragraphs: before={before_fig_idx}, fig={fig_idx}, after={after_fig_idx}"
    );

    // Axis labels inside fig.bbox must NOT appear in any non-Figure block
    let non_fig_text: String = doc
        .blocks
        .iter()
        .filter(|b| !matches!(b, Block::Figure(_)))
        .map(|b| all_document_text(std::slice::from_ref(b)))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!non_fig_text.contains("Epoch"), "axis label leaked:\n{non_fig_text}");
    assert!(
        !non_fig_text.contains("Figure 1: Accuracy per epoch across baselines."),
        "duplicate caption leaked into body:\n{non_fig_text}"
    );

    // --- References ---
    let refs: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Reference { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .collect();
    assert_eq!(refs.len(), 4, "expected 4 reference entries, got {refs:?}");
    assert!(refs[0].starts_with("[1]"));
    assert!(refs[3].starts_with("[4]"));
}

#[test]
fn pt_one_column_article_footnotes_hyphenation_and_references() {
    let raw = load_raw("layout_pt_one_column.json");
    let figures = load_figures("layout_pt_one_column_figures.json");
    let doc = analyze(
        &raw,
        &figures,
        &LayoutOptions {
            source: "artigo_pt.pdf".into(),
        },
    );

    // --- Metadata ---
    assert_eq!(doc.meta.lang, Lang::Pt);
    assert_eq!(doc.meta.pages, 2);
    assert_eq!(doc.meta.source, "artigo_pt.pdf");
    // Implausible Info title ("Microsoft Word - artigo_final.docx") must fall back to page 1 title!
    assert_eq!(
        doc.meta.title.as_deref(),
        Some("Análise Estrutural de Artigos Acadêmicos Digitais")
    );
    assert_eq!(
        doc.meta.authors,
        vec!["Maria da Silva", "João Pereira", "Ana Costa"]
    );
    assert_eq!(doc.meta.year, Some(2024));
    assert_eq!(doc.meta.doi.as_deref(), Some("10.1590/0102-311x00123424"));
    assert_eq!(
        doc.meta.keywords,
        vec![
            "análise de layout",
            "artigos científicos",
            "notas de rodapé",
            "Markdown"
        ]
    );

    let full_text = all_document_text(&doc.blocks);

    // --- Header & footer removed ---
    assert!(!full_text.contains("Revista Brasileira de Computação") || {
        // Note: "Revista Brasileira de Computação" also appears in Reference 2!
        // Verify it only appears in References, not in body paragraphs.
        let body_no_refs: String = doc
            .blocks
            .iter()
            .filter(|b| !matches!(b, Block::Reference { .. }))
            .map(|b| all_document_text(std::slice::from_ref(b)))
            .collect::<Vec<_>>()
            .join("\n");
        !body_no_refs.contains("Silva, Pereira e Costa")
    });
    assert!(!full_text.contains("Página 1 de 2"));
    assert!(!full_text.contains("Página 2 de 2"));
    assert!(!full_text.contains("Palavras-chave:"));

    // --- Abstract (Resumo) ---
    let abstracts: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Abstract { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .collect();
    assert_eq!(abstracts.len(), 1);
    assert!(abstracts[0].contains("artigos acadêmicos digitais em língua portuguesa"));

    // --- Portuguese de-hyphenation + compound/clitic retention ---
    assert!(
        full_text.contains("computação científica"),
        "expected 'compu-' + 'tação' -> 'computação':\n{full_text}"
    );
    assert!(
        full_text.contains("desenvolvimento de repositórios"),
        "expected 'desen-' + 'volvimento' -> 'desenvolvimento':\n{full_text}"
    );
    assert!(
        full_text.contains("segunda-feira"),
        "expected compound 'segunda-feira' preserved:\n{full_text}"
    );
    assert!(
        full_text.contains("fazê-lo"),
        "expected PT clitic 'fazê-lo' preserved:\n{full_text}"
    );
    assert!(
        full_text.contains("disse-me"),
        "expected PT clitic 'disse-me' preserved:\n{full_text}"
    );
    assert!(
        full_text.contains("guarda-chuva"),
        "expected compound 'guarda-chuva' preserved:\n{full_text}"
    );

    // --- Footnotes + inline [^1] / [^2] references ---
    let footnotes: Vec<(String, String)> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Footnote { label, spans } => Some((label.clone(), spans_text(spans))),
            _ => None,
        })
        .collect();
    assert_eq!(footnotes.len(), 2, "expected 2 footnotes, got {footnotes:?}");
    assert_eq!(footnotes[0].0, "1");
    assert!(footnotes[0].1.contains("financiado pela FAPESP"));
    assert_eq!(footnotes[1].0, "2");
    assert!(footnotes[1].1.contains("repositório aberto"));

    // Verify [^1] and [^2] were inserted in the referencing paragraph!
    let intro_para = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { spans, .. } if spans_text(spans).contains("repositórios digitais") => {
                Some(spans_text(spans))
            }
            _ => None,
        })
        .expect("missing intro paragraph");
    assert!(
        intro_para.contains("[^1]") && intro_para.contains("[^2]"),
        "expected [^1] and [^2] in paragraph, got: {intro_para}"
    );

    // --- Figure on page 2 ---
    let fig_pos = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Figure(f) if f.id == "fig-1"))
        .expect("missing PT fig-1");
    let after_fig_pos = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Paragraph { spans, .. } if spans_text(spans).contains("A Figura 1 resume")))
        .expect("missing paragraph after fig-1");
    assert!(fig_pos < after_fig_pos);

    let non_fig_text: String = doc
        .blocks
        .iter()
        .filter(|b| !matches!(b, Block::Figure(_)))
        .map(|b| all_document_text(std::slice::from_ref(b)))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!non_fig_text.contains("Extração -> Layout -> Markdown"));
    assert!(!non_fig_text.contains("Figura 1: Arquitetura do sistema proposto."));

    // --- Hanging-indent ABNT References ---
    let refs: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Reference { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .collect();
    assert_eq!(refs.len(), 2, "expected 2 hanging-indent references, got {refs:?}");
    assert!(refs[0].starts_with("SILVA, M."));
    assert!(refs[1].starts_with("PEREIRA, J."));
}

#[test]
fn three_column_reading_order_and_header_removal() {
    let raw = load_raw("layout_three_column.json");
    let doc = analyze(&raw, &[], &LayoutOptions { source: "three_col.pdf".into() });

    let full_text = all_document_text(&doc.blocks);
    assert!(!full_text.contains("Quarterly Review"));
    assert!(!full_text.contains("1 / 2"));
    assert!(!full_text.contains("2 / 2"));

    // Reading order: Page 1 Col 1 -> Col 2 -> Col 3 -> Page 2 Col 1 -> Col 2 -> Col 3
    let positions: Vec<usize> = [
        "P1 C1 line 0",
        "P1 C1 line 9",
        "P1 C2 line 0",
        "P1 C2 line 9",
        "P1 C3 line 0",
        "P1 C3 line 9",
        "P2 C1 line 0",
        "P2 C2 line 0",
        "P2 C3 line 0",
    ]
    .iter()
    .map(|needle| {
        full_text
            .find(needle)
            .unwrap_or_else(|| panic!("missing '{needle}' in:\n{full_text}"))
    })
    .collect();

    for w in positions.windows(2) {
        assert!(w[0] < w[1], "3-column reading order broken: {positions:?}");
    }
}

#[test]
fn alignment_and_degradation_on_odd_input() {
    // Centered paragraph, right-aligned paragraph, justified paragraph, left paragraph
    let mk = |text: &str, x0: f32, x1: f32, y: f32| TextRun {
        text: text.into(),
        font: "Times-Roman".into(),
        size: 10.0,
        bold: false,
        italic: false,
        monospace: false,
        breaks: Vec::new(),
        color: 0,
        bbox: Rect::new(x0, y - 8.0, x1, y + 2.0),
        baseline: y,
    };
    let raw = RawDocument {
        pages: vec![Page {
            number: 1,
            rules: Vec::new(),
            width: 612.0,
            height: 792.0,
            runs: vec![
                mk("Justified paragraph line one touches both column edges nicely.", 72.0, 520.0, 100.0),
                mk("Justified paragraph line two touches both column edges nicely.", 72.0, 520.0, 113.0),
                mk("Short end line.", 72.0, 160.0, 126.0),
                mk("Centered epigraph line", 220.0, 372.0, 170.0),
                mk("Signed at right", 440.0, 519.0, 210.0),
            ],
        }],
        info: PdfInfo::default(),
    };

    let doc = analyze(&raw, &[], &LayoutOptions { source: "align.pdf".into() });
    let aligns: Vec<Align> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph { align, .. } => Some(*align),
            _ => None,
        })
        .collect();
    assert_eq!(aligns, vec![Align::Justify, Align::Center, Align::Right]);
}

#[test]
fn inline_abstract_numbered_references_and_level_cap_at_6() {
    let mk = |text: &str, x0: f32, x1: f32, y: f32, size: f32, bold: bool| TextRun {
        text: text.into(),
        font: if bold { "Times-Bold" } else { "Times-Roman" }.into(),
        size,
        bold,
        italic: false,
        monospace: false,
        breaks: Vec::new(),
        color: 0,
        bbox: Rect::new(x0, y - size * 0.8, x1, y + size * 0.2),
        baseline: y,
    };

    let raw = RawDocument {
        pages: vec![Page {
            number: 1,
            rules: Vec::new(),
            width: 612.0,
            height: 792.0,
            runs: vec![
                mk("Deep Hierarchy Article", 150.0, 460.0, 60.0, 20.0, true),
                mk("Abstract—This inline abstract should become Block::Abstract directly.", 72.0, 500.0, 95.0, 10.0, false),
                mk("1 Top Section", 72.0, 220.0, 130.0, 16.0, true),
                mk("Body prose under section one with enough characters to establish ten point body size.", 72.0, 520.0, 152.0, 10.0, false),
                mk("1.1 Level Three", 72.0, 220.0, 180.0, 14.5, true),
                mk("More ten point body prose explaining level three content thoroughly for testing.", 72.0, 520.0, 202.0, 10.0, false),
                mk("1.1.1 Level Four", 72.0, 220.0, 230.0, 13.0, true),
                mk("More ten point body prose explaining level four content thoroughly for testing.", 72.0, 520.0, 252.0, 10.0, false),
                mk("1.1.1.1 Level Five", 72.0, 220.0, 280.0, 11.5, true),
                mk("More ten point body prose explaining level five content thoroughly for testing.", 72.0, 520.0, 302.0, 10.0, false),
                mk("1.1.1.1.1 Level Six", 72.0, 220.0, 330.0, 10.0, true),
                mk("More ten point body prose explaining level six content thoroughly for testing.", 72.0, 520.0, 352.0, 10.0, false),
                mk("1.1.1.1.1.1 Still Capped At Six", 72.0, 280.0, 380.0, 10.0, true),
                mk("Final ten point body prose with math x", 72.0, 240.0, 402.0, 10.0, false),
                mk("2", 240.5, 244.0, 398.0, 6.5, false), // math exponent x^2 (NOT footnote ref)
                mk(" and cited note", 244.5, 320.0, 402.0, 10.0, false),
                mk("2", 320.5, 324.0, 398.0, 6.5, false), // footnote ref [^2]
                mk(".", 324.5, 327.0, 402.0, 10.0, false),
                mk("References", 72.0, 180.0, 440.0, 16.0, true),
                mk("1. First numbered reference entry, 2021.", 72.0, 400.0, 462.0, 10.0, false),
                mk("2. Second numbered reference entry, 2022.", 72.0, 400.0, 476.0, 10.0, false),
                // Footnote 2 at bottom of page
                mk("2", 72.0, 76.0, 720.0, 6.0, false),
                mk(" Footnote two explanation at page bottom.", 77.0, 300.0, 722.0, 8.0, false),
            ],
        }],
        info: PdfInfo::default(),
    };

    let doc = analyze(&raw, &[], &LayoutOptions { source: "deep.pdf".into() });

    // Inline abstract stripped prefix
    let abs = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Abstract { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .expect("missing inline abstract");
    assert_eq!(abs, "This inline abstract should become Block::Abstract directly.");

    // All heading levels <= 6 and deepest is capped at 6
    let levels: Vec<(u8, String)> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level, spans } => Some((*level, spans_text(spans))),
            _ => None,
        })
        .collect();
    assert!(levels.iter().all(|(l, _)| (1..=6).contains(l)));
    assert!(levels.iter().any(|(l, t)| *l == 6 && t.contains("Still Capped At Six")));

    // Math exponent x^2 stayed superscript while `note` got [^2]
    let math_para = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { spans, .. } if spans_text(spans).contains("cited note") => Some(spans),
            _ => None,
        })
        .expect("missing math + footnote paragraph");
    assert!(math_para.iter().any(|s| s.superscript && s.text == "2"));
    assert!(spans_text(math_para).contains("cited note[^2]."));

    // Numbered references split into 2 Reference blocks
    let refs: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Reference { spans } => Some(spans_text(spans)),
            _ => None,
        })
        .collect();
    assert_eq!(refs.len(), 2, "expected 2 numbered references, got {refs:?}");
}

