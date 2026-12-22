//! Layout analysis: raw runs + figures -> structured [`Document`].
//!
//! Pipeline:
//! 1. Drop text runs inside figure bboxes and figure `caption_bbox`es ([`figures`]).
//! 2. Detect EN vs. PT ([`lang`]) and take tables out of the text ([`tables`]).
//! 3. Remove repeated running headers/footers and page numbers ([`cleanup`]), and
//!    estimate body font size ([`headings`]).
//! 4. Detect 1/2/3-column layouts and full-width bands per page ([`columns`]),
//!    grouping runs into visual lines with superscript/subscript detection ([`lines`]).
//! 5. Group lines into blocks, classify alignment, and detect preformatted blocks ([`blocks`]).
//! 6. Rank heading levels 1..=6 ([`headings`]).
//! 7. Recognize Abstract, Keywords, References, Footnotes (+ inline `[^n]` refs),
//!    Lists, and merge lines with EN/PT de-hyphenation ([`sections`], [`hyphenation`]).
//! 8. Interleave figures and tables in reading order ([`figures`]) and append footnotes.
//! 9. Extract document metadata ([`meta`]).

pub mod blocks;
pub mod cleanup;
pub mod columns;
pub mod figures;
pub mod headings;
pub mod hyphenation;
pub mod lang;
pub mod lines;
pub mod meta;
pub mod sections;
pub mod tables;

use crate::model::{Block, Document, Figure, Meta, RawDocument};

/// Tunable thresholds. Defaults must work on the committed fixtures.
#[derive(Debug, Clone, Default)]
pub struct LayoutOptions {
    /// Source file name, copied into `Meta::source`.
    pub source: String,
}

/// Build the structured document. Must never panic on odd input; degrades to
/// plain paragraphs instead.
pub fn analyze(raw: &RawDocument, figures: &[Figure], opts: &LayoutOptions) -> Document {
    if raw.pages.is_empty() {
        let mut sorted_figs = figures.to_vec();
        sorted_figs.sort_by(|a, b| a.page.cmp(&b.page).then_with(|| a.bbox.y0.total_cmp(&b.bbox.y0)));
        return Document {
            meta: Meta {
                title: raw.info.title.clone(),
                source: opts.source.clone(),
                ..Default::default()
            },
            blocks: sorted_figs.into_iter().map(Block::Figure).collect(),
        };
    }

    // 1. Filter out runs inside figure bboxes and caption bboxes.
    let runs_no_figs = figures::filter_runs_outside_figures(&raw.pages, figures);

    let doc_lang = lang::detect(&collect_text_sample(&runs_no_figs));

    // 2. Take ruled tables out of the text, before anything can mistake their
    //    rows for running headers, columns or headings.
    let vocabulary = tables::Vocabulary::new(raw.pages.iter().flat_map(|p| &p.runs));
    let mut found_tables: Vec<tables::FoundTable> = Vec::new();
    let mut runs_no_tables = Vec::with_capacity(runs_no_figs.len());
    let page_rules = tables::without_page_rules(&raw.pages);
    for ((page, rules), runs) in raw.pages.iter().zip(&page_rules).zip(runs_no_figs) {
        let boxes: Vec<_> =
            figures.iter().filter(|f| f.page == page.number).map(|f| f.bbox).collect();
        let (found, rest) = tables::extract_ruled(page.number, rules, runs, &boxes, doc_lang, &vocabulary);
        found_tables.extend(found);
        runs_no_tables.push(rest);
    }

    // 3. Remove running headers, running footers, and standalone page numbers,
    //    and detect the body font size.
    let cleaned_runs = cleanup::remove_headers_footers(&raw.pages, &runs_no_tables);
    let body_size = headings::detect_body_size(&cleaned_runs);

    // 4. Per-page column detection & line grouping in reading order.
    //    Tables without rules leave the page here.
    let mut page_layouts: Vec<columns::PageLayout> = Vec::with_capacity(raw.pages.len());
    for (page, runs) in raw.pages.iter().zip(cleaned_runs) {
        let (found, layout) = tables::layout_without_unruled(page, runs, doc_lang, &vocabulary);
        found_tables.extend(found);
        page_layouts.push(layout);
    }

    // 5. Group lines into blocks with alignment and preformatted classification.
    let raw_blocks = blocks::group_pages_into_blocks(&page_layouts, body_size, doc_lang);

    // 6. Classify title (level 1) and section headings (levels 2..=6).
    let heading_map = headings::classify_headings(&raw_blocks, body_size);

    // 7. Build semantic blocks (Abstract, References, Footnotes, Lists, Paragraphs)
    //    and extract keywords + wire inline footnote markers `[^n]`.
    let section_out = sections::build_blocks(&raw_blocks, &heading_map, figures, doc_lang);

    // 8. Interleave figures and tables in reading order, then append footnote
    //    definitions.
    let mut floats: Vec<_> =
        figures.iter().map(|f| (f.page, f.bbox, Block::Figure(f.clone()))).collect();
    floats.extend(found_tables.into_iter().map(|t| (t.page, t.bbox, t.block)));
    let mut final_blocks =
        figures::insert_floats(section_out.anchored_blocks, floats, &page_layouts);
    final_blocks.extend(section_out.footnotes);

    // 9. Assemble document metadata.
    let doc_meta = meta::extract_meta(
        raw,
        &raw_blocks,
        &heading_map,
        section_out.first_section_idx,
        section_out.keywords,
        doc_lang,
        &opts.source,
    );

    Document {
        meta: doc_meta,
        blocks: final_blocks,
    }
}

fn collect_text_sample(page_runs: &[Vec<crate::model::TextRun>]) -> String {
    let mut out = String::new();
    for runs in page_runs {
        for r in runs {
            out.push_str(&r.text);
            out.push(' ');
            if out.len() > 20_000 {
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Page, PdfInfo, Rect, TextRun};

    #[test]
    fn empty_document_never_panics() {
        let raw = RawDocument {
            pages: vec![],
            info: PdfInfo::default(),
        };
        let doc = analyze(&raw, &[], &LayoutOptions { source: "empty.pdf".into() });
        assert_eq!(doc.meta.pages, 0);
        assert_eq!(doc.meta.source, "empty.pdf");
        assert!(doc.blocks.is_empty());
    }

    #[test]
    fn malformed_nan_and_zero_size_runs_never_panic() {
        let raw = RawDocument {
            pages: vec![Page {
                number: 1,
                width: 0.0,
                height: -10.0,
                rules: Vec::new(),
                runs: vec![
                    TextRun {
                        text: "bad".into(),
                        font: "".into(),
                        size: f32::NAN,
                        bold: false,
                        italic: false,
                        monospace: false,
                        breaks: Vec::new(),
                        color: 0,
                        bbox: Rect::new(f32::NAN, 0.0, 10.0, 10.0),
                        baseline: f32::INFINITY,
                    },
                    TextRun {
                        text: "ok".into(),
                        font: "Times".into(),
                        size: 10.0,
                        bold: false,
                        italic: false,
                        monospace: false,
                        breaks: Vec::new(),
                        color: 0,
                        bbox: Rect::new(10.0, 10.0, 30.0, 20.0),
                        baseline: 18.0,
                    },
                ],
            }],
            info: PdfInfo::default(),
        };
        let doc = analyze(&raw, &[], &LayoutOptions::default());
        assert_eq!(doc.meta.pages, 1);
    }
}
