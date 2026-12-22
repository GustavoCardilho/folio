//! Font name normalization, PDF `FontDescriptor` parsing, and style heuristics.

use std::collections::{HashMap, HashSet};

use mupdf::pdf::{PdfObject, PdfPage};
use mupdf::{Font, TextCharFlags};

/// Style flags determined for a font or glyph run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct FontStyle {
    pub bold: bool,
    pub italic: bool,
    pub monospace: bool,
}

impl FontStyle {
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            monospace: self.monospace || other.monospace,
        }
    }
}

/// Strip a PDF subset tag (`^[A-Z]{6}\+`) and any leading `/` from a font name.
///
/// Examples:
/// - `"ABCDEF+Times-Bold"` -> `"Times-Bold"`
/// - `"/ABCDEF+LiberationSerif-Regular"` -> `"LiberationSerif-Regular"`
/// - `"Helvetica"` -> `"Helvetica"`
pub(crate) fn strip_subset_prefix(name: &str) -> &str {
    let trimmed = name.strip_prefix('/').unwrap_or(name).trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() > 7 && bytes[6] == b'+' && bytes[..6].iter().all(|b| b.is_ascii_uppercase()) {
        &trimmed[7..]
    } else {
        trimmed
    }
}

/// PDF FontDescriptor `/Flags` bit masks (ISO 32000-1 Table 123).
const FD_FLAG_FIXED_PITCH: i32 = 1 << 0; // bit 1 (1-based)
const FD_FLAG_ITALIC: i32 = 1 << 6; // bit 7 (1-based)
const FD_FLAG_FORCE_BOLD: i32 = 1 << 18; // bit 19 (1-based)

/// Minimum PDF `/FontWeight` considered bold (600 = SemiBold, 700 = Bold).
const BOLD_FONT_WEIGHT_THRESHOLD: f32 = 600.0;

/// Minimum absolute `/ItalicAngle` (degrees) considered italic.
const ITALIC_ANGLE_THRESHOLD: f32 = 1.0;

/// Walk a page's `/Resources/Font` (and nested Form XObject `/Resources/Font`)
/// to collect style flags from PDF `/FontDescriptor` dictionaries.
///
/// MuPDF does not propagate all PDF `/FontDescriptor` hints (`/FontWeight`,
/// `/Flags` bits) onto `fz_font` when a font stream is embedded, so reading the
/// page's font descriptors directly fills that gap.
pub(crate) fn collect_page_font_descriptors(page: &PdfPage) -> HashMap<String, FontStyle> {
    let mut map = HashMap::new();
    let mut visited_resources = HashSet::new();
    if let Ok(resources) = page.resources() {
        collect_from_resources(&resources, &mut map, &mut visited_resources, 0);
    }
    map
}

fn collect_from_resources(
    resources: &PdfObject,
    out: &mut HashMap<String, FontStyle>,
    visited: &mut HashSet<i32>,
    depth: u8,
) {
    // Guard against cyclic or deeply nested malformed Form XObjects.
    if depth > 8 {
        return;
    }
    if let Ok(xref) = resources.as_indirect() {
        if xref > 0 && !visited.insert(xref) {
            return;
        }
    }

    if let Ok(Some(font_dict)) = resources.get_dict("Font") {
        if let Ok(iter) = font_dict.dict_iter() {
            for (_, font_obj) in iter.flatten() {
                extract_font_dict_style(&font_obj, out);
            }
        }
    }

    if let Ok(Some(xobj_dict)) = resources.get_dict("XObject") {
        if let Ok(iter) = xobj_dict.dict_iter() {
            for (_, xobj) in iter.flatten() {
                let is_form = xobj
                    .get_dict("Subtype")
                    .ok()
                    .flatten()
                    .and_then(|s| s.as_name().ok())
                    .is_some_and(|name| name == b"Form");
                if is_form {
                    if let Ok(Some(sub_res)) = xobj.get_dict("Resources") {
                        collect_from_resources(&sub_res, out, visited, depth + 1);
                    }
                }
            }
        }
    }
}

fn extract_font_dict_style(font_obj: &PdfObject, out: &mut HashMap<String, FontStyle>) {
    let base_font = dict_name_string(font_obj, "BaseFont");

    // Simple fonts carry `/FontDescriptor` directly; Type0 composite fonts
    // carry it on `/DescendantFonts[0]`.
    let descriptor = font_obj
        .get_dict("FontDescriptor")
        .ok()
        .flatten()
        .or_else(|| {
            font_obj
                .get_dict("DescendantFonts")
                .ok()
                .flatten()
                .and_then(|arr| arr.get_array(0).ok().flatten())
                .and_then(|desc_font| desc_font.get_dict("FontDescriptor").ok().flatten())
        });

    let Some(fd) = descriptor else {
        return;
    };

    let mut style = FontStyle::default();

    if let Ok(Some(flags_obj)) = fd.get_dict("Flags") {
        if let Ok(flags) = flags_obj.as_int() {
            if flags & FD_FLAG_FIXED_PITCH != 0 {
                style.monospace = true;
            }
            if flags & FD_FLAG_ITALIC != 0 {
                style.italic = true;
            }
            if flags & FD_FLAG_FORCE_BOLD != 0 {
                style.bold = true;
            }
        }
    }

    if let Ok(Some(weight_obj)) = fd.get_dict("FontWeight") {
        if let Ok(weight) = weight_obj.as_float() {
            if weight >= BOLD_FONT_WEIGHT_THRESHOLD {
                style.bold = true;
            }
        }
    }

    if let Ok(Some(angle_obj)) = fd.get_dict("ItalicAngle") {
        if let Ok(angle) = angle_obj.as_float() {
            if angle.abs() >= ITALIC_ANGLE_THRESHOLD {
                style.italic = true;
            }
        }
    }

    let fd_font_name = dict_name_string(&fd, "FontName");

    for raw_name in [base_font, fd_font_name].into_iter().flatten() {
        let clean = strip_subset_prefix(&raw_name).to_owned();
        if !clean.is_empty() {
            out.entry(clean)
                .and_modify(|existing| *existing = existing.merge(style))
                .or_insert(style);
        }
    }
}

fn dict_name_string(dict: &PdfObject, key: &str) -> Option<String> {
    let obj = dict.get_dict(key).ok()??;
    if let Ok(bytes) = obj.as_name() {
        let s = String::from_utf8_lossy(&bytes).into_owned();
        if !s.is_empty() {
            return Some(s);
        }
    }
    if let Ok(s) = obj.as_string() {
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

/// Infer bold / italic / monospace flags from a cleaned font name.
pub(crate) fn style_from_name(clean_name: &str) -> FontStyle {
    let lower = clean_name.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    let bold = lower.contains("bold")
        || lower.contains("black")
        || lower.contains("semibold")
        || lower.contains("semi-bold")
        || lower.contains("semi_bold")
        || lower.contains("demibold")
        || lower.contains("demi-bold")
        || lower.contains("demi_bold")
        || lower.contains("extrabold")
        || lower.contains("extra-bold")
        || lower.contains("extra_bold")
        || lower.contains("ultrabold")
        || lower.contains("ultra-bold")
        || lower.contains("ultra_bold")
        || lower.contains("heavy")
        || has_tex_prefix(
            &lower,
            &[
                "cmbx", "lmbx", "ecbx", "cmssbx", "sfbx", "cmb1", "cmb5", "cmb6", "cmb7", "cmb8",
                "cmb9",
            ],
        )
        || tokens
            .iter()
            .any(|t| matches!(*t, "bd" | "bdmt" | "semi" | "demi"));

    let italic = lower.contains("italic")
        || lower.contains("oblique")
        || lower.contains("slanted")
        || lower.contains("kursiv")
        || has_tex_prefix(
            &lower,
            &[
                "cmti", "lmti", "ecti", "cmsl", "lmsl", "ecsl", "cmmi", "lmmi", "cmbxti", "lmbxti",
            ],
        )
        || tokens
            .iter()
            .any(|t| matches!(*t, "ital" | "it" | "itmt" | "obl" | "sl"));

    // Guard against "Monotype" (e.g. MonotypeCorsiva) triggering monospace.
    let has_mono = contains_mono_not_monotype(&lower);
    let monospace = has_mono
        || lower.contains("courier")
        || (lower.contains("code") && !lower.starts_with("code200")) // Code2000 has all of Unicode.
        || lower.contains("console")
        || lower.contains("consolas")
        || lower.contains("inconsolata")
        || lower.contains("menlo")
        || lower.contains("monaco")
        || lower.contains("typewriter")
        || lower.contains("fixed")
        || has_tex_prefix(&lower, &["cmtt", "lmtt", "ectt"]);

    FontStyle {
        bold,
        italic,
        monospace,
    }
}

fn has_tex_prefix(lower: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| lower.starts_with(p))
}

fn contains_mono_not_monotype(lower: &str) -> bool {
    let mut rest = lower;
    while let Some(idx) = rest.find("mono") {
        let after = &rest[idx + 4..];
        if !after.starts_with("type") {
            return true;
        }
        rest = after;
    }
    false
}

/// Resolve the final style for a glyph by combining:
/// 1. PDF `/FontDescriptor` flags (`/Flags`, `/FontWeight`, `/ItalicAngle`),
/// 2. MuPDF's `Font` flags + per-char `TextCharFlags::BOLD` (catches fake bold),
/// 3. Font name heuristics on the subset-stripped name.
pub(crate) fn resolve_style(
    clean_name: &str,
    font: Option<&Font>,
    char_flags: TextCharFlags,
    descriptors: &HashMap<String, FontStyle>,
) -> FontStyle {
    let mut style = FontStyle::default();

    if let Some(fd_style) = descriptors.get(clean_name) {
        style = style.merge(*fd_style);
    }

    if let Some(f) = font {
        style = style.merge(FontStyle {
            bold: f.is_bold(),
            italic: f.is_italic(),
            monospace: f.is_monospaced(),
        });
    }

    if char_flags.contains(TextCharFlags::BOLD) {
        style.bold = true;
    }

    style.merge(style_from_name(clean_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_valid_subset_prefix_only() {
        assert_eq!(strip_subset_prefix("ABCDEF+Times-Bold"), "Times-Bold");
        assert_eq!(
            strip_subset_prefix("/XYZABC+LiberationSerif-Regular"),
            "LiberationSerif-Regular"
        );
        assert_eq!(strip_subset_prefix("Times-Bold"), "Times-Bold");
        assert_eq!(strip_subset_prefix("ABC+Short"), "ABC+Short");
        assert_eq!(strip_subset_prefix("abcdef+Lower"), "abcdef+Lower");
    }

    #[test]
    fn name_heuristics_detect_styles_without_false_positives() {
        assert!(style_from_name("Helvetica-Bold").bold);
        assert!(style_from_name("Inter-SemiBold").bold);
        assert!(style_from_name("Roboto-Black").bold);
        assert!(style_from_name("Avenir-Heavy").bold);
        assert!(style_from_name("CMBX10").bold);
        assert!(!style_from_name("Times-Roman").bold);

        assert!(style_from_name("Times-Italic").italic);
        assert!(style_from_name("Helvetica-Oblique").italic);
        assert!(style_from_name("CMTI10").italic);
        assert!(!style_from_name("DigitalSans-Regular").italic);
        assert!(!style_from_name("CapitalSerif").italic);

        assert!(style_from_name("Courier").monospace);
        assert!(style_from_name("LiberationMono-Regular").monospace);
        assert!(style_from_name("FiraCode-Regular").monospace);
        assert!(style_from_name("CMTT10").monospace);
        assert!(!style_from_name("Code2000").monospace);
        assert!(!style_from_name("MonotypeCorsiva").monospace);
        assert!(style_from_name("MonotypeMono").monospace);
    }
}
