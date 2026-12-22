//! Table detection and reconstruction.
//!
//! Tables are found before column detection, because their gaps would confuse
//! it, and their text is taken out of the page:
//!
//! 1. Horizontal rules with the same extent delimit a region ([`regions`]).
//!    Most academic tables have nothing else.
//! 2. The words of the region become lines cut into segments ([`words`]).
//! 3. Columns are learned from the fullest lines, rows from the rules and from
//!    how cells wrap ([`grid`]).
//!
//! Tables without rules ([`layout_without_unruled`]) are looked for later, and
//! need more evidence.
//!
//! A region whose grid is not convincing is left alone: its text goes through
//! the normal flow, exactly as if there were no table detection. Every word of
//! an accepted region ends up in a cell, so text is never lost.

mod furniture;
mod grid;
mod regions;
mod unruled;
mod vocabulary;
mod words;

use crate::model::{Block, Lang, Page, Rect, TextRun};

use super::columns::{layout_page, PageLayout};
pub use furniture::without_page_rules;
use grid::Grid;
pub(crate) use regions::starts_table_caption;
use regions::PageWords;
pub use vocabulary::Vocabulary;
use words::{build_lines, join_stacked, split_words, Word};

/// Pages with more words than this are not worth the time (nor real tables).
const MAX_WORDS: usize = 20_000;

/// A table and where it was on its page.
#[derive(Debug, Clone)]
pub struct FoundTable {
    pub page: u32,
    pub bbox: Rect,
    pub block: Block,
}

/// Find the ruled tables of a page and return them with the runs that are not
/// part of any. `figures` are areas to ignore: plots have rules too.
pub fn extract_ruled(
    page: u32,
    page_rules: &[Rect],
    runs: Vec<TextRun>,
    figures: &[Rect],
    lang: Lang,
    vocabulary: &Vocabulary,
) -> (Vec<FoundTable>, Vec<TextRun>) {
    let rules = regions::usable_rules(page_rules, figures);
    if rules.horizontal.is_empty() || runs.is_empty() {
        return (Vec::new(), runs);
    }
    let mut words = split_words(&runs);
    let part_of = join_stacked(&mut words);
    if words.is_empty() || words.len() > MAX_WORDS {
        return (Vec::new(), runs);
    }

    let page_words = PageWords::new(&words);
    let rules = regions::without_underlines(rules, &page_words);
    let rules = regions::join_halves(rules, &page_words);
    let mut used = vec![false; words.len()];
    let mut tables = Vec::new();
    for region in regions::find(&page_words, &rules) {
        let mut members = page_words.inside(&region.bbox);
        members.retain(|&w| !used[w]);
        members.sort_unstable();
        if members.is_empty() {
            continue;
        }
        let vertical = rules.vertical_in(&region.bbox);
        let readable: Vec<usize> =
            members.iter().copied().filter(|&w| part_of[w].is_none() && !is_drawing(&words[w].run.text)).collect();
        let lines = build_lines(&words, &readable, &vertical);
        let mut grid = Grid::new(&words, region.bbox, lines, rules.horizontal_in(&region.bbox), vertical);
        if !grid.is_convincing() || (region.weak && !is_data(&grid)) {
            continue;
        }
        for &w in &members {
            used[w] = true;
        }
        let bbox = members.iter().fold(region.bbox, |b, &w| b.union(&words[w].run.bbox));
        let cells = grid.cells();
        tables.push(FoundTable { page, bbox, block: grid.into_block(cells, lang, vocabulary) });
    }
    if tables.is_empty() {
        return (tables, runs);
    }
    for w in 0..words.len() {
        if let Some(whole) = part_of[w] {
            used[w] = used[whole];
        }
    }
    let rest = remaining_runs(runs, &words, &used);
    (tables, rest)
}

/// Lay out a page, finding its tables without rules.
///
/// They are looked for across the page first: the gaps of such a table can pass
/// for the space between columns. What is left is searched column by column.
pub fn layout_without_unruled(
    page: &Page,
    runs: Vec<TextRun>,
    lang: Lang,
    vocabulary: &Vocabulary,
) -> (Vec<FoundTable>, PageLayout) {
    let layout = |runs: &[TextRun]| layout_page(page.number, page.width, page.height, runs);
    let everything = Rect::new(f32::MIN, f32::MIN, f32::MAX, f32::MAX);
    let (mut tables, runs) = extract_unruled(page.number, runs, &[everything], lang, vocabulary);

    let first = layout(&runs);
    if first.gutters.is_empty() {
        return (tables, first);
    }
    let columns: Vec<Rect> = first
        .slices
        .iter()
        .map(|s| Rect::new(s.bounds.x0, s.y0, s.bounds.x1, s.y1))
        .collect();
    let (more, rest) = extract_unruled(page.number, runs, &columns, lang, vocabulary);
    if more.is_empty() {
        return (tables, first);
    }
    tables.extend(more);
    (tables, layout(&rest))
}

fn extract_unruled(
    page: u32,
    runs: Vec<TextRun>,
    areas: &[Rect],
    lang: Lang,
    vocabulary: &Vocabulary,
) -> (Vec<FoundTable>, Vec<TextRun>) {
    let mut words = split_words(&runs);
    let part_of = join_stacked(&mut words);
    if words.is_empty() || words.len() > MAX_WORDS {
        return (Vec::new(), runs);
    }
    let mut used = vec![false; words.len()];
    let mut tables = Vec::new();
    for area in areas {
        let members: Vec<usize> = (0..words.len())
            .filter(|&w| !used[w] && part_of[w].is_none() && regions::contains(area, &words[w]))
            .collect();
        for (bbox, lines) in unruled::find(&words, build_lines(&words, &members, &[])) {
            for &w in lines.iter().flat_map(|l| &l.segments).flat_map(|s| &s.words) {
                used[w] = true;
            }
            let mut grid = Grid::new(&words, bbox, lines, Vec::new(), Vec::new());
            let cells = grid.cells();
            tables.push(FoundTable { page, bbox, block: grid.into_block(cells, lang, vocabulary) });
        }
    }
    if tables.is_empty() {
        return (tables, runs);
    }
    for w in 0..words.len() {
        if let Some(whole) = part_of[w] {
            used[w] = used[whole];
        }
    }
    let rest = remaining_runs(runs, &words, &used);
    (tables, rest)
}

/// Pieces of tall brackets, which math fonts put together from several glyphs.
/// They have no meaning as characters, and a cell cannot draw them.
fn is_drawing(text: &str) -> bool {
    text.chars().all(|c| c == '\u{FFFD}' || ('\u{F8E0}'..='\u{F8FF}').contains(&c))
}

/// Stricter evidence, for tables that rules do not delimit well.
fn is_data(grid: &Grid) -> bool {
    grid.lines.len() >= 3 && grid.numeric_share() >= 0.5
}

/// The runs without the words in `used`. A run that is only partly inside a
/// table keeps the rest of its words.
fn remaining_runs(runs: Vec<TextRun>, words: &[Word], used: &[bool]) -> Vec<TextRun> {
    let mut taken = vec![false; runs.len()];
    let mut whole = vec![true; runs.len()];
    for (word, &used) in words.iter().zip(used) {
        let run = word.source.0;
        if used {
            taken[run] = true;
        } else {
            whole[run] = false;
        }
    }
    let mut pieces: Vec<Vec<TextRun>> = vec![Vec::new(); runs.len()];
    for (word, &used) in words.iter().zip(used) {
        let run = word.source.0;
        if !used && taken[run] {
            pieces[run].push(word.run.clone());
        }
    }
    let mut out = Vec::with_capacity(runs.len());
    for (i, run) in runs.into_iter().enumerate() {
        if !taken[i] {
            out.push(run);
        } else if !whole[i] {
            out.append(&mut pieces[i]);
        }
    }
    out
}
