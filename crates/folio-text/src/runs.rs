//! Grouping MuPDF structured-text characters into styled [`TextRun`]s.

use std::collections::HashMap;

use folio_core::model::{Rect, TextRun, WordBreak};
use mupdf::text_page::TextBlockType;
use mupdf::{Quad, TextPage};

use crate::font::{resolve_style, strip_subset_prefix, style_from_name, FontStyle};

/// Maximum font size difference (in points) before splitting a run.
const SIZE_EPSILON: f32 = 0.1;

/// Maximum baseline y-offset difference (in points) before splitting a run.
/// Keeping this tight ensures superscripts/subscripts split into their own run.
const BASELINE_EPSILON: f32 = 0.5;

/// Horizontal gap multiplier relative to font size above which a run splits
/// (prevents merging across column gutters or wide tabular gaps).
const GAP_SIZE_FACTOR: f32 = 1.5;

/// Minimum horizontal gap threshold (in points) before splitting on a gap.
const MIN_GAP_THRESHOLD: f32 = 10.0;

#[derive(Debug)]
struct PendingRun {
    text: String,
    font: String,
    size: f32,
    style: FontStyle,
    color: u32,
    bbox: Rect,
    baseline: f32,
    breaks: Vec<WordBreak>,
}

impl PendingRun {
    fn into_text_run(self) -> TextRun {
        TextRun {
            text: self.text,
            font: self.font,
            size: self.size,
            bold: self.style.bold,
            italic: self.style.italic,
            monospace: self.style.monospace,
            color: self.color,
            bbox: self.bbox,
            baseline: self.baseline,
            breaks: self.breaks,
        }
    }

    fn can_append(
        &self,
        font: &str,
        size: f32,
        style: FontStyle,
        color: u32,
        baseline: f32,
        char_bbox: Rect,
    ) -> bool {
        if self.font != font
            || self.style != style
            || self.color != color
            || (self.size - size).abs() > SIZE_EPSILON
            || (self.baseline - baseline).abs() > BASELINE_EPSILON
        {
            return false;
        }

        // Zero-width glyphs (e.g. combining diacritics or trailing chars of an
        // expanded ligature) stay attached to the active run.
        if char_bbox.width() <= 0.0 {
            return true;
        }

        let max_gap = (self.size * GAP_SIZE_FACTOR).max(MIN_GAP_THRESHOLD);
        let gap = char_bbox.x0 - self.bbox.x1;
        if gap > max_gap {
            return false;
        }

        // Split on a large backwards horizontal jump (e.g. overlapping/reordered
        // column fragments placed on the same MuPDF line).
        if char_bbox.x1 < self.bbox.x0 {
            return false;
        }

        true
    }
}

/// Extract styled [`TextRun`]s from a MuPDF [`TextPage`] in content-stream order.
///
/// `origin_offset` is `(bounds.x0, bounds.y0)` of the page so every emitted
/// coordinate is guaranteed CropBox-relative with top-left `(0, 0)`.
pub(crate) fn extract_page_runs(
    text_page: &TextPage,
    origin_offset: (f32, f32),
    descriptors: &HashMap<String, FontStyle>,
) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let (ox, oy) = origin_offset;

    for block in text_page.blocks() {
        if block.r#type() != TextBlockType::Text {
            continue;
        }

        for line in block.lines() {
            let mut current: Option<PendingRun> = None;
            let mut pending_space = false;
            let mut soft_hyphen = None;

            for ch in line.chars() {
                let Some(value) = ch.char() else {
                    continue;
                };

                // Collapse whitespace inside a run and trim outer whitespace
                // so run bounding boxes tightly wrap visible glyphs.
                if value.is_whitespace() {
                    if current.is_some() {
                        pending_space = true;
                    }
                    continue;
                }

                // A soft hyphen only shows at the end of a line, where it tells
                // that the word goes on.
                if value == '\u{AD}' {
                    soft_hyphen = quad_to_rect(ch.quad(), ox, oy);
                    continue;
                }

                // Skip non-printable control characters and BOM.
                if value.is_control() || value == '\u{FEFF}' {
                    continue;
                }

                let origin = ch.origin();
                let baseline = origin.y - oy;
                let size = ch.size();
                if !baseline.is_finite() || !size.is_finite() || size <= 0.0 {
                    continue;
                }

                let Some(char_bbox) = quad_to_rect(ch.quad(), ox, oy) else {
                    continue;
                };

                let font_handle = ch.font();
                let clean_font = font_handle
                    .as_ref()
                    .map(|f| strip_subset_prefix(f.name()))
                    .unwrap_or("");
                soft_hyphen = None;
                let mut style =
                    resolve_style(clean_font, font_handle.as_ref(), ch.flags(), descriptors);
                // A font with few glyphs, such as a symbol font, may claim to be
                // fixed-pitch. Code is not written in Greek or Chinese.
                if value >= '\u{370}' && !style_from_name(clean_font).monospace {
                    style.monospace = false;
                }
                let color = ch.argb() & 0x00FF_FFFF;

                let should_continue = current.as_ref().is_some_and(|run| {
                    run.can_append(clean_font, size, style, color, baseline, char_bbox)
                });

                if should_continue {
                    let run = current.as_mut().expect("checked is_some");
                    if pending_space {
                        run.breaks.push(WordBreak {
                            at: run.text.len(),
                            x0: run.bbox.x1,
                            x1: char_bbox.x0,
                        });
                        run.text.push(' ');
                        pending_space = false;
                    }
                    push_char_expanding_ligatures(&mut run.text, value);
                    run.bbox = run.bbox.union(&char_bbox);
                } else {
                    if let Some(finished) = current.take() {
                        runs.push(finished.into_text_run());
                    }
                    pending_space = false;

                    let mut text = String::new();
                    push_char_expanding_ligatures(&mut text, value);
                    current = Some(PendingRun {
                        text,
                        font: clean_font.to_owned(),
                        size,
                        style,
                        color,
                        bbox: char_bbox,
                        baseline,
                        breaks: Vec::new(),
                    });
                }
            }

            if let Some(mut finished) = current.take() {
                if let Some(bbox) = soft_hyphen {
                    finished.text.push('\u{AD}');
                    finished.bbox = finished.bbox.union(&bbox);
                }
                runs.push(finished.into_text_run());
            }
        }
    }

    runs
}

/// Convert a MuPDF glyph [`Quad`] into an axis-aligned [`Rect`] shifted by
/// `(ox, oy)`. Returns `None` if any coordinate is non-finite.
fn quad_to_rect(quad: Quad, ox: f32, oy: f32) -> Option<Rect> {
    let xs = [quad.ul.x, quad.ur.x, quad.ll.x, quad.lr.x];
    let ys = [quad.ul.y, quad.ur.y, quad.ll.y, quad.lr.y];
    if !xs.iter().all(|v| v.is_finite()) || !ys.iter().all(|v| v.is_finite()) {
        return None;
    }

    let x0 = xs.into_iter().fold(f32::INFINITY, f32::min) - ox;
    let x1 = xs.into_iter().fold(f32::NEG_INFINITY, f32::max) - ox;
    let y0 = ys.into_iter().fold(f32::INFINITY, f32::min) - oy;
    let y1 = ys.into_iter().fold(f32::NEG_INFINITY, f32::max) - oy;
    Some(Rect::new(x0, y0, x1, y1))
}

/// Fallback ligature expansion for any Unicode presentation ligatures that
/// bypass MuPDF's built-in expansion (for example via `/ActualText`).
fn push_char_expanding_ligatures(out: &mut String, ch: char) {
    match ch {
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        other => out.push(other),
    }
}

#[cfg(test)]
mod tests {
    use super::push_char_expanding_ligatures;

    #[test]
    fn expands_unicode_ligatures_and_preserves_portuguese_accents() {
        let mut out = String::new();
        for ch in "\u{FB01}gure \u{FB02}ow e\u{FB00}ect o\u{FB03}ce ba\u{FB04}e ação".chars() {
            push_char_expanding_ligatures(&mut out, ch);
        }
        assert_eq!(out, "figure flow effect office baffle ação");
    }
}
