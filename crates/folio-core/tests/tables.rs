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

// --- Found by an independent review ----------------------------------------

/// Horizontal rules at `ys` and vertical ones at `xs`, as a full grid.
fn grid(xs: &[f32], ys: &[f32]) -> Vec<Rect> {
    let (left, right) = (xs[0], xs[xs.len() - 1]);
    let (top, bottom) = (ys[0], ys[ys.len() - 1]);
    let horizontal = ys.iter().map(|y| hline(left, right, *y));
    horizontal.chain(xs.iter().map(|x| vline(*x, top, bottom))).collect()
}

#[test]
fn rules_of_the_page_header_and_footer_do_not_make_a_table() {
    // References in a narrower column than the rules, with numbers apart.
    let mut runs = Vec::new();
    for i in 0..27 {
        let y = 76.0 + i as f32 * 24.0;
        runs.push(run(&format!("{}.", i + 1), 200.0, y, 9.0));
        runs.push(run("Author A, Author B. The title of a paper about some things.", 222.0, y, 9.0));
        runs.push(run("Journal of papers 2019; 28: 656 to 715.", 222.0, y + 11.0, 9.0));
    }
    let raw = page(runs, vec![hline(36.0, 576.0, 54.0), hline(36.0, 576.0, 744.0)]);
    assert!(tables(&raw).is_empty(), "{:?}", tables(&raw));
}

#[test]
fn text_below_a_table_does_not_hide_it() {
    let xs = [40.0, 200.0, 400.0];
    let mut runs = cells(&[&["Gene", "Total", "Age"], &["CTLD", "26", "17"], &["SPI", "7", "6"]], &xs, 100.0, 14.0);
    for i in 0..47 {
        runs.push(run("mature reproductives and also the expression levels of three genes", 200.0, 170.0 + i as f32 * 12.0, 10.0));
    }
    // The last rule is that of the page footer.
    let rules = [88.0, 104.0, 132.0, 744.0].map(|y| hline(36.0, 576.0, y)).to_vec();
    assert_eq!(tables(&page(runs, rules)), [[["Gene", "Total", "Age"], ["CTLD", "26", "17"], ["SPI", "7", "6"]]]);
}

#[test]
fn underlined_links_do_not_split_a_row() {
    let xs = [105.0, 265.0, 365.0];
    let mut runs = cells(&[&["Cipher", "Size", "Bits"]], &xs, 200.0, 12.0);
    runs.extend(cells(&[&["Whirlpool [46], Streebog [42],", "8", "64"], &["Kalyna [43]", "", ""]], &xs, 216.0, 11.0));
    runs.extend(cells(&[&["Kuznyechik", "16", "128"]], &xs, 244.0, 11.0));
    let mut rules = grid(&[100.0, 260.0, 360.0, 460.0], &[188.0, 205.0, 232.0, 250.0]);
    // Under `[46]`, right in the middle of the column.
    let x = 105.0 + width("Whirlpool ", 10.0);
    rules.push(Rect::new(x, 217.2, x + width("[46],", 10.0), 217.2));
    rules.push(Rect::new(x + 40.0, 217.2, x + 70.0, 217.2));
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Cipher", "Size", "Bits"],
            ["Whirlpool [46], Streebog [42], Kalyna [43]", "8", "64"],
            ["Kuznyechik", "16", "128"],
        ]]
    );
}

#[test]
fn title_between_two_rules_stays_out_of_the_table() {
    let xs = [50.0, 230.0, 330.0];
    let mut runs = vec![
        run("Tabela 2", 45.0, 80.0, 8.0),
        run("Prevalência de insegurança alimentar da população segundo cor e sexo.", 45.0, 100.0, 7.0),
    ];
    runs.extend(cells(&[&["Cor", "n", "%"], &["Homem", "678", "74,5"], &["Mulher", "846", "69,5"]], &xs, 124.0, 13.0));
    let rules = [84.0, 112.0, 128.0, 155.0].map(|y| hline(42.0, 420.0, y)).to_vec();
    let raw = page(runs, rules);
    assert_eq!(tables(&raw), [[["Cor", "n", "%"], ["Homem", "678", "74,5"], ["Mulher", "846", "69,5"]]]);
    assert!(blocks(&raw).iter().any(|b| matches!(b, Block::Paragraph { spans, .. } if text(spans).contains("Prevalência"))));
}

#[test]
fn merged_header_cells_are_seen_in_the_vertical_rules() {
    // Left aligned over three columns: nothing is centered.
    let xs = [105.0, 205.0, 245.0, 285.0, 325.0, 365.0, 405.0];
    let mut runs = cells(&[&["Criterion", "Humans", "", "", "Model"]], &xs, 200.0, 12.0);
    runs.extend(cells(
        &[&["", "M", "SD", "a", "M", "SD", "a"], &["Topic", "3.58", "1.30", "0.95", "4.24", "1.16", "0.94"]],
        &xs,
        216.0,
        16.0,
    ));
    let mut rules = [189.0, 221.0, 237.0].map(|y| hline(100.0, 440.0, y)).to_vec();
    rules.push(hline(200.0, 440.0, 205.0));
    rules.extend([100.0, 200.0, 320.0, 440.0].map(|x| vline(x, 189.0, 237.0)));
    rules.extend([240.0, 280.0, 360.0, 400.0].map(|x| vline(x, 205.0, 237.0)));
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Criterion", "Humans M", "Humans SD", "Humans a", "Model M", "Model SD", "Model a"],
            ["Topic", "3.58", "1.30", "0.95", "4.24", "1.16", "0.94"],
        ]]
    );
}

#[test]
fn a_wide_label_does_not_take_the_first_row_into_the_header() {
    let xs = [105.0, 205.0, 245.0, 285.0, 325.0];
    let rows: &[&[&str]] = &[
        &["Characteristic", "Human writers", "", "Model answers", ""],
        &["Diversity", "95.72", "23.50", "75.68", "12.89"],
        &["Depth", "5.72", "0.80", "6.18", "0.76"],
    ];
    let runs = cells(rows, &xs, 200.0, 16.0);
    let mut rules = [189.0, 205.0, 221.0, 237.0].map(|y| hline(100.0, 360.0, y)).to_vec();
    rules.extend([100.0, 200.0, 280.0, 360.0].map(|x| vline(x, 189.0, 237.0)));
    rules.extend([240.0, 320.0].map(|x| vline(x, 205.0, 237.0)));
    assert_eq!(tables(&page(runs, rules)), [rows]);
}

#[test]
fn repeated_labels_show_the_groups_of_a_header() {
    let xs = [100.0, 220.0, 250.0, 280.0, 340.0, 370.0, 400.0];
    // Neither label is centered over its three columns.
    let mut runs = vec![run("MUC", 256.0, 200.0, 10.0), run("CEAF", 374.0, 200.0, 10.0)];
    runs.extend(cells(
        &[&["", "P", "R", "F1", "P", "R", "F1"], &["BERT", "81.4", "79.5", "80.4", "72.2", "69.5", "70.8"], &["Ours", "84.9", "82.5", "83.7", "76.7", "74.2", "75.4"]],
        &xs,
        212.0,
        12.0,
    ));
    let rules = [188.0, 216.0, 240.0].map(|y| hline(95.0, 430.0, y)).to_vec();
    assert_eq!(tables(&page(runs, rules))[0][0], ["", "MUC P", "MUC R", "MUC F1", "CEAF P", "CEAF R", "CEAF F1"]);
}

#[test]
fn labels_that_look_like_a_caption_stay_in_the_header() {
    let xs = [105.0, 225.0, 325.0];
    let mut runs = cells(&[&["", "Figure 1a", "Figure 1b"], &["Test", "x", "x"], &["Shapiro", "0.371", "0.879"]], &xs, 200.0, 16.0);
    runs.push(run("Table 1: Normality tests.", 100.0, 180.0, 10.0));
    let rules = grid(&[100.0, 220.0, 320.0, 420.0], &[189.0, 221.0, 237.0]);
    assert_eq!(tables(&page(runs, rules)), [[["Test", "Figure 1a x", "Figure 1b x"], ["Shapiro", "0.371", "0.879"]]]);
}

#[test]
fn a_box_with_a_list_is_one_row() {
    let xs = [105.0, 235.0];
    let mut runs = cells(&[&["TEMAS", "CÓDIGOS"]], &xs, 200.0, 12.0);
    runs.extend(cells(&[&["Medo", "A vacina é experimental"], &["", "Reações adversas"], &["", "Falta de estudos"]], &xs, 217.0, 12.0));
    runs.extend(cells(&[&["Saúde", "Relatos positivos"], &["", "Confiança"]], &xs, 256.0, 12.0));
    let rules = grid(&[100.0, 230.0, 460.0], &[189.0, 205.0, 246.0, 274.0]);
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["TEMAS", "CÓDIGOS"],
            ["Medo", "A vacina é experimental Reações adversas Falta de estudos"],
            ["Saúde", "Relatos positivos Confiança"],
        ]]
    );
}

#[test]
fn algorithms_and_forms_are_not_tables() {
    let steps = ["repeat", "sample x from the data", "sample t from a range", "take a step on the loss", "until converged"];
    let mut algorithm = vec![run("Algorithm 1 Training", 110.0, 200.0, 10.0)];
    for (i, step) in steps.iter().enumerate() {
        let y = 216.0 + i as f32 * 12.0;
        algorithm.push(run(&format!("{}:", i + 1), 112.0, y, 10.0));
        algorithm.push(run(step, 130.0 + (i % 3) as f32 * 8.0, y, 10.0));
        algorithm.push(run("O(n)", 270.0, y, 10.0));
    }
    let rules = [189.0, 204.0, 270.0].map(|y| hline(108.0, 304.0, y)).to_vec();
    assert!(tables(&page(algorithm, rules)).is_empty());

    let form: &[&[&str]] = &[
        &["Full Name: ______________", "Date of Birth: __________"],
        &["Email: __________________", "Phone: __________________"],
        &["Signature: ______________", "Date: ___________________"],
    ];
    let runs = cells(form, &[60.0, 310.0], 200.0, 25.0);
    let rules = grid(&[50.0, 300.0, 550.0], &[185.0, 210.0, 235.0, 260.0]);
    assert!(tables(&page(runs, rules)).is_empty());
}

#[test]
fn an_uneven_last_rule_still_closes_the_table() {
    let xs = [85.0, 250.0, 400.0];
    let rows: &[&[&str]] = &[&["Faixa de rendimento", "Total", "Média"], &["Até 1", "1.807", "52"], &["De 1 a 2", "9.162", "676"], &["Mais", "63.430", "1.250"]];
    let mut runs = cells(&rows[..1], &xs, 200.0, 13.0);
    // The numbers end together, away from both edges of their labels.
    for (r, row) in rows[1..].iter().enumerate() {
        let y = 213.0 + r as f32 * 13.0;
        runs.push(run(row[0], 100.0, y, 10.0));
        for (c, end) in [(1, 300.0), (2, 460.0)] {
            runs.push(run(row[c], end - width(row[c], 10.0), y, 10.0));
        }
    }
    let rules = vec![hline(81.0, 514.0, 189.0), hline(81.0, 514.0, 204.0), hline(80.0, 506.0, 244.0)];
    assert_eq!(tables(&page(runs, rules)), [rows]);
}

#[test]
fn a_real_hyphen_survives_at_the_end_of_a_line() {
    let xs = [105.0, 225.0];
    let mut runs = prose(80.0, 3);
    runs.push(run("O cenário e a tabela base foram comparados com o ano anterior aqui", 72.0, 120.0, 10.0));
    runs.extend(cells(&[&["Faixa", "Valor"]], &xs, 200.0, 12.0));
    runs.extend(cells(&[&["Novo cenário-", "12"], &["base com desen-", ""], &["volvimento", ""]], &xs, 217.0, 12.0));
    runs.extend(cells(&[&["Outro", "15"]], &xs, 258.0, 12.0));
    let rules = grid(&[100.0, 220.0, 300.0], &[189.0, 205.0, 246.0, 263.0]);
    assert_eq!(
        tables(&page(runs, rules)),
        [[["Faixa", "Valor"], ["Novo cenário-base com desenvolvimento", "12"], ["Outro", "15"]]]
    );
}

#[test]
fn bold_goes_across_the_point_of_a_number() {
    let mut runs = cells(&[&["Model", "Accuracy"], &["A", "76.14"], &["B", ""]], &[100.0, 200.0], 200.0, 14.0);
    let bold = |text: &str, x: f32| TextRun { bold: true, ..run(text, x, 228.0, 10.0) };
    runs.push(bold("88", 200.0));
    runs.push(TextRun { font: "CMMI10".into(), ..run(".", 210.0, 228.0, 10.0) });
    runs.push(bold("55", 215.0));
    let rules = [188.0, 204.0, 233.0].map(|y| hline(95.0, 260.0, y)).to_vec();
    let found = blocks(&page(runs, rules));
    let table = found.iter().find_map(|b| match b {
        Block::Table { rows, .. } => Some(rows),
        _ => None,
    });
    let cell = &table.expect("table")[1][1];
    assert_eq!((cell.len(), cell[0].text.as_str(), cell[0].bold), (1, "88.55", true));
}

#[test]
fn a_long_full_grid_takes_linear_time() {
    let rows = 1500;
    let xs = [100.0, 200.0, 300.0];
    let mut runs = Vec::new();
    let mut ys = vec![10.0];
    for r in 0..rows {
        let y = 20.0 + r as f32 * 12.0;
        runs.extend(xs.iter().map(|x| run(&format!("{r}"), x + 5.0, y, 8.0)));
        ys.push(y + 4.0);
    }
    let mut raw = page(runs, grid(&[100.0, 200.0, 300.0, 400.0], &ys));
    raw.pages[0].height = rows as f32 * 12.0 + 60.0;
    let start = std::time::Instant::now();
    assert_eq!(tables(&raw)[0].len(), rows);
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

// --- Found by a second review ---------------------------------------------

/// A run of a given width, whatever its text: spaces stretch as in a justified line.
fn stretched(text: &str, x0: f32, x1: f32, baseline: f32, size: f32) -> TextRun {
    let scale = (x1 - x0) / width(text, 1.0);
    let mut run = run(text, x0, baseline, scale);
    run.size = size;
    run.bbox = Rect::new(x0, baseline - size * 0.8, x1, baseline + size * 0.3);
    run
}

#[test]
fn a_framed_note_does_not_close_what_is_above_it() {
    // A contract: a line under its title, a box for each party, and a note.
    let lines = [
        ("Pelo presente instrumento particular, as partes abaixo qualificadas celebram o presente contrato de prestação de serviços de", 51.1, 543.6, 116.0, 10.0),
        ("engenharia de software, regido pelas cláusulas seguintes:", 51.1, 278.8, 129.9, 10.0),
        ("CONTRATANTE", 57.4, 123.5, 154.9, 9.0),
        ("Instituto Meridional de Pesquisa", 57.4, 184.9, 167.3, 9.0),
        ("CNPJ: 23.456.789/0001-10", 57.4, 166.4, 179.7, 9.0),
        ("Rua XV de Novembro 410, Curitiba - PR", 57.4, 218.8, 192.1, 9.0),
        ("Representante: Dra. Renata Oliveira", 57.4, 202.9, 204.5, 9.0),
        ("CONTRATADA", 312.4, 373.1, 154.9, 9.0),
        ("Vértice Soluções Digitais Ltda.", 312.4, 434.5, 167.3, 9.0),
        ("CNPJ: 98.765.432/0001-55", 312.4, 421.5, 179.7, 9.0),
        ("Av. Borges de Medeiros 700, Porto Alegre - RS", 312.4, 500.1, 192.1, 9.0),
        ("Representante: Eng. Lucas Ferreira", 312.4, 455.5, 204.5, 9.0),
        ("Cláusula 1ª — Do Objeto", 51.1, 191.4, 246.6, 12.0),
        ("Constitui objeto deste contrato o desenvolvimento, documentação técnica e manutenção evolutiva da plataforma de", 51.1, 512.2, 268.6, 10.0),
        ("indexação documental utilizada pela CONTRATANTE.", 51.1, 273.6, 282.4, 10.0),
        ("CLÁUSULA DE SIGILO E LGPD: As partes comprometem-se a cumprir integralmente a Lei nº 13.709/2018 (Lei Geral de", 59.0, 529.5, 314.4, 9.5),
        ("Proteção de Dados Pessoais), vedado o compartilhamento de dados pessoais com terceiros sem autorização prévia por", 59.0, 507.0, 327.5, 9.5),
        ("escrito.", 59.0, 86.6, 340.6, 9.5),
    ];
    let runs = lines.map(|(text, x0, x1, y, size)| stretched(text, x0, x1, y, size)).to_vec();
    let mut rules = vec![hline(51.0, 544.2, 97.8)];
    rules.extend(grid(&[51.0, 289.1], &[139.9, 215.1]));
    rules.extend(grid(&[306.1, 544.3], &[139.9, 215.1]));
    rules.extend(grid(&[51.4, 543.9], &[298.1, 350.5]));
    let raw = page(runs, rules);
    assert!(tables(&raw).is_empty(), "{:?}", tables(&raw));
}

#[test]
fn the_line_over_the_page_footer_does_not_close_a_table() {
    let xs = [90.0, 250.0, 400.0];
    let rows: &[&[&str]] = &[&["Variável", "Fonte", "Média"], &["Renda", "IBGE", "252"], &["Idosos", "IPEA", "11"]];
    let mut pages = Vec::new();
    for number in 1..=4 {
        let mut runs: Vec<TextRun> = Vec::new();
        for (i, words) in [("5.", "Resultados"), ("5.1", "Eficiência do gasto público")].iter().enumerate() {
            let y = 431.0 + i as f32 * 23.0;
            runs.extend([run(words.0, 85.0, y, 13.0), run(words.1, 120.0, y, 13.0)]);
        }
        for i in 0..15 {
            let y = 475.0 + i as f32 * 19.5;
            if i % 5 == 2 {
                // Spaces of a justified line, as wide as those between cells.
                runs.push(stretched("Observa-se que os índices de", 85.0, 250.0, y, 13.0));
                runs.push(stretched("eficiência foram obtidos por meio do método", 259.0, 510.0, y, 13.0));
            } else {
                runs.push(stretched("dependência espacial da eficiência na alocação dos recursos públicos em saúde", 85.0, 510.0, y, 13.0));
            }
        }
        runs.push(run("Revista de Economia 2022", 85.0, 803.0, 11.0));
        // Nearly as wide as the table of the second page.
        let mut rules = vec![hline(85.0, 509.1, 789.7)];
        if number == 2 {
            runs.extend(cells(rows, &xs, 350.0, 14.0));
            rules.extend([338.0, 354.0, 383.0].map(|y| hline(85.1, 521.1, y)));
        }
        pages.push(Page { number, width: 595.0, height: 842.0, runs, rules });
    }
    // Nor in a document of one page, where nothing repeats.
    let alone = Page { number: 1, ..pages[1].clone() };
    assert_eq!(tables(&RawDocument { pages, info: PdfInfo::default() }), [rows]);
    assert_eq!(tables(&RawDocument { pages: vec![alone], info: PdfInfo::default() }), [rows]);
}

#[test]
fn lines_of_a_row_are_closer_than_rows() {
    let xs = [307.0, 440.0, 500.0];
    // Neither `Cuidados` nor `Intermediários` fills its column.
    let mut runs = cells(&[&["Dependência de Cuidados", "SCP", "Horas"]], &xs, 100.0, 12.0);
    for (y, label, rest, a, b) in [
        (120.0, "Cuidados Mínimos", "", "22,67", "90,68"),
        (134.0, "Cuidados", "Intermediários", "11,1", "66,6"),
        (156.0, "Cuidados", "Intensivos", "0,53", "9,54"),
        (178.0, "Total", "", "34,3", "166,8"),
    ] {
        runs.extend(cells(&[&[label, a, b]], &xs, y, 12.0));
        if !rest.is_empty() {
            runs.push(run(rest, xs[0], y + 8.5, 7.5));
        }
    }
    let rules = [88.0, 105.0, 184.0].map(|y| hline(304.0, 552.0, y)).to_vec();
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Dependência de Cuidados", "SCP", "Horas"],
            ["Cuidados Mínimos", "22,67", "90,68"],
            ["Cuidados Intermediários", "11,1", "66,6"],
            ["Cuidados Intensivos", "0,53", "9,54"],
            ["Total", "34,3", "166,8"],
        ]]
    );
}

#[test]
fn a_line_as_near_to_the_next_row_does_not_join_the_one_above() {
    // The label and values of the second row are centered beside its three lines.
    let xs = [100.0, 180.0, 300.0];
    let mut runs = cells(&[&["Task", "Languages", "Score"], &["XSum", "en", "14.5"]], &xs, 100.0, 16.0);
    runs.push(run("ar, ja, ko, ru,", 180.0, 126.0, 10.0));
    runs.extend(cells(&[&["XLSum", "in, sw, ko, ru,", "12.7"]], &xs, 136.0, 12.0));
    runs.push(run("te, th, tr", 180.0, 146.0, 10.0));
    runs.extend(cells(&[&["Wiki", "en", "9.1"], &["WMT", "de", "8.8"]], &xs, 162.0, 16.0));
    let rules = [88.0, 105.0, 184.0].map(|y| hline(95.0, 340.0, y)).to_vec();
    let found = tables(&page(runs, rules));
    let first = found[0].iter().find(|r| r[0] == "XSum").expect("row");
    assert_eq!(first, &["XSum", "en", "14.5"]);
}

#[test]
fn a_rule_under_every_row_joins_its_wrapped_cells() {
    // Labels and years are centered beside the lines of the other cells.
    let xs = [60.0, 180.0, 240.0];
    let mut runs = cells(&[&["Work", "Year", "Attacks"]], &xs, 100.0, 12.0);
    let mut ys = vec![88.0, 105.0];
    let mut y = 118.0;
    for (work, year, lines) in [
        ("Alharbi", "2021", &["Scanning, flooding of the", "gateway, and theft of data"][..]),
        ("Popoola", "2020", &["Reconnaissance"][..]),
        ("Ferrag", "2022", &["Injection, malware that spreads", "over the network, and scanning", "of ports"][..]),
    ] {
        let middle = y + (lines.len() - 1) as f32 * 6.0;
        runs.extend(cells(&[&[work, year]], &xs, middle, 12.0));
        for line in lines {
            runs.push(run(line, xs[2], y, 10.0));
            y += 12.0;
        }
        ys.push(y - 7.0);
        y += 6.0;
    }
    let rules = ys.into_iter().map(|y| hline(55.0, 420.0, y)).collect();
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Work", "Year", "Attacks"],
            ["Alharbi", "2021", "Scanning, flooding of the gateway, and theft of data"],
            ["Popoola", "2020", "Reconnaissance"],
            ["Ferrag", "2022", "Injection, malware that spreads over the network, and scanning of ports"],
        ]]
    );
}

#[test]
fn a_title_alone_between_two_rules_goes_in_the_first_column() {
    let xs = [90.0, 200.0, 380.0];
    let mut runs = cells(&[&["Variável", "Descrição", "Média"]], &xs, 100.0, 12.0);
    let mut ys = vec![88.0, 105.0];
    let mut y = 117.0;
    for (title, rows) in [
        ("Economia", [["População", "Log da população", "9.57"], ["Densidade", "Por área", "89.8"]]),
        ("Demografia", [["Idosos", "Acima de 60 anos", "11.3"], ["Crianças", "Até 5 anos", "10.1"]]),
    ] {
        // Centered over the second column, not over the table.
        runs.push(run(title, 215.0, y, 10.0));
        ys.push(y + 4.0);
        for row in rows {
            y += 13.0;
            runs.extend(cells(&[&row[..]], &xs, y, 12.0));
        }
        ys.push(y + 4.0);
        y += 16.0;
    }
    let rules = ys.into_iter().map(|y| hline(85.0, 430.0, y)).collect();
    let found = tables(&page(runs, rules));
    assert_eq!(found[0][1], ["Economia", "", ""]);
    assert_eq!(found[0][4], ["Demografia", "", ""]);
    assert_eq!(found[0].len(), 7);
}

#[test]
fn a_merged_title_over_numbered_columns_is_repeated() {
    let xs = [105.0, 145.0, 185.0, 225.0];
    let rows: &[&[&str]] = &[&["1", "2", "3", "4"], &["D x B", "E x H", "D x A", "F x D"], &["H x F", "G x D", "J x E", "A x B"]];
    let mut runs = vec![run("Tabela 2: Exemplo de torneio compacto com dez times e muitas rodadas", 60.0, 186.0, 10.0)];
    runs.push(run("Rodadas", 105.0, 200.0, 10.0));
    runs.extend(cells(rows, &xs, 216.0, 16.0));
    // The top border almost touches the caption, which is wider.
    let mut rules = [188.0, 205.0, 221.0, 237.0, 253.0].map(|y| hline(100.0, 260.0, y)).to_vec();
    rules.extend([100.0, 260.0].map(|x| vline(x, 188.0, 253.0)));
    rules.extend([140.0, 180.0, 220.0].map(|x| vline(x, 205.0, 253.0)));
    let found = tables(&page(runs, rules));
    assert_eq!(found[0][0], ["Rodadas 1", "Rodadas 2", "Rodadas 3", "Rodadas 4"]);
    assert_eq!(found[0].len(), 3);
}

#[test]
fn an_empty_strip_does_not_split_a_table_in_two() {
    let xs = [105.0, 165.0, 205.0, 265.0, 305.0];
    let rows: &[&[&str]] =
        &[&["", "1", "2", "3", "4"], &["Inglesa", "A x B", "A x C", "D x A", "A x F"], &["Francesa", "A x B", "C x A", "E x A", "F x A"], &["Outra", "B x A", "C x A", "E x A", "F x A"]];
    let runs = cells(rows, &xs, 200.0, 16.0);
    let ys = [189.0, 205.0, 221.0, 237.0, 253.0];
    let mut rules = grid(&[100.0, 160.0, 200.0, 240.0], &ys);
    rules.extend(grid(&[260.0, 300.0, 340.0], &ys));
    assert_eq!(tables(&page(runs, rules)), [rows]);
}

#[test]
fn a_header_alone_between_two_rules_is_not_a_sentence() {
    // Evenly spaced labels, like the words of a justified line.
    let labels = ["Category", "precision", "recall", "score", "specificity", "support"];
    let mut runs = Vec::new();
    let mut xs = Vec::new();
    let mut x = 100.0;
    for label in labels {
        xs.push(x);
        runs.push(run(label, x, 200.0, 10.0));
        x += width(label, 10.0) + 9.0;
    }
    runs.extend(cells(&[&["Normal", "0.91", "0.92", "0.93", "0.94", "120"], &["Other", "0.81", "0.82", "0.83", "0.84", "130"]], &xs, 217.0, 13.0));
    let rules = [188.0, 205.0, 235.0].map(|y| hline(95.0, x, y)).to_vec();
    assert_eq!(tables(&page(runs, rules))[0][0], labels);
}

#[test]
fn a_soft_hyphen_joins_the_lines_of_a_cell() {
    let xs = [100.0, 220.0, 320.0];
    let mut runs = cells(&[&["Location", "Cases", "Per\u{AD}"]], &xs, 200.0, 12.0);
    runs.push(run("centage", 320.0, 211.0, 10.0));
    runs.extend(cells(&[&["Africa", "285", "161"], &["Asia", "648", "173"]], &xs, 228.0, 13.0));
    let rules = [188.0, 215.0, 245.0].map(|y| hline(95.0, 380.0, y)).to_vec();
    assert_eq!(
        tables(&page(runs, rules)),
        [[["Location", "Cases", "Percentage"], ["Africa", "285", "161"], ["Asia", "648", "173"]]]
    );
}

// --- Tables full of text ---------------------------------------------------

#[test]
fn a_closed_grid_can_hold_paragraphs() {
    let long = [
        "Demonstrar a situação financeira da empresa e",
        "sua capacidade de pagamento dos compromissos",
        "assumidos, seu equilíbrio e a necessidade de",
        "investimento em capital de giro.",
    ];
    let mut runs = prose(80.0, 4);
    runs.push(run("Índice", 130.0, 200.0, 10.0));
    runs.push(run("Função", 330.0, 200.0, 10.0));
    for (label, top) in [("Liquidez", 216.0), ("Rentabilidade", 268.0)] {
        runs.push(run(label, 105.0, top + 18.0, 10.0));
        runs.extend(long.iter().enumerate().map(|(i, l)| run(l, 225.0, top + i as f32 * 12.0, 10.0)));
    }
    let ys = [188.0, 205.0, 257.0, 309.0];
    // Open at both sides, as in many theses.
    let mut rules: Vec<Rect> = ys.map(|y| hline(100.0, 480.0, y)).to_vec();
    rules.push(vline(220.0, 188.0, 309.0));
    let text = long.join(" ");
    let expected = [["Índice", "Função"], ["Liquidez", &text], ["Rentabilidade", &text]];
    assert_eq!(tables(&page(runs.clone(), rules.clone())), [expected]);

    // Without the rules between the rows it is a text in two columns.
    let framed = vec![rules[0], rules[3], rules[4]];
    assert!(tables(&page(runs, framed)).is_empty());
}

#[test]
fn a_long_title_in_a_merged_cell_belongs_to_the_grid() {
    let title = ["Contexto dado pela autora: um professor deseja", "ensinar as propriedades da membrana para que os", "alunos compreendam como ela funciona."];
    let mut runs: Vec<TextRun> =
        title.iter().enumerate().map(|(i, l)| run(l, 130.0, 200.0 + i as f32 * 12.0, 10.0)).collect();
    for (r, label) in ["Cenário 1", "Cenário 2", "Cenário 3"].iter().enumerate() {
        let top = 242.0 + r as f32 * 40.0;
        runs.push(run(label, 105.0, top + 12.0, 10.0));
        for i in 0..3 {
            runs.push(run("Hoje vamos continuar a nossa aula sobre as células", 165.0, top + i as f32 * 12.0, 10.0));
        }
    }
    let mut rules: Vec<Rect> = [188.0, 230.0, 270.0, 310.0, 350.0].map(|y| hline(100.0, 480.0, y)).to_vec();
    rules.extend([vline(100.0, 188.0, 350.0), vline(480.0, 188.0, 350.0), vline(160.0, 230.0, 350.0)]);
    let found = tables(&page(runs, rules));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].len(), 4);
    assert_eq!(found[0][0], [title.join(" "), String::new()]);
    assert_eq!(found[0][3][0], "Cenário 3");
}

#[test]
fn the_hyphen_of_an_item_number_does_not_join_words() {
    let mut runs = Vec::new();
    for (r, label) in ["Introdução", "Desenvolvimento", "Referências"].iter().enumerate() {
        let top = 200.0 + r as f32 * 40.0;
        runs.push(run(&format!("{}-", r + 1), 110.0, top, 10.0));
        runs.push(run(label, 128.0, top, 10.0));
        for i in 0..3 {
            runs.push(run("apresentam-se os objetivos centrais da pesquisa", 245.0, top + i as f32 * 12.0, 10.0));
        }
    }
    let rules = grid(&[100.0, 240.0, 480.0], &[188.0, 228.0, 268.0, 308.0]);
    let found = tables(&page(runs, rules));
    let labels: Vec<&str> = found[0].iter().map(|row| row[0].as_str()).collect();
    assert_eq!(labels, ["1- Introdução", "2- Desenvolvimento", "3- Referências"]);
}

/// `text` centered at `x`, or ending there.
fn centered(text: &str, x: f32, baseline: f32) -> TextRun {
    run(text, x - width(text, 10.0) * 0.5, baseline, 10.0)
}
fn flush_right(text: &str, x: f32, baseline: f32) -> TextRun {
    run(text, x - width(text, 10.0), baseline, 10.0)
}

#[test]
fn a_header_with_lines_around_it_belongs_to_the_rows_below() {
    let mut runs = vec![centered("Categoria", 150.0, 206.0)];
    runs.extend([centered("Ciclo 2023", 280.0, 198.0), centered("Ciclo 2024", 440.0, 198.0)]);
    for (label, x) in [("Meta", 240.0), ("Realizado", 320.0), ("Meta", 400.0), ("Realizado", 480.0)] {
        runs.push(centered(label, x, 216.0));
    }
    for (r, label) in ["Rede urbana", "Coleta", "Tratamento"].iter().enumerate() {
        let y = 236.0 + r as f32 * 18.0;
        runs.push(run(label, 104.0, y, 10.0));
        for x in [276.0, 356.0, 436.0, 516.0] {
            runs.push(flush_right("420", x, y));
        }
    }
    let mut rules: Vec<Rect> = [186.0, 222.0, 240.0, 258.0, 276.0].map(|y| hline(100.0, 520.0, y)).to_vec();
    rules.push(hline(200.0, 520.0, 203.0));
    rules.extend([100.0, 200.0, 360.0, 520.0].map(|x| vline(x, 186.0, 222.0)));
    rules.extend([280.0, 440.0].map(|x| vline(x, 203.0, 222.0)));
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Categoria", "Ciclo 2023 Meta", "Ciclo 2023 Realizado", "Ciclo 2024 Meta", "Ciclo 2024 Realizado"],
            ["Rede urbana", "420", "420", "420", "420"],
            ["Coleta", "420", "420", "420", "420"],
            ["Tratamento", "420", "420", "420", "420"],
        ]]
    );
}

#[test]
fn rows_below_a_header_alone_between_rules_are_found() {
    let labels = [("Tier", 140.0), ("US", 220.0), ("EU", 300.0), ("SA", 380.0)];
    let mut runs: Vec<TextRun> = labels.iter().map(|(l, x)| centered(l, *x, 200.0)).collect();
    let rows = [["Hot", "4,820", "4,610", "3,940"], ["Standard", "2,150", "", "1,890"], ["Glacier", "185", "", ""]];
    for (r, row) in rows.iter().enumerate() {
        let y = 219.0 + r as f32 * 18.0;
        runs.push(run(row[0], 102.0, y, 10.0));
        for (value, x) in row[1..].iter().zip([258.0, 338.0, 418.0]) {
            if !value.is_empty() {
                runs.push(flush_right(value, x, y));
            }
        }
    }
    let after = prose(282.0, 3);
    runs.extend(after);
    let rules = vec![hline(100.0, 420.0, 188.0), hline(100.0, 420.0, 206.0)];
    let mut expected = vec![["Tier", "US", "EU", "SA"]];
    expected.extend(rows);
    assert_eq!(tables(&page(runs, rules)), [expected]);
}

#[test]
fn a_header_of_many_lines_still_shows_its_columns() {
    // The labels at the right come below the five lines of another one.
    let mut runs = vec![run("Ano", 104.0, 212.0, 10.0)];
    for (i, line) in ["PIB", "(índice:", "1995", "igual", "a 100)"].iter().enumerate() {
        runs.push(centered(line, 170.0, 196.0 + i as f32 * 8.0));
    }
    runs.push(centered("Décimos de rendimento", 282.5, 204.0));
    let xs = [225.0, 260.0, 295.0, 330.0];
    for (i, x) in xs.iter().enumerate() {
        runs.push(run(&format!("D{}", i + 1), *x, 230.0, 10.0));
    }
    for r in 0..4 {
        let y = 248.0 + r as f32 * 14.0;
        runs.push(run(&format!("201{r}"), 104.0, y, 10.0));
        runs.push(centered("169,2", 170.0, y));
        runs.extend(xs.iter().map(|x| run("286", *x, y, 10.0)));
    }
    let mut rules = [185.0, 235.0, 295.0].map(|y| hline(100.0, 360.0, y)).to_vec();
    rules.push(hline(210.0, 360.0, 218.0));
    rules.extend([135.0, 210.0].map(|x| vline(x, 185.0, 295.0)));
    let found = tables(&page(runs, rules));
    assert_eq!(found[0][0][2..], ["D1", "D2", "D3", "D4"].map(|d| format!("Décimos de rendimento {d}")));
    assert_eq!(found[0][1], ["2010", "169,2", "286", "286", "286", "286"]);
}

#[test]
fn a_value_and_its_error_around_a_row_are_one_cell() {
    let xs = [104.0, 220.0, 300.0, 380.0];
    let mut runs = cells(&[&["Variável", "Controle", "Tratado", "Diferença"]], &xs, 200.0, 14.0);
    for (r, name) in ["Nota", "Renda", "Urbana"].iter().enumerate() {
        let y = 220.0 + r as f32 * 26.0;
        // The last row is level with the value, not between value and error.
        let level = if r == 2 { y } else { y + 6.0 };
        for (text, x) in [*name, "230,4", "229,3"].iter().zip(xs) {
            runs.push(run(text, x, level, 10.0));
        }
        runs.push(run("1,1***", 380.0, y, 10.0));
        runs.push(run("(10,91)", 380.0, y + 12.0, 10.0));
    }
    let rules = [188.0, 205.0, 290.0].map(|y| hline(100.0, 430.0, y)).to_vec();
    let found = tables(&page(runs, rules));
    assert_eq!(found[0].len(), 4, "{found:?}");
    for (row, name) in found[0][1..].iter().zip(["Nota", "Renda", "Urbana"]) {
        assert_eq!(*row, [name, "230,4", "229,3", "1,1*** (10,91)"]);
    }
}

#[test]
fn labels_at_the_left_of_their_groups_share_one_rule() {
    let xs = [104.0, 220.0, 260.0, 300.0, 340.0];
    let mut runs = cells(&[&["Setor", "2023", "", "", "2024"]], &xs, 200.0, 14.0);
    runs.extend(cells(&[&["", "I", "II", "III", "I"]], &xs, 214.0, 14.0));
    for (r, name) in ["PIB", "Serviços", "Consumo"].iter().enumerate() {
        runs.extend(cells(&[&[*name, "1,2", "0,7", "0,1", "1,0"]], &xs, 232.0 + r as f32 * 14.0, 14.0));
    }
    let mut rules = [188.0, 219.0, 266.0].map(|y| hline(100.0, 370.0, y)).to_vec();
    rules.push(hline(215.0, 370.0, 203.5));
    let found = tables(&page(runs, rules));
    assert_eq!(found[0][0], ["Setor", "2023 I", "2023 II", "2023 III", "2024 I"]);
}

#[test]
fn values_between_the_two_lines_of_their_label_are_one_row() {
    let xs = [104.0, 260.0, 340.0];
    let mut runs = cells(&[&["Construct", "Alpha", "AVE"], &["Marketing", "0.774", "0.822"]], &xs, 200.0, 16.0);
    runs.push(run("Investment in digital", 104.0, 229.0, 10.0));
    runs.extend([run("0.612", 260.0, 235.0, 10.0), run("0.672", 340.0, 235.0, 10.0)]);
    runs.push(run("technology", 104.0, 241.0, 10.0));
    runs.extend(cells(&[&["Performance", "0.775", "0.599"]], &xs, 254.0, 16.0));
    let rules = [188.0, 205.0, 260.0].map(|y| hline(100.0, 380.0, y)).to_vec();
    assert_eq!(
        tables(&page(runs, rules)),
        [[
            ["Construct", "Alpha", "AVE"],
            ["Marketing", "0.774", "0.822"],
            ["Investment in digital technology", "0.612", "0.672"],
            ["Performance", "0.775", "0.599"],
        ]]
    );
}

#[test]
fn the_name_of_a_group_can_be_under_its_labels() {
    let xs = [104.0, 200.0, 250.0, 300.0, 350.0];
    let mut runs = cells(&[&["", "Mean", "Dev", "Mean", "Dev"]], &xs, 200.0, 14.0);
    runs.push(run("Region", 104.0, 207.0, 10.0));
    runs.extend([run("All", 225.0, 214.0, 10.0), run("Against life", 305.0, 214.0, 10.0)]);
    runs.extend(cells(&[&["North", "1.2", "0.7", "0.1", "1.0"], &["South", "1.3", "0.6", "0.2", "1.1"]], &xs, 232.0, 14.0));
    let mut rules = [188.0, 219.0, 252.0].map(|y| hline(100.0, 380.0, y)).to_vec();
    rules.push(hline(195.0, 380.0, 204.0));
    assert_eq!(
        tables(&page(runs, rules))[0][0],
        ["Region", "Mean All", "Dev All", "Mean Against life", "Dev Against life"]
    );
}

#[test]
fn a_merged_label_is_not_cut_at_the_gutter_below_it() {
    // "Contra a" ends where the first column does, "propriedade" starts with
    // the second: only the line between them, which stops, tells.
    let mut runs = vec![run("Contra a propriedade", 200.0, 214.0, 10.0)];
    let split = 200.0 + width("Contra a", 10.0);
    let xs = [104.0, split + 2.5];
    for (r, row) in [["Variável", "Desvio"], ["Norte", "0,123456789"], ["Sul", "0,223456789"], ["Leste", "0,323456789"]].iter().enumerate() {
        let y = if r == 0 { 200.0 } else { 216.0 + r as f32 * 14.0 };
        runs.push(run(row[0], xs[0], y, 10.0));
        runs.push(flush_right(if r == 0 { "Média" } else { "230,4" }, split, y));
        runs.push(run(row[1], xs[1], y, 10.0));
    }
    let mut rules = [188.0, 219.0, 264.0].map(|y| hline(100.0, 300.0, y)).to_vec();
    rules.push(hline(180.0, 300.0, 204.0));
    rules.extend([vline(180.0, 188.0, 264.0), vline(split + 1.2, 188.0, 204.0), vline(split + 1.2, 219.0, 264.0)]);
    let found = tables(&page(runs, rules));
    assert_eq!(found[0][1], ["Norte", "230,4", "0,123456789"]);
    assert!(found[0][0][1].contains("Contra a propriedade"), "{:?}", found[0][0]);
}

#[test]
fn sections_leaders_and_signatures_of_forms_are_not_tables() {
    let found = |rows: &[&[&str]], xs: &[f32], grid_xs: &[f32]| {
        let ys: Vec<f32> = (0..=rows.len()).map(|r| 187.0 + r as f32 * 20.0).collect();
        tables(&page(cells(rows, xs, 200.0, 20.0), grid(grid_xs, &ys)))
    };
    let two = (&[104.0, 180.0][..], &[100.0, 170.0, 480.0][..]);

    let outline: &[&[&str]] = &[
        &["Part V", "Certified Local Bank"],
        &["18", "I certify that the entity identified in Part I is a bank"],
        &["Part VI", "Certified Company"],
        &["19a", "I certify that the entity identified in Part I is a company"],
    ];
    assert!(found(outline, two.0, two.1).is_empty());
    // With a text for each part it is a table.
    let parts: &[&[&str]] = &[&["Part I", "Introduction"], &["Part II", "Methods"], &["Part III", "Results"]];
    assert_eq!(found(parts, two.0, two.1).len(), 1);

    let xs = [104.0, 240.0, 340.0];
    let frame = [100.0, 230.0, 330.0, 480.0];
    let signatures: &[&[&str]] = &[
        &["Your signature", "Date", "Your occupation"],
        &["Preparer signature", "Date", "Phone no."],
    ];
    assert!(found(signatures, &xs, &frame).is_empty());
    // One mention among values changes nothing.
    let genes: &[&[&str]] = &[&["Gene signature", "Cases", "Ratio"], &["Immune signature", "120", "1.4"], &["Stromal", "98", "1.1"]];
    assert_eq!(found(genes, &xs, &frame).len(), 1);

    let dots: &[&[&str]] = &[&[".", ".", ".", "."], &[".", ".", ".", "."], &[".", ".", ".", "."]];
    assert!(found(dots, &[424.0, 436.0, 448.0, 460.0], &[418.0, 475.0]).is_empty());
}

/// A line of group names, a rule under all of it, and the names of the columns.
fn stacked_header(groups: &[(&str, f32)]) -> RawDocument {
    let mut runs: Vec<TextRun> = groups.iter().map(|(t, x)| centered(t, *x, 112.0)).collect();
    for (label, x) in [("Risk", 100.0), ("Item", 180.0), ("2023", 260.0), ("2024", 340.0), ("Total", 420.0)] {
        runs.push(centered(label, x, 132.0));
    }
    for (i, name) in ["Loss", "Trust", "Fear"].iter().enumerate() {
        let y = 152.0 + 14.0 * i as f32;
        runs.push(centered(name, 100.0, y));
        for (c, x) in [180.0, 260.0, 340.0, 420.0].iter().enumerate() {
            runs.push(centered(&format!("{}.{}", i + 4, c + 1), *x, y));
        }
    }
    let rules = [100.0, 118.0, 138.0, 186.0].map(|y| hline(80.0, 440.0, y)).to_vec();
    page(runs, rules)
}

#[test]
fn group_names_above_a_full_rule_join_the_labels_below() {
    let raw = stacked_header(&[("IMA", 140.0), ("Effect", 340.0)]);
    let found = tables(&raw);
    assert_eq!(found[0][0], ["IMA Risk", "IMA Item", "Effect 2023", "Effect 2024", "Effect Total"]);
    assert_eq!(found[0].len(), 4);

    let found = tables(&stacked_header(&[("Weeks 1 to 26", 260.0)]));
    assert_eq!(found[0][0][0], "Weeks 1 to 26 Risk");
    assert_eq!(found[0][0][4], "Weeks 1 to 26 Total");
}

#[test]
fn names_off_the_center_of_the_columns_are_not_groups() {
    let found = tables(&stacked_header(&[("IMA", 100.0), ("Effect", 260.0)]));
    assert_ne!(found[0][0][0], "IMA Risk");
}

/// Rows between rules, below a header that has only a color of its own.
fn banded_table(header: Vec<TextRun>, mut rules: Vec<Rect>) -> RawDocument {
    let mut runs = header;
    for (i, name) in ["Dry matter", "Protein", "Fiber", "In vitro digestibility of the dry matter"].iter().enumerate() {
        let y = 140.0 + 15.0 * i as f32;
        runs.push(run(name, 84.0, y, 10.0));
        for (c, x) in [300.0, 360.0, 420.0].iter().enumerate() {
            runs.push(centered(&format!("{}{},{}b", c + 2, i, c), *x, y));
        }
        if i < 3 {
            rules.push(hline(80.0, 450.0, y + 4.0));
        }
    }
    page(runs, rules)
}

#[test]
fn a_header_with_only_a_rule_under_its_group_is_found() {
    let mut header = vec![centered("Age of cut (days)", 360.0, 108.0), run("Parameter", 84.0, 115.0, 10.0)];
    header.extend([("60", 300.0), ("90", 360.0), ("120", 420.0)].map(|(t, x)| centered(t, x, 124.0)));
    let found = tables(&banded_table(header, vec![hline(270.0, 450.0, 111.5)]));
    assert_eq!(
        found[0][0],
        ["Parameter", "Age of cut (days) 60", "Age of cut (days) 90", "Age of cut (days) 120"]
    );
    assert_eq!(found[0][1], ["Dry matter", "20,0b", "30,1b", "40,2b"]);
    assert_eq!(found[0][4][0], "In vitro digestibility of the dry matter");
}

#[test]
fn a_bold_header_does_not_take_the_first_row() {
    let labels = [("Parameter", 104.0), ("Corn", 300.0), ("Soy", 360.0), ("Urea", 420.0)];
    let header = labels.map(|(t, x)| TextRun { bold: true, ..centered(t, x, 124.0) }).to_vec();
    let found = tables(&banded_table(header, vec![hline(80.0, 450.0, 112.0)]));
    assert_eq!(found[0][0], ["Parameter", "Corn", "Soy", "Urea"]);
    assert_eq!(found[0][1], ["Dry matter", "20,0b", "30,1b", "40,2b"]);
}

#[test]
fn lists_and_phrases_in_a_framed_cell_are_one_row() {
    let cells = [
        ("Federalism", ["How are the relations", "of the levels in the", "process"], ["• Who makes the rules in terms", "of powers?", "• Who pays?"]),
        ("Territory", ["How are the regions", "part of the councils", "and forums"], ["• Is there a policy?", "• Are there any forums in the", "regions?"]),
    ];
    let mut runs = vec![run("Dimension", 84.0, 112.0, 10.0), run("Criteria", 184.0, 112.0, 10.0), run("Items", 314.0, 112.0, 10.0)];
    let mut y = 130.0;
    for (label, criteria, items) in cells {
        runs.push(run(label, 84.0, y, 10.0));
        for i in 0..3 {
            runs.push(run(criteria[i], 184.0, y + 12.0 * i as f32, 10.0));
            runs.push(run(items[i], 314.0, y + 12.0 * i as f32, 10.0));
        }
        y += 42.0;
    }
    let mut rules = [100.0, 118.0, 160.0, 202.0].map(|y| hline(80.0, 500.0, y)).to_vec();
    rules.extend([80.0, 180.0, 310.0, 500.0].map(|x| vline(x, 100.0, 202.0)));
    let found = tables(&page(runs, rules));
    assert_eq!(found[0].len(), 3, "{found:?}");
    assert_eq!(found[0][1][2], "• Who makes the rules in terms of powers? • Who pays?");
    assert_eq!(found[0][2][1], "How are the regions part of the councils and forums");
}

#[test]
fn queries_in_parentheses_are_rows_of_their_own() {
    let queries = [("Science Direct", "((vision) AND (images))"), ("Scopus", "((words) AND (tables))"), ("ACM Library", "((sound) OR (music) OR (speech) OR (noise))")];
    let mut runs = vec![run("Database", 84.0, 112.0, 10.0), run("Query", 214.0, 112.0, 10.0)];
    for (i, (name, query)) in queries.iter().enumerate() {
        runs.push(run(name, 84.0, 130.0 + 12.0 * i as f32, 10.0));
        runs.push(run(query, 214.0, 130.0 + 12.0 * i as f32, 10.0));
    }
    let mut rules = [100.0, 118.0, 160.0].map(|y| hline(80.0, 500.0, y)).to_vec();
    rules.extend([80.0, 210.0, 500.0].map(|x| vline(x, 100.0, 160.0)));
    let found = tables(&page(runs, rules));
    assert_eq!(found[0].len(), 4, "{found:?}");
}
