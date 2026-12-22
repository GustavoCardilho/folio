//! From the lines of a table region to a grid of cells.

use crate::model::{Align, Block, Lang, Rect, Span};

use super::super::blocks::merge_lines_to_spans;
use super::super::lines::{normalize_spans, push_merged_span, Line};
use super::vocabulary::Vocabulary;
use super::words::{is_number, is_phrase, rule_between, Segment, TableLine, Word};

/// Slack when comparing a rule with the table's width (points).
const RULE_SLACK: f32 = 4.0;
/// Largest distance between the middle of a cell and the middle of the columns
/// it is centered over (points).
const CENTER_TOLERANCE: f32 = 3.0;
const BULLETS: [char; 4] = ['•', '▪', '●', '◦'];

#[derive(Debug, Clone, Copy)]
struct Column {
    x0: f32,
    x1: f32,
}

impl Column {
    fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    fn center(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }
}

/// The text of one cell: one list of words per visual line.
type Cell = Vec<Vec<usize>>;
type Row = Vec<Cell>;

/// The index of a line, and its segments with the column each belongs to.
type PlacedLine<'l> = (usize, Vec<(usize, &'l Segment)>);

/// A segment and the columns it lies over.
struct Placed<'a> {
    segment: &'a Segment,
    first: usize,
    last: usize,
}

pub struct Grid<'a> {
    pub words: &'a [Word],
    pub bbox: Rect,
    pub lines: Vec<TableLine>,
    pub horizontal: Vec<Rect>,
    pub vertical: Vec<Rect>,
    columns: Vec<Column>,
    /// Heights of the rules across the whole table, top to bottom.
    full: Vec<f32>,
    group_titles: bool,
    /// Smallest distance between two lines of values.
    row_pitch: Option<f32>,
    /// Whether some row has a value and its error above and below its middle.
    straddled: bool,
}

impl Cells {
    fn remove_column(&mut self, c: usize) {
        self.header.remove(c);
        for row in &mut self.rows {
            row.remove(c);
        }
    }
}

/// What the rules across the table separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowStyle {
    /// Every row.
    Ruled,
    /// Groups of rows.
    Grouped,
    Unknown,
}

/// The finished grid before it is turned into a block.
pub struct Cells {
    header: Row,
    rows: Vec<Row>,
}

impl<'a> Grid<'a> {
    pub fn new(
        words: &'a [Word],
        bbox: Rect,
        lines: Vec<TableLine>,
        horizontal: Vec<Rect>,
        vertical: Vec<Rect>,
    ) -> Self {
        let mut grid = Self {
            words,
            bbox,
            lines,
            horizontal,
            vertical,
            columns: Vec::new(),
            full: Vec::new(),
            group_titles: false,
            row_pitch: None,
            straddled: false,
        };
        grid.full = grid.full_rules();
        let bands = grid.bands();
        let header = if bands.len() > 1 { bands[0].len() } else { 0 };
        grid.columns = find_columns(&grid.lines, header);
        if let Some(framed) = grid.framed_columns(header) {
            grid.columns = framed;
        }
        split_joined_cells(&mut grid.lines, &grid.columns, words, &grid.vertical);
        grid.group_titles = grid.has_group_titles();
        grid.row_pitch = grid.find_row_pitch();
        grid.straddled = (0..grid.lines.len()).any(|l| grid.is_straddled(l));
        grid
    }

    /// Columns of a table whose vertical rules divide it in three or more parts,
    /// or in two parts of plain text.
    ///
    /// Each part is studied on its own. Spaces inside it only are gutters if the
    /// header has labels on both sides: a framed cell can hold several numbers.
    fn framed_columns(&self, header_lines: usize) -> Option<Vec<Column>> {
        let mut sorted: Vec<&Rect> = self.vertical.iter().collect();
        sorted.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut lines: Vec<(f32, Vec<&Rect>)> = Vec::new();
        for r in sorted {
            let x = (r.x0 + r.x1) * 0.5;
            match lines.last_mut() {
                Some((last, pieces)) if x - *last <= 2.0 => pieces.push(r),
                _ => lines.push((x, vec![r])),
            }
        }
        let bbox = self.bbox;
        let frames: Vec<f32> = lines
            .into_iter()
            .filter(|(x, pieces)| {
                let covered = covered_height(pieces.iter().copied(), bbox.y0, bbox.y1);
                covered >= bbox.height() * 0.6 && *x > bbox.x0 + 3.0 && *x < bbox.x1 - 3.0
            })
            .map(|(x, _)| x)
            .collect();
        let halves_are_text = |x: f32| {
            let several = |l: &&TableLine| {
                let (left, right): (Vec<&Segment>, Vec<&Segment>) =
                    l.segments.iter().partition(|s| s.center() < x);
                // The number of an item is part of its text.
                [left, right].iter().any(|half| {
                    half.len() >= 3 || (half.len() == 2 && !is_item_number(&half[0].text(self.words)))
                })
            };
            self.full.len() >= 3 && self.lines.iter().filter(several).count() * 4 <= self.lines.len()
        };
        match frames[..] {
            [] => return None,
            [x] if !halves_are_text(x) => return None,
            _ => {}
        }

        // The second band counts too: the first may hold only a spanning title.
        // A rule ends the first one, however many lines its labels wrap into.
        let bands = self.bands();
        let ruled = if bands.len() > 1 { bands[0].len() } else { 0 };
        let header: Vec<usize> = bands.into_iter().take(2).flatten().take(ruled.max(4)).collect();
        let mut columns = Vec::new();
        for f in 0..=frames.len() {
            let x0 = if f == 0 { bbox.x0 - 5.0 } else { frames[f - 1] };
            let x1 = frames.get(f).map_or(bbox.x1 + 5.0, |x| *x);
            let part: Vec<TableLine> = self
                .lines
                .iter()
                .map(|line| {
                    let within = |s: &&Segment| s.x0 >= x0 - 1.0 && s.x1 <= x1 + 1.0;
                    let segments = line.segments.iter().filter(within).cloned().collect();
                    TableLine { segments, ..*line }
                })
                .collect();
            let labels = header.iter().map(|&l| part[l].segments.len()).max().unwrap_or(0);
            if labels >= 2 && frames.len() >= 2 {
                columns.extend(find_columns(&part, header_lines));
                continue;
            }
            let segments = part.iter().flat_map(|l| &l.segments);
            let whole = segments.fold(None, |all: Option<Column>, s| {
                let all = all.unwrap_or(Column { x0: s.x0, x1: s.x1 });
                Some(Column { x0: all.x0.min(s.x0), x1: all.x1.max(s.x1) })
            });
            columns.extend(whole);
        }
        Some(columns)
    }

    /// Whether the region really is a table, and not framed text, a listing or
    /// columns of prose that happen to lie between two rules.
    pub fn is_convincing(&self) -> bool {
        if self.columns.len() < 2 || self.lines.len() < 2 {
            return false;
        }
        // Two lines without a rule between them are no table yet.
        if self.lines.len() == 2 && self.bands().len() < 2 {
            return false;
        }
        if self.is_closed_grid() {
            return !self.is_sideways() && !self.is_form();
        }
        let split_lines = self.lines.iter().filter(|l| l.segments.len() >= 2).count();
        if split_lines < 2 || split_lines * 3 < self.lines.len() {
            return false;
        }
        let ruled_columns = self.columns_are_ruled(self.bbox.y0, self.bbox.y1);

        let count = |keep: &dyn Fn(&Word) -> bool| {
            let chars = |w: &usize| self.words[*w].run.text.chars().count();
            let members = self.lines.iter().flat_map(|l| &l.segments).flat_map(|s| &s.words);
            members.filter(|w| keep(&self.words[**w])).map(chars).sum::<usize>()
        };
        let total = count(&|_| true).max(1);
        let framed = !ruled_columns && self.full.len() <= 2;
        let monospace = count(&|w| w.run.monospace);
        if (!ruled_columns && monospace * 5 >= total * 4) || (framed && monospace * 2 >= total) {
            return false;
        }
        // Sentences that run over the gutters: they are not gutters.
        let crossing = |l: &&TableLine| {
            l.segments.iter().any(|s| {
                overlapped(&self.columns, s).len() >= 2 && is_phrase(&s.text(self.words))
            })
        };
        if self.lines.iter().filter(crossing).count() * 4 > self.lines.len() {
            return false;
        }
        if self.is_sideways() || self.is_form() || self.is_list() {
            return false;
        }

        // Prose fills its column line after line in at least two columns.
        let mut prose_columns = 0;
        for column in &self.columns {
            let inside = |s: &&Segment| s.center() >= column.x0 && s.center() <= column.x1;
            let segments: Vec<&Segment> =
                self.lines.iter().flat_map(|l| l.segments.iter().filter(inside)).collect();
            let full = segments
                .iter()
                .filter(|s| s.width() >= column.width() * 0.85 && is_phrase(&s.text(self.words)))
                .count();
            if full >= 3 && full * 2 > segments.len() {
                prose_columns += 1;
            }
        }
        prose_columns < 2 || (ruled_columns && self.full.len() >= 3)
    }

    /// Whether rules separate all the columns and at least two rows. Then the
    /// cells are what the rules enclose, and may well hold whole paragraphs:
    /// how many lines each of them has says nothing.
    fn is_closed_grid(&self) -> bool {
        if self.full.len() < 3 || !self.columns_are_ruled(self.bbox.y0, self.bbox.y1) {
            return false;
        }
        let bands = self.bands();
        let has_cells = |band: &&Vec<usize>| {
            let placed = band.iter().flat_map(|&l| self.place(&self.lines[l]));
            let single: Vec<usize> = placed.filter(|p| p.first == p.last).map(|p| p.first).collect();
            single.iter().any(|c| *c != single[0])
        };
        let rows = bands.iter().filter(has_cells).count();
        rows >= 2 && rows * 2 > bands.len()
    }

    /// Text set sideways has no lines. Labels of groups of rows, in the first
    /// columns, are fine; a page or a table printed sideways is not.
    fn is_sideways(&self) -> bool {
        let chars = |keep: &dyn Fn(&Word, usize) -> bool| {
            let segments = self.lines.iter().flat_map(|l| &l.segments);
            segments
                .flat_map(|s| s.words.iter().map(move |&w| (s, w)))
                .map(|(s, w)| (&self.words[w], overlapped(&self.columns, s).first().copied().unwrap_or(0)))
                .filter(|(word, column)| keep(word, *column))
                .map(|(word, _)| word.run.text.chars().count())
                .sum::<usize>()
        };
        let tall = |w: &Word| w.run.bbox.height() > w.run.size * 2.0;
        let all = chars(&|_, _| true);
        chars(&|w, _| tall(w)) * 4 >= all || chars(&|w, c| tall(w) && c > 1) > 0
    }

    /// A form to fill in: blanks to write on, or mostly empty boxes with a few
    /// instructions.
    fn is_form(&self) -> bool {
        let segments = || self.lines.iter().flat_map(|l| &l.segments);
        let blank = |s: &&Segment| {
            let text = s.text(self.words);
            text.contains("____") || text.contains("[ ]") || text.contains(['☐', '□', '❏', '❑'])
        };
        let blanks = segments().filter(blank).count();
        if blanks >= 2 && blanks * 4 >= segments().count() {
            return true;
        }
        if self.numeric_share() < 0.1 && (self.has_leaders() || self.is_outline() || self.asks()) {
            return true;
        }
        let cells: usize = self.lines.iter().map(|l| self.place(l).len()).sum();
        let sentences = segments().filter(|s| is_phrase(&s.text(self.words))).count();
        let sparse = cells * 10 < self.lines.len() * self.columns.len() * 3;
        self.columns.len() >= 4 && sparse && sentences * 5 >= self.lines.len()
    }

    /// Dots that lead from a text to the box at its right, apart from each other.
    fn has_leaders(&self) -> bool {
        let is_dots = |s: &Segment| s.text(self.words).chars().all(|c| matches!(c, '.' | ' ' | '…'));
        self.lines.iter().any(|l| l.segments.windows(3).any(|w| w.iter().all(is_dots)))
    }

    /// Section titles and numbered questions: `Part V | Certified bank` and
    /// then `18 | I certify that`.
    fn is_outline(&self) -> bool {
        let is_question = |text: &str| {
            text.len() <= 4 && text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(char::is_alphanumeric)
        };
        let mut titles = 0;
        for (i, line) in self.lines.iter().enumerate() {
            let Some(first) = line.segments.first() else { continue };
            // The next line of a wrapped text.
            if overlapped(&self.columns, first).first() != Some(&0) {
                continue;
            }
            let text = first.text(self.words);
            if is_section_label(&text) {
                titles += 1;
            } else if i == 0 || !is_question(text.split_whitespace().next().unwrap_or_default()) {
                return false;
            }
        }
        // `Part 1`, `Part 2`... with a text each are the rows of a real table.
        titles > 0 && titles < self.lines.len() && self.columns.len() == 2
    }

    /// Several cells only say what to write in them.
    fn asks(&self) -> bool {
        const PROMPTS: &[&str] = &[
            "signature", "assinatura", "zip code", "postal code", "phone no", "see instructions",
            "if different from", "check if", "assinale", "marque com", "preencher",
        ];
        let segments = self.lines.iter().flat_map(|l| &l.segments);
        let prompts = segments.filter(|s| {
            let text = s.text(self.words).to_lowercase();
            PROMPTS.iter().any(|p| text.contains(p))
        });
        let prompts = prompts.count();
        prompts >= 2 && prompts * 8 >= self.lines.len()
    }

    /// Numbered items (references, steps of an algorithm) whose numbers look
    /// like a column of their own.
    fn is_list(&self) -> bool {
        let mut numbered = 0;
        let mut started = 0;
        for line in &self.lines {
            // Where a line has a single text there is no number apart from it.
            let [first, _, ..] = &line.segments[..] else { continue };
            if overlapped(&self.columns, first).first() == Some(&0) {
                started += 1;
                numbered += usize::from(is_item_number(&first.text(self.words)));
            }
        }
        // A column of ranks (`1.`, `2.`) has a label, or values beside it.
        let labelled = self.lines.first().is_some_and(|l| {
            l.segments.len() >= 2 && !is_item_number(&l.segments[0].text(self.words))
        });
        let has_values =
            self.numeric_share() >= 0.3 || (self.columns.len() >= 3 && self.is_regular());
        numbered >= 3
            && numbered * 10 >= started * 8
            && !labelled
            && !has_values
            && !self.columns_are_ruled(self.bbox.y0, self.bbox.y1)
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    /// Whether most lines have most of the cells, each over a single column:
    /// without rules nothing else shows where the columns are.
    pub fn is_regular(&self) -> bool {
        let regular = |l: &&TableLine| {
            let placed = self.place(l);
            placed.len() * 3 >= self.columns.len() * 2 && placed.iter().all(|p| p.first == p.last)
        };
        self.lines.iter().filter(regular).count() * 3 >= self.lines.len() * 2
    }

    /// Whether many lines hold whole sentences.
    pub fn has_sentences(&self) -> bool {
        let long = |s: &Segment| {
            let text = s.text(self.words);
            is_phrase(&text) && text.split_whitespace().count() >= 7
        };
        let hits = self.lines.iter().filter(|l| l.segments.iter().any(long)).count();
        hits * 4 > self.lines.len()
    }

    /// Share of the lines below the first that have a number in some cell.
    pub fn numeric_share(&self) -> f32 {
        let body = self.lines.get(1..).unwrap_or_default();
        let numeric = |s: &Segment| is_number(&s.text(self.words).replace(' ', ""));
        let hits = body.iter().filter(|l| l.segments.iter().skip(1).any(numeric)).count();
        hits as f32 / body.len().max(1) as f32
    }

    // --- Rules -------------------------------------------------------------

    fn is_full(&self, rule: &Rect) -> bool {
        let covered = rule.x1.min(self.bbox.x1) - rule.x0.max(self.bbox.x0);
        covered >= self.bbox.width() * 0.92 - RULE_SLACK
    }

    /// Heights of the rules across the whole table, including those made of one
    /// piece per group of columns with small gaps in between.
    fn full_rules(&self) -> Vec<f32> {
        let mut sorted = self.horizontal.clone();
        sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        let mut full = Vec::new();
        let mut rest = &sorted[..];
        while let Some(first) = rest.first() {
            let level = rest.iter().take_while(|r| r.y0 - first.y0 <= 1.0).count();
            let (pieces, below) = rest.split_at(level);
            rest = below;
            let mut pieces = pieces.to_vec();
            pieces.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            let complete = pieces[0].x0 <= self.bbox.x0 + RULE_SLACK
                && pieces.windows(2).all(|w| w[1].x0 - w[0].x1 <= RULE_SLACK * 3.0)
                && pieces.iter().any(|r| r.x1 >= self.bbox.x1 - RULE_SLACK);
            if complete || pieces.iter().any(|r| self.is_full(r)) {
                full.push((first.y0 + first.y1) * 0.5);
            }
        }
        full
    }

    /// Whether vertical rules between `y0` and `y1` separate every two columns.
    fn columns_are_ruled(&self, y0: f32, y1: f32) -> bool {
        self.columns.windows(2).all(|pair| {
            let between = self.vertical.iter().filter(|r| {
                let x = (r.x0 + r.x1) * 0.5;
                x >= pair[0].x1 - 2.0 && x <= pair[1].x0 + 2.0
            });
            covered_height(between, y0, y1) >= (y1 - y0) * 0.6
        })
    }

    /// Line indices between consecutive full-width rules.
    fn bands(&self) -> Vec<Vec<usize>> {
        let mut bands: Vec<Vec<usize>> = Vec::new();
        let mut current = usize::MAX;
        for (i, line) in self.lines.iter().enumerate() {
            let band = self.full.partition_point(|y| *y < line.y);
            if band != current || bands.is_empty() {
                bands.push(Vec::new());
                current = band;
            }
            if let Some(last) = bands.last_mut() {
                last.push(i);
            }
        }
        bands
    }

    // --- Placement ---------------------------------------------------------

    fn place<'l>(&self, line: &'l TableLine) -> Vec<Placed<'l>> {
        line.segments
            .iter()
            .map(|segment| {
                let hit = overlapped(&self.columns, segment);
                let (first, last) = match (hit.first(), hit.last()) {
                    (Some(&first), Some(&last)) => (first, last),
                    _ => {
                        // In a gutter: over the two columns around it, but for
                        // one behind a vertical rule.
                        let right = self.columns.iter().take_while(|c| c.x1 <= segment.center()).count();
                        let max = self.columns.len().saturating_sub(1);
                        let (first, last) = (right.saturating_sub(1).min(max), right.min(max));
                        let apart = |x0: f32, x1: f32| rule_between(&self.vertical, x0, x1, line.y);
                        match (
                            apart(self.columns[first].x1, segment.x0),
                            apart(segment.x1, self.columns[last].x0),
                        ) {
                            _ if first == last => (first, last),
                            (true, false) => (last, last),
                            (false, true) => (first, first),
                            _ => (first, last),
                        }
                    }
                };
                Placed { segment, first, last }
            })
            .collect()
    }

    /// Columns around `placed` that no vertical rule separates from it, with
    /// the horizontal extent of that section.
    fn section(&self, placed: &Placed, y: f32) -> (usize, usize, f32, f32) {
        let ruled = |c: usize| {
            let (a, b) = (self.columns[c].x1, self.columns[c + 1].x0);
            self.vertical.iter().find(|r| rule_between(&[**r], a, b, y)).map(|r| (r.x0 + r.x1) * 0.5)
        };
        let (mut first, mut last) = (placed.first, placed.last);
        let (mut x0, mut x1) = (self.bbox.x0, self.bbox.x1);
        while first > 0 {
            if let Some(x) = ruled(first - 1) {
                x0 = x;
                break;
            }
            first -= 1;
        }
        while last + 1 < self.columns.len() {
            if let Some(x) = ruled(last) {
                x1 = x;
                break;
            }
            last += 1;
        }
        (first, last, x0, x1)
    }

    /// The columns of a cell that vertical rules show to be merged: they stop
    /// at it, but separate its columns somewhere else.
    fn merged_span(&self, all: &[Placed], i: usize, y: f32) -> Option<(usize, usize)> {
        let (first, last, _, _) = self.section(&all[i], y);
        let alone = !all.iter().enumerate().any(|(j, o)| j != i && o.last >= first && o.first <= last);
        let separated = |c: usize| {
            // The merged cell itself may have made a column too wide.
            let (a, b) = (self.columns[c].center(), self.columns[c + 1].center());
            self.vertical.iter().any(|r| {
                let x = (r.x0 + r.x1) * 0.5;
                x > a && x < b && r.height() >= self.lines[0].size
            })
        };
        (alone && last > first && (first..last).all(separated)).then_some((first, last))
    }

    /// The column a body cell belongs to: the first of those it spans.
    fn body_column(&self, line: &TableLine, all: &[Placed], i: usize) -> usize {
        let placed = &all[i];
        if let Some((first, _)) = self.merged_span(all, i, line.y) {
            return first;
        }
        let (first, last, x0, x1) = self.section(placed, line.y);
        if all.len() == 1 && self.is_alone_in_band(line) {
            return first;
        }
        let alone = !all.iter().enumerate().any(|(j, o)| j != i && o.last >= first && o.first <= last);
        if alone && last > first {
            let by_text = (self.columns[first].x0 + self.columns[last].x1) * 0.5;
            let off = ((x0 + x1) * 0.5 - placed.segment.center())
                .abs()
                .min((by_text - placed.segment.center()).abs());
            let tolerance = match placed.last - placed.first {
                0 => CENTER_TOLERANCE * 0.5,
                1 => CENTER_TOLERANCE * 2.0,
                _ => CENTER_TOLERANCE * 3.0,
            };
            if off <= tolerance {
                return first;
            }
        }
        placed.first
    }

    /// Whether rules across the table enclose only this line: with a single
    /// text, it is the title of the rows below, wherever it is centered.
    fn is_alone_in_band(&self, line: &TableLine) -> bool {
        let band = |l: &TableLine| self.full.partition_point(|y| *y < l.y);
        let own = band(line);
        let first = self.lines.partition_point(|l| band(l) < own);
        let inside = self.lines[first..].iter().take_while(|l| band(l) == own).take(2).count();
        inside == 1 && own > 0 && own < self.full.len()
    }

    // --- Rows --------------------------------------------------------------

    pub fn cells(&mut self) -> Cells {
        let bands = self.bands();
        let (header_lines, body) = self.split_header(&bands);
        let header = self.header_row(&header_lines);
        let style = self.row_style(&bands, &body);
        let rows = body.iter().flat_map(|band| self.band_rows(band, style)).collect();
        let mut cells = Cells { header, rows };
        // A label at the left of its column and numbers at the right may have
        // nothing in common: one column has only the label, the next the rest.
        let mut c = 0;
        while c + 1 < self.columns.len() {
            let filled = |c: usize| cells.rows.iter().any(|row| !row[c].is_empty());
            let label = |c: usize| !cells.header[c].is_empty();
            let halves = label(c) != label(c + 1)
                && filled(c) != filled(c + 1)
                && label(c) != filled(c);
            let gap = (self.columns[c].x1, self.columns[c + 1].x0);
            let ruled = self.vertical.iter().any(|r| {
                let x = (r.x0 + r.x1) * 0.5;
                gap.0 - 1.0 <= x && x <= gap.1 + 1.0
            });
            if halves && !ruled {
                let label = cells.header[c + 1].clone();
                cells.header[c].extend(label);
                for row in &mut cells.rows {
                    let value = row[c + 1].clone();
                    row[c].extend(value);
                }
                self.columns[c].x1 = self.columns[c + 1].x1;
                cells.remove_column(c + 1);
                self.columns.remove(c + 1);
            }
            c += 1;
        }
        // A column with nothing of its own is part of the one a label spans.
        for c in (1..self.columns.len()).rev() {
            let empty = cells.rows.iter().all(|row| row[c].is_empty());
            let shared = cells.header[c].iter().any(|words| cells.header[c - 1].contains(words));
            if empty && shared {
                let own = std::mem::take(&mut cells.header[c]);
                for words in own {
                    if !cells.header[c - 1].contains(&words) {
                        cells.header[c - 1].push(words);
                    }
                }
                cells.remove_column(c);
                self.columns.remove(c);
            }
        }
        cells
    }

    fn split_header(&self, bands: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
        let Some(first) = bands.first() else { return (Vec::new(), Vec::new()) };
        let is_data = |l: usize| {
            let segments = &self.lines[l].segments;
            let numbers =
                segments.iter().filter(|s| is_number(&s.text(self.words).replace(' ', ""))).count();
            segments.len() * 2 > self.columns.len()
                && numbers * 2 >= segments.len()
                && !self.counts_up(segments)
        };
        if let Some(end) = self.banded_header(first).or_else(|| self.bold_header(first)) {
            let mut body = vec![first[end..].to_vec()];
            body.extend(bands[1..].iter().cloned());
            return (first[..end].to_vec(), body);
        }
        let numeric_rows = first.iter().filter(|&&l| is_data(l)).count();
        if bands.len() < 2 || numeric_rows >= 4 {
            // No rule under the header: it is the first line, or first row
            // when its cells wrap.
            let mut end = 1;
            while end < first.len() && self.continues(first[end - 1], first[end]) {
                end += 1;
            }
            if bands.len() == 1 {
                end = end.max(self.label_lines(first));
            }
            let mut body = vec![first[end..].to_vec()];
            body.extend(bands[1..].iter().cloned());
            return (first[..end].to_vec(), body);
        }

        let has_data = bands[2..].iter().flatten().take(2).any(|&l| is_data(l));
        if has_data && self.is_above_labels(first, &bands[1]) {
            return ([&first[..], &bands[1][..]].concat(), bands[2..].to_vec());
        }

        // The labels of the columns under a wide one may be below a rule. Take
        // the next bands only if they do complete the header.
        let mut header = first.clone();
        let mut next = 1;
        while self.has_open_span(&header) {
            let short = next <= 2
                && next + 1 < bands.len()
                && bands[next].len() <= 2
                && !bands[next].iter().all(|&l| is_data(l));
            if !short {
                return (first.clone(), bands[1..].to_vec());
            }
            header.extend(&bands[next]);
            next += 1;
        }
        (header, bands[next..].to_vec())
    }

    /// Lines of a header that only its color separates from the first row: the
    /// labels under the rule of a group name, and then a row with its own label.
    fn banded_header(&self, lines: &[usize]) -> Option<usize> {
        let partial = |r: &&Rect| !self.is_full(r) && r.x0 > self.columns[0].x1;
        let last = lines.last().map(|&l| self.lines[l].y)?;
        let group = self.horizontal.iter().filter(partial).rfind(|r| r.y0 < last)?;
        let named = lines.iter().any(|&l| {
            let line = &self.lines[l];
            let over = |s: &Segment| s.x0 >= group.x0 - 3.0 && s.x1 <= group.x1 + 3.0;
            line.y < group.y0 && group.y0 - line.y <= line.size * 1.8 && line.segments.iter().any(over)
        });
        let below = |l: usize| self.lines[l].y > group.y1;
        let labels = lines.iter().position(|&l| below(l) && self.lines[l].segments.len() >= 2)?;
        let row = self.place(&self.lines[*lines.get(labels + 1)?]);
        let own = self.place(&self.lines[lines[labels]]);
        let value = |p: &Placed| is_number(&p.segment.text(self.words).replace(' ', ""));
        let is_row = row.len() >= 3 && row[0].first == 0 && !value(&row[0]) && row[1..].iter().all(value);
        (named && own[0].first > 0 && is_row).then_some(labels + 1)
    }

    /// Bold lines above rows of values that are not, with no rule between them.
    fn bold_header(&self, lines: &[usize]) -> Option<usize> {
        let bold = |l: usize| {
            let mut words = self.lines[l].segments.iter().flat_map(|s| &s.words).map(|&w| &self.words[w].run);
            words.all(|run| run.bold)
        };
        let end = lines.iter().position(|&l| !bold(l)).filter(|&end| end > 0)?;
        let rows_have_values = lines[end..].iter().all(|&l| {
            let row = self.place(&self.lines[l]);
            let value = |p: &Placed| is_number(&p.segment.text(self.words).replace(' ', ""));
            row.len() >= 3 && row[0].first == 0 && !value(&row[0]) && row[1..].iter().all(value)
        });
        rows_have_values.then_some(end)
    }

    /// Whether `top` is a line of group names with a rule under all of it, and
    /// `labels` are the names of the columns in those groups.
    fn is_above_labels(&self, top: &[usize], labels: &[usize]) -> bool {
        let [top] = top else { return false };
        let placed: Vec<Placed> = labels.iter().flat_map(|&l| self.place(&self.lines[l])).collect();
        labels.len() <= 5
            && !placed.iter().any(|p| {
                let text = p.segment.text(self.words).replace(' ', "");
                is_number(&text) && !is_year(&text)
            })
            && (0..self.columns.len()).all(|c| placed.iter().any(|p| p.first == c && p.last == c))
            && self.centered_groups(&self.lines[*top]).is_some()
    }

    /// The columns under each text of `line`, when each is centered over its
    /// own and together they take all the columns.
    fn centered_groups(&self, line: &TableLine) -> Option<Vec<(usize, usize)>> {
        let count = self.columns.len();
        if line.segments.is_empty() || line.segments.len() >= count {
            return None;
        }
        // A cell goes from the middle of a gutter to the middle of the next.
        let edge = |c: usize| match c {
            0 => self.bbox.x0,
            c if c == count => self.bbox.x1,
            c => (self.columns[c - 1].x1 + self.columns[c].x0) * 0.5,
        };
        let mut groups = Vec::new();
        let mut first = 0;
        for (i, segment) in line.segments.iter().enumerate() {
            let left = line.segments.len() - i - 1;
            let off = |last: usize| {
                let text = (self.columns[first].x0 + self.columns[last].x1) * 0.5;
                let cell = (edge(first) + edge(last + 1)) * 0.5;
                (text - segment.center()).abs().min((cell - segment.center()).abs())
            };
            let ends = if left == 0 { count - 1..count } else { first..count - left };
            let last = ends.min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
            if off(last) > CENTER_TOLERANCE * 2.0 {
                return None;
            }
            groups.push((first, last));
            first = last + 1;
        }
        Some(groups)
    }

    /// Whether the cells are `1 2 3 4` or `2019 2020 2021`, the names of rounds
    /// or years, and not values.
    fn counts_up(&self, segments: &[Segment]) -> bool {
        let numbers: Vec<i64> =
            segments.iter().filter_map(|s| s.text(self.words).trim().parse().ok()).collect();
        numbers.len() >= 3
            && numbers.len() + 1 >= segments.len()
            && numbers.windows(2).all(|w| w[1] == w[0] + 1)
    }

    /// Lines before the first number of a table of numbers without rules.
    fn label_lines(&self, lines: &[usize]) -> usize {
        let has_number = |l: usize| {
            let line = &self.lines[l];
            self.place(line)
                .iter()
                .any(|p| p.last > 0 && is_number(&p.segment.text(self.words).replace(' ', "")))
        };
        let labels = lines.iter().take_while(|&&l| !has_number(l)).count();
        // A title alone in a line starts a group of rows, unless it is a label
        // centered beside the lines of the others.
        let title = (1..labels).find(|&i| {
            let (above, line) = (&self.lines[lines[i - 1]], &self.lines[lines[i]]);
            line.segments.len() == 1
                && self.place(line)[0].first == 0
                && line.baseline - above.baseline >= line.size
        });
        let labels = title.unwrap_or(labels);
        let body = &lines[labels..];
        let numbers = body.iter().filter(|&&l| has_number(l)).count();
        if labels <= 4 && body.len() >= 2 && numbers * 10 >= body.len() * 7 {
            labels
        } else {
            0
        }
    }

    /// Whether some header cell spans columns that have no label of their own.
    fn has_open_span(&self, header: &[usize]) -> bool {
        header.iter().enumerate().any(|(i, &l)| {
            let line = &self.lines[l];
            let placed = self.place(line);
            let labelled = |c: usize| {
                header[i + 1..].iter().any(|&below| {
                    self.place(&self.lines[below]).iter().any(|p| p.first == c && p.last == c)
                })
            };
            (0..placed.len()).any(|p| {
                let own = (placed[p].first, placed[p].last);
                let (first, last) = self
                    .ruled_span(line, &placed, p)
                    .or_else(|| self.merged_span(&placed, p, line.y))
                    .unwrap_or(own);
                last > first && (first..=last).filter(|&c| labelled(c)).count() < 2
            })
        })
    }

    /// Join the header lines into one row. A cell over several columns is
    /// repeated in front of the label of each.
    fn header_row(&self, header: &[usize]) -> Row {
        let mut row: Row = vec![Vec::new(); self.columns.len()];
        let groups = match header {
            [top, labels @ ..] if self.full.iter().any(|y| self.lines[*top].y < *y && labels.iter().all(|&l| *y < self.lines[l].y)) => {
                self.is_above_labels(&[*top], labels).then(|| self.centered_groups(&self.lines[*top])).flatten()
            }
            _ => None,
        };
        for (i, &l) in header.iter().enumerate() {
            let line = &self.lines[l];
            let placed = self.place(line);
            let below: Vec<Vec<Placed>> =
                header[i + 1..].iter().map(|&b| self.place(&self.lines[b])).collect();
            let labelled =
                |c: usize| below.iter().flatten().any(|p| p.first <= c && c <= p.last);
            // The name of a group may also be under its labels. A label alone,
            // centered beside both lines, may come between them.
            let above = header[..i].iter().rev().map(|&a| self.place(&self.lines[a]));
            let above: Vec<Vec<Placed>> =
                above.filter(|a| below.is_empty() && a.len() > 1).take(1).collect();
            for p in 0..placed.len() {
                if let Some((first, last)) = self.repeated_span(&placed, p, &above) {
                    for cell in &mut row[first..=last] {
                        cell.push(placed[p].segment.words.clone());
                    }
                    continue;
                }
                let (first, last) = match &groups {
                    Some(groups) if i == 0 => groups[p],
                    _ => self.header_span(line, &placed, p, &below, &labelled),
                };
                // The next line of a wrapped title is as wide, and no label.
                let own_label = |c: usize| {
                    let narrower = |o: &Placed| o.last - o.first < last - first;
                    below.iter().flatten().any(|o| o.first <= c && c <= o.last && narrower(o))
                };
                let targets: Vec<usize> = (first..=last).filter(|&c| own_label(c)).collect();
                // A sentence is not a label: it is written once.
                let text = placed[p].segment.text(self.words);
                let sentence = is_phrase(&text) && text.split_whitespace().count() >= 12;
                if first == last || targets.is_empty() || sentence {
                    push_line(&mut row[first], &placed[p].segment.words, self.words);
                } else {
                    for c in targets {
                        row[c].push(placed[p].segment.words.clone());
                    }
                }
            }
        }
        row
    }

    fn header_span(
        &self,
        line: &TableLine,
        placed: &[Placed],
        i: usize,
        below: &[Vec<Placed>],
        labelled: &dyn Fn(usize) -> bool,
    ) -> (usize, usize) {
        let p = &placed[i];
        let center = p.segment.center();

        if let Some(span) = self.ruled_span(line, placed, i) {
            return span;
        }
        if let Some(span) = self.merged_span(placed, i, line.y) {
            return span;
        }

        if let Some(span) = self.repeated_span(placed, i, below) {
            return span;
        }

        // A header that draws such rules draws them under every group.
        let ruled_header = self
            .horizontal
            .iter()
            .any(|r| !self.is_full(r) && r.y0 < line.y + line.size * 2.5);
        // And nothing below it means that it is the label of its own column.
        if p.first == p.last && (ruled_header || !labelled(p.first)) {
            return (p.first, p.last);
        }

        // The next line of a wrapped label, not the label of a lower level.
        let continuation = below.iter().flatten().find(|o| o.first <= p.last && p.first <= o.last);
        if p.first == p.last {
            let text = continuation.map(|o| o.segment.text(self.words)).unwrap_or_default();
            if text.starts_with(|c: char| c.is_lowercase() || c == '(') {
                return (p.first, p.last);
            }
        }

        // Otherwise it is centered over the widest group of free columns.
        let taken: Vec<(usize, usize)> = (0..placed.len())
            .filter(|&j| j != i)
            .map(|j| self.ruled_span(line, placed, j).unwrap_or((placed[j].first, placed[j].last)))
            .collect();
        let free = |c: usize| labelled(c) && !taken.iter().any(|(a, b)| *a <= c && c <= *b);
        let (from, to, _, _) = self.section(p, line.y);
        let mut best = (p.first, p.last);
        let mut first = p.first;
        loop {
            let mut last = p.last;
            loop {
                let middle = (self.columns[first].x0 + self.columns[last].x1) * 0.5;
                let wider = last - first > best.1 - best.0;
                if wider
                    && (middle - center).abs() <= CENTER_TOLERANCE
                {
                    best = (first, last);
                }
                if last < to && free(last + 1) {
                    last += 1;
                } else {
                    break;
                }
            }
            if first > from && free(first - 1) {
                first -= 1;
            } else {
                break;
            }
        }
        best
    }

    /// The group of columns under a header cell when the labels below repeat, as
    /// in `P R F1 P R F1`: each repetition is a group, wherever the cell is over it.
    fn repeated_span(&self, placed: &[Placed], i: usize, below: &[Vec<Placed>]) -> Option<(usize, usize)> {
        let labels: Vec<(usize, String)> = below
            .first()?
            .iter()
            .filter(|p| p.first == p.last)
            .map(|p| (p.first, p.segment.text(self.words)))
            .collect();
        for period in 2..=labels.len() / 2 {
            for start in 0..=labels.len() - 2 * period {
                let same = |k: usize| labels[k].1 == labels[k - period].1;
                let repeated = (start + period..labels.len()).take_while(|&k| same(k)).count();
                let groups = 1 + repeated / period;
                let distinct = (start + 1..start + period).all(|k| labels[k].1 != labels[start].1);
                if groups < 2 || !distinct {
                    continue;
                }
                let bounds = |g: usize| {
                    let first = start + g * period;
                    (labels[first].0, labels[first + period - 1].0)
                };
                let over = |p: &Placed, (first, last): (usize, usize)| {
                    let x = p.segment.center();
                    self.columns[first].x0 <= x && x <= self.columns[last].x1
                };
                // Exactly one label over each group, or it is something else.
                let one_each = (0..groups)
                    .all(|g| placed.iter().filter(|p| over(p, bounds(g))).count() == 1);
                if one_each {
                    return (0..groups).map(bounds).find(|&b| over(&placed[i], b));
                }
            }
        }
        None
    }

    /// The columns under a header cell with a rule of its own drawn below it.
    fn ruled_span(&self, line: &TableLine, placed: &[Placed], i: usize) -> Option<(usize, usize)> {
        let center = placed[i].segment.center();
        let rule = self.horizontal.iter().find(|r| {
            !self.is_full(r)
                && r.x0 <= center
                && center <= r.x1
                && r.y0 >= line.y
                && r.y0 - line.baseline <= line.size * 1.2
        })?;
        let covered = (0..self.columns.len()).filter(|&c| covers(rule, &self.columns[c]));
        let covered: Vec<usize> = covered.collect();
        let taken = |c: &usize| {
            placed.iter().enumerate().any(|(j, o)| j != i && o.first <= *c && *c <= o.last)
        };
        if covered.iter().any(taken) {
            // One rule under `2023` and `2024`, each at the left of its group:
            // a group goes on until the next label. Centered labels would
            // leave the first column under the rule free.
            let under = |p: &&Placed| covered.contains(&p.first) && covered.contains(&p.last);
            let labels: Vec<&Placed> = placed.iter().filter(under).collect();
            let at = labels.iter().position(|p| std::ptr::eq(*p, &placed[i]))?;
            let last = labels.get(at + 1).map_or(*covered.last()?, |next| next.first.saturating_sub(1));
            let narrow = labels.iter().all(|p| p.first == p.last);
            let from_the_left = labels[0].first == covered[0];
            return (narrow && from_the_left).then_some((placed[i].first, last));
        }
        Some((*covered.first()?, *covered.last()?))
    }

    /// Rules under some columns only, between the lines of `band`: the other
    /// columns span several rows.
    fn cuts(&self, band: &[usize]) -> Vec<&Rect> {
        let (Some(&top), Some(&bottom)) = (band.first(), band.last()) else { return Vec::new() };
        let (y0, y1) = (self.lines[top].y, self.lines[bottom].y);
        let mut cuts: Vec<&Rect> = self
            .horizontal
            .iter()
            .filter(|r| !self.is_full(r) && r.y0 > y0 && r.y1 < y1)
            .filter(|r| self.columns.iter().any(|c| covers(r, c)))
            .collect();
        cuts.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        cuts
    }

    /// Rows of the lines between two full-width rules.
    fn band_rows(&self, band: &[usize], style: RowStyle) -> Vec<Row> {
        let cuts = self.cuts(band);
        let mut parts: Vec<Vec<PlacedLine>> = vec![Vec::new(); cuts.len() + 1];
        for &l in band {
            let line = &self.lines[l];
            let placed = self.place(line);
            for (i, p) in placed.iter().enumerate() {
                let column = self.body_column(line, &placed, i);
                let part = cuts
                    .iter()
                    .filter(|r| r.y0 < line.y && covers(r, &self.columns[column]))
                    .count();
                let lines = &mut parts[part];
                match lines.last_mut() {
                    Some((last, cells)) if *last == l => cells.push((column, p.segment)),
                    _ => lines.push((l, vec![(column, p.segment)])),
                }
            }
        }
        parts.iter().flat_map(|part| self.part_rows(part, style)).collect()
    }

    fn part_rows(&self, lines: &[PlacedLine], style: RowStyle) -> Vec<Row> {
        if lines.is_empty() {
            return Vec::new();
        }
        let empty = || -> Row { vec![Vec::new(); self.columns.len()] };

        // In a full grid the rules already say where rows end, unless several
        // lines each have their own label.
        let y0 = self.lines[lines[0].0].y;
        let y1 = self.lines[lines[lines.len() - 1].0].y;
        let labels = lines.iter().filter(|(_, cells)| cells.iter().any(|(c, _)| *c == 0)).count();
        let has = |line: &PlacedLine, c: usize| line.1.iter().any(|(column, _)| *column == c);
        let covers_all = |line: &PlacedLine| (0..self.columns.len()).all(|c| has(line, c));
        // With two columns every line would be complete, so ask for a number: the
        // lines of a text in a frame are items or paragraphs of one cell.
        let is_value = |line: &PlacedLine| {
            self.columns.len() > 2
                || line.1.iter().any(|(c, s)| *c == 1 && is_number(&s.text(self.words)))
        };
        let complete = lines
            .iter()
            .filter(|line| (1..self.columns.len()).all(|c| has(line, c)) && is_value(line));
        let complete = complete.count();
        // The label may have several short lines (`m = 4`, `n = 8`).
        let one_label = labels <= 1
            || self.column_wraps(lines, 0)
            // Centered beside cells that are one text each.
            || (self.columns_wrap(lines) && !self.spanning_label(lines).is_empty())
            || (style == RowStyle::Ruled && complete <= 1);
        // Without lines between the columns, only if the whole table agrees.
        let one_row = style == RowStyle::Ruled && !self.stacks_values(lines);
        let framed = self.columns_are_ruled(y0 - 2.0, y1 + 2.0);
        let whole = (one_row && !framed)
            || framed
            && (complete <= 1 || self.columns_wrap(lines))
            && !(style == RowStyle::Grouped && covers_all(&lines[0]))
            && one_label;
        if whole {
            let mut inside: Vec<Vec<&Segment>> = vec![Vec::new(); self.columns.len()];
            for (column, segment) in lines.iter().flat_map(|(_, cells)| cells) {
                inside[*column].push(segment);
            }
            return vec![inside.into_iter().map(|cell| side_by_side(cell, self.words)).collect()];
        }

        // A label centered beside several rows belongs to the first of them.
        let label = self.spanning_label(lines);
        let mut rows: Vec<Row> = Vec::new();
        let mut previous: Option<usize> = None;
        for (i, (l, cells)) in lines.iter().enumerate() {
            let rest: Vec<&(usize, &Segment)> =
                cells.iter().filter(|(c, _)| !(label.contains(&i) && *c == 0)).collect();
            if rest.is_empty() {
                continue;
            }
            let continues = label.is_empty()
                && !self.is_label_around(*l)
                && previous.is_some_and(|p| self.continues(p, *l) || self.completes_row(p, *l));
            if !continues || rows.is_empty() {
                rows.push(empty());
            }
            if let Some(row) = rows.last_mut() {
                for (column, segment) in rest {
                    row[*column].push(segment.words.clone());
                }
            }
            previous = Some(*l);
        }
        if !label.is_empty() {
            if rows.is_empty() {
                rows.push(empty());
            }
            for i in label {
                for (_, segment) in lines[i].1.iter().filter(|(c, _)| *c == 0) {
                    rows[0][0].push(segment.words.clone());
                }
            }
        }
        rows
    }

    /// Indices into `lines` of a first-column label that stands beside several
    /// rows, vertically centered (`(A)` next to four lines of values).
    fn spanning_label(&self, lines: &[PlacedLine]) -> Vec<usize> {
        let has_label = |i: &usize| lines[*i].1.iter().any(|(c, _)| *c == 0);
        let labels: Vec<usize> = (0..lines.len()).filter(has_label).collect();
        let (Some(&first), Some(&last)) = (labels.first(), labels.last()) else { return Vec::new() };
        let contiguous = last - first + 1 == labels.len() || labels.len() == 1;
        let own_line = |i: usize| lines[i].1.len() == 1;
        // Lines of a label that fall between two rows may be apart by one row.
        let close = labels.windows(2).all(|w| {
            let (a, b) = (&self.lines[lines[w[0]].0], &self.lines[lines[w[1]].0]);
            b.baseline - a.baseline <= a.size * 1.7
        });
        let inside = first > 0 && last + 1 < lines.len();
        let between = own_line(first) && first > 0 && last + 1 >= lines.len() && !own_line(0);
        if (contiguous || close) && labels.len() <= 3 && (inside || (between && labels.len() == 1)) {
            labels
        } else {
            Vec::new()
        }
    }

    /// Read the table both ways, one row for each band or one for each line,
    /// and keep the reading that its cells do not contradict.
    fn row_style(&self, bands: &[Vec<usize>], body: &[Vec<usize>]) -> RowStyle {
        let lines = |band: &[usize]| -> Vec<PlacedLine> {
            let place = |&l: &usize| {
                let line = &self.lines[l];
                let placed = self.place(line);
                let cells =
                    (0..placed.len()).map(|i| (self.body_column(line, &placed, i), placed[i].segment));
                (l, cells.collect())
            };
            band.iter().map(place).collect()
        };
        if self.bands_hold_rows(bands) {
            return RowStyle::Grouped;
        }
        if body.iter().any(|band| !self.cuts(band).is_empty()) {
            return RowStyle::Ruled;
        }
        if body.len() < 3 {
            return RowStyle::Unknown;
        }
        // Two values on top of each other are two rows.
        if body.iter().any(|band| self.stacks_values(&lines(band))) {
            return RowStyle::Grouped;
        }
        RowStyle::Ruled
    }

    /// Whether a column has several values, one on top of the other, in `lines`.
    fn stacks_values(&self, lines: &[PlacedLine]) -> bool {
        (0..self.columns.len()).any(|c| {
            let cells = lines.iter().flat_map(|(_, cells)| cells).filter(|(column, _)| *column == c);
            let texts: Vec<String> = cells.map(|(_, s)| s.text(self.words)).collect();
            texts.windows(2).any(|w| w.iter().all(|t| is_number(&t.replace(' ', ""))))
        })
    }

    /// Whether some band has several full rows, so that rules only separate
    /// groups of rows, even though every column has a frame.
    fn bands_hold_rows(&self, bands: &[Vec<usize>]) -> bool {
        bands.iter().skip(1).any(|band| {
            let full: Vec<Vec<Placed>> = band
                .iter()
                .map(|&l| self.place(&self.lines[l]))
                .filter(|p| p.len() == self.columns.len() && p.iter().all(|p| p.first == p.last))
                .collect();
            full.windows(2).any(|w| {
                let wrap = |c: usize| self.wraps(w[0][c].segment, w[1][c].segment, c, self.lines[band[0]].size);
                !(0..self.columns.len()).all(wrap)
            })
        })
    }

    fn columns_wrap(&self, lines: &[PlacedLine]) -> bool {
        (1..self.columns.len()).all(|c| self.column_wraps(lines, c))
    }

    /// Whether all the lines of `column` are one wrapped text.
    fn column_wraps(&self, lines: &[PlacedLine], column: usize) -> bool {
        let cells: Vec<(f32, &Segment)> = lines
            .iter()
            .filter_map(|(l, cells)| {
                let cell = cells.iter().find(|(c, _)| *c == column)?;
                Some((self.lines[*l].size, cell.1))
            })
            .collect();
        cells.windows(2).all(|w| self.wraps(w[0].1, w[1].1, column, w[1].0))
    }

    /// Whether the lines from `top` are a row with one cell of two lines, a
    /// value over its `(error)`, and the others centered beside it.
    fn is_straddled(&self, top: usize) -> bool {
        let Some([value, row, error]) = self.lines.get(top..top + 3) else { return false };
        let ([v], [e]) = (&self.place(value)[..], &self.place(error)[..]) else { return false };
        let beside = self.place(row);
        v.first > 0
            && (v.first, v.last) == (e.first, e.last)
            && is_number(&v.segment.text(self.words).replace(' ', ""))
            && is_error(&e.segment.text(self.words))
            && beside.len() >= 2
            && beside[0].first == 0
            && beside.iter().all(|p| p.last < v.first || p.first > v.last)
            && error.baseline - value.baseline <= value.size.max(row.size) * 3.0
    }

    /// Whether the lines from `top` are one row whose label has two lines, with
    /// the values centered beside them: as near to one line as to the other,
    /// and nearer than two lines of text are.
    fn is_label_around(&self, top: usize) -> bool {
        let Some([upper, row, lower]) = self.lines.get(top..top + 3) else { return false };
        let is_label = |line: &TableLine| matches!(self.place(line)[..], [ref p] if p.last == 0);
        let (before, after) = (row.baseline - upper.baseline, lower.baseline - row.baseline);
        is_label(upper)
            && is_label(lower)
            && self.place(row).iter().all(|p| p.first > 0)
            && (before - after).abs() <= row.size * 0.15
            && before.max(after) <= row.size * 0.8
    }

    /// Whether `line` is of the same row as `previous` though it is no wrapped
    /// cell: the middle or end of [`Self::is_label_around`], or an error in a
    /// table that sets the error of a value under it, inside the cell. Some row
    /// has to show that by being centered; in others the errors are rows.
    fn completes_row(&self, previous: usize, line: usize) -> bool {
        if self.is_label_around(previous) || (previous > 0 && self.is_label_around(previous - 1)) {
            return true;
        }
        if !self.straddled {
            return false;
        }
        let starts = |l: usize| self.is_straddled(l);
        if starts(previous) || (previous > 0 && starts(previous - 1)) {
            return true;
        }
        // `PIB  36.127  7.336***` and then only `(122,1)`.
        let [error] = &self.place(&self.lines[line])[..] else { return false };
        let above = self.place(&self.lines[previous]);
        error.first > 0
            && is_error(&error.segment.text(self.words))
            && above.iter().any(|p| (p.first, p.last) == (error.first, error.last))
    }

    /// Whether `line` holds the rest of the wrapped cells of `previous`.
    fn continues(&self, previous: usize, line: usize) -> bool {
        let (above, below) = (&self.lines[previous], &self.lines[line]);
        if below.baseline - above.baseline > above.size.max(below.size) * 1.7 {
            return false;
        }
        if self.is_closer_than_rows(previous, line) {
            return true;
        }
        let (upper, lower) = (self.place(above), self.place(below));
        // The file itself says that this word is cut in two.
        let cut = |u: &Placed| u.segment.text(self.words).ends_with('\u{AD}');
        if upper.iter().any(|u| cut(u) && lower.iter().any(|p| p.first == u.first)) {
            return true;
        }
        let above_of = |p: &Placed| upper.iter().find(|u| u.first == p.first && u.last == p.last);
        // Next to a sentence that goes on, a label of one word may too.
        let goes_on = lower.len() < upper.len()
            && lower.iter().any(|p| {
                p.first > 0
                    && p.segment.text(self.words).starts_with(char::is_lowercase)
                    && above_of(p).is_some_and(|u| self.wraps(u.segment, p.segment, p.first, below.size))
            });
        let all_wrap = lower.iter().all(|p| {
            above_of(p).is_some_and(|u| {
                self.wraps(u.segment, p.segment, p.first, below.size)
                    || (goes_on && self.overflows(u.segment, p.segment, p.first, below.size))
            })
        });
        if !all_wrap {
            return false;
        }
        if lower.iter().all(|p| p.first == 0) {
            // Only the row label: a new label is as likely as a wrapped one.
            let ends = upper[0].segment.text(self.words);
            let starts = lower[0].segment.text(self.words);
            // A title of the rows below is set in another style than a label.
            let style = |s: &Segment| {
                let run = &self.words[s.words[0]].run;
                (run.bold, run.italic)
            };
            // And it stands further left than rows that belong to another one.
            let has_values = upper.len() >= 2 && lower[0].segment.x0 >= upper[0].segment.x0 - 1.0;
            return starts.starts_with(|c: char| c.is_lowercase() || c == '(')
                || ends.ends_with(['-', ',', '&', '/'])
                || (has_values && !self.group_titles && style(upper[0].segment) == style(lower[0].segment));
        }
        true
    }

    /// Whether `line` is nearer to `previous` than any two rows are, and only
    /// has text under some of its cells: they are lines of the same row.
    fn is_closer_than_rows(&self, previous: usize, line: usize) -> bool {
        let (above, below) = (&self.lines[previous], &self.lines[line]);
        if self.row_pitch.is_none_or(|pitch| below.baseline - above.baseline > pitch * 0.75) {
            return false;
        }
        let (upper, lower) = (self.place(above), self.place(below));
        // As near to the next row, it may be the first line of a cell of that one.
        let distance = below.baseline - above.baseline;
        let nearer_below = self.lines.get(line + 1).is_some_and(|next| {
            next.segments.len() > lower.len() && next.baseline - below.baseline < distance * 1.2
        });
        if nearer_below {
            return false;
        }
        let bold = |p: &Placed| self.words[p.segment.words[0]].run.bold;
        // A number under another one, such as an error, is a value of its own.
        let under = lower.iter().all(|p| {
            !is_number(&p.segment.text(self.words).replace(' ', ""))
                && upper.iter().any(|u| {
                    u.first == p.first && u.last == p.last && bold(u) == bold(p) && p.segment.x0 >= u.segment.x0 - 1.0
                })
        });
        under
            && (upper.len() > lower.len().max(1)
                || (previous > 0 && upper.len() == lower.len() && self.is_closer_than_rows(previous - 1, previous)))
    }

    /// Smallest distance between two lines with values, below the header.
    fn find_row_pitch(&self) -> Option<f32> {
        let bands = self.bands();
        let has_value = |l: usize| {
            let line = &self.lines[l];
            line.segments.len() >= 2
                && self
                    .place(line)
                    .iter()
                    .any(|p| p.first > 0 && is_number(&p.segment.text(self.words).replace(' ', "")))
        };
        let body: Vec<f32> = bands
            .iter()
            .skip(usize::from(bands.len() > 1))
            .flatten()
            .filter(|&&l| has_value(l))
            .map(|&l| self.lines[l].baseline)
            .collect();
        if body.len() < 3 {
            return None;
        }
        body.windows(2).map(|w| w[1] - w[0]).reduce(f32::min)
    }

    /// Whether the table has titles of groups of rows: a label alone in its line
    /// that had room after the label above, so it is not the rest of it.
    fn has_group_titles(&self) -> bool {
        self.bands().iter().any(|band| {
            band.windows(2).any(|w| {
                let (upper, lower) = (self.place(&self.lines[w[0]]), self.place(&self.lines[w[1]]));
                let ([label], Some(above)) = (&lower[..], upper.first()) else { return false };
                label.first == 0
                    && above.first == 0
                    && !self.wraps(above.segment, label.segment, 0, self.lines[w[1]].size)
            })
        })
    }

    /// Whether the first word of `next` did not fit after `segment`, so that
    /// both are lines of one wrapped cell.
    fn wraps(&self, segment: &Segment, next: &Segment, column: usize, size: f32) -> bool {
        let text = segment.text(self.words);
        self.columns[column].width() >= size * 6.0
            && (text.contains(' ') || text.ends_with('-'))
            && (self.overflows(segment, next, column, size) || goes_on(&text, &next.text(self.words)))
    }

    fn overflows(&self, segment: &Segment, next: &Segment, column: usize, size: f32) -> bool {
        let Some(&word) = next.words.first() else { return false };
        let word = self.words[word].run.bbox.width();
        segment.width() + size * 0.25 + word > self.columns[column].width()
    }

    // --- Output ------------------------------------------------------------

    fn cell_spans(&self, cell: &Cell, lang: Lang, vocabulary: &Vocabulary) -> Vec<Span> {
        let lines: Vec<Line> = cell
            .iter()
            .filter_map(|words| {
                let mut runs: Vec<(usize, crate::model::TextRun)> = Vec::new();
                for &w in words {
                    let word = &self.words[w];
                    match runs.last_mut() {
                        // Pieces of one run get their original spaces back.
                        Some((source, run)) if *source == word.source.0 => {
                            run.text.push(' ');
                            run.text.push_str(&word.run.text);
                            run.bbox = run.bbox.union(&word.run.bbox);
                        }
                        _ => {
                            let mut run = word.run.clone();
                            // Math fonts are slanted, but `±` or `×` is not emphasis.
                            run.italic &= run.text.chars().any(char::is_alphabetic);
                            runs.push((word.source.0, run));
                        }
                    }
                }
                let mut runs: Vec<_> = runs.into_iter().map(|(_, run)| run).collect();
                // The point of a bold number is often set in a math font that
                // has no bold: `88.55` is one bold number, not three pieces.
                for i in 1..runs.len().saturating_sub(1) {
                    let symbol = !runs[i].text.chars().any(char::is_alphanumeric);
                    runs[i].bold |= symbol && runs[i - 1].bold && runs[i + 1].bold;
                }
                Line::from_runs(0, runs)
            })
            .collect();
        // Join the lines, but where the hyphen at the end of one is known to
        // be part of the word nothing may touch it.
        let mut spans = Vec::new();
        let mut start = 0;
        for i in 1..=lines.len() {
            let genuine = i < lines.len() && {
                let first = lines[i - 1].text.trim_end().strip_suffix('-');
                let first = first.and_then(|t| t.split_whitespace().last());
                let second = lines[i].text.split_whitespace().next();
                first.zip(second).is_some_and(|(a, b)| vocabulary.keeps_hyphen(a, b) == Some(true))
            };
            if genuine || i == lines.len() {
                for span in merge_lines_to_spans(&lines[start..i], lang) {
                    push_merged_span(&mut spans, span);
                }
                start = i;
            }
        }
        normalize_spans(spans)
    }

    pub fn into_block(self, cells: Cells, lang: Lang, vocabulary: &Vocabulary) -> Block {
        let mut header: Vec<Vec<Span>> =
            cells.header.iter().map(|c| self.cell_spans(c, lang, vocabulary)).collect();
        let visible = |s: &&Span| !s.text.trim().is_empty();
        // The header row is already emphasized by every reader.
        if header.iter().flatten().filter(visible).all(|s| s.bold) {
            for cell in &mut header {
                let mut plain = Vec::new();
                for span in cell.drain(..) {
                    push_merged_span(&mut plain, Span { bold: false, ..span });
                }
                *cell = normalize_spans(plain);
            }
        }
        let rows = cells
            .rows
            .iter()
            .map(|row| row.iter().map(|c| self.cell_spans(c, lang, vocabulary)).collect())
            .collect();
        let aligns = (0..self.columns.len()).map(|c| self.alignment(c)).collect();
        Block::Table { header, rows, aligns }
    }

    /// Alignment of a column: the edge (or middle) its cells agree on best.
    fn alignment(&self, column: usize) -> Align {
        let mut segments: Vec<&Segment> = Vec::new();
        for line in &self.lines {
            let placed = self.place(line);
            segments.extend(
                placed.iter().filter(|p| p.first == column && p.last == column).map(|p| p.segment),
            );
        }
        let spread = |edge: &dyn Fn(&Segment) -> f32| {
            // The median deviation, so one odd cell does not decide.
            let mut values: Vec<f32> = segments.iter().map(|s| edge(s)).collect();
            values.sort_by(f32::total_cmp);
            let middle = values.get(values.len() / 2).copied().unwrap_or(0.0);
            values.iter().map(|v| (v - middle).abs().min(20.0)).sum::<f32>()
                / values.len().max(1) as f32
        };
        let left = spread(&|s| s.x0);
        let right = spread(&|s| s.x1);
        let center = spread(&|s| s.center());
        if left <= right + 0.05 && left <= center + 0.05 {
            Align::Left
        } else if right <= center {
            Align::Right
        } else {
            Align::Center
        }
    }
}

/// The text of a framed cell: blocks that stand side by side are read one after
/// the other (`[3×3, 64 / 3×3, 64]` and then its `×2`), not line by line.
fn side_by_side(segments: Vec<&Segment>, all: &[Word]) -> Cell {
    let mut order: Vec<usize> = (0..segments.len()).collect();
    order.sort_by(|&a, &b| segments[a].x0.total_cmp(&segments[b].x0));
    let mut blocks: Vec<(f32, Vec<usize>)> = Vec::new();
    for i in order {
        match blocks.last_mut() {
            Some((end, block)) if segments[i].x0 < *end => {
                *end = end.max(segments[i].x1);
                block.push(i);
            }
            _ => blocks.push((segments[i].x1, vec![i])),
        }
    }
    let mut cell = Cell::new();
    for (_, mut block) in blocks {
        // `segments` is ordered from top to bottom.
        block.sort_unstable();
        for i in block {
            push_line(&mut cell, &segments[i].words, all);
        }
    }
    cell
}

/// `Part IV`, `Seção 2`: the number of a section, alone.
fn is_section_label(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let (Some(name), Some(number)) = (words.next(), words.next()) else { return false };
    let number = number.trim_end_matches(['.', ':', '-', '–', '—']);
    ["part", "parte", "section", "seção", "schedule"].contains(&name.to_lowercase().as_str())
        && !number.is_empty()
        && (number.chars().all(|c| c.is_ascii_digit())
            || number.chars().all(|c| matches!(c, 'I' | 'V' | 'X' | 'L')))
}

/// A number in parentheses or brackets: an error or a test statistic.
fn is_error(text: &str) -> bool {
    let text = text.trim();
    let inner = text.strip_prefix(['(', '[']).and_then(|t| t.strip_suffix([')', ']']));
    inner.is_some_and(|t| is_number(&t.replace(' ', "")))
}

/// Add a line to `cell`. What follows a hyphen on the same height is no new
/// line: the hyphen of `1-   Introduction` does not cut a word.
fn push_line(cell: &mut Cell, words: &[usize], all: &[Word]) {
    let same_line = |line: &&mut Vec<usize>| {
        let (Some(&a), Some(&b)) = (line.last(), words.first()) else { return false };
        all[a].run.text.ends_with('-')
            && (all[a].baseline - all[b].baseline).abs() <= all[b].size * 0.22
            && all[a].x1() <= all[b].x0()
    };
    match cell.last_mut().filter(same_line) {
        Some(line) => line.extend(words),
        None => cell.push(words.to_vec()),
    }
}

/// Whether `next` can only be more of the same cell as `text`: another item of
/// its list, or the rest of a phrase that a narrow column broke early.
fn goes_on(text: &str, next: &str) -> bool {
    let open = text.split_whitespace().count() >= 3 && !text.ends_with(['.', '?', '!', ';', ':']);
    let aside = next.starts_with('(') && !text.ends_with(')');
    next.starts_with(BULLETS) || (open && (aside || next.starts_with(char::is_lowercase)))
}

/// `2024`, the name of a column more often than a value.
fn is_year(text: &str) -> bool {
    text.len() == 4 && text.parse::<u32>().is_ok_and(|year| (1900..2100).contains(&year))
}

/// `1.`, `1-`, `12:`, `(3)` or `[4]`, alone or in front of a text.
fn is_item_number(text: &str) -> bool {
    let Some(first) = text.split_whitespace().next() else { return false };
    let bare = first.trim_start_matches(['(', '[']);
    let digits = bare.trim_end_matches(['.', ':', ')', ']', '-', '–']);
    digits.len() < bare.len() && digits.len() <= 3 && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Whether `rule` is drawn for `column`: over its middle and most of its width.
fn covers(rule: &Rect, column: &Column) -> bool {
    let shared = rule.x1.min(column.x1) - rule.x0.max(column.x0);
    rule.x0 - 2.0 <= column.center()
        && column.center() <= rule.x1 + 2.0
        && shared >= column.width() * 0.5
}

/// Height between `y0` and `y1` covered by `rules`, counting overlaps once.
fn covered_height<'r>(rules: impl Iterator<Item = &'r Rect>, y0: f32, y1: f32) -> f32 {
    let mut pieces: Vec<(f32, f32)> =
        rules.map(|r| (r.y0.max(y0), r.y1.min(y1))).filter(|(a, b)| a < b).collect();
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut covered, mut reach) = (0.0, y0);
    for (a, b) in pieces {
        covered += (b - a.max(reach)).max(0.0);
        reach = reach.max(b);
    }
    covered
}

fn overlapped(columns: &[Column], segment: &Segment) -> Vec<usize> {
    let hits = columns.iter().enumerate().filter(|(_, c)| {
        let overlap = segment.x1.min(c.x1) - segment.x0.max(c.x0);
        overlap > 0.5 || (overlap >= 0.0 && segment.width() <= 1.0)
    });
    hits.map(|(i, _)| i).collect()
}

/// Columns are learned from the lines with most cells, then widened by the
/// others. A cell over two known columns spans them and teaches nothing.
///
/// The first `header` lines are above the first rule across the table.
fn find_columns(lines: &[TableLine], header: usize) -> Vec<Column> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    // Among equals the rows first: a label over two columns that is seen before
    // them would pass for a wide cell of one of them.
    order.sort_by_key(|&i| std::cmp::Reverse(lines[i].segments.len()));
    if let Some((_, rest)) = order.split_first_mut() {
        // In the header, from the bottom up.
        let place = |i: usize| if i < header { lines.len() - i } else { i };
        rest.sort_by_key(|&i| (std::cmp::Reverse(lines[i].segments.len()), i < header, place(i)));
    }

    let mut columns: Vec<Column> = Vec::new();
    let mut loose: Vec<(usize, Segment)> = Vec::new();
    for (rank, &i) in order.iter().enumerate() {
        for segment in &lines[i].segments {
            match overlapped(&columns, segment)[..] {
                [] if rank == 0 => columns.push(Column { x0: segment.x0, x1: segment.x1 }),
                [] => loose.push((i, segment.clone())),
                [c] => {
                    columns[c].x0 = columns[c].x0.min(segment.x0);
                    columns[c].x1 = columns[c].x1.max(segment.x1);
                }
                _ => {}
            }
        }
        // Widening may have made two columns touch: keep them apart.
        columns.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        for c in 1..columns.len() {
            if columns[c].x0 < columns[c - 1].x1 {
                let middle = (columns[c].x0 + columns[c - 1].x1) * 0.5;
                columns[c - 1].x1 = middle;
                columns[c].x0 = middle;
            }
        }
    }

    // Cells that fit no column: a sparse column the fullest lines leave empty,
    // or a short cell centered in the gutter of the columns it spans.
    loose.retain(|(_, s)| overlapped(&columns, s).is_empty());
    loose.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
    let mut clusters: Vec<(Column, Vec<usize>)> = Vec::new();
    for (line, s) in loose {
        match clusters.last_mut() {
            Some((c, members)) if s.x0 < c.x1 => {
                c.x1 = c.x1.max(s.x1);
                members.push(line);
            }
            _ => clusters.push((Column { x0: s.x0, x1: s.x1 }, vec![line])),
        }
    }
    let known = columns.clone();
    for (column, members) in clusters {
        let position = known.iter().take_while(|c| c.x1 <= column.x0).count();
        let beside_neighbor = members.iter().any(|&l| {
            let neighbors = [position.checked_sub(1), Some(position)];
            neighbors.into_iter().flatten().filter_map(|n| known.get(n)).any(|n| {
                lines[l].segments.iter().any(|s| s.x1.min(n.x1) - s.x0.max(n.x0) > 0.5)
            })
        });
        let outside = position == 0 || position == known.len();
        let clear = !known.iter().any(|c| column.x0 < c.x1 && c.x0 < column.x1);
        if clear && (outside || (beside_neighbor && members.len() >= 2)) {
            columns.push(column);
        }
    }
    columns.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    columns
}

/// Cut segments that hold the cells of several columns because these are only
/// a word space apart in this line. A text that spans the columns also has
/// spaces near their gutters, so every piece must line up with its column. And
/// where the line between two columns stops, their cells are merged.
fn split_joined_cells(lines: &mut [TableLine], columns: &[Column], words: &[Word], vertical: &[Rect]) {
    let mut known: Vec<Vec<(f32, f32)>> = vec![Vec::new(); columns.len()];
    for segment in lines.iter().flat_map(|l| &l.segments) {
        if let [c] = overlapped(columns, segment)[..] {
            known[c].push((segment.x0, segment.x1));
        }
    }
    for line in lines {
        // Only rows with most of their cells: a text alone in its line spans.
        let covered: usize = line.segments.iter().map(|s| overlapped(columns, s).len()).sum();
        if covered * 2 < columns.len() {
            continue;
        }
        let merged = |segment: &Segment| {
            overlapped(columns, segment).windows(2).any(|pair| {
                let (a, b) = (columns[pair[0]].x1, columns[pair[1]].x0);
                let between = |r: &&Rect| {
                    let x = (r.x0 + r.x1) * 0.5;
                    x >= a - 1.0 && x <= b + 1.0 && r.height() >= line.size
                };
                vertical.iter().any(|r| between(&r)) && !rule_between(vertical, a, b, line.y)
            })
        };
        let mut segments = Vec::with_capacity(line.segments.len());
        for segment in std::mem::take(&mut line.segments) {
            if merged(&segment) {
                segments.push(segment);
                continue;
            }
            match split_at_gutters(&segment, columns, words, line.size) {
                Some(pieces) if {
                    // The space between words of one text is about 0.25 em.
                    let strict =
                        pieces.windows(2).any(|w| w[1].1.x0 - w[0].1.x1 <= line.size * 0.3);
                    pieces.iter().all(|(c, piece)| lines_up(piece, &known[*c], strict))
                } =>
                {
                    segments.extend(pieces.into_iter().map(|(_, piece)| piece));
                }
                _ => segments.push(segment),
            }
        }
        line.segments = segments;
    }
}

/// One piece per column under `segment`, or `None` if it does not split so.
fn split_at_gutters(
    segment: &Segment,
    columns: &[Column],
    words: &[Word],
    size: f32,
) -> Option<Vec<(usize, Segment)>> {
    let hit = overlapped(columns, segment);
    if hit.len() < 2 {
        return None;
    }
    let mut groups: Vec<Vec<usize>> = vec![Vec::new()];
    let mut end = f32::NEG_INFINITY;
    for &w in &segment.words {
        let start = words[w].x0();
        let over_gutter = hit.windows(2).any(|pair| {
            end <= columns[pair[1]].x0 + 1.0 && start >= columns[pair[0]].x1 - 1.0
        });
        if over_gutter && end.is_finite() && start - end >= size * 0.08 {
            groups.push(Vec::new());
        }
        groups.last_mut()?.push(w);
        end = end.max(words[w].x1());
    }
    if groups.len() != hit.len() {
        return None;
    }
    let pieces = groups.into_iter().map(|g| Segment::new(g, words));
    let placed: Vec<(usize, Segment)> = hit.iter().copied().zip(pieces).collect();
    placed.iter().all(|(c, piece)| overlapped(columns, piece) == [*c]).then_some(placed)
}

/// Whether `piece` shares its left edge, right edge or middle with a good part
/// of the cells of its column.
///
/// With `strict` most of the cells have to agree: a label over two columns
/// ("Homem branco" over `n` and `%`) lines up with a few of them by chance.
fn lines_up(piece: &Segment, cells: &[(f32, f32)], strict: bool) -> bool {
    let tolerance = if strict { 1.0 } else { 2.0 };
    let agree = |edge: &dyn Fn(f32, f32) -> f32| {
        let own = edge(piece.x0, piece.x1);
        cells.iter().filter(|(x0, x1)| (edge(*x0, *x1) - own).abs() <= tolerance).count()
    };
    let best = agree(&|a, _| a).max(agree(&|_, b| b)).max(agree(&|a, b| (a + b) * 0.5));
    best > 0 && if strict { best * 2 > cells.len() } else { best * 4 >= cells.len() }
}
