//! Words, visual lines and segments: the raw material of a table grid.

use crate::model::{Rect, TextRun};

use super::super::lines::is_finite_rect;

/// Gap between two words, in ems, that always separates two cells.
const CELL_GAP: f32 = 0.6;
/// Gap, in ems, that separates two numbers. Tight numeric columns are often
/// closer than `CELL_GAP`, but never as close as words (0.25 em).
const NUMBER_GAP: f32 = 0.3;

/// A piece of a run without spaces.
#[derive(Debug, Clone)]
pub struct Word {
    pub run: TextRun,
    /// Index of the run it comes from and byte offset inside it, to put the
    /// pieces of one run back together.
    pub source: (usize, usize),
    /// Baseline of the line it belongs to: a superscript has its host's.
    pub baseline: f32,
    /// Font size of the line it belongs to.
    pub size: f32,
}

impl Word {
    pub fn x0(&self) -> f32 {
        self.run.bbox.x0
    }
    pub fn x1(&self) -> f32 {
        self.run.bbox.x1
    }
    /// Vertical middle of the letters. Unlike the bounding box it is not
    /// misled by fonts with tall ascents, which often cross a table rule.
    pub fn y(&self) -> f32 {
        self.baseline - self.size * 0.3
    }
}

/// Split `runs` into words. Runs that cannot be placed are skipped: they stay
/// in the page's normal flow.
pub fn split_words(runs: &[TextRun]) -> Vec<Word> {
    let mut words = Vec::new();
    for (idx, run) in runs.iter().enumerate() {
        if !is_finite_rect(&run.bbox)
            || !run.baseline.is_finite()
            || !run.size.is_finite()
            || run.size <= 0.0
            || run.text.trim().is_empty()
        {
            continue;
        }
        let mut push = |start: usize, end: usize, x0: f32, x1: f32| {
            let mut piece = run.clone();
            piece.text = run.text[start..end].to_string();
            piece.bbox = Rect::new(x0, run.bbox.y0, x1, run.bbox.y1);
            piece.breaks = Vec::new();
            words.push(Word {
                run: piece,
                source: (idx, start),
                baseline: run.baseline,
                size: run.size,
            });
        };
        let (mut start, mut x0) = (0usize, run.bbox.x0);
        for b in &run.breaks {
            // Ignore anything inconsistent: the text then stays in one piece.
            let usable = b.at > start
                && run.text.as_bytes().get(b.at) == Some(&b' ')
                && b.at + 1 < run.text.len()
                && b.x0 >= x0
                && b.x1 >= b.x0
                && b.x1 <= run.bbox.x1;
            if usable {
                push(start, b.at, x0, b.x0);
                (start, x0) = (b.at + 1, b.x1);
            }
        }
        push(start, run.text.len(), x0, run.bbox.x1);
    }
    attach_scripts(&mut words);
    words
}

/// Give superscripts and subscripts the baseline and size of the word they
/// hang from, following chains such as the parts of `10^(2i/d_model)`.
fn attach_scripts(words: &mut [Word]) {
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by(|&a, &b| words[a].x0().total_cmp(&words[b].x0()));

    let mut widest = 0.0f32;
    let mut attached = vec![false; words.len()];
    for pos in 0..order.len() {
        let i = order[pos];
        let own = &words[i].run;
        let mut host: Option<(usize, f32)> = None;
        for &j in order[..pos].iter().rev() {
            let near = &words[j];
            if own.bbox.x0 - near.x0() > widest + near.size {
                break;
            }
            let gap = own.bbox.x0 - near.x1();
            if gap > near.size * 0.35 || gap < -near.size * 0.35 {
                continue;
            }
            // Measured from the host of `near`, if it is a script itself: a
            // superscript may follow a subscript (`x_i^2`).
            let rise = near.baseline - own.baseline;
            let is_script = own.size <= near.size * 0.85
                && rise.abs() >= near.size * 0.1
                && rise <= near.size * 0.85
                && -rise <= near.size * 0.5;
            let continues_script = attached[j]
                && (own.size - near.run.size).abs() <= 0.5
                && (near.run.baseline - own.baseline).abs() <= near.run.size * 0.15;
            if (is_script || continues_script) && host.is_none_or(|(_, g)| gap.abs() < g) {
                host = Some((j, gap.abs()));
            }
        }
        widest = widest.max(own.bbox.width());
        if let Some((j, _)) = host {
            (words[i].baseline, words[i].size) = (words[j].baseline, words[j].size);
            attached[i] = true;
        }
    }
}

/// Join glyphs that are only separate because they are on top of each other:
/// the letters of a text set sideways, and three dots that draw a `⋮`. As they
/// are, each would be a row.
///
/// The first of them becomes the whole. For every word the result says which
/// one it is now part of, if any.
pub fn join_stacked(words: &mut [Word]) -> Vec<Option<usize>> {
    let mut part_of = vec![None; words.len()];
    let mut order: Vec<usize> =
        (0..words.len()).filter(|&w| words[w].run.text.chars().count() <= 2).collect();
    // Letters set sideways share their horizontal extent: the font's height.
    let key = |w: &Word| ((w.x0() * 2.0).round() as i32, (w.x1() * 2.0).round() as i32);
    order.sort_by(|&a, &b| {
        let (a, b) = (&words[a], &words[b]);
        key(a).cmp(&key(b)).then(a.run.bbox.y0.total_cmp(&b.run.bbox.y0))
    });

    let mut start = 0;
    while start < order.len() {
        let mut end = start + 1;
        while end < order.len() && {
            let (above, below) = (&words[order[end - 1]], &words[order[end]]);
            let step = below.run.bbox.y0 - above.run.bbox.y0;
            // Closer than any two lines of text can be.
            key(above) == key(below) && step > 0.0 && step <= below.size * 0.85
        } {
            end += 1;
        }
        let group = &order[start..end];
        let dots = group.len() == 3 && group.iter().all(|&w| words[w].run.text == ".");
        let letters =
            group.iter().filter(|&&w| words[w].run.text.chars().all(char::is_alphabetic)).count();
        if dots || (group.len() >= 4 && letters * 2 > group.len()) {
            join_group(words, group, dots, &mut part_of);
        }
        start = end;
    }
    part_of
}

fn join_group(words: &mut [Word], group: &[usize], dots: bool, part_of: &mut [Option<usize>]) {
    let bbox = group.iter().map(|&w| words[w].run.bbox).reduce(|a, b| a.union(&b));
    let Some(bbox) = bbox else { return };
    // The content stream has the letters in reading order.
    let mut reading = group.to_vec();
    reading.sort_by_key(|&w| words[w].source);
    let mut text = String::new();
    for (i, &w) in reading.iter().enumerate() {
        if i > 0 {
            let (a, b) = (&words[reading[i - 1]].run.bbox, &words[w].run.bbox);
            let gap = (b.y0 - a.y1).max(a.y0 - b.y1);
            if gap > words[w].size * 0.15 {
                text.push(' ');
            }
        }
        text.push_str(&words[w].run.text);
    }
    let whole = reading[0];
    for &w in &reading[1..] {
        part_of[w] = Some(whole);
    }
    let word = &mut words[whole];
    word.run.text = if dots { "⋮".to_string() } else { text };
    word.run.bbox = bbox;
    // In the middle of the rows it stands beside.
    word.baseline = (bbox.y0 + bbox.y1) * 0.5 + word.size * 0.3;
    word.run.baseline = word.baseline;
}

/// Words that sit next to each other on one line, all in the same cell.
#[derive(Debug, Clone)]
pub struct Segment {
    pub words: Vec<usize>,
    pub x0: f32,
    pub x1: f32,
}

impl Segment {
    pub fn new(words: Vec<usize>, all: &[Word]) -> Self {
        let x0 = words.iter().map(|&w| all[w].x0()).fold(f32::INFINITY, f32::min);
        let x1 = words.iter().map(|&w| all[w].x1()).fold(f32::NEG_INFINITY, f32::max);
        Self { words, x0, x1 }
    }
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn center(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }
    pub fn text(&self, all: &[Word]) -> String {
        let mut out = String::new();
        for (i, &w) in self.words.iter().enumerate() {
            if i > 0 && all[w].x0() - all[self.words[i - 1]].x1() > all[w].size * 0.12 {
                out.push(' ');
            }
            out.push_str(&all[w].run.text);
        }
        out
    }
}

/// One visual line, already cut into segments.
#[derive(Debug, Clone)]
pub struct TableLine {
    pub baseline: f32,
    pub size: f32,
    pub y: f32,
    pub segments: Vec<Segment>,
}

/// Group `members` (indices into `all`) into lines, top to bottom, and cut each
/// line where a cell ends: at a vertical rule or a wide enough gap.
pub fn build_lines(all: &[Word], members: &[usize], vertical_rules: &[Rect]) -> Vec<TableLine> {
    let mut order = members.to_vec();
    order.sort_by(|&a, &b| all[a].baseline.total_cmp(&all[b].baseline));

    let mut groups: Vec<Vec<usize>> = Vec::new();
    for w in order {
        if let Some(group) = groups.last_mut() {
            let first = &all[group[0]];
            if all[w].baseline - first.baseline <= (first.size * 0.22).max(1.5) {
                group.push(w);
                continue;
            }
        }
        groups.push(vec![w]);
    }

    let mut lines: Vec<TableLine> = groups
        .into_iter()
        .map(|mut group| {
            group.sort_by(|&a, &b| {
                all[a].x0().total_cmp(&all[b].x0()).then(all[a].source.cmp(&all[b].source))
            });
            let size = group.iter().map(|&w| all[w].size).fold(0.0, f32::max);
            let baseline = group.iter().map(|&w| all[w].baseline).sum::<f32>() / group.len() as f32;
            let y = baseline - size * 0.3;
            TableLine { baseline, size, y, segments: cut(all, &group, size, y, vertical_rules) }
        })
        .collect();
    join_justified(&mut lines, all);
    lines
}

fn cut(all: &[Word], sorted: &[usize], size: f32, y: f32, vertical_rules: &[Rect]) -> Vec<Segment> {
    // Glue what touches first, so `87.1` and its `±.0` are judged as one number.
    let mut tokens: Vec<(Vec<usize>, f32)> = Vec::new();
    for &w in sorted {
        match tokens.last_mut() {
            Some((token, end)) if all[w].x0() - *end <= size * 0.15 => {
                token.push(w);
                *end = end.max(all[w].x1());
            }
            _ => tokens.push((vec![w], all[w].x1())),
        }
    }

    let numeric: Vec<bool> = tokens
        .iter()
        .map(|(token, _)| is_number(&token.iter().map(|&w| all[w].run.text.as_str()).collect::<String>()))
        .collect();

    let mut segments: Vec<Vec<usize>> = Vec::new();
    let mut previous_end = f32::NEG_INFINITY;
    for (i, (token, end)) in tokens.into_iter().enumerate() {
        let start = all[token[0]].x0();
        let gap = start - previous_end;
        let new_cell = i == 0
            || gap >= size * CELL_GAP
            || (gap >= size * NUMBER_GAP && numeric[i] && numeric[i - 1])
            || rule_between(vertical_rules, previous_end, start, y);
        match segments.last_mut() {
            Some(segment) if !new_cell => segment.extend(token),
            _ => segments.push(token),
        }
        previous_end = previous_end.max(end);
    }
    segments.into_iter().map(|s| Segment::new(s, all)).collect()
}

/// Put back together the sentences stretched to the width of their column. All
/// their spaces are as wide, and the words are not under or over anything: the
/// labels of evenly spaced columns are, by the cells of the next lines.
fn join_justified(lines: &mut [TableLine], all: &[Word]) {
    let stretched: Vec<bool> = lines
        .iter()
        .map(|line| {
            let gaps = || line.segments.windows(2).map(|w| w[1].x0 - w[0].x1);
            let narrow = gaps().fold(f32::INFINITY, f32::min);
            let wide = gaps().fold(0.0, f32::max);
            let text: Vec<String> = line.segments.iter().map(|s| s.text(all)).collect();
            text.len() >= 4 && wide - narrow <= line.size * 0.25 && is_phrase(&text.join(" "))
        })
        .collect();
    for i in 0..lines.len() {
        if !stretched[i] {
            continue;
        }
        let near = |a: &Segment, b: &Segment| {
            (a.x0 - b.x0).abs() <= 1.5
                || (a.x1 - b.x1).abs() <= 1.5
                || (a.center() - b.center()).abs() <= 1.5
        };
        let around = lines[i.saturating_sub(2)..(i + 3).min(lines.len())].iter();
        let others: Vec<&Segment> = around
            .filter(|l| l.baseline != lines[i].baseline)
            .flat_map(|l| &l.segments)
            .collect();
        // Alone between two rules, nothing tells it from a row of labels.
        if others.is_empty() {
            continue;
        }
        // The ends of the line meet the sides of the column in any text.
        let inner = &lines[i].segments[1..lines[i].segments.len() - 1];
        let aligned = inner.iter().filter(|s| others.iter().any(|o| near(s, o))).count();
        if aligned * 2 < inner.len() {
            let words = lines[i].segments.iter().flat_map(|s| s.words.clone()).collect();
            lines[i].segments = vec![Segment::new(words, all)];
        }
    }
}

/// True if a vertical rule separates `x0` from `x1` at height `y`.
pub fn rule_between(vertical_rules: &[Rect], x0: f32, x1: f32, y: f32) -> bool {
    vertical_rules.iter().any(|r| {
        let x = (r.x0 + r.x1) * 0.5;
        x >= x0 - 1.0 && x <= x1 + 1.0 && r.y0 - 2.0 <= y && y <= r.y1 + 2.0
    })
}

/// At least five words, most of them made of letters.
pub fn is_phrase(text: &str) -> bool {
    let words = text.split_whitespace().count();
    let letters = |w: &&str| w.chars().filter(|c| c.is_alphabetic()).count() >= 2;
    words >= 5 && text.split_whitespace().filter(letters).count() * 2 > words
}

/// True for a value of a numeric column: digits with the usual signs and units,
/// or a dash standing for "no value".
pub fn is_number(token: &str) -> bool {
    let t = token.trim();
    if matches!(t, "-" | "–" | "—" | "−") {
        return true;
    }
    let digits = t.chars().filter(char::is_ascii_digit).count();
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    digits > 0
        && letters <= 1
        && !t.ends_with([',', ';', ':'])
        && t.chars().all(|c| {
            c.is_ascii_digit()
                || c.is_alphabetic()
                || matches!(
                    c,
                    '.' | ',' | '%' | '±' | '+' | '-' | '−' | '–' | '/' | '*' | '∗' | '†' | '‡' | '$' | '×' | '<' | '>'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WordBreak;

    fn run(text: &str, x0: f32, x1: f32, baseline: f32, size: f32) -> TextRun {
        TextRun {
            text: text.into(),
            font: "Times".into(),
            size,
            bold: false,
            italic: false,
            monospace: false,
            breaks: Vec::new(),
            color: 0,
            bbox: Rect::new(x0, baseline - size * 0.8, x1, baseline + size * 0.2),
            baseline,
        }
    }

    fn texts(line: &TableLine, words: &[Word]) -> Vec<String> {
        line.segments.iter().map(|s| s.text(words)).collect()
    }

    #[test]
    fn separates_tight_numbers_but_not_words() {
        let mut numbers = run("43.6 51.0", 100.0, 123.0, 50.0, 6.0);
        numbers.breaks = vec![WordBreak { at: 4, x0: 110.5, x1: 112.5 }];
        let mut label = run("Few shot", 40.0, 70.0, 50.0, 6.0);
        label.breaks = vec![WordBreak { at: 3, x0: 52.0, x1: 54.0 }];
        let words = split_words(&[numbers, label]);
        let lines = build_lines(&words, &[0, 1, 2, 3], &[]);
        assert_eq!(lines.len(), 1);
        assert_eq!(texts(&lines[0], &words), ["Few shot", "43.6", "51.0"]);
    }

    #[test]
    fn scripts_follow_their_host_line() {
        let words = split_words(&[
            run("10", 100.0, 110.0, 50.0, 10.0),
            run("20", 110.2, 117.0, 46.4, 7.0),
            run("87.1", 200.0, 218.0, 50.0, 10.0),
            run("±.2", 218.3, 229.0, 51.5, 7.0),
            run("next", 100.0, 120.0, 61.0, 10.0),
        ]);
        let lines = build_lines(&words, &[0, 1, 2, 3, 4], &[]);
        assert_eq!(lines.len(), 2);
        assert_eq!(texts(&lines[0], &words), ["1020", "87.1±.2"]);
    }

    #[test]
    fn a_vertical_rule_always_separates() {
        let words = split_words(&[
            run("4.7M", 100.0, 118.0, 50.0, 10.0),
            run("Yes", 120.0, 135.0, 50.0, 10.0),
        ]);
        let rule = Rect::new(118.8, 40.0, 119.2, 55.0);
        assert_eq!(build_lines(&words, &[0, 1], &[rule])[0].segments.len(), 2);
        assert_eq!(build_lines(&words, &[0, 1], &[])[0].segments.len(), 1);
    }

    #[test]
    fn inconsistent_breaks_are_ignored() {
        let mut odd = run("ação útil", 10.0, 60.0, 50.0, 10.0);
        odd.breaks = vec![
            WordBreak { at: 2, x0: 15.0, x1: 16.0 },
            WordBreak { at: 900, x0: 20.0, x1: 21.0 },
            WordBreak { at: 6, x0: f32::NAN, x1: 30.0 },
        ];
        let words = split_words(&[odd]);
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].run.text, "ação útil");
    }

    #[test]
    fn joins_sideways_letters_and_vertical_dots() {
        // Rotated letters: as wide as the font is tall, one advance apart.
        let letter = |t: &str, y: f32| TextRun {
            bbox: Rect::new(80.0, y, 90.0, y + 5.0),
            baseline: y + 5.0,
            ..run(t, 80.0, 90.0, y, 10.0)
        };
        // Read from bottom to top, as a label turned to the left.
        let mut runs: Vec<TextRun> =
            ["X", "S", "u", "m"].iter().enumerate().map(|(i, t)| letter(t, 140.0 - i as f32 * 5.0)).collect();
        // A column of one digit numbers is not such a text.
        runs.extend((0..4).map(|i| run("1", 200.0, 205.0, 100.0 + i as f32 * 11.0, 10.0)));
        runs.extend((0..3).map(|i| run(".", 300.0, 302.5, 100.0 + i as f32 * 4.0, 10.0)));
        let mut words = split_words(&runs);
        let part_of = join_stacked(&mut words);
        let left: Vec<&str> = words
            .iter()
            .zip(&part_of)
            .filter(|(_, p)| p.is_none())
            .map(|(w, _)| w.run.text.as_str())
            .collect();
        assert_eq!(left, ["XSum", "1", "1", "1", "1", "⋮"]);
    }

    #[test]
    fn superscript_after_a_subscript_stays_on_the_line() {
        let words = split_words(&[
            run("IC", 100.0, 110.0, 50.0, 9.0),
            run("95%", 110.2, 120.0, 52.9, 5.0),
            run("b", 120.2, 123.0, 47.1, 5.0),
            run("next", 160.0, 180.0, 50.0, 9.0),
        ]);
        let lines = build_lines(&words, &[0, 1, 2, 3], &[]);
        assert_eq!(lines.len(), 1);
        assert_eq!(texts(&lines[0], &words), ["IC95%b", "next"]);
    }

    #[test]
    fn recognizes_numbers() {
        for n in ["87.1±.0", "1,000", "-", "175.0B", "5E-04", "100%", "52.0/28.0/44.5", "$12"] {
            assert!(is_number(n), "{n}");
        }
        for t in ["GPT-3", "[42,", "32,", "h", "", "2018)", "a"] {
            assert!(!is_number(t), "{t}");
        }
    }
}
