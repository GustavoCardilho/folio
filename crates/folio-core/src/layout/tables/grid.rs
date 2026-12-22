//! From the lines of a table region to a grid of cells.

use crate::model::{Align, Block, Lang, Rect, Span};

use super::super::blocks::merge_lines_to_spans;
use super::super::lines::{normalize_spans, push_merged_span, Line};
use super::words::{is_number, rule_between, Segment, TableLine, Word};

/// Slack when comparing a rule with the table's width (points).
const RULE_SLACK: f32 = 4.0;
/// Largest distance between the middle of a cell and the middle of the columns
/// it is centered over (points).
const CENTER_TOLERANCE: f32 = 3.0;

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
        let columns = find_columns(&lines);
        let mut grid =
            Self { words, bbox, lines, horizontal, vertical, columns };
        if let Some(framed) = grid.framed_columns() {
            grid.columns = framed;
        }
        split_joined_cells(&mut grid.lines, &grid.columns, words);
        grid
    }

    /// Columns of a table whose vertical rules divide it in three or more parts.
    ///
    /// Each part is studied on its own. Spaces inside it only are gutters if the
    /// header has labels on both sides: a framed cell can hold several numbers.
    fn framed_columns(&self) -> Option<Vec<Column>> {
        let mut xs: Vec<(f32, f32)> =
            self.vertical.iter().map(|r| ((r.x0 + r.x1) * 0.5, r.height())).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut frames: Vec<(f32, f32)> = Vec::new();
        for (x, height) in xs {
            match frames.last_mut() {
                Some((last, total)) if x - *last <= 2.0 => *total += height,
                _ => frames.push((x, height)),
            }
        }
        let bbox = self.bbox;
        frames.retain(|(x, height)| {
            *height >= bbox.height() * 0.6 && *x > bbox.x0 + 3.0 && *x < bbox.x1 - 3.0
        });
        if frames.len() < 2 {
            return None;
        }

        // The second band counts too: the first may hold only a spanning title.
        let header: Vec<usize> = self.bands().into_iter().take(2).flatten().take(4).collect();
        let mut columns = Vec::new();
        for f in 0..=frames.len() {
            let x0 = if f == 0 { bbox.x0 - 5.0 } else { frames[f - 1].0 };
            let x1 = frames.get(f).map_or(bbox.x1 + 5.0, |(x, _)| *x);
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
            if labels >= 2 {
                columns.extend(find_columns(&part));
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
        let framed = !ruled_columns && self.full_rules().len() <= 2;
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
        // Text set sideways has no lines to speak of.
        if count(&|w| w.run.bbox.height() > w.run.size * 2.0) * 4 >= total {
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
        prose_columns < 2 || (ruled_columns && self.full_rules().len() >= 3)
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
            let covered: f32 = self
                .vertical
                .iter()
                .filter(|r| {
                    let x = (r.x0 + r.x1) * 0.5;
                    x >= pair[0].x1 - 2.0 && x <= pair[1].x0 + 2.0
                })
                .map(|r| (r.y1.min(y1) - r.y0.max(y0)).max(0.0))
                .sum();
            covered >= (y1 - y0) * 0.6
        })
    }

    /// Line indices between consecutive full-width rules.
    fn bands(&self) -> Vec<Vec<usize>> {
        let rules = self.full_rules();
        let mut bands: Vec<Vec<usize>> = Vec::new();
        let mut current = usize::MAX;
        for (i, line) in self.lines.iter().enumerate() {
            let band = rules.iter().filter(|y| **y < line.y).count();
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
                        // In a gutter: over the two columns around it.
                        let right = self.columns.iter().take_while(|c| c.x1 <= segment.center()).count();
                        let max = self.columns.len() - 1;
                        (right.saturating_sub(1).min(max), right.min(max))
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

    /// The column a body cell belongs to: the first of those it spans.
    fn body_column(&self, line: &TableLine, all: &[Placed], i: usize) -> usize {
        let placed = &all[i];
        let (first, last, x0, x1) = self.section(placed, line.y);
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

    // --- Rows --------------------------------------------------------------

    pub fn cells(&self) -> Cells {
        let bands = self.bands();
        let (header_lines, body) = self.split_header(&bands);
        let header = self.header_row(&header_lines);
        let rows = body.iter().flat_map(|band| self.band_rows(band)).collect();
        Cells { header, rows }
    }

    fn split_header(&self, bands: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
        let Some(first) = bands.first() else { return (Vec::new(), Vec::new()) };
        let numeric_rows = first
            .iter()
            .filter(|&&l| {
                let segments = &self.lines[l].segments;
                let numbers =
                    segments.iter().filter(|s| is_number(&s.text(self.words).replace(' ', ""))).count();
                segments.len() * 2 > self.columns.len() && numbers * 2 >= segments.len()
            })
            .count();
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

        let mut header = first.clone();
        let mut next = 1;
        while next + 1 < bands.len() && bands[next].len() <= 2 && self.has_open_span(&header) {
            header.extend(&bands[next]);
            next += 1;
        }
        (header, bands[next..].to_vec())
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
                let (first, last) = self.ruled_span(line, &placed, p).unwrap_or(own);
                last > first && !(first..=last).any(labelled)
            })
        })
    }

    /// Join the header lines into one row. A cell over several columns is
    /// repeated in front of the label of each.
    fn header_row(&self, header: &[usize]) -> Row {
        let mut row: Row = vec![Vec::new(); self.columns.len()];
        for (i, &l) in header.iter().enumerate() {
            let line = &self.lines[l];
            let placed = self.place(line);
            let below: Vec<Vec<Placed>> =
                header[i + 1..].iter().map(|&b| self.place(&self.lines[b])).collect();
            let labelled =
                |c: usize| below.iter().flatten().any(|p| p.first <= c && c <= p.last);
            for p in 0..placed.len() {
                let (first, last) = self.header_span(line, &placed, p, &below, &labelled);
                let targets: Vec<usize> = (first..=last).filter(|&c| labelled(c)).collect();
                if first == last || targets.is_empty() {
                    row[first].push(placed[p].segment.words.clone());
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
            return None;
        }
        Some((*covered.first()?, *covered.last()?))
    }

    /// Rows of the lines between two full-width rules.
    fn band_rows(&self, band: &[usize]) -> Vec<Row> {
        let (Some(&top), Some(&bottom)) = (band.first(), band.last()) else { return Vec::new() };
        let (y0, y1) = (self.lines[top].y, self.lines[bottom].y);

        // Rules under some columns only: the others span several rows.
        let mut cuts: Vec<&Rect> = self
            .horizontal
            .iter()
            .filter(|r| !self.is_full(r) && r.y0 > y0 && r.y1 < y1)
            .filter(|r| self.columns.iter().filter(|c| covers(r, c)).count() >= 1)
            .collect();
        cuts.sort_by(|a, b| a.y0.total_cmp(&b.y0));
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
        parts.iter().flat_map(|part| self.part_rows(part)).collect()
    }

    fn part_rows(&self, lines: &[PlacedLine]) -> Vec<Row> {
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
        let complete =
            lines.iter().filter(|line| (1..self.columns.len()).all(|c| has(line, c)));
        let whole = self.columns_are_ruled(y0 - 2.0, y1 + 2.0)
            && (complete.count() <= 1 || self.columns_wrap(lines))
            && !(self.bands_hold_rows() && covers_all(&lines[0]))
            && (labels <= 1 || self.column_wraps(lines, 0));
        if whole {
            let mut inside: Vec<Vec<&Segment>> = vec![Vec::new(); self.columns.len()];
            for (column, segment) in lines.iter().flat_map(|(_, cells)| cells) {
                inside[*column].push(segment);
            }
            return vec![inside.into_iter().map(side_by_side).collect()];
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
            let continues = label.is_empty() && previous.is_some_and(|p| self.continues(p, *l));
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

    /// Whether some band has several full rows, so that rules only separate
    /// groups of rows, even though every column has a frame.
    fn bands_hold_rows(&self) -> bool {
        self.bands().iter().skip(1).any(|band| {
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

    /// Whether `line` holds the rest of the wrapped cells of `previous`.
    fn continues(&self, previous: usize, line: usize) -> bool {
        let (above, below) = (&self.lines[previous], &self.lines[line]);
        if below.baseline - above.baseline > above.size.max(below.size) * 1.7 {
            return false;
        }
        let (upper, lower) = (self.place(above), self.place(below));
        let all_wrap = lower.iter().all(|p| {
            upper
                .iter()
                .find(|u| u.first == p.first && u.last == p.last)
                .is_some_and(|u| self.wraps(u.segment, p.segment, p.first, below.size))
        });
        if !all_wrap {
            return false;
        }
        if lower.iter().all(|p| p.first == 0) {
            // Only the row label: a new label is as likely as a wrapped one.
            let ends = upper[0].segment.text(self.words);
            let starts = lower[0].segment.text(self.words);
            return starts.starts_with(|c: char| c.is_lowercase() || c == '(')
                || ends.ends_with(['-', ',', '&', '/']);
        }
        true
    }

    /// Whether the first word of `next` did not fit after `segment`, so that
    /// both are lines of one wrapped cell.
    fn wraps(&self, segment: &Segment, next: &Segment, column: usize, size: f32) -> bool {
        let width = self.columns[column].width();
        let text = segment.text(self.words);
        if width < size * 6.0 || !(text.contains(' ') || text.ends_with('-')) {
            return false;
        }
        let Some(&word) = next.words.first() else { return false };
        let word = self.words[word].run.bbox.width();
        segment.width() + size * 0.25 + word > width
    }

    // --- Output ------------------------------------------------------------

    fn cell_spans(&self, cell: &Cell, lang: Lang) -> Vec<Span> {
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
                Line::from_runs(0, runs.into_iter().map(|(_, run)| run).collect())
            })
            .collect();
        merge_lines_to_spans(&lines, lang)
    }

    pub fn into_block(self, cells: Cells, lang: Lang) -> Block {
        let mut header: Vec<Vec<Span>> =
            cells.header.iter().map(|c| self.cell_spans(c, lang)).collect();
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
            .map(|row| row.iter().map(|c| self.cell_spans(c, lang)).collect())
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
fn side_by_side(segments: Vec<&Segment>) -> Cell {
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
        cell.extend(block.into_iter().map(|i| segments[i].words.clone()));
    }
    cell
}

/// At least five words, most of them made of letters.
fn is_phrase(text: &str) -> bool {
    let words = text.split_whitespace().count();
    let letters = |w: &&str| w.chars().filter(|c| c.is_alphabetic()).count() >= 2;
    words >= 5 && text.split_whitespace().filter(letters).count() * 2 > words
}

fn covers(rule: &Rect, column: &Column) -> bool {
    rule.x0 - 2.0 <= column.center() && column.center() <= rule.x1 + 2.0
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
fn find_columns(lines: &[TableLine]) -> Vec<Column> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(lines[i].segments.len()));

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
/// spaces near their gutters, so every piece must line up with its column.
fn split_joined_cells(lines: &mut [TableLine], columns: &[Column], words: &[Word]) {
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
        let mut segments = Vec::with_capacity(line.segments.len());
        for segment in std::mem::take(&mut line.segments) {
            match split_at_gutters(&segment, columns, words, line.size) {
                Some(pieces) if pieces.iter().all(|(c, piece)| lines_up(piece, &known[*c])) => {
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
fn lines_up(piece: &Segment, cells: &[(f32, f32)]) -> bool {
    let agree = |edge: &dyn Fn(f32, f32) -> f32| {
        let own = edge(piece.x0, piece.x1);
        cells.iter().filter(|(x0, x1)| (edge(*x0, *x1) - own).abs() <= 2.0).count()
    };
    let best = agree(&|a, _| a).max(agree(&|_, b| b)).max(agree(&|a, b| (a + b) * 0.5));
    best > 0 && best * 4 >= cells.len()
}
