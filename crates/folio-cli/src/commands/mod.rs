pub mod app;
pub mod automation;
pub mod convert;
pub mod inspect;
pub mod merge;
pub mod skill;

use anyhow::Context;
use clap::{Parser, Subcommand};
use folio_cli::inputs;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "folio",
    version,
    about = "Convert digital PDF articles into Obsidian Markdown notes"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Convert a PDF (or every PDF under a directory) into Obsidian notes.
    Convert(convert::ConvertArgs),
    /// Merge PDFs into one, in the order given. The originals are not changed.
    Merge(merge::MergeArgs),
    /// Dump raw extracted runs as JSON, for debugging heuristics.
    Inspect(inspect::InspectArgs),
    /// Send live actions to an open Folio desktop app.
    App(app::AppArgs),
    /// Manage saved Folio automations.
    Automation(automation::AutomationArgs),
    /// Print the embedded Folio agent skill document.
    Skill(skill::SkillArgs),
}

impl Command {
    pub fn wants_json(&self) -> bool {
        match self {
            Command::Convert(a) => a.json,
            Command::Merge(a) => a.json,
            Command::Inspect(a) => a.json,
            Command::App(a) => a.json,
            Command::Automation(a) => a.json,
            Command::Skill(a) => a.json,
        }
    }
}

#[derive(Debug)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
}

impl CliError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn from_anyhow(code: &'static str, err: anyhow::Error) -> Self {
        Self::new(code, format!("{err:#}"))
    }
}

#[derive(Serialize)]
struct JsonErrorBody<'a> {
    code: &'a str,
    message: &'a str,
}

#[derive(Serialize)]
struct JsonErrorEnvelope<'a> {
    ok: bool,
    error: JsonErrorBody<'a>,
}

/// Format an error as `{"ok":false,"error":{"code","message"}}`.
pub fn format_json_error(code: &str, message: &str) -> String {
    serde_json::to_string(&JsonErrorEnvelope {
        ok: false,
        error: JsonErrorBody { code, message },
    })
    .unwrap_or_else(|_| {
        r#"{"ok":false,"error":{"code":"internal","message":"failed to encode error"}}"#.to_string()
    })
}

/// Print one JSON object on stdout.
pub fn print_json<T: Serialize>(value: &T) -> Result<(), CliError> {
    let encoded = serde_json::to_string(value)
        .map_err(|e| CliError::new("internal", format!("failed to serialize JSON output: {e}")))?;
    println!("{encoded}");
    Ok(())
}

pub fn run(command: Command) -> Result<(), CliError> {
    match command {
        Command::Convert(args) => convert::run(args),
        Command::Merge(args) => merge::run(args),
        Command::Inspect(args) => inspect::run(args),
        Command::App(args) => app::run(args),
        Command::Automation(args) => automation::run(args),
        Command::Skill(args) => skill::run(args),
    }
}

/// Convert `path` to an absolute display string without `\\?\` prefixes on Windows.
pub fn abs_path_string(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Resolve a CLI input path: missing paths fail explicitly, an explicitly named
/// single file is tried regardless of extension, and directories expand
/// recursively through `inputs::expand`.
pub fn resolve_cli_inputs(input: &Path) -> Result<Vec<PathBuf>, CliError> {
    let meta = match std::fs::metadata(input) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::new(
                "not_found",
                format!("path does not exist: {}", input.display()),
            ));
        }
        Err(e) => {
            return Err(CliError::new(
                "io_error",
                format!("cannot read {}: {e}", input.display()),
            ));
        }
    };
    if meta.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if meta.is_dir() {
        std::fs::read_dir(input)
            .with_context(|| format!("cannot read {}", input.display()))
            .map_err(|e| CliError::from_anyhow("io_error", e))?;
        let dir = input.to_path_buf();
        let files = inputs::expand(std::slice::from_ref(&dir)).pdfs;
        if files.is_empty() {
            return Err(CliError::new(
                "not_found",
                format!("no PDF files found in {}", input.display()),
            ));
        }
        return Ok(files);
    }
    Ok(vec![input.to_path_buf()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;
    use clap::CommandFactory;
    use std::collections::BTreeSet;

    /// Commands documented in `skills/folio/SKILL.md` that are added by the
    /// sibling `v05-cli-tools` workstream. Remove entries as they land in clap.
    const PENDING_SKILL_COMMANDS: &[&str] = &[
        "split",
        "protect",
        "unlock",
        "rotate",
        "organize",
        "watermark",
        "number",
        "info",
        "text",
        "note",
    ];

    #[test]
    fn version_keeps_folio_prefix_for_all_invoked_names() {
        let expected = format!("folio {}\n", env!("CARGO_PKG_VERSION"));

        for argv0 in ["folio-pdf", "folio", "folio-pdf.exe", "folio.exe"] {
            let err = Cli::command()
                .try_get_matches_from([argv0, "--version"])
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::DisplayVersion);
            assert_eq!(err.to_string(), expected);
        }
    }

    #[test]
    fn help_usage_reflects_invoked_command_name() {
        let err = Cli::command()
            .try_get_matches_from(["folio-pdf", "--help"])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf <COMMAND>"));

        let err = Cli::command()
            .try_get_matches_from(["folio-pdf", "convert", "--help"])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio-pdf convert"));

        let err = Cli::command()
            .try_get_matches_from(["folio", "--help"])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("Usage: folio <COMMAND>"));
    }

    #[test]
    fn every_command_named_in_skill_md_exists_in_clap_or_pending() {
        let skill = folio_cli::SKILL_MD;
        assert!(
            skill.starts_with("---\n") && skill.contains("\nname: folio\n"),
            "SKILL.md must begin with frontmatter containing `name: folio`"
        );

        let root = Cli::command();
        let mut found_top: BTreeSet<String> = BTreeSet::new();
        let mut found_nested: BTreeSet<(String, String)> = BTreeSet::new();

        // Extract every `folio-pdf <cmd> [subcmd]` invocation mentioned in SKILL.md.
        let mut rest = skill;
        while let Some(pos) = rest.find("folio-pdf ") {
            let after = &rest[pos + "folio-pdf ".len()..];
            let tokens: Vec<&str> = after
                .split(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | ',' | ')' | ';'))
                .filter(|t| !t.is_empty())
                .take(2)
                .collect();

            if let Some(&cmd) = tokens.first() {
                let is_command_word = cmd
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '-')
                    && !cmd.starts_with('-');
                if is_command_word {
                    found_top.insert(cmd.to_string());
                    if let Some(sub) = root.find_subcommand(cmd) {
                        if sub.has_subcommands() {
                            if let Some(&nested) = tokens.get(1) {
                                let is_sub_word = nested
                                    .chars()
                                    .all(|c| c.is_ascii_lowercase() || c == '-')
                                    && !nested.starts_with('-');
                                if is_sub_word {
                                    found_nested.insert((cmd.to_string(), nested.to_string()));
                                }
                            }
                        }
                    }
                }
            }
            rest = after;
        }

        assert!(!found_top.is_empty(), "expected commands in SKILL.md");

        let pending: BTreeSet<&str> = PENDING_SKILL_COMMANDS.iter().copied().collect();
        for cmd in &found_top {
            let in_clap = root.find_subcommand(cmd).is_some();
            let in_pending = pending.contains(cmd.as_str());
            assert!(
                in_clap || in_pending,
                "command `{cmd}` named in SKILL.md does not exist in clap (and is not listed in PENDING_SKILL_COMMANDS)"
            );
            assert!(
                !(in_clap && in_pending),
                "command `{cmd}` already exists in clap; remove it from PENDING_SKILL_COMMANDS"
            );
        }

        for expected_pending in PENDING_SKILL_COMMANDS {
            assert!(
                found_top.contains(*expected_pending),
                "PENDING_SKILL_COMMANDS entry `{expected_pending}` is not documented in SKILL.md"
            );
        }

        for (cmd, nested) in &found_nested {
            let parent = root.find_subcommand(cmd).unwrap();
            assert!(
                parent.find_subcommand(nested).is_some(),
                "nested command `{cmd} {nested}` named in SKILL.md does not exist in clap"
            );
        }
    }
}
