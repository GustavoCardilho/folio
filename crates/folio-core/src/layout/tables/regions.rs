//! Which parts of a page may be tables, judging by its ruling lines.

use crate::model::Rect;

use super::super::lines::is_finite_rect;
use super::words::{build_lines, Segment, TableLine, Word};

/// Rules of one table start and end at the same place, give or take this.
const SAME_EXTENT: f32 = 1.5;
/// Shortest rule that can delimit a table (points).
const MIN_WIDTH: f32 = 40.0;
/// Largest empty height inside a table, in ems.
const MAX_BLANK: f32 = 4.0;

pub struct Rules {
    pub horizontal: Vec<Rect>,
    pub vertical: Vec<Rect>,
}

impl Rules {
    pub fn horizontal_in(&self, area: &Rect) -> Vec<Rect> {
        inside(&self.horizontal, area)
    }
    pub fn vertical_in(&self, area: &Rect) -> Vec<Rect> {
        inside(&self.vertical, area)
    }
}

fn inside(rules: &[Rect], area: &Rect) -> Vec<Rect> {
    let hit = |r: &&Rect| {
        let (x, y) = ((r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5);
        x >= area.x0 - 2.0 && x <= area.x1 + 2.0 && y >= area.y0 - 2.0 && y <= area.y1 + 2.0
    };
    rules.iter().filter(hit).copied().collect()
}

/// The page's rules outside `figures`, by direction.
pub fn usable_rules(rules: &[Rect], figures: &[Rect]) -> Rules {
    let in_figure = |r: &Rect| {
        let (x, y) = ((r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5);
        figures.iter().any(|f| x >= f.x0 - 2.0 && x <= f.x1 + 2.0 && y >= f.y0 - 2.0 && y <= f.y1 + 2.0)
    };
    let (horizontal, vertical) = rules
        .iter()
        .filter(|r| is_finite_rect(r) && !in_figure(r))
        .partition(|r| r.width() >= r.height());
    Rules { horizontal, vertical }
}

pub struct Region {
    pub bbox: Rect,
    /// Only one rule: the table needs more evidence.
    pub weak: bool,
}

pub fn contains(area: &Rect, word: &Word) -> bool {
    let x = (word.x0() + word.x1()) * 0.5;
    let y = word.y();
    x >= area.x0 - 3.0 && x <= area.x1 + 3.0 && y >= area.y0 && y <= area.y1
}

/// Candidate regions, largest first.
pub fn find(words: &[Word], rules: &Rules) -> Vec<Region> {
    let mut regions: Vec<Region> = Vec::new();
    for group in same_extent(&rules.horizontal) {
        let mut stack: Vec<Rect> = vec![group[0]];
        let mut stacks: Vec<Vec<Rect>> = Vec::new();
        for rule in &group[1..] {
            let previous = stack[stack.len() - 1];
            if !same_table(words, &previous, rule, rules) {
                stacks.push(std::mem::take(&mut stack));
            }
            stack.push(*rule);
        }
        stacks.push(stack);
        for (i, stack) in stacks.iter().enumerate() {
            let above = if i > 0 { bottom(&stacks[i - 1]) } else { f32::NEG_INFINITY };
            let below = stacks.get(i + 1).map_or(f32::INFINITY, |s| s[0].y0);
            regions.extend(grow(words, rules, stack, above, below));
        }
    }
    let area = |r: &Region| r.bbox.width() * r.bbox.height();
    regions.sort_by(|a, b| a.weak.cmp(&b.weak).then(area(b).total_cmp(&area(a))));
    regions
}

fn bottom(stack: &[Rect]) -> f32 {
    stack.last().map_or(f32::NEG_INFINITY, |r| r.y1)
}

/// Horizontal rules grouped by extent, each group from top to bottom.
fn same_extent(rules: &[Rect]) -> Vec<Vec<Rect>> {
    let mut sorted: Vec<Rect> = rules.iter().filter(|r| r.width() >= MIN_WIDTH).copied().collect();
    sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut groups: Vec<Vec<Rect>> = Vec::new();
    for rule in sorted {
        let same = |g: &&mut Vec<Rect>| {
            (g[0].x0 - rule.x0).abs() <= SAME_EXTENT && (g[0].x1 - rule.x1).abs() <= SAME_EXTENT
        };
        match groups.iter_mut().find(same) {
            Some(group) => group.push(rule),
            None => groups.push(vec![rule]),
        }
    }
    groups
}

fn lines_between(words: &[Word], rules: &Rules, x0: f32, x1: f32, y0: f32, y1: f32) -> Vec<TableLine> {
    let area = Rect::new(x0, y0, x1, y1);
    let members: Vec<usize> = (0..words.len()).filter(|&w| contains(&area, &words[w])).collect();
    build_lines(words, &members, &rules.vertical_in(&area))
}

/// Whether what lies between two rules can be part of one table.
fn same_table(words: &[Word], upper: &Rect, lower: &Rect, rules: &Rules) -> bool {
    let (x0, x1) = (upper.x0.min(lower.x0), upper.x1.max(lower.x1));
    let lines = lines_between(words, rules, x0, x1, upper.y1, lower.y0);
    let Some(size) = lines.iter().map(|l| l.size).reduce(f32::max) else {
        return lower.y0 - upper.y1 <= 12.0;
    };
    let mut y = upper.y1;
    for line in &lines {
        if line.y - y > size * MAX_BLANK || leaves(words, line, x0, x1) || is_caption(words, line) {
            return false;
        }
        y = line.y;
    }
    if lower.y0 - y > size * MAX_BLANK {
        return false;
    }
    let prose = lines.iter().filter(|l| is_prose(l, x0, x1)).count();
    prose < 3 || prose * 2 <= lines.len()
}

/// A line of text that fills the whole width.
fn is_prose(line: &TableLine, x0: f32, x1: f32) -> bool {
    matches!(&line.segments[..], [s] if s.words.len() >= 6 && s.width() >= (x1 - x0) * 0.8)
}

/// Whether the text of `line` goes on past the sides of the region.
fn leaves(words: &[Word], line: &TableLine, x0: f32, x1: f32) -> bool {
    let (Some(first), Some(last)) = (line.segments.first(), line.segments.last()) else {
        return false;
    };
    // Wider than the spaces of justified text, narrower than a column gutter.
    let near = line.size;
    first.x0 < x0 - line.size * 0.4
        || last.x1 > x1 + line.size * 0.4
        || words.iter().any(|w| {
            (w.y() - line.y).abs() <= 1.5
                && ((w.x1() <= first.x0 && first.x0 - w.x1() <= near && w.x0() < x0)
                    || (w.x0() >= last.x1 && w.x0() - last.x1 <= near && w.x1() > x1))
        })
}

/// "Table 3: ...", "Tabela 3 - ...", "Quadro 3. ..." (also figures).
pub fn is_caption(words: &[Word], line: &TableLine) -> bool {
    line.segments.first().is_some_and(|s| starts_caption(&s.text(words)))
}

pub fn starts_caption(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let Some(label) = parts.next() else { return false };
    let label = label.trim_end_matches('.').to_lowercase();
    let known = [
        "table", "tab", "tabela", "quadro", "figure", "fig", "figura", "gráfico", "algorithm", "algoritmo",
    ];
    known.contains(&label.as_str())
        && parts.next().is_some_and(|number| {
            let number = number.trim_end_matches([':', '.', '-', '–', '—']);
            number.len() <= 6
                && number.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
                && (number.chars().any(|c| c.is_ascii_digit())
                    || number.chars().all(|c| matches!(c, 'I' | 'V' | 'X')))
        })
}

/// Like [`starts_caption`], but only for tables, and not for a sentence that
/// begins with "Table 3 shows".
pub fn starts_table_caption(text: &str) -> bool {
    let figure = ["fig", "grá", "alg"];
    let start = text.trim_start().to_lowercase();
    let mut words = text.split_whitespace().skip(1);
    let ends = |w: &str| w.ends_with([':', '.', '-', '–', '—']);
    starts_caption(text)
        && !figure.iter().any(|f| start.starts_with(f))
        && (words.next().is_some_and(ends)
            || words.next().is_none_or(|w| ends(w) && w.chars().count() == 1))
}

/// The region of a stack of rules, with the rows that lie outside its first
/// and last rule (a header without a rule above, a body without one below).
fn grow(words: &[Word], rules: &Rules, stack: &[Rect], above: f32, below: f32) -> Option<Region> {
    let first = stack.first()?;
    let (x0, x1) = (first.x0, first.x1);
    let mut bbox = Rect::new(x0, first.y0, x1, bottom(stack));

    let tall = 200.0;
    let upper = lines_between(words, rules, x0, x1, (bbox.y0 - tall).max(above), bbox.y0);
    let lower_end = if stack.len() == 1 { bbox.y1 + tall * 4.0 } else { bbox.y1 + tall * 2.0 };
    let lower = lines_between(words, rules, x0, x1, bbox.y1, lower_end.min(below));

    let inner = lines_between(words, rules, x0, x1, bbox.y0, bbox.y1);
    let start = if inner.is_empty() { &lower } else { &inner };
    let up = adjacent_rows(words, upper.iter().rev(), start, bbox.y0, x0, x1);
    if let Some(last) = up.last() {
        bbox.y0 = last.y - last.size;
    }
    let inside = if inner.is_empty() { &upper } else { &inner };
    let down = adjacent_rows(words, lower.iter(), inside, bbox.y1, x0, x1);
    if let Some(last) = down.last() {
        bbox.y1 = last.y + last.size * 0.6;
    }

    let weak = stack.len() == 1;
    if weak && (up.is_empty() || down.len() < 2) {
        return None;
    }
    Some(Region { bbox, weak })
}

/// Lines next to a rule that look like rows of its table, nearest first.
fn adjacent_rows<'l>(
    words: &[Word],
    lines: impl Iterator<Item = &'l TableLine>,
    inside: &[TableLine],
    edge: f32,
    x0: f32,
    x1: f32,
) -> Vec<&'l TableLine> {
    let mut rows: Vec<&TableLine> = Vec::new();
    let mut y = edge;
    for line in lines {
        let close = (line.y - y).abs() <= line.size * if rows.is_empty() { 2.2 } else { 1.7 };
        let wordy = |s: &Segment| s.words.len() >= 5 && s.width() > (x1 - x0) * 0.35;
        let is_row = line.segments.len() >= 2
            // A lone short label on top of a column whose label wraps.
            || (rows.first().is_some_and(|r| r.segments.len() >= 3)
                && line.segments.iter().all(|s| s.width() <= (x1 - x0) * 0.25));
        if !close
            || !is_row
            || line.segments.iter().any(wordy)
            || leaves(words, line, x0, x1)
            || is_caption(words, line)
        {
            break;
        }
        // The first one decides, so it has to share columns with the table.
        if rows.is_empty() && !shares_columns(line, inside) {
            break;
        }
        rows.push(line);
        y = line.y;
    }
    rows
}

/// Whether at least two cells of `line` line up with cells of a line in `table`.
fn shares_columns(line: &TableLine, table: &[TableLine]) -> bool {
    table.iter().any(|other| {
        let matches = line.segments.iter().filter(|a| {
            other.segments.iter().any(|b| {
                (a.x0 - b.x0).abs() <= 1.2
                    || (a.x1 - b.x1).abs() <= 1.2
                    || (a.center() - b.center()).abs() <= 1.2
            })
        });
        matches.count() >= 2 && line.segments.len() <= other.segments.len() + 1
    })
}

#[cfg(test)]
mod tests {
    use super::starts_caption;

    #[test]
    fn recognizes_captions_in_english_and_portuguese() {
        for text in ["Table 3: Results", "Tabela 2 - Dados", "Quadro 1. Etapas", "Table C.1: Overlap", "TABLE IV"] {
            assert!(starts_caption(text), "{text}");
        }
        for text in ["Table of contents", "Tables 3", "Model 1", "table", "Table (3)"] {
            assert!(!starts_caption(text), "{text}");
        }
    }
}
