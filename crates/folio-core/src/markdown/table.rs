//! GFM tables.

use crate::model::{Align, Span};

use super::inline::render_spans_markdown;

/// Render a table, or `None` when it has no text at all.
///
/// Rows shorter or longer than `aligns` are padded or widen the table, so no
/// cell is ever dropped (GFM ignores cells beyond the header's).
pub(super) fn render_table(
    header: &[Vec<Span>],
    rows: &[Vec<Vec<Span>>],
    aligns: &[Align],
) -> Option<String> {
    let header: Vec<String> = header.iter().map(|c| render_cell(c)).collect();
    let rows: Vec<Vec<String>> =
        rows.iter().map(|row| row.iter().map(|c| render_cell(c)).collect()).collect();
    if header.iter().chain(rows.iter().flatten()).all(String::is_empty) {
        return None;
    }

    let columns = rows.iter().map(Vec::len).chain([header.len(), aligns.len()]).max()?;
    let mut lines = vec![render_row(&header, columns)];
    lines.push(render_row(
        &(0..columns).map(|i| delimiter(aligns.get(i).copied())).collect::<Vec<_>>(),
        columns,
    ));
    lines.extend(rows.iter().map(|row| render_row(row, columns)));
    Some(lines.join("\n"))
}

fn delimiter(align: Option<Align>) -> String {
    match align.unwrap_or_default() {
        Align::Left | Align::Justify => "---",
        Align::Center => ":---:",
        Align::Right => "---:",
    }
    .to_string()
}

fn render_row(cells: &[String], columns: usize) -> String {
    let mut line = String::from("|");
    for i in 0..columns {
        let cell = cells.get(i).map_or("", String::as_str);
        if !cell.is_empty() {
            line.push(' ');
            line.push_str(cell);
        }
        line.push_str(" |");
    }
    line
}

/// One cell on one line, with every `|` escaped. Unlike in prose this includes
/// code spans: GFM splits a row into cells before it parses inline content.
fn render_cell(spans: &[Span]) -> String {
    let rendered = render_spans_markdown(spans);
    let mut out = String::with_capacity(rendered.len());
    let mut backslashes = 0usize;
    for (i, word) in rendered.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
            backslashes = 0;
        }
        for ch in word.chars() {
            if ch == '|' && backslashes % 2 == 0 {
                out.push('\\');
            }
            backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
            out.push(ch);
        }
    }
    // A backslash at the end would escape nothing today, but keep it away from
    // the closing pipe whatever a reader does with the space in between.
    if backslashes % 2 == 1 {
        out.push('\\');
    }
    out
}
