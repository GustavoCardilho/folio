//! Obsidian deep-link URI construction (`obsidian://open?path=...`).

use std::path::Path;

use anyhow::{bail, Result};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// RFC 3986 unreserved characters (`A-Z a-z 0-9 - _ . ~`) stay literal;
/// everything else (including `/`, spaces, `#`, `?`, `&`, and UTF-8 bytes)
/// is percent-encoded for the `path` query parameter.
const QUERY_VALUE_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Build an `obsidian://open?path=<urlencoded abs note path>` URI.
pub fn build_open_uri(note_path: &Path) -> Result<String> {
    let raw = note_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("note path is not valid UTF-8"))?;

    if raw.trim().is_empty() {
        bail!("note path is empty");
    }
    if !note_path.is_absolute() {
        bail!("note path must be absolute: {raw}");
    }

    let encoded = utf8_percent_encode(raw, QUERY_VALUE_ENCODE_SET);
    Ok(format!("obsidian://open?path={encoded}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn encodes_absolute_path_with_spaces_and_accents() {
        let uri =
            build_open_uri(Path::new("/home/user/Meu Cofre/Articles/Introdução à IA.md")).unwrap();
        assert_eq!(
            uri,
            "obsidian://open?path=%2Fhome%2Fuser%2FMeu%20Cofre%2FArticles%2FIntrodu%C3%A7%C3%A3o%20%C3%A0%20IA.md"
        );
    }

    #[cfg(unix)]
    #[test]
    fn encodes_reserved_query_characters() {
        let uri = build_open_uri(Path::new("/vault/a&b?c#d+e%f (2).md")).unwrap();
        assert_eq!(
            uri,
            "obsidian://open?path=%2Fvault%2Fa%26b%3Fc%23d%2Be%25f%20%282%29.md"
        );
    }

    #[cfg(windows)]
    #[test]
    fn encodes_windows_drive_path() {
        let uri = build_open_uri(Path::new(r"C:\Users\me\Meu Cofre\Introdução & IA.md")).unwrap();
        assert_eq!(
            uri,
            "obsidian://open?path=C%3A%5CUsers%5Cme%5CMeu%20Cofre%5CIntrodu%C3%A7%C3%A3o%20%26%20IA.md"
        );
    }

    #[test]
    fn rejects_empty_and_relative_paths() {
        assert!(build_open_uri(Path::new("")).is_err());
        assert!(build_open_uri(Path::new("Articles/paper.md")).is_err());
    }
}
