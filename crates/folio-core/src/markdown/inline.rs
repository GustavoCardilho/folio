//! Inline span merging, emphasis rendering, and Markdown/HTML escaping.

use crate::model::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpanStyle {
    bold: bool,
    italic: bool,
    monospace: bool,
    superscript: bool,
    subscript: bool,
}

impl SpanStyle {
    fn from_span(span: &Span) -> Self {
        Self {
            bold: span.bold,
            italic: span.italic,
            monospace: span.monospace,
            superscript: span.superscript,
            subscript: span.subscript,
        }
    }
}

struct MergedSpan {
    text: String,
    style: SpanStyle,
}

fn merge_spans(spans: &[Span]) -> Vec<MergedSpan> {
    let mut merged: Vec<MergedSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let style = SpanStyle::from_span(span);
        let is_ws_only = span.text.chars().all(char::is_whitespace);

        if let Some(last) = merged.last_mut() {
            if last.style == style {
                last.text.push_str(&span.text);
                continue;
            }
            if is_ws_only && last.text.chars().all(char::is_whitespace) {
                last.text.push_str(&span.text);
                continue;
            }
        }

        if !is_ws_only
            && merged.len() >= 2
            && merged.last().unwrap().text.chars().all(char::is_whitespace)
            && merged[merged.len() - 2].style == style
        {
            let ws = merged.pop().unwrap();
            let prev = merged.last_mut().unwrap();
            prev.text.push_str(&ws.text);
            prev.text.push_str(&span.text);
            continue;
        }

        merged.push(MergedSpan {
            text: span.text.clone(),
            style,
        });
    }
    merged
}

/// Split `s` into `(leading_whitespace, trimmed_core, trailing_whitespace)`.
/// If `s` is entirely whitespace, `trimmed_core` and `trailing_whitespace` are empty.
fn split_outer_whitespace(s: &str) -> (&str, &str, &str) {
    let Some((start, _)) = s.char_indices().find(|&(_, c)| !c.is_whitespace()) else {
        return (s, "", "");
    };
    let (end_idx, end_ch) = s
        .char_indices()
        .rev()
        .find(|&(_, c)| !c.is_whitespace())
        .expect("non-whitespace char already found");
    let end = end_idx + end_ch.len_utf8();
    (&s[..start], &s[start..end], &s[end..])
}

struct InlineChunk {
    text: String,
    escapable_pipes: bool,
}

/// Render a slice of [`Span`]s into Obsidian Markdown inline text.
///
/// Adjacent spans with identical styling are merged first. Emphasis and inline
/// tags wrap only the trimmed text (leaving leading/trailing spaces outside the
/// markers) and are never emitted around empty/whitespace-only spans.
pub(crate) fn render_spans_markdown(spans: &[Span]) -> String {
    let merged = merge_spans(spans);
    let mut chunks: Vec<InlineChunk> = Vec::with_capacity(merged.len() * 3);

    for span in merged {
        let (lead, core, trail) = split_outer_whitespace(&span.text);
        if !lead.is_empty() {
            chunks.push(InlineChunk {
                text: lead.to_string(),
                escapable_pipes: false,
            });
        }
        if !core.is_empty() {
            let has_wrapper = span.style.bold
                || span.style.italic
                || span.style.monospace
                || span.style.superscript
                || span.style.subscript;
            let mut rendered = if span.style.monospace {
                render_markdown_code(core)
            } else if has_wrapper {
                escape_markdown_inline_with_context(core, None, None)
            } else {
                escape_markdown_inline_with_context(
                    core,
                    lead.chars().last(),
                    trail.chars().next(),
                )
            };

            rendered = match (span.style.bold, span.style.italic) {
                (true, true) => format!("***{rendered}***"),
                (true, false) => format!("**{rendered}**"),
                (false, true) => format!("*{rendered}*"),
                (false, false) => rendered,
            };

            if span.style.subscript {
                rendered = format!("<sub>{rendered}</sub>");
            }
            if span.style.superscript {
                rendered = format!("<sup>{rendered}</sup>");
            }

            chunks.push(InlineChunk {
                text: rendered,
                escapable_pipes: !span.style.monospace,
            });
        }
        if !trail.is_empty() {
            chunks.push(InlineChunk {
                text: trail.to_string(),
                escapable_pipes: false,
            });
        }
    }

    finalize_pipes(&chunks)
}

/// Escape inline Markdown characters and apply table-risk pipe escaping to a
/// standalone plain-text line (e.g. a figure caption).
pub(crate) fn escape_markdown_plain(text: &str) -> String {
    let chunk = InlineChunk {
        text: escape_markdown_inline(text),
        escapable_pipes: true,
    };
    finalize_pipes(&[chunk])
}

/// Escape `|` only on lines where it could form a GFM/Obsidian table: a line
/// whose first non-space character is `|` or that contains 2 or more non-code
/// pipes. Pipes inside monospace code spans are never escaped.
fn finalize_pipes(chunks: &[InlineChunk]) -> String {
    let mut lines: Vec<Vec<(&str, bool)>> = vec![Vec::new()];

    for chunk in chunks {
        for (idx, part) in chunk.text.split('\n').enumerate() {
            if idx > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().unwrap().push((part, chunk.escapable_pipes));
            }
        }
    }

    let mut out = String::new();
    for (line_idx, segs) in lines.iter().enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let mut pipe_count = 0usize;
        let mut starts_with_pipe = false;
        let mut seen_non_space = false;

        for &(seg, escapable) in segs {
            for ch in seg.chars() {
                if !seen_non_space && ch != ' ' && ch != '\t' {
                    seen_non_space = true;
                    if ch == '|' && escapable {
                        starts_with_pipe = true;
                    }
                }
                if ch == '|' && escapable {
                    pipe_count += 1;
                }
            }
        }

        let escape_line_pipes = starts_with_pipe || pipe_count >= 2;
        for &(seg, escapable) in segs {
            if escape_line_pipes && escapable && seg.contains('|') {
                for ch in seg.chars() {
                    if ch == '|' {
                        out.push_str("\\|");
                    } else {
                        out.push(ch);
                    }
                }
            } else {
                out.push_str(seg);
            }
        }
    }

    out
}

/// Render a slice of [`Span`]s into inline HTML (used inside `<p align="...">`
/// blocks, since Obsidian does not parse Markdown inside HTML blocks).
pub(crate) fn render_spans_html(spans: &[Span]) -> String {
    let merged = merge_spans(spans);
    let mut out = String::new();

    for span in merged {
        let (lead, core, trail) = split_outer_whitespace(&span.text);
        push_escaped_html(&mut out, lead);
        if !core.is_empty() {
            let mut rendered = escape_html(core);
            if span.style.monospace {
                rendered = format!("<code>{rendered}</code>");
            }
            if span.style.italic {
                rendered = format!("<em>{rendered}</em>");
            }
            if span.style.bold {
                rendered = format!("<strong>{rendered}</strong>");
            }
            if span.style.subscript {
                rendered = format!("<sub>{rendered}</sub>");
            }
            if span.style.superscript {
                rendered = format!("<sup>{rendered}</sup>");
            }
            out.push_str(&rendered);
        }
        push_escaped_html(&mut out, trail);
    }

    out
}

/// Render an inline Markdown code span, expanding the backtick fence if `code`
/// contains backticks (CommonMark §6.1).
fn render_markdown_code(code: &str) -> String {
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for ch in code.chars() {
        if ch == '`' {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    let needs_pad = code.starts_with('`')
        || code.ends_with('`')
        || (code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty());
    if needs_pad {
        format!("{fence} {code} {fence}")
    } else {
        format!("{fence}{code}{fence}")
    }
}

/// Escape inline Markdown-significant characters while keeping readable prose
/// and preserving Obsidian footnote references (`[^label]`).
///
/// Brackets `[` and `]` are only escaped where they could form a Markdown link,
/// wikilink, embed, or malformed footnote (`[[`, `]]`, `](`, `][`, `[^`, `![`).
/// Pipes `|` are handled per-line in [`finalize_pipes`].
pub(crate) fn escape_markdown_inline(text: &str) -> String {
    escape_markdown_inline_with_context(text, None, None)
}

fn escape_markdown_inline_with_context(
    text: &str,
    initial_prev: Option<char>,
    trailing_next: Option<char>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut prev = initial_prev;

    while i < bytes.len() {
        let rest = &text[i..];
        let ch = rest.chars().next().unwrap();
        let ch_len = ch.len_utf8();
        let next = text[i + ch_len..].chars().next().or(trailing_next);

        match ch {
            '\\' => {
                let raw_next = text[i + ch_len..].chars().next();
                if raw_next.is_none_or(|n| n.is_ascii_punctuation() || n == '\n' || n == '\r') {
                    out.push_str("\\\\");
                } else {
                    out.push('\\');
                }
                prev = Some(ch);
                i += ch_len;
            }
            '*' => {
                // A single `*` flanked by horizontal whitespace on both sides is
                // neither left- nor right-flanking in CommonMark, so it cannot
                // open or close emphasis (e.g. `x = h * k`). Line-start `* `
                // bullets and `* * *` thematic breaks are escaped separately by
                // `escape_markdown_line_starts`.
                let flanked_by_space =
                    matches!(prev, Some(' ' | '\t')) && matches!(next, Some(' ' | '\t'));
                if flanked_by_space {
                    out.push('*');
                } else {
                    out.push_str("\\*");
                }
                prev = Some('*');
                i += ch_len;
            }
            '_' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
                prev = Some(ch);
                i += ch_len;
            }
            '[' => {
                if let Some(fref) = match_footnote_ref(rest) {
                    out.push_str(fref);
                    prev = Some(']');
                    i += fref.len();
                } else {
                    let dangerous = matches!(prev, Some('[' | ']' | '!'))
                        || matches!(next, Some('[' | '^'));
                    if dangerous {
                        out.push_str("\\[");
                    } else {
                        out.push('[');
                    }
                    prev = Some('[');
                    i += ch_len;
                }
            }
            ']' => {
                let dangerous = prev == Some(']') || matches!(next, Some(']' | '(' | '['));
                if dangerous {
                    out.push_str("\\]");
                } else {
                    out.push(']');
                }
                prev = Some(']');
                i += ch_len;
            }
            '<' => {
                if next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!')) {
                    out.push_str("\\<");
                } else {
                    out.push('<');
                }
                prev = Some(ch);
                i += ch_len;
            }
            _ => {
                out.push(ch);
                prev = Some(ch);
                i += ch_len;
            }
        }
    }

    out
}

/// If `s` begins with a valid footnote reference `[^label]`, return that slice.
fn match_footnote_ref(s: &str) -> Option<&str> {
    let after_prefix = s.strip_prefix("[^")?;
    let close = after_prefix.find(']')?;
    let label = &after_prefix[..close];
    if label.is_empty() {
        return None;
    }
    if label
        .chars()
        .all(|c| !c.is_whitespace() && !matches!(c, '[' | ']' | '\\'))
    {
        Some(&s[..2 + close + 1])
    } else {
        None
    }
}

/// Escape block-level Markdown triggers at the start of every line in a
/// paragraph or text block (`#`, `>`, ordered list `1.`, bullet `- `/`+ `, `---`).
pub(crate) fn escape_markdown_line_starts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        escape_single_line_start(line, &mut out);
    }
    out
}

fn escape_single_line_start(line: &str, out: &mut String) {
    let indent_len = line.bytes().take_while(|&b| b == b' ').count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];

    out.push_str(indent);

    if rest.starts_with('#') || rest.starts_with('>') {
        out.push('\\');
        out.push_str(rest);
        return;
    }

    if let Some(delim_offset) = ordered_list_marker_delim(rest) {
        out.push_str(&rest[..delim_offset]);
        out.push('\\');
        out.push_str(&rest[delim_offset..]);
        return;
    }

    if starts_with_bullet_or_rule(rest) {
        out.push('\\');
        out.push_str(rest);
        return;
    }

    out.push_str(rest);
}

/// If `s` starts with a CommonMark ordered-list marker (`1.` or `1)` followed by
/// whitespace or end-of-line, up to 9 digits), return the byte offset of `.`/`)`.
fn ordered_list_marker_delim(s: &str) -> Option<usize> {
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let after_digits = &s[digits..];
    let delim = after_digits.as_bytes().first().copied()?;
    if delim != b'.' && delim != b')' {
        return None;
    }
    let after_delim = after_digits.as_bytes().get(1).copied();
    if matches!(after_delim, None | Some(b' ' | b'\t')) {
        Some(digits)
    } else {
        None
    }
}

fn starts_with_bullet_or_rule(s: &str) -> bool {
    let bytes = s.as_bytes();
    match bytes.first().copied() {
        Some(b'-' | b'*') => {
            let marker = bytes[0];
            if matches!(bytes.get(1).copied(), None | Some(b' ' | b'\t')) {
                return true;
            }
            // Thematic break (`---`, `- - -`, `***`, `* * *`, etc.).
            let mut count = 0usize;
            for &b in bytes {
                if b == marker {
                    count += 1;
                } else if b != b' ' && b != b'\t' {
                    return false;
                }
            }
            count >= 3
        }
        Some(b'+') => matches!(bytes.get(1).copied(), None | Some(b' ' | b'\t')),
        _ => false,
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped_html(&mut out, text);
    out
}

fn push_escaped_html(out: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("<br>");
            }
            '\n' => out.push_str("<br>"),
            _ => out.push(ch),
        }
    }
}
