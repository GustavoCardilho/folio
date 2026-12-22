//! Agent discovery, version lookup, and sign-in status checks.
//!
//! Searches both `PATH` and usual user/package-manager install folders (since
//! desktop launchers often inherit a minimal `PATH`), runs checks in parallel
//! with strict timeouts, and caches the result. Never reads credential files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::agent::codex_rules;
use crate::agent::process::{configure_background_command, read_bounded, strip_parent_agent_env};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentId {
    Claude,
    Codex,
    Agy,
}

impl AgentId {
    pub const ALL: [AgentId; 3] = [AgentId::Claude, AgentId::Codex, AgentId::Agy];

    pub fn binary_name(self) -> &'static str {
        match self {
            AgentId::Claude => "claude",
            AgentId::Codex => "codex",
            AgentId::Agy => "agy",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            AgentId::Claude => "Claude Code",
            AgentId::Codex => "Codex",
            AgentId::Agy => "Antigravity",
        }
    }

    pub fn login_command(self) -> &'static str {
        match self {
            AgentId::Claude => "claude auth login",
            AgentId::Codex => "codex login",
            AgentId::Agy => "agy login",
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            AgentId::Claude => "https://claude.ai/code",
            AgentId::Codex => "npm i -g @openai/codex",
            AgentId::Agy => "https://antigravity.google",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Ready,
    NotInstalled,
    SignedOut,
    Unknown,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: AgentId,
    pub name: String,
    pub state: AgentState,
    pub version: Option<String>,
    pub path: Option<String>,
    pub login_command: String,
    pub install_hint: String,
    pub reason: Option<String>,
}

/// Cached detector for the three supported CLI agents.
#[derive(Default)]
pub struct AgentDetector {
    cache: Mutex<Option<Vec<AgentInfo>>>,
    /// Agents that ignored Folio's limits, and what they did.
    blocked: Mutex<HashMap<AgentId, String>>,
}

impl AgentDetector {
    pub fn new() -> Self {
        Self::default()
    }

    /// List all supported agents, using cached results unless `refresh` is true.
    pub async fn list(&self, refresh: bool) -> Vec<AgentInfo> {
        let cached = self.cache.lock().ok().and_then(|cache| cache.clone());
        let mut list = match cached {
            Some(list) if !refresh => list,
            _ => {
                if refresh {
                    self.unblock_all();
                }
                let detected = detect_all().await;
                if let Ok(mut cache) = self.cache.lock() {
                    *cache = Some(detected.clone());
                }
                detected
            }
        };
        for info in &mut list {
            if let Some(reason) = self.blocked(info.id) {
                info.state = AgentState::Unsupported;
                info.reason = Some(reason);
            }
        }
        list
    }

    /// Report `agent` as unsupported, and do not run it, until a refresh.
    pub fn block(&self, agent: AgentId, reason: &str) {
        let mut blocked = self.blocked.lock().unwrap_or_else(|e| e.into_inner());
        blocked.insert(agent, reason.to_string());
    }

    pub fn blocked(&self, agent: AgentId) -> Option<String> {
        let blocked = self.blocked.lock().unwrap_or_else(|e| e.into_inner());
        blocked.get(&agent).cloned()
    }

    fn unblock_all(&self) {
        self.blocked.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Resolve the executable path for `agent`, using the cached path when
    /// available and falling back to a direct search.
    pub fn resolve_binary(&self, agent: AgentId) -> Option<PathBuf> {
        if let Ok(guard) = self.cache.lock() {
            if let Some(list) = guard.as_ref() {
                if let Some(info) = list.iter().find(|item| item.id == agent) {
                    if let Some(path) = &info.path {
                        let pb = PathBuf::from(path);
                        if pb.is_file() {
                            return Some(pb);
                        }
                    }
                }
            }
        }
        find_binary(agent.binary_name())
    }
}

/// Detect all three agents in parallel.
pub async fn detect_all() -> Vec<AgentInfo> {
    let (claude, codex, agy) = tokio::join!(
        detect_one(AgentId::Claude),
        detect_one(AgentId::Codex),
        detect_one(AgentId::Agy),
    );
    vec![claude, codex, agy]
}

/// Why `id` is not offered on this system. The limits of Codex and Antigravity
/// were only tried on Linux; drop an agent from here once they are on Windows.
pub fn platform_limit(id: AgentId, windows: bool) -> Option<&'static str> {
    (windows && matches!(id, AgentId::Codex | AgentId::Agy))
        .then_some("limits not verified on Windows yet")
}

async fn detect_one(id: AgentId) -> AgentInfo {
    if let Some(limit) = platform_limit(id, cfg!(windows)) {
        return AgentInfo {
            id,
            name: id.display_name().to_string(),
            state: AgentState::Unsupported,
            version: None,
            path: None,
            login_command: id.login_command().to_string(),
            install_hint: id.install_hint().to_string(),
            reason: Some(limit.to_string()),
        };
    }
    let Some(path) = find_binary(id.binary_name()) else {
        return AgentInfo {
            id,
            name: id.display_name().to_string(),
            state: AgentState::NotInstalled,
            version: None,
            path: None,
            login_command: id.login_command().to_string(),
            install_hint: id.install_hint().to_string(),
            reason: None,
        };
    };

    let (version, mut state) = tokio::join!(probe_version(&path), probe_auth(id, &path));
    // A program that cannot even tell its version did not run, so what it said
    // about the login means nothing.
    if version.is_none() {
        state = AgentState::Unknown;
    }
    let mut reason = None;
    if id == AgentId::Codex {
        reason = codex_rules::problem();
        if reason.is_some() {
            state = AgentState::Unsupported;
        }
    }

    AgentInfo {
        id,
        name: id.display_name().to_string(),
        state,
        version,
        path: Some(path.to_string_lossy().into_owned()),
        login_command: id.login_command().to_string(),
        install_hint: id.install_hint().to_string(),
        reason,
    }
}

async fn probe_version(path: &Path) -> Option<String> {
    let output = run_probe(path, &["--version"], VERSION_TIMEOUT).await?;
    parse_version(&output.stdout).or_else(|| parse_version(&output.stderr))
}

async fn probe_auth(id: AgentId, path: &Path) -> AgentState {
    match id {
        AgentId::Claude => {
            let Some(out) = run_probe(path, &["auth", "status"], AUTH_TIMEOUT).await else {
                return AgentState::Unknown;
            };
            parse_claude_auth_status(out.exit_ok, &out.stdout, &out.stderr)
        }
        AgentId::Codex => {
            let Some(out) = run_probe(path, &["login", "status"], AUTH_TIMEOUT).await else {
                return AgentState::Unknown;
            };
            parse_codex_login_status(out.exit_ok, &out.stdout, &out.stderr)
        }
        AgentId::Agy => {
            let Some(out) = run_probe(path, &["usage", "--json"], AUTH_TIMEOUT).await else {
                return AgentState::Unknown;
            };
            parse_agy_auth_status(out.exit_ok, &out.stdout, &out.stderr)
        }
    }
}

struct ProbeOutput {
    exit_ok: bool,
    stdout: String,
    stderr: String,
}

async fn run_probe(path: &Path, args: &[&str], timeout: Duration) -> Option<ProbeOutput> {
    let mut cmd = Command::new(path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    strip_parent_agent_env(&mut cmd);
    configure_background_command(&mut cmd);

    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;

    let work = async {
        let (status, out_text, err_text) = tokio::join!(
            child.wait(),
            read_bounded(stdout, 16 * 1024),
            read_bounded(stderr, 16 * 1024),
        );
        status.ok().map(|s| ProbeOutput {
            exit_ok: s.success(),
            stdout: out_text,
            stderr: err_text,
        })
    };

    match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill().await;
            None
        }
    }
}

/// Find an executable by name on `PATH` and in common user/package-manager
/// install folders.
pub fn find_binary(name: &str) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    dirs.extend(usual_install_dirs());
    find_binary_in_dirs(name, &dirs, cfg!(windows))
}

pub(crate) fn find_binary_in_dirs(
    name: &str,
    dirs: &[PathBuf],
    windows: bool,
) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let candidates: Vec<String> = if windows {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".exe") || lower.ends_with(".cmd") || lower.ends_with(".bat") {
            vec![name.to_string()]
        } else {
            vec![
                format!("{name}.exe"),
                format!("{name}.cmd"),
                format!("{name}.bat"),
            ]
        }
    } else {
        vec![name.to_string()]
    };

    for dir in dirs {
        if dir.as_os_str().is_empty() || !seen.insert(dir.clone()) {
            continue;
        }
        for candidate_name in &candidates {
            let candidate = dir.join(candidate_name);
            if is_executable_file(&candidate, windows) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path, windows: bool) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    if windows {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn usual_install_dirs() -> Vec<PathBuf> {
    let non_empty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut dirs = Vec::new();

    #[cfg(not(windows))]
    {
        if let Some(home) = non_empty("HOME") {
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join(".bun/bin"));
            dirs.push(home.join(".npm-global/bin"));
            dirs.push(home.join(".npm/bin"));
            dirs.push(home.join(".local/share/mise/shims"));
            dirs.push(home.join(".volta/bin"));
            dirs.push(home.join(".asdf/shims"));
            dirs.push(home.join(".nvm/current/bin"));
            // Check newest installed nvm node version if present.
            if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path().join("bin"))
                    .filter(|p| p.is_dir())
                    .collect();
                versions.sort();
                versions.reverse();
                dirs.extend(versions);
            }
            dirs.push(home.join(".cargo/bin"));
            dirs.push(home.join(".antigravity/bin"));
            dirs.push(home.join(".claude/local"));
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/home/linuxbrew/.linuxbrew/bin"));
    }

    #[cfg(windows)]
    {
        if let Some(profile) = non_empty("USERPROFILE") {
            dirs.push(profile.join(".local").join("bin"));
            dirs.push(profile.join(".bun").join("bin"));
            dirs.push(profile.join(".local").join("share").join("mise").join("shims"));
            dirs.push(profile.join(".volta").join("bin"));
            dirs.push(profile.join("scoop").join("shims"));
            dirs.push(profile.join(".cargo").join("bin"));
        }
        if let Some(appdata) = non_empty("APPDATA") {
            dirs.push(appdata.join("npm"));
        }
        if let Some(local) = non_empty("LOCALAPPDATA") {
            dirs.push(local.join("mise").join("shims"));
            dirs.push(local.join("Volta").join("bin"));
            dirs.push(local.join("Programs").join("claude"));
            dirs.push(local.join("Programs").join("antigravity"));
        }
        if let Some(volta) = non_empty("VOLTA_HOME") {
            dirs.push(volta.join("bin"));
        }
    }

    dirs
}

/// Extract a clean version token from `--version` output (e.g.
/// `"2.1.355 (Claude Code)"` -> `"2.1.355"`, `"codex-cli 0.178.0"` -> `"0.178.0"`).
pub(crate) fn parse_version(output: &str) -> Option<String> {
    // Only something that looks like a version: a broken launcher prints an
    // error instead, which is not one.
    output
        .lines()
        .take(5)
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_start_matches('v'))
        .find(|word| {
            let mut parts = word.split('.');
            let digits = |part: Option<&str>| {
                part.is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit()))
            };
            digits(parts.next()) && digits(parts.next()) && word.len() <= 32
        })
        .map(ToOwned::to_owned)
}

pub(crate) fn parse_claude_auth_status(exit_ok: bool, stdout: &str, stderr: &str) -> AgentState {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        if let Some(logged_in) = val.get("loggedIn").and_then(|v| v.as_bool()) {
            return if logged_in {
                AgentState::Ready
            } else {
                AgentState::SignedOut
            };
        }
    }
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if combined.contains("\"loggedin\": true") || combined.contains("\"loggedin\":true") {
        AgentState::Ready
    } else if combined.contains("\"loggedin\": false")
        || combined.contains("\"loggedin\":false")
        || combined.contains("not logged in")
        || combined.contains("logged out")
        || !exit_ok
    {
        AgentState::SignedOut
    } else {
        AgentState::Unknown
    }
}

pub(crate) fn parse_codex_login_status(exit_ok: bool, stdout: &str, stderr: &str) -> AgentState {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if exit_ok && combined.contains("logged in") && !combined.contains("not logged in") {
        AgentState::Ready
    } else if combined.contains("not logged in")
        || combined.contains("logged out")
        || combined.contains("codex login")
        || combined.contains("sign in")
        || !exit_ok
    {
        AgentState::SignedOut
    } else {
        AgentState::Unknown
    }
}

pub(crate) fn parse_agy_auth_status(_exit_ok: bool, stdout: &str, stderr: &str) -> AgentState {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        if val
            .get("status")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("SUCCESS"))
        {
            return AgentState::Ready;
        }
    }
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if combined.contains("not logged in")
        || combined.contains("unauthenticated")
        || combined.contains("unauthorized")
        || combined.contains("agy login")
        || combined.contains("sign in")
        || combined.contains("login required")
    {
        AgentState::SignedOut
    } else {
        AgentState::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_version_strings() {
        assert_eq!(
            parse_version("2.1.355 (Claude Code)\n"),
            Some("2.1.355".to_string())
        );
        assert_eq!(
            parse_version("codex-cli 0.178.0\n"),
            Some("0.178.0".to_string())
        );
        assert_eq!(parse_version("1.6.2\n"), Some("1.6.2".to_string()));
        assert_eq!(parse_version("   \n"), None);
        assert_eq!(parse_version("v24.1.0"), Some("24.1.0".to_string()));
        assert_eq!(parse_version("mise ERROR error parsing config file: ~/.config/mise/config.toml\n"), None);
    }

    #[test]
    fn parses_claude_auth_status() {
        assert_eq!(
            parse_claude_auth_status(true, r#"{"loggedIn": true, "authMethod": "claude.ai"}"#, ""),
            AgentState::Ready
        );
        assert_eq!(
            parse_claude_auth_status(true, r#"{"loggedIn": false}"#, ""),
            AgentState::SignedOut
        );
        assert_eq!(
            parse_claude_auth_status(false, "", "Not logged in"),
            AgentState::SignedOut
        );
    }

    #[test]
    fn parses_codex_login_status() {
        assert_eq!(
            parse_codex_login_status(true, "Logged in using ChatGPT\n", ""),
            AgentState::Ready
        );
        assert_eq!(
            parse_codex_login_status(false, "Not logged in\n", ""),
            AgentState::SignedOut
        );
        assert_eq!(
            parse_codex_login_status(true, "Not logged in\n", ""),
            AgentState::SignedOut
        );
    }

    #[test]
    fn parses_agy_auth_status() {
        assert_eq!(
            parse_agy_auth_status(true, r#"{"status":"SUCCESS","response":"ok"}"#, ""),
            AgentState::Ready
        );
        assert_eq!(
            parse_agy_auth_status(false, "", "Error: unauthenticated, please run agy login"),
            AgentState::SignedOut
        );
        assert_eq!(
            parse_agy_auth_status(false, "", "connection refused"),
            AgentState::Unknown
        );
    }

    #[test]
    fn finds_windows_exe_and_cmd_shims_in_priority_order() {
        let dir = tempdir().unwrap();
        let cmd_path = dir.path().join("codex.cmd");
        std::fs::write(&cmd_path, "@echo off\n").unwrap();

        assert_eq!(
            find_binary_in_dirs("codex", &[dir.path().to_path_buf()], true),
            Some(cmd_path.clone())
        );

        let exe_path = dir.path().join("codex.exe");
        std::fs::write(&exe_path, "MZ").unwrap();
        assert_eq!(
            find_binary_in_dirs("codex", &[dir.path().to_path_buf()], true),
            Some(exe_path)
        );
    }

    #[cfg(unix)]
    #[test]
    fn finds_executable_on_unix_and_skips_non_executable() {
        use std::os::unix::fs::PermissionsExt;

        let dir1 = tempdir().unwrap();
        let dir2 = tempdir().unwrap();

        let non_exec = dir1.path().join("claude");
        std::fs::write(&non_exec, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();

        let exec = dir2.path().join("claude");
        std::fs::write(&exec, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            find_binary_in_dirs(
                "claude",
                &[dir1.path().to_path_buf(), dir2.path().to_path_buf()],
                false
            ),
            Some(exec)
        );
    }

    #[tokio::test]
    async fn a_blocked_agent_is_unsupported_until_the_next_refresh() {
        let info = |id: AgentId| AgentInfo {
            id,
            name: id.display_name().into(),
            state: AgentState::Ready,
            version: None,
            path: None,
            login_command: String::new(),
            install_hint: String::new(),
            reason: None,
        };
        let detector = AgentDetector::new();
        *detector.cache.lock().unwrap() = Some(AgentId::ALL.map(info).to_vec());
        detector.block(AgentId::Agy, "ran a tool");

        let list = detector.list(false).await;
        assert_eq!(list[2].state, AgentState::Unsupported);
        assert_eq!(list[2].reason.as_deref(), Some("ran a tool"));
        assert_eq!(list[0].state, AgentState::Ready);
        assert_eq!(detector.blocked(AgentId::Agy).as_deref(), Some("ran a tool"));

        detector.unblock_all();
        assert_eq!(detector.blocked(AgentId::Agy), None);
        assert_eq!(detector.list(false).await[2].state, AgentState::Ready);
    }

    #[test]
    fn only_claude_is_offered_on_windows() {
        for id in AgentId::ALL {
            assert_eq!(platform_limit(id, false), None);
        }
        assert_eq!(platform_limit(AgentId::Claude, true), None);
        for id in [AgentId::Codex, AgentId::Agy] {
            assert_eq!(platform_limit(id, true), Some("limits not verified on Windows yet"));
        }
    }
}
