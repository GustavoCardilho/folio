//! Agent workspace preparation: writes the embedded Folio skill, agent
//! instruction files, Antigravity's `PreToolUse` permission hook, and a
//! `bin/` directory holding `folio-pdf` for `PATH`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The Folio skill bundled into the app binary.
pub const EMBEDDED_SKILL: &str = include_str!("../../../../skills/folio/SKILL.md");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedWorkspace {
    pub root: PathBuf,
    pub claude_md: PathBuf,
    pub agents_md: PathBuf,
    pub gemini_md: PathBuf,
    pub skill_path: PathBuf,
    pub hooks_path: PathBuf,
    pub cli_bin_dir: Option<PathBuf>,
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

/// Default live-events directory (`FOLIO_LIVE_DIR` overrides it):
/// - Linux/macOS: `$XDG_STATE_HOME/folio/live` (default `~/.local/state/folio/live`)
/// - Windows: `%LOCALAPPDATA%\folio\live`
pub fn default_live_dir() -> Option<PathBuf> {
    let non_empty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(override_dir) = non_empty("FOLIO_LIVE_DIR") {
        return Some(override_dir);
    }
    let base = if cfg!(windows) {
        non_empty("LOCALAPPDATA")?
    } else {
        non_empty("XDG_STATE_HOME")
            .or_else(|| non_empty("HOME").map(|h| h.join(".local").join("state")))?
    };
    Some(base.join("folio").join("live"))
}

/// Prepare the agent workspace at `root` with `skill` and a `folio-pdf` shim.
pub fn prepare(
    root: &Path,
    skill: &str,
    cli_override: Option<&Path>,
) -> Result<PreparedWorkspace> {
    fs::create_dir_all(root)
        .with_context(|| format!("failed to create agent workspace {}", root.display()))?;

    let skill_path = root.join(".agents").join("skills").join("folio").join("SKILL.md");
    let claude_skill = root.join(".claude").join("skills").join("folio").join("SKILL.md");
    let claude_md = root.join("CLAUDE.md");
    let agents_md = root.join("AGENTS.md");
    let gemini_md = root.join("GEMINI.md");
    let hooks_path = root.join(".agents").join("hooks.json");

    write_if_changed(&skill_path, skill)?;
    write_if_changed(&claude_skill, skill)?;
    write_if_changed(&claude_md, skill)?;
    write_if_changed(&agents_md, skill)?;
    write_if_changed(&gemini_md, skill)?;
    write_if_changed(&hooks_path, &agy_hooks_json(cfg!(windows)))?;

    let cli_bin_dir = prepare_cli_bin_dir(root, cli_override)?;

    Ok(PreparedWorkspace {
        root: root.to_path_buf(),
        claude_md,
        agents_md,
        gemini_md,
        skill_path,
        hooks_path,
        cli_bin_dir,
    })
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

/// Put a `folio-pdf` executable (symlink on Unix, hardlink or copy on Windows)
/// inside `<root>/bin/` pointing to the Folio CLI binary.
pub fn prepare_cli_bin_dir(root: &Path, cli_override: Option<&Path>) -> Result<Option<PathBuf>> {
    let source = match cli_override {
        Some(p) if p.is_file() => Some(p.to_path_buf()),
        Some(_) => None,
        None => locate_cli_binary(),
    };
    let Some(source) = source else {
        return Ok(None);
    };

    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir)
        .with_context(|| format!("failed to create CLI bin dir {}", bin_dir.display()))?;

    let link_name = if cfg!(windows) {
        "folio-pdf.exe"
    } else {
        "folio-pdf"
    };
    let dest = bin_dir.join(link_name);
    install_cli_shim(&source, &dest)?;

    Ok(Some(bin_dir))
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

fn install_cli_shim(source: &Path, dest: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        if let Ok(existing) = fs::read_link(dest) {
            if existing == source {
                return Ok(());
            }
        }
        if dest.symlink_metadata().is_ok() {
            let _ = fs::remove_file(dest);
        }
        std::os::unix::fs::symlink(source, dest).with_context(|| {
            format!(
                "failed to link {} -> {}",
                dest.display(),
                source.display()
            )
        })?;
        Ok(())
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
    let tmp = path.with_extension("tmp");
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

    #[test]
    fn prepare_writes_skill_instructions_hooks_and_cli_shim() {
        let dir = tempdir().unwrap();
        let fake_cli = dir.path().join("folio");
        fs::write(&fake_cli, "#!/bin/sh\necho ok\n").unwrap();

        let ws = dir.path().join("agent-ws");
        let skill = "# Test Folio Skill\nUse folio-pdf.";
        let prepared = prepare(&ws, skill, Some(&fake_cli)).unwrap();

        assert_eq!(fs::read_to_string(&prepared.claude_md).unwrap(), skill);
        assert_eq!(fs::read_to_string(&prepared.agents_md).unwrap(), skill);
        assert_eq!(fs::read_to_string(&prepared.gemini_md).unwrap(), skill);
        assert_eq!(fs::read_to_string(&prepared.skill_path).unwrap(), skill);
        assert_eq!(
            fs::read_to_string(ws.join(".claude/skills/folio/SKILL.md")).unwrap(),
            skill
        );

        let hooks: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&prepared.hooks_path).unwrap()).unwrap();
        assert_eq!(
            hooks["folio-force-ask"]["PreToolUse"][0]["matcher"],
            "*"
        );
        assert!(hooks["folio-force-ask"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("force_ask"));

        let bin_dir = prepared.cli_bin_dir.expect("cli_bin_dir should be set");
        let shim = bin_dir.join(if cfg!(windows) {
            "folio-pdf.exe"
        } else {
            "folio-pdf"
        });
        assert!(shim.exists());
    }

    #[test]
    fn prepare_is_idempotent_and_updates_when_skill_changes() {
        let dir = tempdir().unwrap();
        let ws = dir.path().join("ws");

        prepare(&ws, "v1", None).unwrap();
        assert_eq!(fs::read_to_string(ws.join("CLAUDE.md")).unwrap(), "v1");

        prepare(&ws, "v2", None).unwrap();
        assert_eq!(fs::read_to_string(ws.join("CLAUDE.md")).unwrap(), "v2");
        assert_eq!(fs::read_to_string(ws.join("AGENTS.md")).unwrap(), "v2");
        assert_eq!(fs::read_to_string(ws.join("GEMINI.md")).unwrap(), "v2");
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
