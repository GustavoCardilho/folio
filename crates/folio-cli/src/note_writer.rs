//! New Markdown notes from a title and a text, for the `note` command and flows.

use crate::note_safety;
use folio_core::markdown::note_file_name;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_NOTE_COLLISIONS: usize = 10_000;

/// Derives a safe filename stem from `title` that is valid on Linux, macOS and
/// Windows and can never escape the destination folder.
pub fn safe_note_stem(title: &str) -> String {
    let raw = note_file_name(Some(title), "Nota");
    let stem = raw.strip_suffix(".md").unwrap_or(&raw);
    let stem = stem.trim().trim_matches('.');
    let stem = if stem.is_empty() || stem.contains('/') || stem.contains('\\') {
        "Nota"
    } else {
        stem
    };
    let stem = if is_windows_reserved(stem) {
        format!("_{stem}")
    } else {
        stem.to_string()
    };
    note_safety::guard_note_stem(&stem)
}

fn is_windows_reserved(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or("").trim_end();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    RESERVED.iter().any(|r| base.eq_ignore_ascii_case(r))
}

/// Writes a new note named `stem`, adding a number when the name is taken.
/// Never replaces a file.
pub fn create_unique_note(dir: &Path, stem: &str, content: &str) -> Result<(PathBuf, u64), String> {
    for attempt in 1..=MAX_NOTE_COLLISIONS {
        let filename = if attempt == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} ({attempt}).md")
        };
        // Defense in depth: ensure filename is strictly one normal path component.
        let mut comps = Path::new(&filename).components();
        if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
            return Err("derived note filename is unsafe".into());
        }
        let path = dir.join(&filename);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(content.as_bytes()).and_then(|_| file.sync_all()) {
                    let _ = fs::remove_file(&path);
                    return Err(format!("cannot write {}: {err}", path.display()));
                }
                return Ok((path, content.len() as u64));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!("cannot create {}: {err}", path.display()));
            }
        }
    }
    Err(format!("too many existing notes named '{stem}'"))
}

/// A whole note: frontmatter with `title` and who made it, then `body`.
pub fn render_note(title: &str, body: &str, created_by: &str) -> String {
    let created_at = iso8601_utc_now();
    let title_yaml = format_yaml_scalar(title);
    let body_trimmed = body.trim_end();
    format!(
        "---\ntitle: {title_yaml}\ncreated_at: {created_at}\ncreated_by: {created_by}\ntags: [note, {created_by}]\n---\n\n{body_trimmed}\n"
    )
}

fn format_yaml_scalar(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => continue,
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn iso8601_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_traversal_windows_reserved_and_leading_hyphen_titles() {
        assert_eq!(safe_note_stem("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_note_stem("CON"), "_CON");
        assert_eq!(safe_note_stem("NUL.txt"), "_NUL.txt");
        assert_eq!(safe_note_stem("..."), "Nota");
        assert_eq!(safe_note_stem("Resumo: Ação & Revisão"), "Resumo Ação & Revisão");
        assert_eq!(safe_note_stem("-resumo"), "-resumo");
    }
}
