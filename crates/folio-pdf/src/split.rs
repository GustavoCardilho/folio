//! Dividing one PDF into parts, preserving links, bookmarks, forms and layers
//! that stay inside each part.

use std::collections::HashSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use mupdf::pdf::PdfDocument;
use tempfile::TempPath;

use crate::copy::{Copier, Stop};
use crate::error::ToolError;
use crate::forms::{self, Forms};
use crate::io;
use crate::layers::Layers;
use crate::outline::Outline;
use crate::page_tree;
use crate::ranges::{validate_ranges, PageRange, RangeError};
use crate::security;
use crate::source;

/// Maximum number of output files [`split`] will create in one run.
pub const MAX_SPLIT_PARTS: usize = 2000;

/// Maximum byte length of a generated output file name (well below the 255-byte
/// / 255-UTF-16-unit limit on Linux, macOS and Windows).
const MAX_FILENAME_BYTES: usize = 200;

/// Maximum length of the explicit range list in an [`SplitPlan::Extract`] name
/// before summarizing by total page count.
const MAX_EXTRACT_LABEL_CHARS: usize = 60;

/// Fallback stem used when the input stem has no valid filename characters.
const FALLBACK_STEM: &str = "documento";

/// How to divide a PDF into one or more output files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitPlan {
    /// One output file per range.
    Ranges(Vec<PageRange>),
    /// Consecutive chunks of at most `n` pages (`n >= 1`).
    Every(u32),
    /// One output file per page.
    EachPage,
    /// A single output file containing every page listed in the ranges, in order.
    Extract(Vec<PageRange>),
}

/// One output file planned by [`plan_split`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedPart {
    /// Output file name (no directory separators), valid on Linux, macOS and Windows.
    pub name: String,
    /// 1-based page ranges included in this output file, in order.
    pub ranges: Vec<PageRange>,
}

/// Stage of a [`split`] operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitPhase {
    /// Building and writing temporary output parts (`done` of `total`).
    Writing,
    /// Moving finished parts into their final locations (`done` of `total`).
    Finalizing,
}

/// Progress update passed to the callback of [`split`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitProgress {
    pub phase: SplitPhase,
    pub done: usize,
    pub total: usize,
}

/// Summary of one output file produced by [`split`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitPartReport {
    pub output: PathBuf,
    pub pages: usize,
    pub bytes: u64,
    pub ranges: Vec<PageRange>,
}

/// Summary returned by [`split`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitReport {
    pub parts: Vec<SplitPartReport>,
    pub total_pages: usize,
    pub total_bytes: u64,
    /// Whether a digital signature in the input had to be stripped from at least one part.
    pub signed_input: bool,
}

/// Computes the exact list of output files that [`split`] would produce for a
/// document with `stem` and `pages` pages.
///
/// Pure and side-effect free so the UI can preview output names before running.
/// All generated file names are safe on Linux, macOS and Windows.
pub fn plan_split(stem: &str, pages: u32, plan: &SplitPlan) -> Result<Vec<PlannedPart>, ToolError> {
    if pages == 0 {
        return Err(ToolError::BadRanges(RangeError::OutOfBounds {
            part: "1".to_string(),
            page: 1,
            pages: 0,
        }));
    }

    let raw_parts: Vec<Vec<PageRange>> = match plan {
        SplitPlan::Ranges(ranges) => {
            validate_ranges(ranges, pages)?;
            if ranges.len() > MAX_SPLIT_PARTS {
                return Err(ToolError::TooManyParts { count: ranges.len(), max: MAX_SPLIT_PARTS });
            }
            ranges.iter().copied().map(|range| vec![range]).collect()
        }
        SplitPlan::Every(n) => {
            let n = *n;
            if n == 0 {
                return Err(ToolError::BadRanges(RangeError::InvalidPart { part: "0".to_string() }));
            }
            let count = (pages as usize).div_ceil(n as usize);
            if count > MAX_SPLIT_PARTS {
                return Err(ToolError::TooManyParts { count, max: MAX_SPLIT_PARTS });
            }
            let mut parts = Vec::with_capacity(count);
            let mut start = 1u32;
            while start <= pages {
                let end = start.saturating_add(n - 1).min(pages);
                parts.push(vec![PageRange { start, end }]);
                if end == pages {
                    break;
                }
                start = end + 1;
            }
            parts
        }
        SplitPlan::EachPage => {
            let count = pages as usize;
            if count > MAX_SPLIT_PARTS {
                return Err(ToolError::TooManyParts { count, max: MAX_SPLIT_PARTS });
            }
            (1..=pages).map(|page| vec![PageRange { start: page, end: page }]).collect()
        }
        SplitPlan::Extract(ranges) => {
            validate_ranges(ranges, pages)?;
            vec![ranges.clone()]
        }
    };

    let clean_stem = sanitize_stem(stem);
    let mut used_lower = HashSet::with_capacity(raw_parts.len());
    let mut planned = Vec::with_capacity(raw_parts.len());

    for ranges in raw_parts {
        let label = part_label(&ranges);
        let mut candidate = build_filename(&clean_stem, &label, None);
        let mut suffix = 2usize;
        while !used_lower.insert(candidate.to_lowercase()) {
            candidate = build_filename(&clean_stem, &label, Some(suffix));
            suffix += 1;
        }
        planned.push(PlannedPart { name: candidate, ranges });
    }

    Ok(planned)
}

/// Splits `input` according to `plan`, writing the resulting PDFs into
/// `out_dir`.
///
/// If `password` is `Some`, it is used to unlock an encrypted `input`; wrong
/// passwords are never included in returned errors. When `input` required a
/// password to open, every output part stays AES-256 protected with that same
/// password (only [`crate::unlock`] removes encryption).
///
/// Every output part is built and written to a temporary file inside `out_dir`
/// first; only after every part succeeds are the files moved into place. A
/// failure or cancellation leaves no partial or temporary files behind.
pub fn split(
    input: &Path,
    password: Option<&str>,
    plan: &SplitPlan,
    out_dir: &Path,
    replace: bool,
    mut on_progress: impl FnMut(SplitProgress),
    cancel: &AtomicBool,
) -> Result<SplitReport, ToolError> {
    catch_unwind(AssertUnwindSafe(|| {
        run(input, password, plan, out_dir, replace, &mut on_progress, cancel)
    }))
    .unwrap_or_else(|_| Err(ToolError::Internal("PDF backend panic".into())))
}

struct StagedPart {
    temporary: TempPath,
    target: PathBuf,
    output: PathBuf,
    pages: usize,
    bytes: u64,
    ranges: Vec<PageRange>,
}

fn run(
    input: &Path,
    password: Option<&str>,
    plan: &SplitPlan,
    out_dir: &Path,
    replace: bool,
    on_progress: &mut dyn FnMut(SplitProgress),
    cancel: &AtomicBool,
) -> Result<SplitReport, ToolError> {
    stop_if(cancel)?;
    source::check_file(input).map_err(|problem| ToolError::from_problem(input, problem))?;
    let source = source::open(input, password).map_err(|problem| ToolError::from_problem(input, problem))?;

    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let planned = plan_split(&stem, source.pages, plan)?;

    check_out_dir(out_dir)?;
    // Probe writability before doing page-copying work.
    drop(io::temporary_file_in(out_dir, out_dir, "split").map_err(ToolError::from_io)?);

    let input_slice = [input.to_path_buf()];
    let mut outputs = Vec::with_capacity(planned.len());
    for part in &planned {
        stop_if(cancel)?;
        let output = out_dir.join(&part.name);
        io::check_output(&input_slice, &output, cancel).map_err(ToolError::from_io)?;
        if !replace && output.symlink_metadata().is_ok() {
            return Err(ToolError::OutputExists(output));
        }
        let target = io::resolve_target(&output);
        outputs.push((output, target));
    }

    let reencrypt_password = source.locked.then_some(password).flatten();

    let total = planned.len();
    let mut staged = Vec::with_capacity(total);
    let mut signed_input = false;

    for (done, (part, (output, target))) in planned.into_iter().zip(outputs).enumerate() {
        on_progress(SplitProgress { phase: SplitPhase::Writing, done, total });
        stop_if(cancel)?;

        let page_indices = ranges_to_zero_based(&part.ranges)?;
        let mut dst = PdfDocument::new();
        let (pages, signed) = copy_selected_pages(&source.doc, &page_indices, &mut dst, cancel)
            .map_err(|stop| match stop {
                Stop::Cancelled => ToolError::Cancelled,
                Stop::Backend(err) => ToolError::Unreadable { path: input.to_path_buf(), detail: err.to_string() },
            })?;
        signed_input |= signed;

        stop_if(cancel)?;
        let temporary = io::temporary_file(&target, &output, "split").map_err(ToolError::from_io)?;
        let expected_pages = u32::try_from(pages)
            .map_err(|err| ToolError::Internal(format!("page count overflow: {err}")))?;
        security::save_preserving_protection(&dst, &temporary, &output, expected_pages, reencrypt_password)?;
        let bytes = io::settle(&temporary, &target).map_err(|err| ToolError::write_failed(&output, err))?;

        staged.push(StagedPart { temporary, target, output, pages, bytes, ranges: part.ranges });
    }
    on_progress(SplitProgress { phase: SplitPhase::Writing, done: total, total });
    stop_if(cancel)?;

    let mut reports = Vec::with_capacity(total);
    let mut created_for_rollback = Vec::new();
    let mut total_pages = 0usize;
    let mut total_bytes = 0u64;

    for (done, part) in staged.into_iter().enumerate() {
        on_progress(SplitProgress { phase: SplitPhase::Finalizing, done, total });
        if let Err(err) = io::persist_checked(part.temporary, &part.target, &part.output, replace) {
            // Roll back any newly created files when `!replace` so no partial output remains.
            for path in created_for_rollback {
                let _ = fs::remove_file(path);
            }
            return Err(ToolError::from_io(err));
        }
        if !replace {
            created_for_rollback.push(part.target);
        }
        total_pages += part.pages;
        total_bytes += part.bytes;
        reports.push(SplitPartReport {
            output: part.output,
            pages: part.pages,
            bytes: part.bytes,
            ranges: part.ranges,
        });
    }
    on_progress(SplitProgress { phase: SplitPhase::Finalizing, done: total, total });

    Ok(SplitReport { parts: reports, total_pages, total_bytes, signed_input })
}

/// Copies `page_indices` (0-based, in any order, allowing duplicates and
/// omissions) from `src` into `dst`, keeping links, bookmarks, forms and
/// layers that belong to the selected pages.
pub(crate) fn copy_selected_pages(
    src: &PdfDocument,
    page_indices: &[i32],
    dst: &mut PdfDocument,
    cancel: &AtomicBool,
) -> Result<(usize, bool), Stop> {
    dst.catalog()?.dict_delete("Info")?;
    let mut outline = Outline::new(dst)?;
    let mut forms = Forms::new(dst)?;
    let mut layers = Layers::new(dst)?;

    let mut copier = Copier::new_pages(src, page_indices, dst, cancel)?;
    let patches = forms.add_selected(&mut copier)?;
    copier.copy_pages()?;
    layers.add_file(&mut copier)?;
    outline.add_selected(&mut copier)?;
    copier.drain()?;
    forms::apply(patches, copier.dst)?;
    let pages = copier.pages;
    let signed = copier.signed;

    page_tree::build(dst, &pages)?;
    outline.write_if_non_empty(dst)?;
    forms.write(dst)?;
    layers.write(dst)?;
    Ok((pages.len(), signed))
}

fn ranges_to_zero_based(ranges: &[PageRange]) -> Result<Vec<i32>, ToolError> {
    let mut indices = Vec::new();
    for &range in ranges {
        for page in range.pages() {
            let idx = i32::try_from(page - 1)
                .map_err(|err| ToolError::Internal(format!("page index overflow: {err}")))?;
            indices.push(idx);
        }
    }
    Ok(indices)
}

fn check_out_dir(out_dir: &Path) -> Result<(), ToolError> {
    match fs::metadata(out_dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(ToolError::write_failed(out_dir, "output path is not a folder")),
        Err(err) => Err(ToolError::write_failed(out_dir, err)),
    }
}

fn stop_if(cancel: &AtomicBool) -> Result<(), ToolError> {
    if io::is_cancelled(cancel) { Err(ToolError::Cancelled) } else { Ok(()) }
}

/// Formats the range label (`página 4` / `páginas 1-3` / `páginas 1-3, 5`).
fn part_label(ranges: &[PageRange]) -> String {
    let total_pages: u64 = ranges.iter().map(|r| u64::from(r.len())).sum();
    if ranges.len() == 1 && total_pages == 1 {
        return format!("página {}", ranges[0].start);
    }
    let joined = ranges.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    if joined.chars().count() <= MAX_EXTRACT_LABEL_CHARS {
        format!("páginas {joined}")
    } else {
        format!("{total_pages} páginas")
    }
}

/// Cleans a file stem so that `<stem> - <label>.pdf` is valid on Linux, macOS
/// and Windows.
fn sanitize_stem(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let invalid = ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*');
        if invalid {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    // Trim leading/trailing whitespace and dots, and reject stems made only of
    // replacement underscores / dots / spaces.
    let trimmed = cleaned.trim().trim_matches('.');
    let trimmed = trimmed.trim();
    if trimmed.is_empty() || trimmed.chars().all(|ch| ch == '_') {
        return FALLBACK_STEM.to_string();
    }
    if is_windows_reserved_prefix(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// On Windows, a filename whose substring before the first `.` (ignoring
/// trailing spaces) matches a DOS device name is invalid, even with further
/// characters after the dot (e.g. `NUL.txt - página 1.pdf`).
fn is_windows_reserved_prefix(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    RESERVED.iter().any(|r| base.eq_ignore_ascii_case(r))
}

fn build_filename(clean_stem: &str, label: &str, duplicate: Option<usize>) -> String {
    let tail = match duplicate {
        Some(n) => format!(" - {label} ({n}).pdf"),
        None => format!(" - {label}.pdf"),
    };
    let max_stem_bytes = MAX_FILENAME_BYTES.saturating_sub(tail.len());
    let truncated = truncate_utf8_and_utf16(clean_stem, max_stem_bytes);
    let stem = truncated.trim_end_matches([' ', '.']);
    let stem = if stem.is_empty() { FALLBACK_STEM } else { stem };
    format!("{stem}{tail}")
}

fn truncate_utf8_and_utf16(text: &str, max_bytes: usize) -> &str {
    let mut bytes = 0usize;
    let mut utf16 = 0usize;
    let mut end = 0usize;
    for (idx, ch) in text.char_indices() {
        let ch_bytes = ch.len_utf8();
        let ch_utf16 = ch.len_utf16();
        if bytes + ch_bytes > max_bytes || utf16 + ch_utf16 > max_bytes {
            break;
        }
        bytes += ch_bytes;
        utf16 += ch_utf16;
        end = idx + ch_bytes;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_windows_filename(name: &str) -> bool {
        if name.is_empty() || name.len() > 255 || name.encode_utf16().count() > 255 {
            return false;
        }
        if name == "." || name == ".." || name.ends_with(' ') || name.ends_with('.') {
            return false;
        }
        if name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        {
            return false;
        }
        let base = name.split('.').next().unwrap_or("").trim_end();
        let reserved = [
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ];
        !reserved.iter().any(|r| base.eq_ignore_ascii_case(r))
    }

    #[test]
    fn plans_all_four_modes_with_expected_portuguese_names() {
        let ranges = vec![PageRange { start: 1, end: 3 }, PageRange { start: 4, end: 4 }];
        let planned = plan_split("Relatório", 6, &SplitPlan::Ranges(ranges.clone())).unwrap();
        assert_eq!(
            planned,
            vec![
                PlannedPart {
                    name: "Relatório - páginas 1-3.pdf".into(),
                    ranges: vec![PageRange { start: 1, end: 3 }],
                },
                PlannedPart {
                    name: "Relatório - página 4.pdf".into(),
                    ranges: vec![PageRange { start: 4, end: 4 }],
                },
            ]
        );

        let every = plan_split("Manual", 5, &SplitPlan::Every(2)).unwrap();
        assert_eq!(
            every.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec![
                "Manual - páginas 1-2.pdf",
                "Manual - páginas 3-4.pdf",
                "Manual - página 5.pdf",
            ]
        );

        let each = plan_split("Folha", 3, &SplitPlan::EachPage).unwrap();
        assert_eq!(
            each.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec![
                "Folha - página 1.pdf",
                "Folha - página 2.pdf",
                "Folha - página 3.pdf",
            ]
        );

        let extract = plan_split("Livro", 10, &SplitPlan::Extract(ranges)).unwrap();
        assert_eq!(extract.len(), 1);
        assert_eq!(extract[0].name, "Livro - páginas 1-3, 4.pdf");
    }

    #[test]
    fn produces_windows_safe_and_unique_names() {
        let bad_stems = [
            "",
            "   ",
            "...",
            "a:b/c\\d*e?f\"g<h>i|j",
            "CON",
            "NUL.txt",
            "line1\nline2\0tab\t",
            &"ação_longa_".repeat(40),
        ];
        for stem in bad_stems {
            let parts = plan_split(stem, 2, &SplitPlan::EachPage).unwrap();
            for part in parts {
                assert!(is_valid_windows_filename(&part.name), "invalid filename: {:?}", part.name);
            }
        }

        // Duplicate ranges in Ranges mode do not collide.
        let dup = plan_split(
            "Doc",
            5,
            &SplitPlan::Ranges(vec![
                PageRange { start: 1, end: 2 },
                PageRange { start: 1, end: 2 },
                PageRange { start: 1, end: 2 },
            ]),
        )
        .unwrap();
        assert_eq!(
            dup.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec![
                "Doc - páginas 1-2.pdf",
                "Doc - páginas 1-2 (2).pdf",
                "Doc - páginas 1-2 (3).pdf",
            ]
        );

        // Long Extract range list summarizes cleanly.
        let many: Vec<PageRange> = (1..=40).map(|p| PageRange { start: p, end: p }).collect();
        let extracted = plan_split("Doc", 40, &SplitPlan::Extract(many)).unwrap();
        assert_eq!(extracted[0].name, "Doc - 40 páginas.pdf");
        assert!(is_valid_windows_filename(&extracted[0].name));
    }

    #[test]
    fn refuses_more_than_2000_parts_and_invalid_plans() {
        assert!(matches!(
            plan_split("Big", 2001, &SplitPlan::EachPage),
            Err(ToolError::TooManyParts { count: 2001, max: 2000 })
        ));
        assert!(plan_split("Max", 2000, &SplitPlan::EachPage).is_ok());
        assert!(matches!(
            plan_split("Big", 4001, &SplitPlan::Every(2)),
            Err(ToolError::TooManyParts { count: 2001, max: 2000 })
        ));
        assert!(matches!(plan_split("Doc", 5, &SplitPlan::Every(0)), Err(ToolError::BadRanges(_))));
        assert!(matches!(plan_split("Doc", 0, &SplitPlan::EachPage), Err(ToolError::BadRanges(_))));
    }
}
