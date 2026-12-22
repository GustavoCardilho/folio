//! Obsidian Markdown writer: [`Document`] -> note text.
//!
//! Owned by the writer workstream. See design spec "Markdown output".

mod frontmatter;
mod inline;
mod paths;
mod table;

use crate::model::{Align, Block, Document, Figure, Lang, Span};

pub use paths::{note_file_name, slug};

#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    /// Folder (relative to the note) holding this note's images, e.g.
    /// `"assets/my-article"`. Figures render as `![[<assets_dir>/<file>]]`.
    pub assets_dir: String,
    /// Wrap centered/right-aligned non-heading paragraphs in
    /// `<p align="...">` instead of rendering them as plain paragraphs.
    pub keep_alignment: bool,
    /// ISO-8601 timestamp written as `converted_at` in frontmatter.
    pub converted_at: String,
    /// Content identity (hex SHA-256) of the source PDF, written as `source_id`
    /// after `source` when non-empty.
    pub source_id: String,
}

/// Render a structured [`Document`] into an Obsidian Markdown note.
pub fn render(doc: &Document, opts: &RenderOptions) -> String {
    let mut sections: Vec<String> = Vec::new();
    sections.push(frontmatter::render_frontmatter(&doc.meta, opts));

    let mut pending_refs: Vec<String> = Vec::new();
    let mut footnotes: Vec<(&str, &[Span])> = Vec::new();

    for block in &doc.blocks {
        match block {
            Block::Footnote { label, spans } => {
                footnotes.push((label.as_str(), spans.as_slice()));
            }
            Block::Reference { spans } => {
                if let Some(item) = render_reference_item(spans) {
                    pending_refs.push(item);
                }
            }
            other => {
                flush_references(&mut pending_refs, &mut sections);
                if let Some(rendered) = render_block(other, doc.meta.lang, opts) {
                    sections.push(rendered);
                }
            }
        }
    }

    flush_references(&mut pending_refs, &mut sections);

    if let Some(fn_section) = render_footnotes(&footnotes) {
        sections.push(fn_section);
    }

    normalize_output(without_soft_hyphens(sections.join("\n\n")))
}

/// Soft hyphens are invisible, but split a word for search and for the reader's
/// spelling. Those of joined lines are gone by now; what is left goes too.
fn without_soft_hyphens(text: String) -> String {
    if !text.contains('\u{AD}') {
        return text;
    }
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{AD}' {
            clean.push(c);
            continue;
        }
        // The space of a line end that was not joined.
        let mut rest = chars.clone();
        if rest.next() == Some(' ') && rest.next().is_some_and(char::is_lowercase) {
            chars.next();
        }
    }
    clean
}

fn flush_references(pending_refs: &mut Vec<String>, sections: &mut Vec<String>) {
    if !pending_refs.is_empty() {
        sections.push(pending_refs.join("\n"));
        pending_refs.clear();
    }
}

fn render_block(block: &Block, lang: Lang, opts: &RenderOptions) -> Option<String> {
    match block {
        Block::Heading { level, spans } => render_heading(*level, spans),
        Block::Paragraph { spans, align } => render_paragraph(spans, *align, opts),
        Block::List { ordered, items } => render_list(*ordered, items),
        Block::Abstract { spans } => render_abstract(spans, lang),
        Block::Figure(fig) => Some(render_figure(fig, opts)),
        Block::Table { header, rows, aligns } => table::render_table(header, rows, aligns),
        Block::Preformatted { text } => Some(render_preformatted(text)),
        Block::Footnote { .. } | Block::Reference { .. } => unreachable!(),
    }
}

fn render_heading(level: u8, spans: &[Span]) -> Option<String> {
    let hashes = "#".repeat(level.clamp(1, 6) as usize);
    let all_bold = spans
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .all(|s| s.bold);
    let rendered = if all_bold && spans.iter().any(|s| s.bold) {
        let unbolded: Vec<Span> = spans
            .iter()
            .cloned()
            .map(|mut s| {
                s.bold = false;
                s
            })
            .collect();
        inline::render_spans_markdown(&unbolded)
    } else {
        inline::render_spans_markdown(spans)
    };
    let single_line = collapse_newlines_to_space(&rendered);
    if single_line.is_empty() {
        return None;
    }
    Some(format!("{hashes} {single_line}"))
}

fn render_paragraph(spans: &[Span], align: Align, opts: &RenderOptions) -> Option<String> {
    if opts.keep_alignment && matches!(align, Align::Center | Align::Right) {
        let html = inline::render_spans_html(spans);
        let trimmed = html.trim();
        if trimmed.is_empty() {
            return None;
        }
        let attr = match align {
            Align::Center => "center",
            Align::Right => "right",
            Align::Left | Align::Justify => unreachable!(),
        };
        return Some(format!("<p align=\"{attr}\">{trimmed}</p>"));
    }

    let rendered = normalize_newlines(&inline::render_spans_markdown(spans));
    let trimmed = rendered.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(inline::escape_markdown_line_starts(trimmed))
}

fn render_list(ordered: bool, items: &[Vec<Span>]) -> Option<String> {
    let mut rendered_items: Vec<String> = Vec::new();
    let mut index = 1usize;

    for item_spans in items {
        let rendered = normalize_newlines(&inline::render_spans_markdown(item_spans));
        let trimmed = rendered.trim();
        if trimmed.is_empty() {
            continue;
        }
        let escaped = inline::escape_markdown_line_starts(trimmed);
        let prefix = if ordered {
            let p = format!("{index}. ");
            index += 1;
            p
        } else {
            "- ".to_string()
        };
        rendered_items.push(format_prefixed_item(&prefix, &escaped));
    }

    if rendered_items.is_empty() {
        None
    } else {
        Some(rendered_items.join("\n"))
    }
}

fn render_reference_item(spans: &[Span]) -> Option<String> {
    let rendered = normalize_newlines(&inline::render_spans_markdown(spans));
    let trimmed = rendered.trim();
    if trimmed.is_empty() {
        return None;
    }
    let escaped = inline::escape_markdown_line_starts(trimmed);
    Some(format_prefixed_item("- ", &escaped))
}

fn format_prefixed_item(prefix: &str, text: &str) -> String {
    let indent = " ".repeat(prefix.len());
    let mut out = String::with_capacity(prefix.len() + text.len());
    for (idx, line) in text.split('\n').enumerate() {
        if idx == 0 {
            out.push_str(prefix);
            out.push_str(line);
        } else {
            out.push('\n');
            if !line.trim().is_empty() {
                out.push_str(&indent);
                out.push_str(line);
            }
        }
    }
    out
}

fn render_abstract(spans: &[Span], lang: Lang) -> Option<String> {
    let rendered = normalize_newlines(&inline::render_spans_markdown(spans));
    let trimmed = rendered.trim();
    if trimmed.is_empty() {
        return None;
    }
    let escaped = inline::escape_markdown_line_starts(trimmed);
    let label = match lang {
        Lang::En => "Abstract",
        Lang::Pt => "Resumo",
    };

    let mut out = format!("> [!abstract] {label}");
    for line in escaped.split('\n') {
        let clean = line.trim_end_matches([' ', '\t']);
        if clean.is_empty() {
            out.push_str("\n>");
        } else {
            out.push_str("\n> ");
            out.push_str(clean);
        }
    }
    Some(out)
}

fn render_figure(fig: &Figure, opts: &RenderOptions) -> String {
    let dir = opts.assets_dir.trim_matches('/');
    let file = fig.file.trim_start_matches('/');
    let target = if dir.is_empty() {
        file.to_string()
    } else {
        format!("{dir}/{file}")
    };

    let mut out = format!("![[{target}]]");
    if let Some(caption) = fig.caption.as_deref() {
        let single_line = collapse_newlines_to_space(caption);
        if !single_line.is_empty() {
            let escaped = inline::escape_markdown_plain(&single_line);
            out.push_str("\n*");
            out.push_str(&escaped);
            out.push('*');
        }
    }
    out
}

fn render_preformatted(text: &str) -> String {
    let normalized = normalize_newlines(text);
    let body = normalized.trim_end_matches('\n');

    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for ch in body.chars() {
        if ch == '`' {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }
    let fence = "`".repeat(max_run.max(2) + 1);

    if body.is_empty() {
        format!("{fence}text\n{fence}")
    } else {
        format!("{fence}text\n{body}\n{fence}")
    }
}

fn render_footnotes(footnotes: &[(&str, &[Span])]) -> Option<String> {
    let mut rendered: Vec<String> = Vec::new();

    for &(label, spans) in footnotes {
        let clean_label = label.trim();
        if clean_label.is_empty() {
            continue;
        }
        let text = normalize_newlines(&inline::render_spans_markdown(spans));
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let escaped = inline::escape_markdown_line_starts(trimmed);
        let mut entry = String::new();
        for (idx, line) in escaped.split('\n').enumerate() {
            if idx == 0 {
                entry.push_str(&format!("[^{clean_label}]: {line}"));
            } else {
                entry.push('\n');
                if !line.trim().is_empty() {
                    entry.push_str("    ");
                    entry.push_str(line);
                }
            }
        }
        rendered.push(entry);
    }

    if rendered.is_empty() {
        None
    } else {
        Some(rendered.join("\n"))
    }
}

fn normalize_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

fn collapse_newlines_to_space(s: &str) -> String {
    let normalized = normalize_newlines(s);
    let mut out = String::with_capacity(normalized.len());
    let mut prev_space = false;
    for ch in normalized.trim().chars() {
        if ch == '\n' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            prev_space = ch == ' ' || ch == '\t';
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// Enforce output invariants:
/// - LF line endings
/// - No trailing spaces/tabs on any line
/// - No more than one blank line in a row
/// - Ends with a single trailing newline
fn normalize_output(raw: String) -> String {
    let normalized = normalize_newlines(&raw);
    let mut out = String::with_capacity(normalized.len() + 1);
    let mut consecutive_blank_lines = 0usize;

    for (idx, line) in normalized.split('\n').enumerate() {
        let trimmed = line.trim_end_matches([' ', '\t']);
        if trimmed.is_empty() {
            consecutive_blank_lines += 1;
            if consecutive_blank_lines > 1 {
                continue;
            }
        } else {
            consecutive_blank_lines = 0;
        }
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(trimmed);
    }

    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
    out
}
