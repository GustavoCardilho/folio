//! Cross-platform child process tree management, environment hygiene, and
//! bounded pipe draining.
//!
//! - On Unix, each child starts in its own process group (`setpgid(0, 0)`) and
//!   cancellation kills the entire group (`SIGTERM` then `SIGKILL` to `-pgid`).
//! - On Windows, each child spawns with `CREATE_NO_WINDOW` and is attached to
//!   an anonymous Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so
//!   stopping a turn or closing Folio terminates the whole tree (including
//!   `.cmd` shims and grandchildren).

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

/// Maximum stderr bytes kept in memory per agent turn.
pub const MAX_STDERR_BYTES: usize = 32 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Exact environment variable names belonging to a parent agent harness that
/// should be removed before spawning a child agent. Never includes user login
/// or provider credentials.
const STRIPPED_EXACT_VARS: &[&str] = &[
    "CLAUDECODE",
    "CODEX_CI",
    "CODEX_THREAD_ID",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "ANTIGRAVITY_CLI_ALIAS",
    "ANTIGRAVITY_AGENT",
    "AGY_CONVERSATION_ID",
    "AGY_SESSION_ID",
    "ORCA_TERMINAL_ID",
    "ORCA_DISPATCH_ID",
    "ORCA_TASK_ID",
];

/// `CLAUDE_CODE_*` prefixes that represent a user's own login or provider
/// choice and must therefore NEVER be stripped.
const PRESERVED_CLAUDE_CODE_PREFIXES: &[&str] = &[
    "CLAUDE_CODE_USE_",
    "CLAUDE_CODE_OAUTH_",
    "CLAUDE_CODE_API_",
    "CLAUDE_CODE_SKIP_",
];

/// Returns `true` when `key` is a parent-agent session variable that should be
/// removed from a child agent's environment.
pub fn should_strip_env_key(key: &str) -> bool {
    if STRIPPED_EXACT_VARS
        .iter()
        .any(|exact| exact.eq_ignore_ascii_case(key))
    {
        return true;
    }

    let upper = key.to_ascii_uppercase();
    if upper.starts_with("CLAUDE_CODE_") {
        return !PRESERVED_CLAUDE_CODE_PREFIXES
            .iter()
            .any(|keep| upper.starts_with(keep));
    }

    false
}

/// Remove parent-agent session variables without touching user login settings.
pub fn strip_parent_agent_env(cmd: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if let Some(key_str) = key.to_str() {
            if should_strip_env_key(key_str) {
                cmd.env_remove(&key);
            }
        }
    }
}

/// Build a new `PATH` value with `prepend_dir` placed first.
pub fn prepend_path(prepend_dir: &Path, current_path: Option<&OsString>) -> Option<OsString> {
    let mut dirs = Vec::new();
    dirs.push(prepend_dir.to_path_buf());
    if let Some(current) = current_path {
        dirs.extend(std::env::split_paths(current));
    }
    std::env::join_paths(dirs).ok()
}

/// Origin of an agent run, propagated via `FOLIO_ORIGIN` so the CLI can tag
/// live events and avoid automation trigger loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOrigin {
    Chat,
    Automation,
}

impl AgentOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentOrigin::Chat => "chat",
            AgentOrigin::Automation => "automation",
        }
    }
}

/// Apply Folio's standard environment for a spawned agent turn:
/// strips parent-agent variables, sets `FOLIO_AGENT=1`, `FOLIO_ORIGIN`,
/// `FOLIO_LIVE_DIR`, and prepends `cli_bin_dir` to `PATH`.
pub fn apply_agent_env(
    cmd: &mut Command,
    cli_bin_dir: Option<&Path>,
    live_dir: Option<&Path>,
    origin: AgentOrigin,
) {
    strip_parent_agent_env(cmd);
    cmd.env("FOLIO_AGENT", "1");
    cmd.env("FOLIO_ORIGIN", origin.as_str());
    if let Some(dir) = live_dir {
        cmd.env("FOLIO_LIVE_DIR", dir);
    }
    if let Some(bin_dir) = cli_bin_dir {
        let current = std::env::var_os("PATH");
        if let Some(joined) = prepend_path(bin_dir, current.as_ref()) {
            cmd.env("PATH", joined);
        }
    }
}

/// Configure a short-lived background helper command (e.g. version/auth check)
/// so it never opens a console window on Windows.
pub fn configure_background_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Configure an agent child command so it runs in its own process group (Unix)
/// or without a console window (Windows) and is killed cleanly on drop/cancel.
pub fn configure_agent_command(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(unix)]
    {
        // SAFETY: `setpgid(0, 0)` is async-signal-safe and only changes the
        // newly forked child's process group before `exec`.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Owns the OS handle needed to terminate a spawned child and all of its
/// descendants. Dropping an armed guard terminates the process tree.
pub struct ProcessTreeGuard {
    armed: AtomicBool,
    #[cfg(unix)]
    pgid: Option<i32>,
    #[cfg(windows)]
    job: std::sync::Mutex<Option<isize>>,
}

impl ProcessTreeGuard {
    /// Attach to a freshly spawned `Child`.
    pub fn attach(child: &Child) -> Self {
        #[cfg(unix)]
        {
            let pgid = child.id().and_then(|id| i32::try_from(id).ok());
            Self {
                armed: AtomicBool::new(pgid.is_some()),
                pgid,
            }
        }
        #[cfg(windows)]
        {
            let job = attach_windows_job(child);
            Self {
                armed: AtomicBool::new(job.is_some()),
                job: std::sync::Mutex::new(job),
            }
        }
    }

    /// Disarm the guard once the child has exited normally.
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
        #[cfg(windows)]
        {
            if let Ok(mut slot) = self.job.lock() {
                if let Some(handle) = slot.take() {
                    // SAFETY: `handle` is an owned Job Object handle created by `CreateJobObjectW`.
                    unsafe {
                        windows_sys::Win32::Foundation::CloseHandle(handle as _);
                    }
                }
            }
        }
    }

    /// Gracefully terminate the whole process tree (`SIGTERM` -> wait -> `SIGKILL`
    /// on Unix; `TerminateJobObject` on Windows).
    pub async fn terminate_graceful(&self) {
        if !self.armed.swap(false, Ordering::SeqCst) {
            return;
        }

        #[cfg(unix)]
        {
            if let Some(pgid) = self.pgid {
                // SAFETY: sending signals to a negative pid targets our child's
                // dedicated process group created via `setpgid(0, 0)`.
                unsafe {
                    libc::kill(-pgid, libc::SIGTERM);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }

        #[cfg(windows)]
        {
            self.terminate_windows_job();
        }
    }

    /// Synchronously kill the entire process tree (used on app exit and `Drop`).
    pub fn kill_now(&self) {
        if !self.armed.swap(false, Ordering::SeqCst) {
            return;
        }

        #[cfg(unix)]
        {
            if let Some(pgid) = self.pgid {
                // SAFETY: targets only our child's dedicated process group.
                unsafe {
                    libc::kill(-pgid, libc::SIGTERM);
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }

        #[cfg(windows)]
        {
            self.terminate_windows_job();
        }
    }

    #[cfg(windows)]
    fn terminate_windows_job(&self) {
        if let Ok(mut slot) = self.job.lock() {
            if let Some(handle) = slot.take() {
                // SAFETY: `handle` is an owned Job Object handle.
                unsafe {
                    windows_sys::Win32::System::JobObjects::TerminateJobObject(handle as _, 1);
                    windows_sys::Win32::Foundation::CloseHandle(handle as _);
                }
            }
        }
    }
}

impl Drop for ProcessTreeGuard {
    fn drop(&mut self) {
        self.kill_now();
    }
}

#[cfg(windows)]
fn attach_windows_job(child: &Child) -> Option<isize> {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    let process_handle = child.raw_handle()?;
    // SAFETY: Win32 Job Object lifecycle with valid zeroed struct and process handle.
    unsafe {
        let job = CreateJobObjectW(null_mut(), null_mut());
        if job == 0 {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 || AssignProcessToJobObject(job, process_handle as _) == 0 {
            CloseHandle(job);
            return None;
        }
        Some(job as isize)
    }
}

/// Drain `reader` to EOF while retaining at most `limit` bytes in memory.
/// Keeping stderr drained prevents the child process from blocking on a full
/// OS pipe buffer.
pub async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, limit: usize) -> String {
    let mut kept = Vec::with_capacity(limit.min(4096));
    let mut buf = [0u8; 4096];
    let mut truncated = false;

    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if kept.len() < limit {
                    let take = (limit - kept.len()).min(n);
                    kept.extend_from_slice(&buf[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }

    let mut text = String::from_utf8_lossy(&kept).into_owned();
    if truncated {
        text.push_str("\n...[stderr truncated]");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_parent_agent_vars_but_keeps_user_login_vars() {
        assert!(should_strip_env_key("CLAUDECODE"));
        assert!(should_strip_env_key("CLAUDE_CODE_ENTRYPOINT"));
        assert!(should_strip_env_key("CLAUDE_CODE_SSE_PORT"));
        assert!(should_strip_env_key("CLAUDE_CODE_SESSION_ID"));
        assert!(should_strip_env_key("CODEX_THREAD_ID"));
        assert!(should_strip_env_key("ORCA_TERMINAL_ID"));

        assert!(!should_strip_env_key("CLAUDE_CODE_USE_BEDROCK"));
        assert!(!should_strip_env_key("CLAUDE_CODE_USE_VERTEX"));
        assert!(!should_strip_env_key("CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(!should_strip_env_key("ANTHROPIC_API_KEY"));
        assert!(!should_strip_env_key("OPENAI_API_KEY"));
        assert!(!should_strip_env_key("CODEX_HOME"));
        assert!(!should_strip_env_key("CLAUDE_CONFIG_DIR"));
        assert!(!should_strip_env_key("HOME"));
        assert!(!should_strip_env_key("PATH"));
    }

    #[tokio::test]
    async fn read_bounded_caps_memory_and_marks_truncation() {
        let data = [b'x'; 200];
        let out = read_bounded(&data[..], 50).await;
        assert!(out.starts_with(&"x".repeat(50)));
        assert!(out.ends_with("...[stderr truncated]"));

        let small = b"hello world";
        assert_eq!(read_bounded(&small[..], 50).await, "hello world");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_tree_guard_kills_child_and_grandchild() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60 & echo $!; wait"]);
        cmd.stdout(std::process::Stdio::piped());
        configure_agent_command(&mut cmd);

        let mut child = cmd.spawn().expect("spawn sh");
        let guard = ProcessTreeGuard::attach(&child);

        let mut stdout = child.stdout.take().unwrap();
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while stdout.read(&mut byte).await.unwrap_or(0) == 1 {
            if byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        let grandchild_pid: i32 = String::from_utf8(line)
            .unwrap()
            .trim()
            .parse()
            .expect("grandchild pid");

        // Grandchild is alive before termination.
        assert_eq!(unsafe { libc::kill(grandchild_pid, 0) }, 0);

        guard.terminate_graceful().await;
        let _ = child.wait().await;
        // Wait briefly for OS to reap grandchild.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_ne!(unsafe { libc::kill(grandchild_pid, 0) }, 0);
    }
}
