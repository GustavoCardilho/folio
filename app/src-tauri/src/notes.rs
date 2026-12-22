//! Read-only access to notes, for the Markdown reader.
//!
//! A note is untrusted input: its image and link targets may point anywhere.
//! Every target is checked twice against the allowed folders (the note's own
//! folder and the destination): first on the text of the path, so nothing
//! outside is even touched (on Windows, looking at `\\server\share` already
//! sends the user's credentials), then on the canonical path, so a symlink
//! cannot lead out.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tauri::Url;

pub const MAX_NOTE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 40 * 1024 * 1024;
/// A frontmatter block longer than this is treated as text.
const MAX_FRONTMATTER_BYTES: usize = 64 * 1024;

const NOTE_EXTENSIONS: &[&str] = &["md", "markdown"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif", "svg"];

/// Why a note or image could not be read. The UI picks its words from `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "detail")]
pub enum NoteError {
    NotFound,
    NotMarkdown,
    NotText,
    TooLarge,
    /// The target is outside the folders a note may read from.
    Denied,
    Io(String),
}

impl From<std::io::Error> for NoteError {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            ErrorKind::NotFound => Self::NotFound,
            _ => Self::Io(err.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PropertyValue {
    Text(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Property {
    pub key: String,
    pub value: PropertyValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub path: String,
    pub file_name: String,
    /// Subfolder inside the destination, `""` at its root.
    pub folder: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<String>,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteDocument {
    pub path: String,
    pub file_name: String,
    /// The frontmatter as written, with its fences. `head + body` is the file.
    pub head: String,
    pub body: String,
    pub properties: Vec<Property>,
    pub modified_ms: u64,
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

/// Every note under `dir`, newest first. Reads only the frontmatter of each.
/// A missing folder is an empty library; unreadable entries are left out.
pub fn list(dir: &Path) -> Vec<NoteSummary> {
    let files = note_files(dir);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let chunk = files.len().div_ceil(threads).max(1);

    let mut notes: Vec<NoteSummary> = std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || part.iter().filter_map(|p| summarize(dir, p)).collect::<Vec<_>>())
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    notes.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.path.cmp(&b.path)));
    notes
}

/// Markdown files under `dir`. Symlinks are not followed (no cycles, no way
/// out) and hidden folders such as `.obsidian` and `.trash` are skipped.
fn note_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && has_extension(&path, NOTE_EXTENSIONS) {
                found.push(path);
            }
        }
    }
    found
}

fn summarize(dir: &Path, path: &Path) -> Option<NoteSummary> {
    let mut file = File::open(path).ok()?;
    let modified_ms = modified_ms(&file.metadata().ok()?);
    let start = read_frontmatter_bytes(&mut file).ok()?;
    let text = String::from_utf8_lossy(&start);
    let properties = split_frontmatter(&text).map_or_else(Vec::new, |(head, _)| parse_frontmatter(head));

    let folder = path
        .parent()
        .and_then(|parent| parent.strip_prefix(dir).ok())
        .map(|rel| rel.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(NoteSummary {
        path: display_path(path),
        file_name: file_name(path),
        folder,
        title: text_property(&properties, "title").unwrap_or_else(|| {
            path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
        }),
        authors: list_property(&properties, "authors"),
        year: text_property(&properties, "year"),
        modified_ms,
    })
}

/// Reads until the frontmatter closes; one small read when there is none.
fn read_frontmatter_bytes(file: &mut File) -> std::io::Result<Vec<u8>> {
    let mut start = Vec::with_capacity(4096);
    let mut buffer = [0u8; 4096];
    loop {
        let read = file.read(&mut buffer)?;
        start.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&start);
        let open = strip_bom(&text).starts_with("---");
        if read == 0 || !open || start.len() >= MAX_FRONTMATTER_BYTES || split_frontmatter(&text).is_some() {
            return Ok(start);
        }
    }
}

fn text_property(properties: &[Property], key: &str) -> Option<String> {
    properties.iter().find(|p| p.key == key).and_then(|p| match &p.value {
        PropertyValue::Text(text) if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

fn list_property(properties: &[Property], key: &str) -> Vec<String> {
    match properties.iter().find(|p| p.key == key).map(|p| &p.value) {
        Some(PropertyValue::List(items)) => items.clone(),
        Some(PropertyValue::Text(text)) if !text.is_empty() => vec![text.clone()],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// One note
// ---------------------------------------------------------------------------

/// Reads a note chosen by the user, from anywhere on disk.
pub fn read(path: &Path) -> Result<NoteDocument, NoteError> {
    let canonical = canonical_note(path)?;
    let (bytes, modified_ms) = read_limited(&canonical, MAX_NOTE_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|_| NoteError::NotText)?;
    if text.contains('\0') {
        return Err(NoteError::NotText);
    }
    let text = strip_bom(&text);
    let (head, body) = split_frontmatter(text).unwrap_or(("", text));
    Ok(NoteDocument {
        path: display_path(&canonical),
        file_name: file_name(&canonical),
        head: head.to_string(),
        body: body.to_string(),
        properties: parse_frontmatter(head),
        modified_ms,
    })
}

/// The bytes of an image a note shows.
pub fn read_image(note: &Path, target: &str, destination: Option<&Path>) -> Result<Vec<u8>, NoteError> {
    let note = canonical_note(note)?;
    let mut denied = false;
    for candidate in candidates(&note, target, destination) {
        match contained_file(&candidate, &note, destination, IMAGE_EXTENSIONS) {
            Ok(path) => return read_limited(&path, MAX_IMAGE_BYTES).map(|(bytes, _)| bytes),
            Err(NoteError::Denied) => denied = true,
            Err(_) => {}
        }
    }
    Err(if denied { NoteError::Denied } else { NoteError::NotFound })
}

/// The note a link points to, or `None` when there is no such note within
/// reach. `target` is a relative path (`other.md`) or an Obsidian name.
pub fn resolve_link(note: &Path, target: &str, destination: Option<&Path>) -> Option<PathBuf> {
    let note = canonical_note(note).ok()?;
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let with_extension = format!("{target}.md");
    for name in [target, with_extension.as_str()] {
        for candidate in candidates(&note, name, destination) {
            if let Ok(path) = contained_file(&candidate, &note, destination, NOTE_EXTENSIONS) {
                return Some(path);
            }
        }
    }
    // `[[Name]]` finds a note in any subfolder, like Obsidian.
    if target.contains(['/', '\\']) {
        return None;
    }
    let destination = destination?;
    let wanted = [target.to_lowercase(), with_extension.to_lowercase()];
    let mut matches: Vec<PathBuf> = note_files(destination)
        .into_iter()
        .filter(|path| wanted.contains(&file_name(path).to_lowercase()))
        .collect();
    matches.sort();
    matches
        .into_iter()
        .find_map(|path| contained_file(&path, &note, Some(destination), NOTE_EXTENSIONS).ok())
}

/// Where a target may be: next to the note, or at the destination's root.
fn candidates(note: &Path, target: &str, destination: Option<&Path>) -> Vec<PathBuf> {
    note.parent().into_iter().chain(destination).map(|base| {
        // `join` with an absolute target gives that target; the containment check decides.
        strip_verbatim(base).join(target)
    }).collect()
}

/// `path` as a canonical regular file with one of `extensions`, if it is
/// inside the note's folder or the destination.
fn contained_file(
    path: &Path,
    note: &Path,
    destination: Option<&Path>,
    extensions: &[&str],
) -> Result<PathBuf, NoteError> {
    let roots: Vec<&Path> = note.parent().into_iter().chain(destination).collect();

    // The note's path is canonical. The destination is as the user wrote it and
    // may go through a link or a Windows short name, so compare with both forms.
    let canonical_destination = destination.and_then(|dir| fs::canonicalize(dir).ok());
    let lexical = normalize(path);
    let inside = |root: &Path| lexical.starts_with(normalize(&strip_verbatim(root)));
    let allowed = roots.iter().copied().chain(canonical_destination.as_deref()).any(inside);
    if !allowed || !has_extension(&lexical, extensions) {
        return Err(NoteError::Denied);
    }

    let canonical = fs::canonicalize(path)?;
    let inside = |root: &&Path| fs::canonicalize(root).is_ok_and(|root| canonical.starts_with(root));
    if !roots.iter().any(inside) || !has_extension(&canonical, extensions) {
        return Err(NoteError::Denied);
    }
    if !fs::metadata(&canonical)?.is_file() {
        return Err(NoteError::NotFound);
    }
    Ok(canonical)
}

/// Resolves `.` and `..` on the text of the path, without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn canonical_note(path: &Path) -> Result<PathBuf, NoteError> {
    if !path.is_absolute() {
        return Err(NoteError::NotFound);
    }
    if !has_extension(path, NOTE_EXTENSIONS) {
        return Err(NoteError::NotMarkdown);
    }
    let canonical = fs::canonicalize(path)?;
    // A `note.md` that links to something else is not a note.
    if !has_extension(&canonical, NOTE_EXTENSIONS) {
        return Err(NoteError::NotMarkdown);
    }
    if !fs::metadata(&canonical)?.is_file() {
        return Err(NoteError::NotMarkdown);
    }
    Ok(canonical)
}

/// The limit holds even if the file grows while it is read.
fn read_limited(path: &Path, limit: u64) -> Result<(Vec<u8>, u64), NoteError> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if metadata.len() > limit {
        return Err(NoteError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(NoteError::TooLarge);
    }
    Ok((bytes, modified_ms(&metadata)))
}

fn modified_ms(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn has_extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| allowed.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// `canonicalize` on Windows gives `\\?\C:\...`, which neither people nor
/// Obsidian understand.
fn strip_verbatim(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) if cfg!(windows) => {
            if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{share}"))
            } else {
                PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
            }
        }
        _ => path.to_path_buf(),
    }
}

pub fn display_path(path: &Path) -> String {
    strip_verbatim(path).to_string_lossy().into_owned()
}

// ---------------------------------------------------------------------------
// Frontmatter
// ---------------------------------------------------------------------------

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Splits `text` into its frontmatter (fences included) and the rest.
/// `None` when it has none, or when the block never closes.
fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let text = strip_bom(text);
    let mut end = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        end += line.len();
        let fence = line.trim_end();
        if index == 0 {
            if fence != "---" {
                return None;
            }
        } else if fence == "---" || fence == "..." {
            return Some(text.split_at(end));
        } else if end > MAX_FRONTMATTER_BYTES {
            return None;
        }
    }
    None
}

/// Reads the YAML that notes use: scalars, quoted strings, flow and block
/// lists, block text. Anything else (nested maps) keeps its text as written.
fn parse_frontmatter(head: &str) -> Vec<Property> {
    let lines: Vec<&str> = head.lines().collect();
    if lines.len() < 2 {
        return Vec::new();
    }
    let lines = &lines[1..lines.len() - 1];

    let mut properties = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if line.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((key, rest)) = split_key(line) else { continue };
        let start = index;
        while index < lines.len() && (lines[index].is_empty() || lines[index].starts_with([' ', '\t', '-'])) {
            index += 1;
        }
        let nested = &lines[start..index];
        properties.push(Property { key, value: parse_value(rest.trim(), nested) });
    }
    properties
}

fn split_key(line: &str) -> Option<(String, &str)> {
    let (key, rest) = line.split_once(':')?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let key = unquote(key.trim());
    (!key.is_empty()).then_some((key, rest))
}

fn parse_value(inline: &str, nested: &[&str]) -> PropertyValue {
    let inner = inline.split(" #").next().unwrap_or(inline).trim_end();
    if let Some(items) = inner.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return PropertyValue::List(split_flow(items));
    }
    let filled = || nested.iter().map(|line| line.trim()).filter(|line| !line.is_empty());
    if inline.starts_with(['|', '>']) && inline.len() <= 3 {
        let separator = if inline.starts_with('|') { "\n" } else { " " };
        return PropertyValue::Text(filled().collect::<Vec<_>>().join(separator));
    }
    if inline.is_empty() || inline.starts_with('#') {
        if filled().next().is_some() && filled().all(|line| line == "-" || line.starts_with("- ")) {
            let items = filled().map(|line| scalar(line[1..].trim())).filter(|item| !item.is_empty());
            return PropertyValue::List(items.collect());
        }
        return PropertyValue::Text(filled().collect::<Vec<_>>().join("\n"));
    }
    let mut text = scalar(inline);
    if !inline.starts_with(['"', '\'']) {
        for line in filled() {
            text.push(' ');
            text.push_str(line);
        }
    }
    PropertyValue::Text(text)
}

/// Splits `a, "b, c"` on the commas outside quotes.
fn split_flow(items: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in items.chars() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if ch == '\\' => escaped = true,
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if ch == ',' => {
                parts.push(String::new());
                continue;
            }
            None if matches!(ch, '"' | '\'') && parts.last().is_some_and(|p| p.trim().is_empty()) => {
                quote = Some(ch);
            }
            None => {}
        }
        if let Some(part) = parts.last_mut() {
            part.push(ch);
        }
    }
    parts.iter().map(|part| scalar(part.trim())).filter(|part| !part.is_empty()).collect()
}

fn scalar(raw: &str) -> String {
    if raw.starts_with(['"', '\'']) {
        return unquote(raw);
    }
    // A comment needs a space before its `#`.
    raw.split(" #").next().unwrap_or(raw).trim_end().to_string()
}

/// Reverses `format_yaml_scalar` in folio-core.
fn unquote(raw: &str) -> String {
    let Some(open) = raw.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return raw.to_string();
    };
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw[1..].chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == open {
            if open == '\'' && chars.peek() == Some(&'\'') {
                chars.next();
                out.push('\'');
                continue;
            }
            return out;
        }
        if ch != '\\' || open == '\'' {
            out.push(ch);
            continue;
        }
        let Some(code) = chars.next() else { break };
        let hex_digits = match code {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        if hex_digits > 0 {
            let hex: String = chars.by_ref().take(hex_digits).collect();
            out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
            continue;
        }
        out.push(match code {
            '0' => '\0',
            'a' => '\x07',
            'b' => '\x08',
            't' => '\t',
            'n' => '\n',
            'v' => '\x0b',
            'f' => '\x0c',
            'r' => '\r',
            'e' => '\x1b',
            'N' => '\u{85}',
            '_' => '\u{a0}',
            'L' => '\u{2028}',
            'P' => '\u{2029}',
            other => other,
        });
    }
    // No closing quote: it was not a quoted string after all.
    raw.to_string()
}

// ---------------------------------------------------------------------------
// External links
// ---------------------------------------------------------------------------

/// The URL to hand to the system, or `None` if it is not a web or mail link.
pub fn external_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    match url.scheme() {
        "http" | "https" => url.has_host().then(|| url.to_string()),
        // Some mail clients honor `attach=`, which would let a note pick a file to send.
        "mailto" => url
            .query_pairs()
            .all(|(key, _)| matches!(key.to_lowercase().as_str(), "subject" | "body" | "cc" | "bcc"))
            .then(|| url.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

    fn write(root: &Path, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn text(value: &str) -> PropertyValue {
        PropertyValue::Text(value.to_string())
    }

    fn list_of(items: &[&str]) -> PropertyValue {
        PropertyValue::List(items.iter().map(|s| s.to_string()).collect())
    }

    fn get<'a>(properties: &'a [Property], key: &str) -> &'a PropertyValue {
        &properties.iter().find(|p| p.key == key).unwrap().value
    }

    /// `<tmp>/vault/Articles/{note.md, sub/deep.md}` and `<tmp>/secret.{png,md}`.
    fn vault() -> (TempDir, PathBuf, PathBuf) {
        let tmp = tempdir().unwrap();
        let destination = tmp.path().join("vault/Articles");
        let note = write(&destination, "note.md", "# Note");
        write(&destination, "sub/deep.md", "# Deep");
        write(&destination, "assets/x/fig-1.png", PNG);
        write(tmp.path(), "secret.png", PNG);
        write(tmp.path(), "secret.md", "secret");
        (tmp, destination, note)
    }

    #[test]
    fn reads_folio_frontmatter_and_keeps_the_file_intact() {
        let (_tmp, destination, _) = vault();
        let raw = "---\ntitle: \"A: \\\"b\\\"\"\nauthors:\n  - Ana\n  - \"Li, B\"\nyear: 2025\ntags: [article, \"x, y\"]\n---\n\n# A\n";
        let path = write(&destination, "Título ã.md", raw);
        let doc = read(&path).unwrap();
        assert_eq!(get(&doc.properties, "title"), &text("A: \"b\""));
        assert_eq!(get(&doc.properties, "authors"), &list_of(&["Ana", "Li, B"]));
        assert_eq!(get(&doc.properties, "year"), &text("2025"));
        assert_eq!(get(&doc.properties, "tags"), &list_of(&["article", "x, y"]));
        assert_eq!(format!("{}{}", doc.head, doc.body), raw);
        assert_eq!(doc.body, "\n# A\n");
        assert_eq!(doc.file_name, "Título ã.md");
    }

    #[test]
    fn reads_hand_written_frontmatter() {
        let head = "---\r\n# comment\r\ntitle: 'It''s' # why\r\nurl: https://a.b/c#d\r\nlist:\r\n- a\r\n- b\r\nempty:\r\nnotes: |\r\n  one\r\n  two\r\nmap:\r\n  k: v\r\nbad: \"open\r\n---\r\n";
        let properties = parse_frontmatter(head);
        assert_eq!(get(&properties, "title"), &text("It's"));
        assert_eq!(get(&properties, "url"), &text("https://a.b/c#d"));
        assert_eq!(get(&properties, "list"), &list_of(&["a", "b"]));
        assert_eq!(get(&properties, "empty"), &text(""));
        assert_eq!(get(&properties, "notes"), &text("one\ntwo"));
        assert_eq!(get(&properties, "map"), &text("k: v"));
        assert_eq!(get(&properties, "bad"), &text("\"open"));
    }

    #[test]
    fn unclosed_or_absent_frontmatter_is_body() {
        let (_tmp, destination, _) = vault();
        for raw in ["---\ntitle: x\n\n# Text", "# Text\n---\n", "", "---"] {
            let doc = read(&write(&destination, "a.md", raw)).unwrap();
            assert_eq!((doc.head.as_str(), doc.body.as_str()), ("", raw));
            assert!(doc.properties.is_empty());
        }
        let doc = read(&write(&destination, "bom.md", "\u{feff}---\ntitle: x\n---\nhi")).unwrap();
        assert_eq!(get(&doc.properties, "title"), &text("x"));
    }

    #[test]
    fn refuses_what_is_not_a_readable_note() {
        let (tmp, destination, _) = vault();
        let error = |path: &Path| read(path).unwrap_err();
        assert_eq!(error(&write(&destination, "latin1.md", b"caf\xe9")), NoteError::NotText);
        assert_eq!(error(&write(&destination, "binary.md", b"a\0b")), NoteError::NotText);
        assert_eq!(error(&write(&destination, "a.txt", "x")), NoteError::NotMarkdown);
        assert_eq!(error(&destination.join("gone.md")), NoteError::NotFound);
        assert_eq!(error(Path::new("note.md")), NoteError::NotFound);
        fs::create_dir(destination.join("folder.md")).unwrap();
        assert_eq!(error(&destination.join("folder.md")), NoteError::NotMarkdown);

        let huge = File::create(tmp.path().join("huge.md")).unwrap();
        huge.set_len(MAX_NOTE_BYTES + 1).unwrap();
        assert_eq!(error(&tmp.path().join("huge.md")), NoteError::TooLarge);
    }

    #[test]
    fn reads_images_beside_the_note_and_from_the_destination() {
        let (_tmp, destination, note) = vault();
        let target = "assets/x/fig-1.png";
        assert_eq!(read_image(&note, target, None).unwrap(), PNG);
        let deep = destination.join("sub/deep.md");
        assert_eq!(read_image(&deep, target, Some(&destination)).unwrap(), PNG);
        assert_eq!(read_image(&deep, "../assets/x/fig-1.png", Some(&destination)).unwrap(), PNG);
        assert_eq!(read_image(&note, "assets/x/none.png", None), Err(NoteError::NotFound));
    }

    #[test]
    fn blocks_images_outside_the_allowed_folders() {
        let (tmp, destination, note) = vault();
        let absolute = tmp.path().join("secret.png");
        for target in ["../../secret.png", "assets/../../../secret.png", absolute.to_str().unwrap()] {
            assert_eq!(read_image(&note, target, Some(&destination)), Err(NoteError::Denied), "{target}");
        }
        // Without a destination, a note may not leave its own folder.
        let deep = destination.join("sub/deep.md");
        assert_eq!(read_image(&deep, "../assets/x/fig-1.png", None), Err(NoteError::Denied));
        // Only images, even inside the folder.
        assert_eq!(read_image(&note, "note.md", Some(&destination)), Err(NoteError::Denied));
        assert!(read_image(&note, "", Some(&destination)).is_err());
        assert!(read_image(&note, "a\0.png", Some(&destination)).is_err());
        // An absolute path to an allowed file is fine.
        let inside = destination.join("assets/x/fig-1.png");
        assert!(read_image(&note, inside.to_str().unwrap(), Some(&destination)).is_ok());
    }

    #[test]
    fn a_folder_with_the_same_prefix_is_outside() {
        let (tmp, destination, note) = vault();
        write(tmp.path(), "vault/Articles-private/a.png", PNG);
        let target = "../Articles-private/a.png";
        assert_eq!(read_image(&note, target, Some(&destination)), Err(NoteError::Denied));
    }

    #[cfg(unix)]
    #[test]
    fn blocks_symlinks_that_lead_out() {
        use std::os::unix::fs::symlink;
        let (tmp, destination, note) = vault();
        symlink(tmp.path().join("secret.png"), destination.join("link.png")).unwrap();
        symlink(tmp.path(), destination.join("out")).unwrap();
        symlink(tmp.path().join("secret.md"), destination.join("link.md")).unwrap();
        let some = Some(destination.as_path());
        assert_eq!(read_image(&note, "link.png", some), Err(NoteError::Denied));
        assert_eq!(read_image(&note, "out/secret.png", some), Err(NoteError::Denied));
        assert_eq!(resolve_link(&note, "link.md", some), None);
        assert_eq!(resolve_link(&note, "out/secret.md", some), None);

        // A symlink named like a note or an image does not make its target one.
        let passwd = write(tmp.path(), "passwd", "root");
        symlink(&passwd, destination.join("p.md")).unwrap();
        symlink(&passwd, destination.join("p.png")).unwrap();
        assert_eq!(read(&destination.join("p.md")), Err(NoteError::NotMarkdown));
        assert_eq!(read_image(&note, "p.png", some), Err(NoteError::Denied));

        // Neither links nor cycles appear in the library.
        symlink(&destination, destination.join("sub/loop")).unwrap();
        let mut names: Vec<_> = list(&destination).into_iter().map(|n| n.file_name).collect();
        names.sort();
        assert_eq!(names, ["deep.md", "note.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_destination_behind_a_symlink_works() {
        let (tmp, destination, note) = vault();
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&destination, &alias).unwrap();
        assert!(read_image(&note, "assets/x/fig-1.png", Some(&alias)).is_ok());
        assert!(resolve_link(&alias.join("note.md"), "deep", Some(&alias)).is_some());
        // The note's path is canonical and the destination's is not: `..` must still match.
        let deep = alias.join("sub/deep.md");
        assert_eq!(resolve_link(&deep, "../note.md", Some(&alias)), Some(fs::canonicalize(&note).unwrap()));
        assert!(read_image(&deep, "../assets/x/fig-1.png", Some(&alias)).is_ok());
        assert_eq!(read_image(&deep, "../../../secret.png", Some(&alias)), Err(NoteError::Denied));
    }

    #[test]
    fn resolves_links_by_path_and_by_name() {
        let (tmp, destination, note) = vault();
        let some = Some(destination.as_path());
        let deep = fs::canonicalize(destination.join("sub/deep.md")).unwrap();
        for target in ["sub/deep.md", "sub/deep", "deep", "Deep", "DEEP.md"] {
            assert_eq!(resolve_link(&note, target, some), Some(deep.clone()), "{target}");
        }
        let from_deep = resolve_link(&deep, "../note.md", some);
        assert_eq!(from_deep, Some(fs::canonicalize(&note).unwrap()));
        let absolute = tmp.path().join("secret.md");
        for target in ["", "none", "../../secret.md", "../../secret", absolute.to_str().unwrap()] {
            assert_eq!(resolve_link(&note, target, some), None, "{target}");
        }
    }

    #[test]
    fn lists_newest_first_and_skips_hidden_folders() {
        let (_tmp, destination, note) = vault();
        write(&destination, ".trash/old.md", "x");
        write(&destination, "UPPER.MD", "---\ntitle: Upper\nauthors: [Ana]\nyear: 1999\n---\n");
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        File::options().write(true).open(&note).unwrap().set_modified(past).unwrap();

        let notes = list(&destination);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[2].file_name, "note.md");
        assert_eq!(notes[2].title, "note");
        let upper = notes.iter().find(|n| n.file_name == "UPPER.MD").unwrap();
        assert_eq!((upper.title.as_str(), upper.year.as_deref()), ("Upper", Some("1999")));
        assert_eq!(upper.authors, ["Ana"]);
        assert_eq!(notes.iter().find(|n| n.file_name == "deep.md").unwrap().folder, "sub");
        assert!(list(&destination.join("missing")).is_empty());
    }

    #[test]
    fn frontmatter_longer_than_one_read_is_found() {
        let (_tmp, destination, _) = vault();
        let authors: String = (0..800).map(|i| format!("  - Autor número {i}\n")).collect();
        write(&destination, "long.md", format!("---\nauthors:\n{authors}title: Longo\n---\n{}", "x".repeat(9000)));
        let notes = list(&destination);
        let long = notes.iter().find(|n| n.file_name == "long.md").unwrap();
        assert_eq!((long.title.as_str(), long.authors.len()), ("Longo", 800));
    }

    #[test]
    fn five_thousand_notes_list_quickly() {
        let tmp = tempdir().unwrap();
        let body = "palavra ".repeat(4000);
        for i in 0..5000 {
            fs::write(tmp.path().join(format!("{i}.md")), format!("---\ntitle: Nota {i}\n---\n{body}")).unwrap();
        }
        let start = std::time::Instant::now();
        let notes = list(tmp.path());
        let elapsed = start.elapsed();
        println!("listed {} notes in {elapsed:?}", notes.len());
        assert_eq!(notes.len(), 5000);
        assert!(elapsed.as_secs() < 5, "{elapsed:?}");
    }

    #[test]
    fn only_web_and_mail_links_open() {
        for ok in ["https://doi.org/10.1/x", "http://a.b", "mailto:a@b.c?subject=oi"] {
            assert!(external_url(ok).is_some(), "{ok}");
        }
        for bad in [
            "javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "obsidian://open", "C:\\x.exe",
            "/etc/passwd", "relative", "", "--help", "smb://host/x", "mailto:a@b.c?attach=/etc/passwd",
            "mailto:a@b.c?ATTACHMENT=/etc/passwd",
        ] {
            assert_eq!(external_url(bad), None, "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn network_paths_are_refused_before_touching_them() {
        let (_tmp, destination, note) = vault();
        for target in [r"\\server\share\a.png", "//server/share/a.png", r"\\?\C:\a.png", r"D:a.png"] {
            assert_eq!(read_image(&note, target, Some(&destination)), Err(NoteError::Denied), "{target}");
        }
    }
}
