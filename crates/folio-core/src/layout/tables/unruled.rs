//! Tables drawn without a single rule: runs of lines whose cells line up.
//!
//! Author blocks, tables of contents, prompts and verse line up too, so this
//! asks for a table caption next to the rows, or for columns of numbers.

use crate::model::Rect;

use super::grid::Grid;
use super::regions::starts_table_caption;
use super::words::{TableLine, Word};

/// Largest distance between rows, in ems.
const MAX_STEP: f32 = 2.6;
/// Largest distance between a table and its caption, in ems.
const CAPTION_GAP: f32 = 4.0;

/// Find tables among the `lines` of one column.
pub fn find(words: &[Word], lines: Vec<TableLine>) -> Vec<(Rect, Vec<TableLine>)> {
    let mut found = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        if lines[start].segments.len() < 2 {
            start += 1;
            continue;
        }
        let end = stretch(&lines, start);
        let table = lines[start..end].to_vec();
        if let Some(bbox) = bounds(words, &table) {
            if is_table(words, &lines, start, end, bbox) {
                found.push((bbox, table));
            }
        }
        start = end;
    }
    found
}

/// End of the rows that start at `start`: lines at a regular distance, with at
/// most one line in a row that has a single cell.
fn stretch(lines: &[TableLine], start: usize) -> usize {
    let mut end = start + 1;
    for i in start + 1..lines.len() {
        let (previous, line) = (&lines[i - 1], &lines[i]);
        let size = previous.size.max(line.size);
        if line.baseline - previous.baseline > size * MAX_STEP
            || (line.size - previous.size).abs() > 1.0
        {
            break;
        }
        if line.segments.len() >= 2 {
            end = i + 1;
        } else if i > end {
            break;
        }
    }
    end
}

fn is_table(words: &[Word], lines: &[TableLine], start: usize, end: usize, bbox: Rect) -> bool {
    let table = &lines[start..end];
    let grid = Grid::new(words, bbox, table.to_vec(), Vec::new(), Vec::new());
    if table.len() < 3 || !grid.is_convincing() || !grid.is_regular() || grid.has_sentences() {
        return false;
    }
    let caption_above = start.checked_sub(1).is_some_and(|last| {
        // The caption may take several lines.
        let near = lines[start].y - lines[last].y <= lines[last].size * CAPTION_GAP;
        near && (0..=last)
            .rev()
            .take(6)
            .take_while(|&i| i == last || lines[i + 1].y - lines[i].y <= lines[i].size * 1.8)
            .any(|i| is_caption(words, &lines[i]))
    });
    let caption_below = lines.get(end).is_some_and(|next| {
        next.y - lines[end - 1].y <= next.size * CAPTION_GAP && is_caption(words, next)
    });
    if caption_above || caption_below {
        return true;
    }
    table.len() >= 4 && grid.column_count() >= 3 && grid.numeric_share() >= 0.75
}

fn is_caption(words: &[Word], line: &TableLine) -> bool {
    line.segments.first().is_some_and(|s| starts_table_caption(&s.text(words)))
}

fn bounds(words: &[Word], lines: &[TableLine]) -> Option<Rect> {
    let members = lines.iter().flat_map(|l| &l.segments).flat_map(|s| &s.words);
    members.map(|&w| words[w].run.bbox).reduce(|a, b| a.union(&b))
}
