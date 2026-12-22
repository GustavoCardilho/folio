pub mod app;
pub mod common;
pub mod convert;
pub mod info;
pub mod inspect;
pub mod merge;
pub mod note;
pub mod number;
pub mod organize;
pub mod protect;
pub mod rotate;
pub mod skill;
pub mod split;
pub mod text;
pub mod unlock;
pub mod watermark;
pub mod workflow;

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
    /// Split a PDF into parts or extract selected pages.
    Split(split::SplitArgs),
    /// Encrypt a PDF with AES-256.
    Protect(protect::ProtectArgs),
    /// Write an unlocked copy of an encrypted PDF.
    Unlock(unlock::UnlockArgs),
    /// Rotate all or selected pages of a PDF.
    Rotate(rotate::RotateArgs),
    /// Reorder, duplicate, delete, or rotate pages of a PDF.
    Organize(organize::OrganizeArgs),
    /// Stamp a text or PNG/JPEG image watermark onto a PDF.
    Watermark(watermark::WatermarkArgs),
    /// Stamp page numbers onto a PDF.
    Number(number::NumberArgs),
    /// Show metadata, page dimensions, encryption state and signature status of a PDF.
    Info(info::InfoArgs),
    /// Extract text per page from a PDF.
    Text(text::TextArgs),
    /// Create a new Markdown note in the destination folder without overwriting.
    Note(note::NoteArgs),
    /// Dump raw extracted runs as JSON, for debugging heuristics.
    Inspect(inspect::InspectArgs),
    /// Send live actions to an open Folio desktop app.
    App(app::AppArgs),
    /// Manage the flows Folio runs: steps chained after a trigger.
    Workflow(workflow::WorkflowArgs),
    /// Print the embedded Folio agent skill document.
    Skill(skill::SkillArgs),
}

impl Command {
    pub fn wants_json(&self) -> bool {
        match self {
            Command::Convert(a) => a.json,
            Command::Merge(a) => a.json,
            Command::Split(a) => a.json,
            Command::Protect(a) => a.json,
            Command::Unlock(a) => a.json,
            Command::Rotate(a) => a.json,
            Command::Organize(a) => a.json,
            Command::Watermark(a) => a.json,
            Command::Number(a) => a.json,
            Command::Info(a) => a.json,
            Command::Text(a) => a.json,
            Command::Note(a) => a.json,
            Command::Inspect(a) => a.json,
            Command::App(a) => a.json,
            Command::Workflow(a) => a.wants_json(),
            Command::Skill(a) => a.json,
        }
    }

    /// Whether this invocation requests replacing an existing output file via
    /// `--force` or `--overwrite`.
    pub fn requests_replace(&self) -> bool {
        match self {
            Command::Convert(a) => a.overwrite,
            Command::Merge(a) => a.force,
            Command::Split(a) => a.force,
            Command::Protect(a) => a.force,
            Command::Unlock(a) => a.force,
            Command::Rotate(a) => a.force,
            Command::Organize(a) => a.force,
            Command::Watermark(a) => a.force,
            Command::Number(a) => a.force,
            Command::Info(_)
            | Command::Text(_)
            | Command::Note(_)
            | Command::Inspect(_)
            | Command::App(_)
            | Command::Workflow(_)
            | Command::Skill(_) => false,
        }
    }

    /// Output path explicitly passed on the CLI for commands that write files or
    /// directories directly via `--output`.
    pub fn output_path(&self) -> Option<&Path> {
        match self {
            Command::Merge(a) => Some(&a.output),
            Command::Split(a) => Some(&a.output),
            Command::Protect(a) => Some(&a.output),
            Command::Unlock(a) => Some(&a.output),
            Command::Rotate(a) => Some(&a.output),
            Command::Organize(a) => Some(&a.output),
            Command::Watermark(a) => Some(&a.output),
            Command::Number(a) => Some(&a.output),
            Command::Convert(_)
            | Command::Info(_)
            | Command::Text(_)
            | Command::Note(_)
            | Command::Inspect(_)
            | Command::App(_)
            | Command::Workflow(_)
            | Command::Skill(_) => None,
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
    if common::is_agent_session() {
        if command.requests_replace() {
            return Err(CliError::new(
                "needs_user",
                "agents cannot replace existing files with --force or --overwrite; choose another output name instead",
            ));
        }
        if let Some(output) = command.output_path() {
            common::check_agent_output_path(output)?;
            // What a PDF says ends up in the file: under another name, such as
            // `x.bat`, it could be run. A split names its own files.
            let pdf = output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
            if !pdf && !matches!(command, Command::Split(_)) {
                return Err(CliError::new("invalid_args", "the name in --output must end in .pdf"));
            }
        }
    }
    match command {
        Command::Convert(args) => convert::run(args),
        Command::Merge(args) => merge::run(args),
        Command::Split(args) => split::run(args),
        Command::Protect(args) => protect::run(args),
        Command::Unlock(args) => unlock::run(args),
        Command::Rotate(args) => rotate::run(args),
        Command::Organize(args) => organize::run(args),
        Command::Watermark(args) => watermark::run(args),
        Command::Number(args) => number::run(args),
        Command::Info(args) => info::run(args),
        Command::Text(args) => text::run(args),
        Command::Note(args) => note::run(args),
        Command::Inspect(args) => inspect::run(args),
        Command::App(args) => app::run(args),
        Command::Workflow(args) => workflow::run(args),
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

    /// Every command documented in `skills/folio/SKILL.md` is now implemented.
    const PENDING_SKILL_COMMANDS: &[&str] = &[];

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
    fn every_command_and_option_named_in_skill_md_exists_in_clap() {
        let skill = folio_cli::SKILL_MD;
        assert!(
            skill.starts_with("---\n") && skill.contains("\nname: folio\n"),
            "SKILL.md must begin with frontmatter containing `name: folio`"
        );
        assert!(
            PENDING_SKILL_COMMANDS.is_empty(),
            "PENDING_SKILL_COMMANDS must be empty"
        );

        let mut root = Cli::command();
        root.build();
        let mut found_top: BTreeSet<String> = BTreeSet::new();
        let mut found_nested: BTreeSet<(String, String)> = BTreeSet::new();
        let mut found_options: BTreeSet<(Vec<String>, String)> = BTreeSet::new();

        // Extract every inline-code `folio-pdf ...` invocation mentioned in SKILL.md
        // and verify every command, subcommand, and `--option` flag exists in clap.
        let mut rest = skill;
        while let Some(pos) = rest.find("folio-pdf ") {
            let after = &rest[pos + "folio-pdf ".len()..];
            let snippet = after
                .split(['`', '\n'])
                .next()
                .unwrap_or("");
            let tokens: Vec<&str> = snippet
                .split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | '|' | '"' | '\'' | ',' | ';'))
                .filter(|t| !t.is_empty())
                .collect();

            if let Some(&cmd) = tokens.first() {
                let is_command_word = cmd
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '-')
                    && !cmd.starts_with('-');
                if is_command_word {
                    found_top.insert(cmd.to_string());
                    let mut path = vec![cmd.to_string()];
                    let mut opt_start = 1usize;
                    if let Some(sub) = root.find_subcommand(cmd) {
                        if sub.has_subcommands() {
                            if let Some(&nested) = tokens.get(1) {
                                let is_sub_word = nested
                                    .chars()
                                    .all(|c| c.is_ascii_lowercase() || c == '-')
                                    && !nested.starts_with('-');
                                if is_sub_word {
                                    found_nested.insert((cmd.to_string(), nested.to_string()));
                                    path.push(nested.to_string());
                                    opt_start = 2;
                                }
                            }
                        }
                    }
                    for &tok in &tokens[opt_start..] {
                        if let Some(long_opt) = tok.strip_prefix("--") {
                            let long_opt = long_opt.split('=').next().unwrap_or(long_opt);
                            if !long_opt.is_empty()
                                && long_opt
                                    .chars()
                                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                            {
                                found_options.insert((path.clone(), long_opt.to_string()));
                            }
                        }
                    }
                }
            }
            rest = after;
        }

        assert!(!found_top.is_empty(), "expected commands in SKILL.md");
        assert!(!found_options.is_empty(), "expected options in SKILL.md");

        for cmd in &found_top {
            assert!(
                root.find_subcommand(cmd).is_some(),
                "command `{cmd}` named in SKILL.md does not exist in clap"
            );
        }

        for (cmd, nested) in &found_nested {
            let parent = root.find_subcommand(cmd).unwrap();
            assert!(
                parent.find_subcommand(nested).is_some(),
                "nested command `{cmd} {nested}` named in SKILL.md does not exist in clap"
            );
        }

        for (cmd_path, long_opt) in &found_options {
            let mut current = &root;
            for segment in cmd_path {
                current = current
                    .find_subcommand(segment)
                    .unwrap_or_else(|| panic!("missing command path {cmd_path:?}"));
            }
            let has_opt = current
                .get_arguments()
                .any(|arg| arg.get_long() == Some(long_opt.as_str()));
            assert!(
                has_opt,
                "option `--{long_opt}` documented for `folio-pdf {}` in SKILL.md does not exist in clap",
                cmd_path.join(" ")
            );
            assert!(
                long_opt != "force" && long_opt != "overwrite",
                "SKILL.md must not instruct agents to pass --{long_opt} (refused under FOLIO_AGENT=1)"
            );
            assert!(
                !(cmd_path.as_slice() == ["note"]
                    && (long_opt == "vault" || long_opt == "folder")),
                "SKILL.md must not instruct agents to pass --{long_opt} on `note` (refused under FOLIO_AGENT=1)"
            );
        }
    }
}
