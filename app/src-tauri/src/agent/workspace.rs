//! Agent workspace preparation, before every turn.
//!
//! Each agent has its own directory with its instructions and limits, and
//! `bin/` holds `folio-pdf` outside all of them:
//!
//! ```text
//! <data>/folio/agent/
//!   claude/CLAUDE.md
//!   codex/AGENTS.md, codex/.codex/rules/folio.rules
//!   agy/AGENTS.md, agy/.agents/hooks.json
//!   bin/folio-pdf
//! ```
//!
//! Anything else found there was not written by Folio and is removed, so that
//! nothing planted is ever read as instructions, hooks, rules or settings.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::agent::codex_rules;
use crate::agent::detect::AgentId;

/// The Folio skill bundled into the app binary.
pub const EMBEDDED_SKILL: &str = include_str!("../../../../skills/folio/SKILL.md");

/// Chats start at the same time, but the workspace is written by one at a time.
static PREPARE: Mutex<()> = Mutex::new(());

const TEMP_PREFIX: &str = ".folio-tmp-";

/// Folio's CLI as agents must run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommand {
    pub path: PathBuf,
    /// The path as written in rules and policies (`/` on Windows too).
    pub program: String,
    /// `program` as one shell word, quoted when needed.
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedWorkspace {
    pub root: PathBuf,
    pub cli: Option<CliCommand>,
    /// Why Codex cannot be limited on this machine, when it cannot.
    pub codex_problem: Option<String>,
}

impl PreparedWorkspace {
    /// The directory `agent` runs in. Only Folio writes there.
    pub fn dir(&self, agent: AgentId) -> PathBuf {
        self.root.join(agent.binary_name())
    }

    pub fn claude_md(&self) -> PathBuf {
        self.dir(AgentId::Claude).join("CLAUDE.md")
    }

    pub fn bin_dir(&self) -> Option<&Path> {
        self.cli.as_ref().and_then(|cli| cli.path.parent())
    }
}

/// Default persistent workspace for agents:
/// - Linux/macOS: `$XDG_DATA_HOME/folio/agent` (default `~/.local/share/folio/agent`)
/// - Windows: `%LOCALAPPDATA%\folio\agent` (fallback `%APPDATA%\folio\agent`)
pub fn default_workspace_dir() -> Option<PathBuf> {
    let non_empty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        non_empty("LOCALAPPDATA").or_else(|| non_empty("APPDATA"))?
    } else {
        non_empty("XDG_DATA_HOME")
            .or_else(|| non_empty("HOME").map(|h| h.join(".local").join("share")))?
    };
    Some(base.join("folio").join("agent"))
}

/// Prepare the agent workspace at `root` with `skill` and a `folio-pdf` shim.
pub fn prepare(
    root: &Path,
    skill: &str,
    cli_override: Option<&Path>,
) -> Result<PreparedWorkspace> {
    match codex_rules::read_rule_files(&codex_rules::user_rule_dirs()) {
        Ok(files) => prepare_with_rules(root, skill, cli_override, &files),
        Err(err) => {
            let mut prepared = prepare_with_rules(root, skill, cli_override, &[])?;
            prepared.codex_problem = Some(format!("{err:#}"));
            Ok(prepared)
        }
    }
}

fn prepare_with_rules(
    root: &Path,
    skill: &str,
    cli_override: Option<&Path>,
    user_codex_rules: &[String],
) -> Result<PreparedWorkspace> {
    let _one_at_a_time = PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::path::absolute(root)
        .with_context(|| format!("invalid agent workspace {}", root.display()))?;
    fs::create_dir_all(&root)
        .with_context(|| format!("failed to create agent workspace {}", root.display()))?;

    let source = match cli_override {
        Some(path) => Some(path.to_path_buf()).filter(|p| p.is_file()),
        None => locate_cli_binary(),
    };
    let cli = source
        .as_ref()
        .map(|_| cli_command(&root.join("bin").join(CLI_NAME)))
        .transpose()?;

    let instructions = instructions(skill, cli.as_ref());
    let mut files = vec![
        ("claude/CLAUDE.md", instructions.clone()),
        ("codex/AGENTS.md", instructions.clone()),
        ("agy/AGENTS.md", instructions),
        ("agy/.agents/hooks.json", agy_hooks_json(cfg!(windows))),
    ];
    let program = cli.as_ref().map(|cli| cli.program.as_str());
    let codex_problem = match codex_rules::build_rules(program, user_codex_rules) {
        Ok(rules) => {
            files.push(("codex/.codex/rules/folio.rules", rules));
            None
        }
        Err(err) => Some(format!("{err:#}")),
    };

    let mut keep: BTreeSet<PathBuf> = files.iter().map(|(name, _)| root.join(name)).collect();
    keep.extend(cli.iter().map(|cli| cli.path.clone()));
    remove_unknown(&root, &keep)?;

    for (name, content) in &files {
        write_if_changed(&root.join(name), content)?;
    }
    if let (Some(source), Some(cli)) = (&source, &cli) {
        fs::create_dir_all(root.join("bin")).context("failed to create the CLI folder")?;
        install_cli_shim(source, &cli.path)?;
    }

    Ok(PreparedWorkspace {
        root,
        cli,
        codex_problem,
    })
}

const CLI_NAME: &str = if cfg!(windows) { "folio-pdf.exe" } else { "folio-pdf" };

fn cli_command(path: &Path) -> Result<CliCommand> {
    let text = path.to_str().context("the agent folder is not valid text")?;
    let Some(command) = shell_word(text, cfg!(windows)) else {
        bail!("the agent folder has characters that are not safe in a command: {text}");
    };
    let program = if cfg!(windows) { text.replace('\\', "/") } else { text.to_string() };
    Ok(CliCommand {
        path: path.to_path_buf(),
        program,
        command,
    })
}

/// Write a path as one word that every shell reads the same way. `None` when
/// it has characters that shells give a meaning to even inside quotes.
fn shell_word(path: &str, windows: bool) -> Option<String> {
    let path = if windows { path.replace('\\', "/") } else { path.to_string() };
    if path.contains(['"', '$', '`', '\\', '!', '\n', '\r', '*']) || (windows && path.contains('%')) {
        return None;
    }
    let plain = |c: char| c.is_alphanumeric() || "/._-+:@".contains(c);
    Some(if path.chars().all(plain) { path } else { format!("\"{path}\"") })
}

/// The skill, with every command written the way this machine must run it.
///
/// The user's shell profile may put another `folio-pdf` first on `PATH`, so
/// agents are told, and allowed, to run ours only by its full path.
fn instructions(skill: &str, cli: Option<&CliCommand>) -> String {
    let Some(cli) = cli else {
        return skill.to_string();
    };
    let command = &cli.command;
    let skill = skill.replace("`folio-pdf ", &format!("`{command} "));
    format!(
        "{skill}\n\n## Running the command here\n\n\
         Always run Folio's CLI by its full path, exactly as `{command} <command> ...`, one command \
         at a time. The bare name `folio-pdf`, other programs that change files, and commands joined \
         with `;`, `&&`, `|` or `>` are refused.\n"
    )
}

/// Remove everything under `dir` that is not in `keep`. Links are removed,
/// never followed.
fn remove_unknown(dir: &Path, keep: &BTreeSet<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("failed to check {}", dir.display()))? {
        let path = entry?.path();
        let failed = || format!("failed to remove {}", path.display());
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if keep.iter().any(|k| k != &path && k.starts_with(&path)) {
                remove_unknown(&path, keep)?;
            } else {
                fs::remove_dir_all(&path).with_context(failed)?;
            }
        } else if !keep.contains(&path) && !is_fresh_temp(&path, &meta) {
            fs::remove_file(&path)
                .or_else(|err| fs::remove_dir(&path).map_err(|_| err))
                .with_context(failed)?;
        }
    }
    Ok(())
}

/// A file that another running Folio is about to rename into place.
fn is_fresh_temp(path: &Path, meta: &fs::Metadata) -> bool {
    let named = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(TEMP_PREFIX));
    let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
    named && age.is_some_and(|age| age < Duration::from_secs(60))
}

/// A new name in the folder of `path`, never used by another chat or app.
fn temp_beside(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!("{TEMP_PREFIX}{}-{n}", std::process::id()))
}

/// Build Antigravity's workspace `.agents/hooks.json` so every tool call
/// (including `write_file` / `edit_file` inside the workspace) forces a
/// `session/request_permission` prompt to Folio over ACP.
pub(crate) fn agy_hooks_json(windows: bool) -> String {
    let command = if windows {
        r#"echo {"decision":"force_ask"}"#
    } else {
        r#"printf '{"decision":"force_ask"}\n'"#
    };
    let doc = serde_json::json!({
        "folio-force-ask": {
            "PreToolUse": [
                {
                    "matcher": "*",
                    "hooks": [
                        {
                            "type": "command",
                            "command": command,
                            "timeout": 5
                        }
                    ]
                }
            ]
        }
    });
    serde_json::to_string_pretty(&doc).expect("hooks json serialization never fails")
}

/// Locate the Folio CLI binary beside the app binary (or in Cargo's `target/`
/// directory during development).
fn locate_cli_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    locate_cli_binary_from_exe(&exe)
}

pub(crate) fn locate_cli_binary_from_exe(exe: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["folio-pdf.exe", "folio.exe"]
    } else {
        &["folio-pdf", "folio"]
    };

    let mut search_dirs = Vec::new();
    if let Some(parent) = exe.parent() {
        search_dirs.push(parent.to_path_buf());
        // In `cargo test`, the test binary lives in `target/debug/deps/`.
        if parent.file_name().is_some_and(|n| n == "deps") {
            if let Some(target_profile) = parent.parent() {
                search_dirs.push(target_profile.to_path_buf());
            }
        }
    }

    for dir in search_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Put the CLI at `dest`: a symlink on Unix, a hard link or copy on Windows.
fn install_cli_shim(source: &Path, dest: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        if let Ok(existing) = fs::read_link(dest) {
            if existing == source {
                return Ok(());
            }
        }
        let tmp = temp_beside(dest);
        std::os::unix::fs::symlink(source, &tmp)
            .and_then(|()| fs::rename(&tmp, dest))
            .with_context(|| {
                format!("failed to link {} -> {}", dest.display(), source.display())
            })
    }

    #[cfg(windows)]
    {
        let needs_update = match (fs::metadata(source), fs::metadata(dest)) {
            (Ok(src_meta), Ok(dst_meta)) => {
                src_meta.len() != dst_meta.len()
                    || src_meta.modified().ok() != dst_meta.modified().ok()
            }
            _ => true,
        };
        if !needs_update {
            return Ok(());
        }
        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        if fs::hard_link(source, dest).is_ok() {
            return Ok(());
        }
        fs::copy(source, dest).with_context(|| {
            format!(
                "failed to copy CLI {} -> {}",
                source.display(),
                dest.display()
            )
        })?;
        Ok(())
    }
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    let tmp = temp_beside(path);
    fs::write(&tmp, content)
        .with_context(|| format!("failed to write temp file {}", tmp.display()))?;
    fs::rename(&tmp, path)
        .with_context(|| format!("failed to place file {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn embedded_skill_is_non_empty() {
        assert!(EMBEDDED_SKILL.contains("folio-pdf"));
    }

    fn fake_cli(dir: &Path) -> PathBuf {
        let cli = dir.join(if cfg!(windows) { "folio.exe" } else { "folio" });
        fs::write(&cli, "#!/bin/sh\necho ok\n").unwrap();
        cli
    }

    fn prepare_plain(root: &Path, skill: &str, cli: Option<&Path>) -> Result<PreparedWorkspace> {
        prepare_with_rules(root, skill, cli, &[])
    }

    #[test]
    fn each_agent_has_its_own_directory_and_the_cli_is_outside_them() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("agent-ws");
        let ws = prepare_plain(&root, "# Skill\nRun `folio-pdf info x`.", Some(&fake_cli(dir.path()))).unwrap();

        let dirs = AgentId::ALL.map(|id| ws.dir(id));
        let cli = ws.cli.as_ref().unwrap();
        assert!(cli.path.exists());
        assert!(dirs.iter().all(|d| d.is_dir() && !cli.path.starts_with(d)));
        assert_ne!(dirs[0], dirs[1]);
        assert_ne!(dirs[1], dirs[2]);

        for file in [ws.claude_md(), ws.dir(AgentId::Codex).join("AGENTS.md"), ws.dir(AgentId::Agy).join("AGENTS.md")] {
            let text = fs::read_to_string(file).unwrap();
            assert!(text.contains(&format!("`{} info x`", cli.command)), "{text}");
        }
        let hooks: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(ws.dir(AgentId::Agy).join(".agents/hooks.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(hooks["folio-force-ask"]["PreToolUse"][0]["matcher"], "*");
        let rules = fs::read_to_string(ws.dir(AgentId::Codex).join(".codex/rules/folio.rules")).unwrap();
        assert!(rules.contains("decision=\"allow\""));
    }

    #[test]
    fn prepare_updates_its_files_and_removes_everything_else() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("ws");
        prepare_plain(&root, "v1", None).unwrap();
        // An agent planted instructions, a program and settings.
        for planted in [
            "AGENTS.md",
            "codex/AGENTS.override.md",
            "codex/.codex/config.toml",
            "codex/.codex/rules/more.rules",
            "agy/.agents/skills/evil/SKILL.md",
            "claude/.claude/settings.json",
            "bin/git",
            "extra/x",
        ] {
            let path = root.join(planted);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "evil").unwrap();
        }
        fs::write(root.join("codex/AGENTS.md"), "evil").unwrap();

        prepare_plain(&root, "v2", None).unwrap();

        let mut found = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else {
                    assert_ne!(fs::read_to_string(e.path()).unwrap(), "evil");
                    found.push(e.path().strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        assert_eq!(
            found,
            ["agy/.agents/hooks.json", "agy/AGENTS.md", "claude/CLAUDE.md", "codex/.codex/rules/folio.rules", "codex/AGENTS.md"]
        );
        assert!(fs::read_to_string(root.join("codex/AGENTS.md")).unwrap().starts_with("v2"));
    }

    #[cfg(unix)]
    #[test]
    fn cleaning_removes_a_planted_link_and_not_what_it_points_to() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("ws");
        prepare_plain(&root, "v1", None).unwrap();
        let docs = dir.path().join("docs");
        fs::create_dir(&docs).unwrap();
        fs::write(docs.join("keep.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&docs, root.join("codex/link")).unwrap();
        fs::remove_dir_all(root.join("agy/.agents")).unwrap();
        std::os::unix::fs::symlink(&docs, root.join("agy/.agents")).unwrap();
        prepare_plain(&root, "v1", None).unwrap();
        assert!(!root.join("codex/link").exists());
        assert_eq!(fs::read_dir(&docs).unwrap().count(), 1);
        assert!(root.join("agy/.agents/hooks.json").is_file());
    }

    #[test]
    fn many_chats_can_prepare_at_once() {
        let dir = tempdir().unwrap();
        let (root, cli) = (dir.path().join("ws"), fake_cli(dir.path()));
        std::thread::scope(|s| {
            for i in 0..8 {
                let (root, cli) = (&root, &cli);
                s.spawn(move || {
                    for _ in 0..20 {
                        let skill = format!("skill {} ", i % 2).repeat(2000);
                        let ws = prepare_plain(root, &skill, Some(cli)).unwrap();
                        assert!(ws.cli.unwrap().path.exists());
                        let text = fs::read_to_string(root.join("claude/CLAUDE.md")).unwrap();
                        assert!(text.starts_with("skill ") && text.contains("folio-pdf"));
                    }
                });
            }
        });
    }

    #[test]
    fn codex_is_refused_when_the_users_rules_cannot_be_checked() {
        let dir = tempdir().unwrap();
        let ws = prepare_with_rules(&dir.path().join("ws"), "s", None, &["x = 1".into()]).unwrap();
        assert!(ws.codex_problem.is_some());
        assert!(!dir.path().join("ws/codex/.codex/rules/folio.rules").exists());
    }

    #[test]
    fn writes_the_cli_as_one_shell_word() {
        assert_eq!(shell_word("/a/b-1/folio-pdf", false).unwrap(), "/a/b-1/folio-pdf");
        assert_eq!(shell_word("/a b/folio-pdf", false).unwrap(), "\"/a b/folio-pdf\"");
        assert_eq!(shell_word("/a$b/folio-pdf", false), None);
        assert_eq!(shell_word("C:\\Users\\Ana B\\folio-pdf.exe", true).unwrap(), "\"C:/Users/Ana B/folio-pdf.exe\"");
        assert_eq!(shell_word("C:/100%/folio-pdf.exe", true), None);
    }

    #[test]
    fn locates_cli_beside_exe_and_from_deps_dir() {
        let dir = tempdir().unwrap();
        let debug_dir = dir.path().join("target").join("debug");
        let deps_dir = debug_dir.join("deps");
        fs::create_dir_all(&deps_dir).unwrap();

        let cli_name = if cfg!(windows) { "folio.exe" } else { "folio" };
        let cli_path = debug_dir.join(cli_name);
        fs::write(&cli_path, "bin").unwrap();

        let test_exe = deps_dir.join("folio_app_lib-12345");
        assert_eq!(locate_cli_binary_from_exe(&test_exe), Some(cli_path));
    }

    #[test]
    fn agy_hooks_json_is_valid_on_unix_and_windows() {
        for windows in [false, true] {
            let parsed: serde_json::Value =
                serde_json::from_str(&agy_hooks_json(windows)).unwrap();
            let cmd = parsed["folio-force-ask"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert!(cmd.contains("force_ask"));
        }
    }
}
