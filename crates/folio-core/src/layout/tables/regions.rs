//! Which parts of a page may be tables, judging by its ruling lines.

use crate::model::Rect;

use super::super::lines::is_finite_rect;
use super::words::{build_lines, is_number, is_phrase, Segment, TableLine, Word};

/// Rules of one table start and end at the same place, give or take this.
const SAME_EXTENT: f32 = 1.5;
/// Shortest rule that can delimit a table (points).
const MIN_WIDTH: f32 = 40.0;
/// Widest empty strip between the two halves of one table (points).
const MAX_STRIP: f32 = 30.0;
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
    /// Vertical rules that cross `area`, even if most of them is outside.
    pub fn vertical_in(&self, area: &Rect) -> Vec<Rect> {
        let crosses = |r: &&Rect| {
            let x = (r.x0 + r.x1) * 0.5;
            x >= area.x0 - 2.0 && x <= area.x1 + 2.0 && r.y1 > area.y0 && r.y0 < area.y1
        };
        self.vertical.iter().filter(crosses).copied().collect()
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

/// Drop the rules that belong to the text and not to a table: underlines of
/// links and headings, and fraction bars.
///
/// An underline hugs the baseline and ends with its text. The border of a cell
/// leaves some padding, and a rule under a group of columns is wider than its
/// label.
pub fn without_underlines(rules: Rules, page: &PageWords) -> Rules {
    let underlines = |r: &Rect| {
        let y = (r.y0 + r.y1) * 0.5;
        // No text is so large that its baseline is further than this.
        page.between(y - 40.0, y + 1.0)
            .filter(|w| {
                let drop = y - w.run.baseline;
                drop >= -w.size * 0.05
                    && drop <= w.size * 0.3
                    && w.x1() > r.x0 + 0.5
                    && w.x0() < r.x1 - 0.5
            })
            .map(|w| (w.x0(), w.x1()))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .is_some_and(|(x0, x1)| r.x0 >= x0 - 1.0 && r.x1 <= x1 + 1.0)
    };
    // Lines that go down from both ends make it the top of a box, however near
    // the text above is.
    let opens_box = |r: &Rect| {
        [r.x0, r.x1].iter().all(|x| {
            rules.vertical.iter().any(|v| {
                ((v.x0 + v.x1) * 0.5 - x).abs() <= 2.0
                    && (v.y0 - r.y1).abs() <= 2.0
                    && v.height() >= 5.0
            })
        })
    };
    let horizontal =
        rules.horizontal.iter().filter(|r| !underlines(r) || opens_box(r)).copied().collect();
    Rules { horizontal, vertical: rules.vertical }
}

/// An empty strip from `x0` to `x1`, and the rules that end on both sides of it.
struct Strip {
    x0: f32,
    x1: f32,
    pairs: Vec<(Rect, Rect)>,
}

/// Join the rules of a table that has an empty strip from top to bottom, with
/// its own lines on each side. The strip separates two groups of columns; two
/// tables side by side seldom have all their rows level, and have two captions.
pub fn join_halves(rules: Rules, page: &PageWords) -> Rules {
    let mut sorted = rules.horizontal.clone();
    sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let level = |a: &Rect, b: &Rect| (a.y0 - b.y0).abs() <= 1.0;
    // Every pair of neighbors on one level, by the strip between them.
    let mut strips: Vec<Strip> = Vec::new();
    for a in &sorted {
        let next = sorted
            .iter()
            .filter(|b| level(a, b) && b.x0 > a.x1)
            .min_by(|x, y| x.x0.total_cmp(&y.x0));
        let Some(b) = next.filter(|b| b.x0 - a.x1 <= MAX_STRIP) else { continue };
        let same = |s: &&mut Strip| {
            (s.x0 - a.x1).abs() <= SAME_EXTENT && (s.x1 - b.x0).abs() <= SAME_EXTENT
        };
        match strips.iter_mut().find(same) {
            Some(strip) => strip.pairs.push((*a, *b)),
            None => strips.push(Strip { x0: a.x1, x1: b.x0, pairs: vec![(*a, *b)] }),
        }
    }
    let mut horizontal = rules.horizontal;
    for Strip { x0, x1, pairs } in strips {
        let (Some(first), Some(last)) = (pairs.first(), pairs.last()) else { continue };
        let area = Rect::new(x0, first.0.y0 - 1.0, x1, last.0.y1 + 1.0);
        // On both sides no level without its other half.
        let halves = |side: &dyn Fn(&Rect) -> bool| {
            let within = |r: &&Rect| r.y0 >= area.y0 && r.y1 <= area.y1 && side(r);
            sorted.iter().filter(within).count()
        };
        let left = halves(&|r| (r.x1 - x0).abs() <= SAME_EXTENT);
        let right = halves(&|r| (r.x0 - x1).abs() <= SAME_EXTENT);
        let empty = !page.between(area.y0, area.y1).any(|w| w.x1() > x0 + 1.0 && w.x0() < x1 - 1.0);
        let own_caption = page.between(area.y0 - 40.0, area.y1 + 40.0).any(|w| {
            w.x0() >= x1 - 2.0 && w.x0() <= x1 + 60.0 && is_caption_label(&w.run.text)
        });
        if pairs.len() < 4 || left != right || left != pairs.len() || !empty || own_caption {
            continue;
        }
        for (a, b) in pairs {
            horizontal.retain(|r| *r != a && *r != b);
            horizontal.push(a.union(&b));
        }
    }
    Rules { horizontal, vertical: rules.vertical }
}

/// The words of a page, ordered from top to bottom to look them up by height.
pub struct PageWords<'a> {
    pub words: &'a [Word],
    order: Vec<usize>,
}

impl<'a> PageWords<'a> {
    pub fn new(words: &'a [Word]) -> Self {
        let mut order: Vec<usize> = (0..words.len()).collect();
        order.sort_by(|&a, &b| words[a].y().total_cmp(&words[b].y()));
        Self { words, order }
    }

    fn indices(&self, y0: f32, y1: f32) -> &[usize] {
        let start = self.order.partition_point(|&w| self.words[w].y() < y0);
        let end = self.order.partition_point(|&w| self.words[w].y() <= y1);
        self.order.get(start..end).unwrap_or_default()
    }

    fn between(&self, y0: f32, y1: f32) -> impl Iterator<Item = &'a Word> + '_ {
        self.indices(y0, y1).iter().map(|&w| &self.words[w])
    }

    /// Indices of the words inside `area`.
    pub fn inside(&self, area: &Rect) -> Vec<usize> {
        let hits = self.indices(area.y0, area.y1).iter().copied();
        hits.filter(|&w| contains(area, &self.words[w])).collect()
    }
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
pub fn find(page: &PageWords, rules: &Rules) -> Vec<Region> {
    let mut stacks: Vec<Vec<Rect>> = Vec::new();
    for group in same_extent(&rules.horizontal) {
        let mut stack: Vec<Rect> = vec![group[0]];
        for rule in &group[1..] {
            let previous = stack[stack.len() - 1];
            if !same_table(page, &previous, rule, rules) {
                stacks.push(std::mem::take(&mut stack));
            }
            stack.push(*rule);
        }
        stacks.push(stack);
    }
    let stacks = join_lone_rules(page, rules, stacks);

    let mut regions: Vec<Region> = Vec::new();
    for stack in &stacks {
        let stack = without_titles(page, rules, stack);
        let (Some(first), Some(last)) = (stack.first(), stack.last()) else { continue };
        if is_algorithm(page, rules, first) {
            continue;
        }
        // Rows outside the rules reach no further than the next stack.
        let across = |r: &Rect| r.x0 < first.x1 && r.x1 > first.x0;
        let others = || stacks.iter().flatten().filter(|r| across(r));
        let above = others().filter(|r| r.y1 < first.y0).map(|r| r.y1).fold(f32::NEG_INFINITY, f32::max);
        let below = others().filter(|r| r.y0 > last.y1).map(|r| r.y0).fold(f32::INFINITY, f32::min);
        regions.extend(grow(page, rules, stack, above, below));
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

/// Word processors often draw the first or last rule of a table a little
/// longer or shorter than the others. Such a rule is alone in its stack, and
/// joins the nearest one if both cover nearly the same width.
fn join_lone_rules(page: &PageWords, rules: &Rules, mut stacks: Vec<Vec<Rect>>) -> Vec<Vec<Rect>> {
    let alike = |a: &Rect, b: &Rect| {
        let shared = a.x1.min(b.x1) - a.x0.max(b.x0);
        shared >= (a.x1.max(b.x1) - a.x0.min(b.x0)) * 0.93
    };
    // Three rules already close a table: only more rows can follow the last.
    let has_rows = |stack: &[Rect], upper: &Rect, lower: &Rect| {
        let (x0, x1) = (upper.x0.min(lower.x0), upper.x1.max(lower.x1));
        let lines = lines_between(page, rules, x0, x1, upper.y1, lower.y0);
        stack.len() < 3 || lines.iter().filter(|l| l.segments.len() >= 2).count() * 2 >= lines.len()
    };
    let mut i = 0;
    while i < stacks.len() {
        let [lone] = stacks[i][..] else {
            i += 1;
            continue;
        };
        // The stack that ends right above it, or else starts right below.
        let upper = (0..stacks.len())
            .filter(|&j| j != i && bottom(&stacks[j]) <= lone.y0 && alike(&stacks[j][0], &lone))
            .max_by(|&a, &b| bottom(&stacks[a]).total_cmp(&bottom(&stacks[b])))
            .filter(|&j| {
                let last = stacks[j][stacks[j].len() - 1];
                same_table(page, &last, &lone, rules) && has_rows(&stacks[j], &last, &lone)
            });
        let lower = || {
            (0..stacks.len())
                .filter(|&j| j != i && stacks[j][0].y0 >= lone.y1 && alike(&stacks[j][0], &lone))
                .min_by(|&a, &b| stacks[a][0].y0.total_cmp(&stacks[b][0].y0))
                .filter(|&j| {
                    let first = stacks[j][0];
                    same_table(page, &lone, &first, rules) && has_rows(&stacks[j], &lone, &first)
                })
        };
        let Some(j) = upper.or_else(lower) else {
            i += 1;
            continue;
        };
        stacks[j].push(lone);
        stacks[j].sort_by(|a, b| a.y0.total_cmp(&b.y0));
        stacks.remove(i);
        // Another lone rule may have been waiting for this one.
        i = 0;
    }
    stacks
}

fn lines_between(page: &PageWords, rules: &Rules, x0: f32, x1: f32, y0: f32, y1: f32) -> Vec<TableLine> {
    let area = Rect::new(x0, y0, x1, y1);
    build_lines(page.words, &page.inside(&area), &rules.vertical_in(&area))
}

/// Whether one of two rules is the border of a closed box that the other is not
/// part of: the first line of a framed note does not end what is above it.
fn crosses_box(rules: &Rules, upper: &Rect, lower: &Rect) -> bool {
    // Lines at both ends of `rule`, going from it up or down.
    let sides = |rule: &Rect, down: bool| {
        [rule.x0, rule.x1].iter().all(|x| {
            rules.vertical.iter().any(|v| {
                let reaches = if down {
                    v.y0 <= rule.y1 + 2.0 && v.y1 >= rule.y1 + 5.0
                } else {
                    v.y1 >= rule.y0 - 2.0 && v.y0 <= rule.y0 - 5.0
                };
                ((v.x0 + v.x1) * 0.5 - x).abs() <= 2.0 && reaches
            })
        })
    };
    let opens = sides(lower, true) && !sides(lower, false) && !sides(upper, true);
    let closes = sides(upper, false) && !sides(upper, true) && !sides(lower, false);
    opens || closes
}

/// Whether `lines`, between two rules, go on with the columns of a box that
/// ends or starts at one of them: often only the header has lines around it.
fn keeps_columns(rules: &Rules, lines: &[TableLine], upper: &Rect, lower: &Rect) -> bool {
    let dividers = |rule: &Rect, up: bool| -> Vec<f32> {
        let ends = |v: &&Rect| {
            let past = if up { v.y0 <= rule.y0 - 5.0 } else { v.y1 >= rule.y1 + 5.0 };
            past && v.y0 <= rule.y1 + 2.0
                && v.y1 >= rule.y0 - 2.0
                && v.x0 > rule.x0 + 3.0
                && v.x1 < rule.x1 - 3.0
        };
        rules.vertical.iter().filter(ends).map(|v| (v.x0 + v.x1) * 0.5).collect()
    };
    let same = |xs: Vec<f32>| {
        let part = |x: f32| xs.iter().filter(|d| **d < x).count();
        !xs.is_empty()
            && !lines.is_empty()
            && lines.iter().all(|l| {
                l.segments.iter().all(|s| part(s.x0 + 1.0) == part(s.x1 - 1.0))
                    && l.segments.windows(2).any(|w| part(w[0].x0 + 1.0) != part(w[1].x0 + 1.0))
            })
    };
    same(dividers(upper, true)) || same(dividers(lower, false))
}

/// Whether what lies between two rules can be part of one table.
fn same_table(page: &PageWords, upper: &Rect, lower: &Rect, rules: &Rules) -> bool {
    let (x0, x1) = (upper.x0.min(lower.x0), upper.x1.max(lower.x1));
    let lines = lines_between(page, rules, x0, x1, upper.y1, lower.y0);
    let Some(size) = lines.iter().map(|l| l.size).reduce(f32::max) else {
        return lower.y0 - upper.y1 <= 12.0;
    };
    if crosses_box(rules, upper, lower) && !keeps_columns(rules, &lines, upper, lower) {
        return false;
    }
    let mut y = upper.y1;
    for line in &lines {
        if line.y - y > size * MAX_BLANK
            || leaves(page, line, x0, x1)
            || (is_caption(page.words, line) && !is_label(page.words, line, x0, x1))
        {
            return false;
        }
        y = line.y;
    }
    lower.y0 - y <= size * MAX_BLANK && !is_running_text(page.words, &lines, rules, upper, lower)
}

/// Whether `line` is only `Figure 5`, and neither at the left side nor in the
/// middle, where a caption would be: it is the label of a column.
fn is_label(words: &[Word], line: &TableLine, x0: f32, x1: f32) -> bool {
    let [only] = &line.segments[..] else { return false };
    let text = only.text(words);
    text.split_whitespace().count() <= 3
        && !starts_table_caption(&text)
        && only.x0 - x0 > line.size * 3.0
        && (only.center() - (x0 + x1) * 0.5).abs() > line.size
}

/// Whether the lines between two rules are paragraphs. How wide they are says
/// nothing: the text of a page is often narrower than the rules of its header.
fn is_running_text(words: &[Word], lines: &[TableLine], rules: &Rules, upper: &Rect, lower: &Rect) -> bool {
    if lines.len() < 3 {
        return false;
    }
    let height = lower.y0 - upper.y1;
    let framed = rules.vertical.iter().any(|r| {
        let x = (r.x0 + r.x1) * 0.5;
        x > upper.x0 + 3.0
            && x < upper.x1 - 3.0
            && r.y1.min(lower.y0) - r.y0.max(upper.y1) >= height * 0.8
    });
    // The sides of a box that go on past one of the rules: a long title in a
    // merged cell. More lines than this are a framed text above or below.
    let goes_on = |x: f32| {
        rules.vertical.iter().any(|r| {
            ((r.x0 + r.x1) * 0.5 - x).abs() <= 2.0
                && r.y0 <= upper.y1 + 2.0
                && r.y1 >= lower.y0 - 2.0
                && (r.y0 <= upper.y0 - 5.0 || r.y1 >= lower.y1 + 5.0)
        })
    };
    if framed || (lines.len() <= 4 && goes_on(upper.x0) && goes_on(upper.x1)) {
        return false;
    }
    let split = lines.iter().filter(|l| l.segments.len() >= 2).count();
    let sentences =
        lines.iter().filter(|l| matches!(&l.segments[..], [s] if is_phrase(&s.text(words)))).count();
    // No line has two cells, or so few that they cannot be the rows.
    (split == 0 && sentences > 0) || (sentences * 2 > lines.len() && split * 6 < lines.len())
}

/// The rules of `stack` without those that only enclose a title above the
/// table or a note below it: one or two lines of text and no second cell.
fn without_titles<'s>(page: &PageWords, rules: &Rules, stack: &'s [Rect]) -> &'s [Rect] {
    let is_title = |upper: &Rect, lower: &Rect, labelled: bool| {
        let lines = lines_between(page, rules, upper.x0, upper.x1, upper.y1, lower.y0);
        !lines.is_empty()
            && lines.iter().all(|l| l.segments.len() == 1)
            && (labelled || lines.iter().any(|l| is_phrase(&l.segments[0].text(page.words))))
    };
    let mut rest = stack;
    // In a closed box, a text alone in its row is a merged cell instead.
    let boxed = |above: &Rect, below: &Rect| {
        let area = Rect::new(above.x0, above.y1, above.x1, below.y0);
        let crossing = |r: &&Rect| {
            r.y1.min(area.y1) - r.y0.max(area.y0) >= area.height() * 0.8
        };
        rules.vertical_in(&area).iter().any(|r| crossing(&r))
    };
    while let [first, second, _, ..] = rest {
        // "Tabela 2" alone above its rule, and the title itself below it.
        let above = lines_between(page, rules, first.x0, first.x1, first.y0 - 30.0, first.y0);
        let labelled = above.last().is_some_and(|l| {
            let words: usize = l.segments.iter().map(|s| s.words.len()).sum();
            first.y0 - l.y <= l.size * 2.5 && is_caption(page.words, l) && words <= 3
        });
        if boxed(first, second) || !is_title(first, second, labelled) {
            break;
        }
        rest = &rest[1..];
    }
    while let [_, .., above, last] = rest {
        // A source, a link or a note.
        if boxed(above, last) || !is_title(above, last, true) {
            break;
        }
        rest = &rest[..rest.len() - 1];
    }
    rest
}

/// Whether the rules starting with `first` enclose an algorithm: its title is
/// a caption, but what follows is a listing.
fn is_algorithm(page: &PageWords, rules: &Rules, first: &Rect) -> bool {
    let above = lines_between(page, rules, first.x0, first.x1, first.y0 - 30.0, first.y0);
    above.last().is_some_and(|l| {
        let title = l.segments[0].text(page.words).to_lowercase();
        first.y0 - l.y <= l.size * 2.5
            && title.starts_with("algor")
            && is_caption(page.words, l)
    })
}

/// Whether the text of `line` goes on past the sides of the region.
fn leaves(page: &PageWords, line: &TableLine, x0: f32, x1: f32) -> bool {
    let (Some(first), Some(last)) = (line.segments.first(), line.segments.last()) else {
        return false;
    };
    // Wider than the spaces of justified text, narrower than a column gutter.
    let near = line.size;
    first.x0 < x0 - line.size * 0.4
        || last.x1 > x1 + line.size * 0.4
        || page.between(line.y - 1.5, line.y + 1.5).any(|w| {
            (w.x1() <= first.x0 && first.x0 - w.x1() <= near && w.x0() < x0)
                || (w.x0() >= last.x1 && w.x0() - last.x1 <= near && w.x1() > x1)
        })
}

/// "Table 3: ...", "Tabela 3 - ...", "Quadro 3. ..." (also figures).
pub fn is_caption(words: &[Word], line: &TableLine) -> bool {
    line.segments.first().is_some_and(|s| {
        let text = s.text(words);
        // `Figure 1a | Figure 1b` are the labels of two columns.
        let alone = line.segments.len() == 1 || text.split_whitespace().count() >= 4;
        starts_caption(&text) && (alone || text.trim_end().ends_with([':', '.']))
    })
}

fn is_caption_label(word: &str) -> bool {
    let label = word.trim_end_matches('.').to_lowercase();
    ["table", "tab", "tabela", "quadro"].contains(&label.as_str())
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
fn grow(page: &PageWords, rules: &Rules, stack: &[Rect], above: f32, below: f32) -> Option<Region> {
    let first = stack.first()?;
    let x0 = stack.iter().map(|r| r.x0).fold(first.x0, f32::min);
    let x1 = stack.iter().map(|r| r.x1).fold(first.x1, f32::max);
    let mut bbox = Rect::new(x0, first.y0, x1, bottom(stack));

    // Lines between columns that go on past the first or last rule show that
    // the table does too: its border is often only the edge of a color.
    let columns: Vec<&Rect> = rules
        .vertical
        .iter()
        .filter(|v| v.x0 > x0 + 3.0 && v.x1 < x1 - 3.0)
        .collect();
    let past = |edge: f32, up: bool| {
        let reaching: Vec<f32> = columns
            .iter()
            .filter(|v| v.y0 <= edge + 2.0 && v.y1 >= edge - 2.0)
            .map(|v| if up { v.y0 } else { v.y1 })
            .filter(|y| if up { *y < edge - 5.0 } else { *y > edge + 5.0 })
            .collect();
        let pick = if up { f32::min } else { f32::max };
        if reaching.len() >= 2 { reaching.into_iter().reduce(pick) } else { None }
    };
    bbox.y0 = past(bbox.y0, true).unwrap_or(bbox.y0);
    bbox.y1 = past(bbox.y1, false).unwrap_or(bbox.y1);

    let tall = 200.0;
    let upper = lines_between(page, rules, x0, x1, (bbox.y0 - tall).max(above), bbox.y0);
    let lower_end = if stack.len() == 1 { bbox.y1 + tall * 4.0 } else { bbox.y1 + tall * 2.0 };
    let lower = lines_between(page, rules, x0, x1, bbox.y1, lower_end.min(below));

    let inner = lines_between(page, rules, x0, x1, bbox.y0, bbox.y1);
    let start = if inner.is_empty() { &lower } else { &inner };
    let up = adjacent_rows(page, upper.iter().rev(), start, bbox.y0, x0, x1);
    if let Some(last) = up.last() {
        bbox.y0 = last.y - last.size;
    }
    if let Some(top) = banded_header(page, rules, &bbox, start) {
        bbox.y0 = top;
    }
    let inside = if inner.is_empty() { &upper } else { &inner };
    let down = adjacent_rows(page, lower.iter(), inside, bbox.y1, x0, x1);
    if let Some(last) = down.last() {
        bbox.y1 = last.y + last.size * 0.6;
    }

    let weak = stack.len() == 1;
    if weak && (up.is_empty() || down.len() < 2) {
        return None;
    }
    Some(Region { bbox, weak })
}

/// The top of a header above `table` that is told apart by its color, with no
/// rule around it: only one between a group name and the labels of its columns.
fn banded_header(page: &PageWords, rules: &Rules, table: &Rect, inside: &[TableLine]) -> Option<f32> {
    let size = inside.first()?.size;
    let group = rules.horizontal.iter().rev().find(|r| {
        let near = r.y1 < table.y0 && table.y0 - r.y1 <= size * 2.5;
        near && r.x0 > table.x0 + size && r.x1 <= table.x1 + 3.0
    })?;
    let labels = lines_between(page, rules, group.x0, group.x1, group.y1, table.y0);
    let [labels] = labels.as_slice() else { return None };
    let names = lines_between(page, rules, group.x0, group.x1, group.y0 - size * 1.8, group.y0);
    let [name] = names.as_slice() else { return None };
    let center = (group.x0 + group.x1) * 0.5;
    let centered = name.segments.len() == 1 && (name.segments[0].center() - center).abs() <= 3.0;
    let top = name.y - name.size;
    // Nothing else may be cut by the new top of the table.
    let header = lines_between(page, rules, table.x0, table.x1, top, table.y0);
    let fits = !header.iter().any(|l| leaves(page, l, table.x0, table.x1) || is_caption(page.words, l));
    (centered && fits && labels.segments.len() >= 2 && shares_columns(labels, inside)).then_some(top)
}

/// Lines next to a rule that look like rows of its table, nearest first.
fn adjacent_rows<'l>(
    page: &PageWords,
    lines: impl Iterator<Item = &'l TableLine>,
    inside: &[TableLine],
    edge: f32,
    x0: f32,
    x1: f32,
) -> Vec<&'l TableLine> {
    let mut rows: Vec<&TableLine> = Vec::new();
    let mut y = edge;
    // Distance between two rows, if known to be larger than usual.
    let mut pitch = 0.0_f32;
    for line in lines {
        let reach = line.size * if rows.is_empty() { 2.2 } else { 1.7 };
        let close = (line.y - y).abs() <= reach.max(pitch);
        let wordy = |s: &Segment| s.words.len() >= 5 && s.width() > (x1 - x0) * 0.35;
        // A long label is no sentence when all the rest are values.
        let value = |s: &Segment| is_number(&s.text(page.words).replace(' ', ""));
        let labelled = line.segments.len() >= 3 && line.segments[1..].iter().all(value);
        let is_row = line.segments.len() >= 2
            // A lone short label on top of a column whose label wraps.
            || (rows.first().is_some_and(|r| r.segments.len() >= 3)
                && line.segments.iter().all(|s| s.width() <= (x1 - x0) * 0.25));
        if !close
            || !is_row
            || (!labelled && line.segments.iter().any(wordy))
            || leaves(page, line, x0, x1)
            || is_caption(page.words, line)
        {
            break;
        }
        // The first one decides, so it has to share columns with the table.
        if rows.is_empty() && !shares_columns(line, inside) {
            if !matches_labels(line, inside) {
                break;
            }
            pitch = (line.y - inside[0].y).abs().min(line.size * 2.5);
        }
        rows.push(line);
        y = line.y;
    }
    rows
}

/// Whether `line` has one cell for each label of a header alone between its
/// rules, and each is nearest to its own: centered labels over numbers at the
/// right of their columns have no edge in common.
fn matches_labels(line: &TableLine, table: &[TableLine]) -> bool {
    let [header] = table else { return false };
    let (labels, cells) = (&header.segments, &line.segments);
    let nearest = |x: f32| {
        let distance = |i: &usize| (labels[*i].center() - x).abs();
        (0..labels.len()).min_by(|a, b| distance(a).total_cmp(&distance(b)))
    };
    labels.len() >= 3
        && labels.len() == cells.len()
        && cells.iter().enumerate().all(|(i, c)| nearest(c.center()) == Some(i))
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
