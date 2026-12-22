//! Table detection on synthetic pages: what must become a table, what must
//! not, and that no text is ever lost.

use folio_core::layout::{analyze, LayoutOptions};
use folio_core::model::{Align, Block, Page, PdfInfo, RawDocument, Rect, Span, TextRun, WordBreak};

/// Average glyph width of the made-up font, in ems.
const GLYPH: f32 = 0.5;
const SPACE: f32 = 0.25;

fn width(text: &str, size: f32) -> f32 {
    text.chars().map(|c| if c == ' ' { SPACE } else { GLYPH }).sum::<f32>() * size
}

fn run(text: &str, x0: f32, baseline: f32, size: f32) -> TextRun {
    let mut breaks = Vec::new();
    for (at, _) in text.match_indices(' ') {
        let x = x0 + width(&text[..at], size);
        breaks.push(WordBreak { at, x0: x, x1: x + SPACE * size });
    }
    TextRun {
        text: text.into(),
        font: "Times-Roman".into(),
        size,
        bold: false,
        italic: false,
        monospace: false,
        color: 0,
        bbox: Rect::new(x0, baseline - size * 0.8, x0 + width(text, size), baseline + size * 0.2),
        baseline,
        breaks,
    }
}

fn hline(x0: f32, x1: f32, y: f32) -> Rect {
    Rect::new(x0, y - 0.2, x1, y + 0.2)
}

fn vline(x: f32, y0: f32, y1: f32) -> Rect {
    Rect::new(x - 0.2, y0, x + 0.2, y1)
}

fn page(runs: Vec<TextRun>, rules: Vec<Rect>) -> RawDocument {
    let page = Page { number: 1, width: 612.0, height: 792.0, runs, rules };
    RawDocument { pages: vec![page], info: PdfInfo::default() }
}

fn blocks(raw: &RawDocument) -> Vec<Block> {
    analyze(raw, &[], &LayoutOptions::default()).blocks
}

fn text(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Header and rows of every table, as plain text.
fn tables(raw: &RawDocument) -> Vec<Vec<Vec<String>>> {
    let row = |cells: &Vec<Vec<Span>>| cells.iter().map(|c| text(c)).collect::<Vec<_>>();
    blocks(raw)
        .iter()
        .filter_map(|b| match b {
            Block::Table { header, rows, aligns } => {
                assert!(rows.iter().chain([header]).all(|r| r.len() == aligns.len()));
                Some(std::iter::once(header).chain(rows).map(row).collect())
            }
            _ => None,
        })
        .collect()
}

/// Every visible character of the document.
fn characters(blocks: &[Block]) -> Vec<char> {
    let mut out = String::new();
    let mut add = |spans: &[Span]| out.push_str(&text(spans));
    for block in blocks {
        match block {
            Block::Heading { spans, .. }
            | Block::Paragraph { spans, .. }
            | Block::Abstract { spans }
            | Block::Footnote { spans, .. }
            | Block::Reference { spans } => add(spans),
            Block::List { items, .. } => items.iter().for_each(|i| add(i)),
            Block::Table { header, rows, .. } => {
                header.iter().chain(rows.iter().flatten()).for_each(|c| add(c));
            }
            Block::Preformatted { text } => add(&[Span::plain(text.clone())]),
            Block::Figure(_) => {}
        }
    }
    out.chars().filter(|c| !c.is_whitespace()).collect()
}

const PROSE: &str = "Body prose that fills the whole line so that the page has an ordinary text body here";

fn prose(from: f32, lines: usize) -> Vec<TextRun> {
    (0..lines).map(|i| run(PROSE, 72.0, from + i as f32 * 12.0, 10.0)).collect()
}

/// Lay out `rows` with columns starting at `xs`, one line every `step` points.
fn cells(rows: &[&[&str]], xs: &[f32], top: f32, step: f32) -> Vec<TextRun> {
    let mut runs = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (cell, x) in row.iter().zip(xs) {
            if !cell.is_empty() {
                runs.push(run(cell, *x, top + r as f32 * step, 10.0));
            }
        }
    }
    runs
}

#[test]
fn booktabs_with_empty_cells_and_spanning_header() {
    let xs = [100.0, 220.0, 280.0, 360.0, 420.0];
    let mut runs = prose(80.0, 4);
    runs.push(run("BLEU", 243.0, 200.0, 10.0));
    runs.push(run("Cost", 383.0, 200.0, 10.0));
    let body: &[&[&str]] = &[
        &["Model", "DE", "FR", "DE", "FR"],
        &["ByteNet", "23.7", "", "", ""],
        &["GNMT", "24.6", "39.9", "2.3", "1.4"],
        &["Transformer", "", "41.8", "", "3.3"],
    ];
    runs.extend(cells(body, &xs, 214.0, 14.0));
    runs.extend(prose(320.0, 4));
    let rules = vec![
        hline(95.0, 450.0, 188.0),
        hline(215.0, 305.0, 203.5),
        hline(355.0, 445.0, 203.5),
        hline(95.0, 450.0, 218.0),
        hline(95.0, 450.0, 262.0),
    ];
    let raw = page(runs, rules);
    assert_eq!(
        tables(&raw),
        [[
            ["Model", "BLEU DE", "BLEU FR", "Cost DE", "Cost FR"],
            ["ByteNet", "23.7", "", "", ""],
            ["GNMT", "24.6", "39.9", "2.3", "1.4"],
            ["Transformer", "", "41.8", "", "3.3"],
        ]]
    );
    // Between the paragraphs, not at the end.
    let kinds: Vec<bool> = blocks(&raw).iter().map(|b| matches!(b, Block::Table { .. })).collect();
    assert_eq!(kinds, [false, true, false]);
}

#[test]
fn full_grid_with_wrapped_cells() {
    let mut runs = prose(80.0, 4);
    let xs = [105.0, 205.0, 405.0];
    runs.extend(cells(&[&["Etapa", "Descrição", "Prazo"]], &xs, 200.0, 14.0));
    runs.extend(cells(
        &[&["Coleta", "Entrevistas semiestruturadas com desen-", "3 meses"], &["", "volvedores de cinco instituições", ""]],
        &xs,
        220.0,
        12.0,
    ));
    // Centered beside the two lines of its row.
    runs.push(run("Análise", 105.0, 256.0, 10.0));
    runs.push(run("Codificação aberta das respostas e", 205.0, 250.0, 10.0));
    runs.push(run("revisão por pares", 205.0, 262.0, 10.0));
    runs.push(run("2 meses", 405.0, 256.0, 10.0));
    let mut rules: Vec<Rect> = [188.0, 206.0, 238.0, 268.0].map(|y| hline(100.0, 460.0, y)).to_vec();
    rules.extend([100.0, 200.0, 400.0, 460.0].map(|x| vline(x, 188.0, 268.0)));
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Etapa", "Descrição", "Prazo"],
            ["Coleta", "Entrevistas semiestruturadas com desenvolvedores de cinco instituições", "3 meses"],
            ["Análise", "Codificação aberta das respostas e revisão por pares", "2 meses"],
        ]]
    );
}

#[test]
fn row_label_beside_several_rows_goes_to_the_first() {
    let xs = [100.0, 200.0, 300.0];
    let mut runs = cells(&[&["", "h", "PPL"]], &xs, 200.0, 12.0);
    runs.extend(cells(&[&["", "1", "5.29"], &["", "4", "5.00"], &["", "16", "4.91"], &["", "32", "5.01"]], &xs, 214.0, 12.0));
    runs.push(run("(A)", 100.0, 232.0, 10.0));
    let rules = [188.0, 204.0, 254.0].map(|y| hline(95.0, 330.0, y)).to_vec();
    assert_eq!(
        tables(&page(runs, rules)),
        [[["", "h", "PPL"], ["(A)", "1", "5.29"], ["", "4", "5.00"], ["", "16", "4.91"], ["", "32", "5.01"]]]
    );
}

#[test]
fn framed_groups_of_rows_stay_separate_rows() {
    let xs = [105.0, 185.0, 265.0];
    let rows: &[&[&str]] = &[&["A", "B", "C"], &["conv3-64", "conv3-64", "conv3-64"], &["", "LRN", "conv3-64"], &["conv5", "conv5", "conv5"], &["conv6", "conv6", "conv6"]];
    let runs = cells(rows, &xs, 200.0, 12.0);
    let mut rules: Vec<Rect> = [189.0, 203.0, 227.0, 251.0].map(|y| hline(100.0, 340.0, y)).to_vec();
    rules.extend([100.0, 180.0, 260.0, 340.0].map(|x| vline(x, 189.0, 251.0)));
    assert_eq!(tables(&page(runs, rules)), [rows]);
}

#[test]
fn header_labels_a_word_space_apart_are_separate_cells() {
    let xs = [100.0, 200.0, 250.0, 300.0];
    let mut runs = vec![run("Model", 100.0, 200.0, 10.0)];
    // Centered over their numbers, and as close as two words.
    runs.push(run("HellaSwag WinoGrande", 187.5, 200.0, 10.0));
    runs.push(run("OBQA", 300.0, 200.0, 10.0));
    let body: &[&[&str]] = &[&["GPT", "78.9", "70.2", "57.6"], &["PaLM", "79.7", "77.0", "50.4"]];
    runs.extend(cells(body, &xs, 214.0, 12.0));
    let rules = [188.0, 204.0, 230.0].map(|y| hline(95.0, 330.0, y)).to_vec();
    assert_eq!(tables(&page(runs, rules))[0][0], ["Model", "HellaSwag", "WinoGrande", "OBQA"]);
}

#[test]
fn table_in_a_column_leaves_the_other_column_alone() {
    let mut runs = Vec::new();
    for i in 0..30 {
        let y = 80.0 + i as f32 * 12.0;
        if !(8..15).contains(&i) {
            runs.push(run("Left column prose with enough words in it", 54.0, y, 10.0));
        }
        runs.push(run("Right column prose with enough words in it", 318.0, y, 10.0));
    }
    runs.extend(cells(&[&["Layers", "plain", "ResNet"], &["18", "27.94", "27.88"], &["34", "28.54", "25.03"]], &[80.0, 150.0, 210.0], 190.0, 14.0));
    let rules = [178.0, 194.0, 223.0].map(|y| hline(75.0, 250.0, y)).to_vec();
    let raw = page(runs, rules);
    assert_eq!(tables(&raw), [[["Layers", "plain", "ResNet"], ["18", "27.94", "27.88"], ["34", "28.54", "25.03"]]]);
    for block in blocks(&raw) {
        if let Block::Paragraph { spans, .. } = block {
            let t = text(&spans);
            assert!(!(t.contains("Left") && t.contains("Right column") && t.find("Right") < t.rfind("Left")), "{t}");
        }
    }
}

#[test]
fn table_without_rules_needs_a_caption_or_numbers() {
    let xs = [100.0, 220.0, 320.0];
    let words: &[&[&str]] = &[&["Tool", "License", "Language"], &["Folio", "AGPL", "Rust"], &["Marker", "GPL", "Python"]];
    let mut runs = prose(80.0, 4);
    runs.extend(cells(words, &xs, 200.0, 13.0));
    assert!(tables(&page(runs.clone(), vec![])).is_empty());
    runs.push(run("Table 2: Tools and their licenses.", 100.0, 184.0, 10.0));
    let expected: Vec<Vec<String>> =
        words.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect();
    assert_eq!(tables(&page(runs, vec![])), [expected]);

    let numbers: &[&[&str]] = &[&["Model", "Acc", "F1"], &["A", "81.2", "79.0"], &["B", "83.5", "80.1"], &["C", "84.9", "82.2"]];
    let mut runs = prose(80.0, 4);
    runs.extend(cells(numbers, &xs, 200.0, 13.0));
    assert_eq!(tables(&page(runs, vec![])).len(), 1);
}

#[test]
fn numeric_columns_are_right_aligned_when_their_right_edges_match() {
    let mut runs = Vec::new();
    for (r, (name, value)) in [("Index", "Memory"), ("Flat", "3072"), ("IVF-PQ", "480"), ("HNSW", "41200")].iter().enumerate() {
        let y = 200.0 + r as f32 * 14.0;
        runs.push(run(name, 100.0, y, 10.0));
        runs.push(run(value, 300.0 - width(value, 10.0), y, 10.0));
    }
    let rules = [188.0, 204.0, 248.0].map(|y| hline(95.0, 305.0, y)).to_vec();
    let found = blocks(&page(runs, rules));
    assert!(found.iter().any(|b| matches!(b, Block::Table { aligns, .. } if aligns[..] == [Align::Left, Align::Right])));
}

#[test]
fn text_that_only_looks_like_a_table_stays_as_it_is() {
    let frame = |y0: f32, y1: f32| {
        vec![hline(72.0, 480.0, y0), hline(72.0, 480.0, y1), vline(72.0, y0, y1), vline(480.0, y0, y1)]
    };
    let mono = |text: &str, x: f32, y: f32| TextRun { monospace: true, ..run(text, x, y, 9.0) };

    let mut cases: Vec<(&str, RawDocument)> = Vec::new();
    cases.push(("prose between two rules", page(prose(200.0, 6), vec![hline(72.0, 480.0, 188.0), hline(72.0, 480.0, 265.0)])));
    cases.push(("framed text", page(prose(200.0, 5), frame(188.0, 254.0))));
    cases.push((
        "listing",
        page(
            vec![
                mono("def rate(x, y):", 80.0, 200.0),
                mono("a = 1       # first", 100.0, 211.0),
                mono("bb = 22     # second", 100.0, 222.0),
                mono("return a", 100.0, 233.0),
            ],
            frame(188.0, 240.0),
        ),
    ));
    // A page of two columns between the rules of its header and footer.
    let mut columns = Vec::new();
    for i in 0..40 {
        let y = 90.0 + i as f32 * 12.0;
        columns.push(run("Left column prose that goes on and on here", 72.0, y, 10.0));
        columns.push(run("Right column prose that goes on and on", 300.0, y, 10.0));
    }
    cases.push(("two columns", page(columns, vec![hline(72.0, 480.0, 76.0), hline(72.0, 480.0, 570.0)])));
    cases.push((
        "equations",
        page(
            vec![
                run("E = mc", 230.0, 200.0, 10.0),
                run("(1)", 460.0, 200.0, 10.0),
                run("F = ma", 230.0, 224.0, 10.0),
                run("(2)", 460.0, 224.0, 10.0),
            ],
            vec![],
        ),
    ));
    cases.push((
        "authors",
        page(
            cells(
                &[&["Ana Souza", "Bruno Lima", "Carla Dias"], &["USP", "UFMG", "Unicamp"], &["ana@usp.br", "bruno@ufmg.br", "carla@uni.br"]],
                &[90.0, 230.0, 370.0],
                120.0,
                12.0,
            ),
            vec![],
        ),
    ));
    let entry = |i: usize| format!("[{i}] A. Author and B. Author. A title of a paper. Journal, 20{i}, 1-{i}.");
    cases.push(("references", page((10..20).map(|i| run(&entry(i), 72.0, 100.0 + i as f32 * 12.0, 10.0)).collect(), vec![])));

    for (name, raw) in cases {
        assert!(tables(&raw).is_empty(), "{name}: {:?}", tables(&raw));
    }
}

/// Small deterministic generator, to avoid a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
    fn float(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * (self.next(10_000) as f32 / 10_000.0)
    }
}

#[test]
fn no_text_is_lost_and_nothing_panics() {
    let vocabulary = ["alpha", "12.5", "-", "Beta gamma", "3", "a|b", "99.1 88.2 77.3", "(x)", "ação", "Table 1:"];
    let mut found = 0;
    for seed in 1..400u64 {
        let mut rng = Rng(seed * 7919);
        let (mut runs, mut rules) = (Vec::new(), Vec::new());
        let columns = 1 + rng.next(7);
        let step = rng.float(9.0, 20.0);
        let x_step = rng.float(25.0, 90.0);
        for r in 0..1 + rng.next(12) {
            let y = 200.0 + r as f32 * step;
            for c in 0..columns {
                if rng.next(5) > 0 {
                    let jitter = rng.float(-6.0, 6.0) * rng.next(2) as f32;
                    let word = vocabulary[rng.next(vocabulary.len())];
                    let size = [10.0, 10.0, 10.0, 7.0][rng.next(4)];
                    runs.push(run(word, 80.0 + c as f32 * x_step + jitter, y + jitter * 0.3, size));
                }
            }
            if rng.next(3) == 0 {
                rules.push(hline(75.0, 80.0 + columns as f32 * x_step, y + 3.0));
            }
            if rng.next(6) == 0 {
                rules.push(hline(75.0 + x_step, 80.0 + x_step * 2.5, y + 3.0));
            }
        }
        for c in 0..columns {
            if rng.next(3) == 0 {
                rules.push(vline(76.0 + c as f32 * x_step, 190.0, 200.0 + rng.float(10.0, 200.0)));
            }
        }
        let count = |chars: &[char], c: char| chars.iter().filter(|x| **x == c).count();
        let expected: Vec<char> =
            runs.iter().flat_map(|r| r.text.chars()).filter(|c| !c.is_whitespace()).collect();
        let raw = page(runs, rules);
        found += tables(&raw).len();
        let actual = characters(&blocks(&raw));
        for &c in &expected {
            // Break hyphens and list markers are syntax. A header over several
            // columns is repeated on purpose, so there may be more text.
            if c != '-' {
                assert!(count(&actual, c) >= count(&expected, c), "seed {seed}: lost {c:?}");
            }
        }
    }
    assert!(found > 100, "the pages should exercise the detector: {found}");
}

#[test]
fn odd_rules_and_breaks_never_panic() {
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0e30, 0.0, 1.0e30, 200.0];
    let mut rng = Rng(42);
    for _ in 0..300 {
        let odd = |rng: &mut Rng| if rng.next(3) == 0 { bad[rng.next(bad.len())] } else { rng.float(0.0, 600.0) };
        let rules = (0..12).map(|_| Rect::new(odd(&mut rng), odd(&mut rng), odd(&mut rng), odd(&mut rng))).collect();
        let runs = (0..20)
            .map(|_| {
                let mut r = run("ação 1.5 x", odd(&mut rng), odd(&mut rng), 10.0);
                if rng.next(4) == 0 {
                    r.bbox = Rect::new(odd(&mut rng), odd(&mut rng), odd(&mut rng), odd(&mut rng));
                    r.size = odd(&mut rng);
                    r.breaks = vec![WordBreak { at: rng.next(20), x0: odd(&mut rng), x1: odd(&mut rng) }];
                }
                r
            })
            .collect();
        blocks(&page(runs, rules));
    }
}
