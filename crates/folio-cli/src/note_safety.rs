//! Note filename and title safety helpers shared by `convert` and `note`.
//!
//! Ensures neither `note` nor `convert` can create a Markdown file whose name
//! other AI coding tools read as instructions (such as `CLAUDE.md`, `AGENTS.md`,
//! `CLAUDE.local.md`, `GEMINI.md`, `SKILL.md`, or `COPILOT-INSTRUCTIONS.md`).

/// Prefix added to notes whose filename would otherwise match an agent
/// instruction file.
pub const INSTRUCTION_NOTE_PREFIX: &str = "Nota - ";

const INSTRUCTION_FILE_STEMS: &[&str] = &[
    "agents",
    "claude",
    "gemini",
    "codex",
    "opencode",
    "skill",
    "copilot-instructions",
    "cursorrules",
    "windsurfrules",
    "clinerules",
    "roorules",
    "instructions",
    "system",
    "append-system",
    "soul",
    "llms",
    "llms-full",
];

/// Returns `true` if `stem` (without its final `.md` extension) would be read
/// as an instruction file by AI coding/agent tools, ignoring ASCII case,
/// trailing dots or spaces, optional `.local`/`.override` qualifiers, and
/// separator differences (`-`, `_`, spaces).
pub fn is_instruction_file_stem(stem: &str) -> bool {
    let mut trimmed = stem.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        return false;
    }

    // Also guard titles like "CLAUDE.md" or "AGENTS.local.md".
    let lower = trimmed.to_ascii_lowercase();
    let base = lower
        .strip_suffix(".md")
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || c == '.'))
        .unwrap_or(&lower);
    trimmed = base;

    let mut segments: Vec<&str> = trimmed
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return false;
    }
    if segments.len() >= 2
        && matches!(
            *segments.last().unwrap(),
            "local" | "override" | "instructions"
        )
    {
        segments.pop();
    }
    if segments.len() != 1 {
        return false;
    }

    let normalized = normalize_separators(segments[0]);
    INSTRUCTION_FILE_STEMS
        .iter()
        .any(|reserved| *reserved == normalized)
}

/// If `stem` matches an agent instruction filename, prepends `"Nota - "`.
pub fn guard_note_stem(stem: &str) -> String {
    let trimmed = stem.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if is_instruction_file_stem(trimmed) {
        format!("{INSTRUCTION_NOTE_PREFIX}{trimmed}")
    } else {
        stem.to_string()
    }
}

/// Guards a `.md` note filename (such as the output of
/// `folio_core::markdown::note_file_name`) so it can never be an agent
/// instruction filename.
pub fn guard_note_filename(filename: &str) -> String {
    if let Some((stem, ext)) = split_md_extension(filename) {
        let guarded = guard_note_stem(stem);
        format!("{guarded}{ext}")
    } else {
        guard_note_stem(filename)
    }
}

/// Cleans a user/agent-supplied note title for frontmatter and JSON output:
/// strips path separators and dot-only traversal segments (`..`, `.`), replaces
/// control characters and repeated whitespace with single spaces, and trims
/// leading/trailing dots and spaces. Falls back to `"Nota"` if empty.
pub fn clean_note_title(raw: &str) -> String {
    let mut kept_segments = Vec::new();
    for segment in raw.split(['/', '\\']) {
        let cleaned = collapse_whitespace(segment);
        let stripped = cleaned.trim_matches(|c: char| c.is_whitespace() || c == '.');
        if !stripped.is_empty() {
            kept_segments.push(stripped.to_string());
        }
    }
    let joined = kept_segments.join(" ");
    let final_title = joined.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if final_title.is_empty() {
        "Nota".to_string()
    } else {
        final_title.to_string()
    }
}

fn split_md_extension(filename: &str) -> Option<(&str, &str)> {
    if filename.len() >= 3 && filename[filename.len() - 3..].eq_ignore_ascii_case(".md") {
        let split = filename.len() - 3;
        Some((&filename[..split], &filename[split..]))
    } else {
        None
    }
}

fn normalize_separators(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch == '-' || ch == '_' || ch.is_whitespace() {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        } else {
            out.push(ch);
            prev_dash = false;
        }
    }
    if out.ends_with('-') {
        out.pop();
    }
    out
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_agent_instruction_filenames_across_case_and_variants() {
        for (input, expected) in [
            ("CLAUDE.md", "Nota - CLAUDE.md"),
            ("claude.md", "Nota - claude.md"),
            ("CLAUDE.local.md", "Nota - CLAUDE.local.md"),
            ("claude.local .md", "Nota - claude.local.md"),
            ("AGENTS.md", "Nota - AGENTS.md"),
            ("agents.override.md", "Nota - agents.override.md"),
            ("GEMINI.md", "Nota - GEMINI.md"),
            ("gemini.local.md", "Nota - gemini.local.md"),
            ("SKILL.md", "Nota - SKILL.md"),
            ("COPILOT-INSTRUCTIONS.md", "Nota - COPILOT-INSTRUCTIONS.md"),
            ("copilot_instructions.md", "Nota - copilot_instructions.md"),
            ("Copilot Instructions.md", "Nota - Copilot Instructions.md"),
            ("CURSORRULES.md", "Nota - CURSORRULES.md"),
            ("WINDSURFRULES.md", "Nota - WINDSURFRULES.md"),
            ("CLINERULES.md", "Nota - CLINERULES.md"),
            ("CLAUDE...md", "Nota - CLAUDE.md"),
            ("CLAUDE.md.md", "Nota - CLAUDE.md.md"),
        ] {
            assert_eq!(guard_note_filename(input), expected, "input={input:?}");
        }
    }

    #[test]
    fn normal_note_names_and_already_prefixed_names_are_unchanged() {
        for unchanged in [
            "Nota - CLAUDE.md",
            "Nota - AGENTS.md",
            "Resumo sobre Claude.md",
            "Multi-Agent Systems.md",
            "Skills for Research.md",
            "Resumo Ação & Revisão.md",
        ] {
            assert_eq!(guard_note_filename(unchanged), unchanged);
        }
    }

    #[test]
    fn clean_note_title_strips_traversal_and_control_chars() {
        assert_eq!(clean_note_title("../../AGENTS"), "AGENTS");
        assert_eq!(clean_note_title("..\\..\\CLAUDE.local."), "CLAUDE.local");
        assert_eq!(clean_note_title("  Resumo:\n\tAção...  "), "Resumo: Ação");
        assert_eq!(clean_note_title("Resumo: Ação & Revisão"), "Resumo: Ação & Revisão");
        assert_eq!(clean_note_title("../../.."), "Nota");
        assert_eq!(clean_note_title("-resumo-diário"), "-resumo-diário");
    }
}
