//! Append-only live events between the `folio` CLI and running desktop apps.
//!
//! Each open Folio app creates `<state>/live/<pid>-<random>.jsonl` (0600 on
//! Unix), tails complete JSON lines, and deletes its file on exit. The CLI
//! appends one JSON line per event (`O_APPEND`) to every active live file; if
//! no app is open, nothing is created or logged.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::hash_map::RandomState;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const LIVE_EVENT_VERSION: u32 = 1;
pub const DEFAULT_PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Tool IDs accepted by `app show <tool>` and validated by the desktop app.
pub const VALID_SHOW_TOOLS: &[&str] = &[
    "pdf-to-markdown",
    "markdown-reader",
    "pdf-reader",
    "merge-pdf",
    "split-pdf",
    "rotate-pdf",
    "organize-pdf",
    "watermark-pdf",
    "number-pages-pdf",
    "protect-pdf",
    "unlock-pdf",
    "automations",
    "flows",
];

/// Tool names emitted in `job` live events and matched by event triggers.
pub const VALID_JOB_TOOLS: &[&str] = &[
    "convert",
    "merge",
    "split",
    "rotate",
    "organize",
    "watermark",
    "number",
    "protect",
    "unlock",
    "note",
];

/// Most files named by each list of an event. The app drops events with more,
/// and a longer line might not fit in one poll.
pub const MAX_EVENT_PATHS: usize = 2000;

/// Maximum bytes read per poll to bound memory if a file is corrupted externally.
const MAX_POLL_READ_BYTES: usize = 1024 * 1024;
/// Maximum length of a single line without a trailing newline before skipping.
const MAX_INCOMPLETE_LINE_BYTES: usize = 256 * 1024;

/// Where a Folio job originated. Used by triggers to prevent feedback loops:
/// jobs with `Automation` origin never fire triggers, and unknown values fall
/// back to `Automation` (the safe side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOrigin {
    App,
    Cli,
    Chat,
    Automation,
}

impl JobOrigin {
    /// Parse an origin string; any unknown value maps to [`JobOrigin::Automation`]
    /// so unrecognized origins can never trigger automations.
    pub fn parse_safe(value: &str) -> Self {
        match value.trim() {
            "app" => Self::App,
            "cli" => Self::Cli,
            "chat" => Self::Chat,
            "automation" => Self::Automation,
            _ => Self::Automation,
        }
    }

    /// Read the origin from `FOLIO_ORIGIN`. Unset or empty defaults to
    /// [`JobOrigin::Cli`]; any unknown value maps to [`JobOrigin::Automation`].
    pub fn from_env() -> Self {
        match std::env::var("FOLIO_ORIGIN") {
            Ok(val) if !val.trim().is_empty() => Self::parse_safe(&val),
            _ => Self::Cli,
        }
    }
}

impl<'de> Deserialize<'de> for JobOrigin {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse_safe(&raw))
    }
}

fn default_deserialized_origin() -> JobOrigin {
    JobOrigin::Automation
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    Started,
    Progress,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LivePayload {
    Job {
        #[serde(default = "default_deserialized_origin")]
        origin: JobOrigin,
        tool: String,
        phase: JobPhase,
        #[serde(default)]
        inputs: Vec<String>,
        #[serde(default)]
        outputs: Vec<String>,
        #[serde(default)]
        done: usize,
        #[serde(default)]
        total: usize,
        #[serde(default)]
        message: Option<String>,
    },
    Open {
        path: String,
        #[serde(default)]
        page: Option<u32>,
    },
    Show {
        tool: String,
        #[serde(default)]
        files: Vec<String>,
    },
    /// The saved flows changed.
    Flows {
        /// The flow that changed, and how.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change: Option<FlowChange>,
    },
    /// Asks the open app to run a flow now.
    Run {
        #[serde(default = "default_deserialized_origin")]
        origin: JobOrigin,
        flow: String,
        #[serde(default)]
        files: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowChange {
    Added,
    Saved,
    Enabled,
    Disabled,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEvent {
    pub v: u32,
    pub run: String,
    pub at: u64,
    #[serde(flatten)]
    pub payload: LivePayload,
}

impl LiveEvent {
    pub fn new(run: impl Into<String>, payload: LivePayload) -> Self {
        Self {
            v: LIVE_EVENT_VERSION,
            run: run.into(),
            at: now_epoch_ms(),
            payload,
        }
    }

    /// Parse one JSON line into a `LiveEvent`, ignoring malformed lines,
    /// unknown event types, and unsupported schema versions.
    pub fn parse_line(line: &str) -> Option<Self> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let event: Self = serde_json::from_str(trimmed).ok()?;
        if event.v != LIVE_EVENT_VERSION {
            return None;
        }
        Some(event)
    }
}

/// Current Unix timestamp in milliseconds.
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Generate a 16-character lowercase hex identifier unique across calls.
pub fn generate_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u64(now);
    hasher.write_u64(seq);
    format!("{:016x}", hasher.finish())
}

/// Directory holding active live `.jsonl` files.
///
/// Uses `FOLIO_LIVE_DIR` when set and non-empty; otherwise:
/// - Linux/macOS: `$XDG_STATE_HOME/folio/live` (default `~/.local/state/folio/live`)
/// - Windows: `%LOCALAPPDATA%\folio\live`
pub fn live_dir() -> Option<PathBuf> {
    let non_empty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(override_dir) = non_empty("FOLIO_LIVE_DIR") {
        return Some(override_dir);
    }
    let state_base = if cfg!(windows) {
        non_empty("LOCALAPPDATA")?.join("folio")
    } else {
        non_empty("XDG_STATE_HOME")
            .or_else(|| non_empty("HOME").map(|h| h.join(".local").join("state")))?
            .join("folio")
    };
    Some(state_base.join("live"))
}

/// Parse `<pid>` from a live file name shaped `<pid>-<random>.jsonl`.
fn parse_live_file_pid(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".jsonl")?;
    let (pid_part, rest) = stem.split_once('-')?;
    if pid_part.is_empty() || rest.is_empty() {
        return None;
    }
    pid_part.parse::<u32>().ok()
}

/// Whether `pid` refers to a currently live OS process.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    is_pid_alive_os(pid)
}

#[cfg(target_os = "linux")]
fn is_pid_alive_os(pid: u32) -> bool {
    let stat_path = format!("/proc/{pid}/stat");
    match fs::read_to_string(&stat_path) {
        Ok(stat) => {
            // Format: "<pid> (<comm>) <state> ..."; find the last ')' in case comm has ')'.
            match stat.rfind(')') {
                Some(idx) => {
                    let state = stat[idx + 1..].trim_start().chars().next();
                    !matches!(state, Some('Z') | Some('X'))
                }
                None => true,
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(_) => Path::new(&format!("/proc/{pid}")).exists(),
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn is_pid_alive_os(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let Ok(raw_pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: kill(pid, 0) checks process existence without sending a signal.
    let rc = unsafe { kill(raw_pid, 0) };
    if rc == 0 {
        return true;
    }
    // EPERM (1 on macOS/BSD) means the process exists but belongs to another user.
    io::Error::last_os_error().raw_os_error() == Some(1)
}

#[cfg(windows)]
fn is_pid_alive_os(pid: u32) -> bool {
    use std::ffi::c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;

    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    // SAFETY: Win32 handle lifecycle is scoped within this function.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE
    }
}

/// Active regular `.jsonl` live files in `dir`, skipping stale dead-PID files.
pub fn live_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.ends_with(".jsonl") {
            continue;
        }
        if let Some(pid) = parse_live_file_pid(name_str) {
            if !is_pid_alive(pid) {
                continue;
            }
        }
        files.push(entry.path());
    }
    files.sort();
    files
}

/// Active live files in the default [`live_dir`].
pub fn find_live_files() -> Vec<PathBuf> {
    live_dir().map(|d| live_files(&d)).unwrap_or_default()
}

/// Remove stale `<pid>-<random>.jsonl` files in `dir` whose process has exited.
/// Returns the number of files removed.
pub fn clean_stale_in(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let my_pid = std::process::id();
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(pid) = parse_live_file_pid(name_str) else {
            continue;
        };
        if pid != my_pid && !is_pid_alive(pid) && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Best-effort CLI writer that appends JSONL events to every open Folio app.
///
/// Never fails, never creates files when no app is open, and throttles
/// `JobPhase::Progress` events so commands are never slowed down.
pub struct LiveWriter {
    dir: Option<PathBuf>,
    run: String,
    origin: JobOrigin,
    progress_interval: Duration,
    last_progress: Mutex<Option<Instant>>,
}

impl Default for LiveWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveWriter {
    pub fn new() -> Self {
        Self {
            dir: live_dir(),
            run: generate_id(),
            origin: JobOrigin::from_env(),
            progress_interval: DEFAULT_PROGRESS_INTERVAL,
            last_progress: Mutex::new(None),
        }
    }

    pub fn in_dir(dir: PathBuf) -> Self {
        Self {
            dir: Some(dir),
            run: generate_id(),
            origin: JobOrigin::from_env(),
            progress_interval: DEFAULT_PROGRESS_INTERVAL,
            last_progress: Mutex::new(None),
        }
    }

    pub fn with_run_id(mut self, run: impl Into<String>) -> Self {
        self.run = run.into();
        self
    }

    pub fn with_origin(mut self, origin: JobOrigin) -> Self {
        self.origin = origin;
        self
    }

    pub fn with_progress_interval(mut self, interval: Duration) -> Self {
        self.progress_interval = interval;
        self
    }

    pub fn run_id(&self) -> &str {
        &self.run
    }

    pub fn origin(&self) -> JobOrigin {
        self.origin
    }

    /// Whether at least one active live file is present.
    pub fn has_live_apps(&self) -> bool {
        self.dir
            .as_deref()
            .is_some_and(|dir| !live_files(dir).is_empty())
    }

    /// Append one event line to every active live file. Returns the number of
    /// live files successfully written to (0 when no app is open).
    pub fn emit(&self, mut payload: LivePayload) -> usize {
        let Some(dir) = self.dir.as_deref() else {
            return 0;
        };
        let targets = live_files(dir);
        if targets.is_empty() {
            return 0;
        }
        if let LivePayload::Job { inputs, outputs, .. } = &mut payload {
            inputs.truncate(MAX_EVENT_PATHS);
            outputs.truncate(MAX_EVENT_PATHS);
        }
        let event = LiveEvent::new(self.run.clone(), payload);
        let Ok(mut line) = serde_json::to_string(&event) else {
            return 0;
        };
        line.push('\n');
        let bytes = line.as_bytes();

        let mut written = 0;
        for path in targets {
            // Never `.create(true)`: if an app exited and deleted its file,
            // do not recreate a stale file.
            if let Ok(mut file) = OpenOptions::new().append(true).open(&path) {
                if file.write_all(bytes).is_ok() {
                    written += 1;
                }
            }
        }
        written
    }

    /// Emit a throttled `JobPhase::Progress` event.
    pub fn emit_progress(
        &self,
        tool: impl Into<String>,
        inputs: Vec<String>,
        outputs: Vec<String>,
        done: usize,
        total: usize,
        message: Option<String>,
    ) -> usize {
        if !self.should_emit_progress(Instant::now()) {
            return 0;
        }
        self.emit(LivePayload::Job {
            origin: self.origin,
            tool: tool.into(),
            phase: JobPhase::Progress,
            inputs,
            outputs,
            done,
            total,
            message,
        })
    }

    pub fn job_started(&self, tool: &str, inputs: Vec<String>, total: usize) -> usize {
        self.emit(LivePayload::Job {
            origin: self.origin,
            tool: tool.to_string(),
            phase: JobPhase::Started,
            inputs,
            outputs: Vec::new(),
            done: 0,
            total,
            message: None,
        })
    }

    pub fn job_progress(
        &self,
        tool: &str,
        inputs: Vec<String>,
        outputs: Vec<String>,
        done: usize,
        total: usize,
    ) -> usize {
        self.emit_progress(tool, inputs, outputs, done, total, None)
    }

    pub fn job_done(
        &self,
        tool: &str,
        inputs: Vec<String>,
        outputs: Vec<String>,
        done: usize,
        total: usize,
        message: Option<String>,
    ) -> usize {
        self.emit(LivePayload::Job {
            origin: self.origin,
            tool: tool.to_string(),
            phase: JobPhase::Done,
            inputs,
            outputs,
            done,
            total,
            message,
        })
    }

    pub fn job_failed(
        &self,
        tool: &str,
        inputs: Vec<String>,
        outputs: Vec<String>,
        done: usize,
        total: usize,
        message: impl Into<String>,
    ) -> usize {
        self.emit(LivePayload::Job {
            origin: self.origin,
            tool: tool.to_string(),
            phase: JobPhase::Failed,
            inputs,
            outputs,
            done,
            total,
            message: Some(message.into()),
        })
    }

    fn should_emit_progress(&self, now: Instant) -> bool {
        let mut guard = self
            .last_progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let allow = guard.is_none_or(|prev| now.duration_since(prev) >= self.progress_interval);
        if allow {
            *guard = Some(now);
        }
        allow
    }
}

/// Live file owned by a running Folio desktop app instance.
///
/// Created on startup (cleaning stale files first), tailed for complete lines,
/// and deleted automatically on drop.
pub struct LiveFile {
    path: PathBuf,
    file: Option<File>,
    offset: u64,
}

impl LiveFile {
    /// Clean stale files in the default [`live_dir`] and create a new live file.
    pub fn create() -> io::Result<Self> {
        let dir = live_dir().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not determine live directory (HOME/XDG_STATE_HOME/LOCALAPPDATA not set)",
            )
        })?;
        Self::create_in(&dir)
    }

    /// Clean stale files in `dir` and create a new `<pid>-<random>.jsonl` file
    /// with owner-only permissions (`0600` on Unix).
    pub fn create_in(dir: &Path) -> io::Result<Self> {
        let existed = dir.exists();
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        if !existed {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        let _ = existed;

        clean_stale_in(dir);

        let pid = std::process::id();
        for _ in 0..16 {
            let candidate = dir.join(format!("{pid}-{}.jsonl", generate_id()));
            let mut opts = OpenOptions::new();
            opts.create_new(true).read(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&candidate) {
                Ok(file) => {
                    return Ok(Self {
                        path: candidate,
                        file: Some(file),
                        offset: 0,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate a unique live file name",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read any newly completed `\n`-terminated lines since the last poll.
    /// Incomplete trailing lines stay buffered in the file until finished.
    pub fn poll_lines(&mut self) -> Vec<String> {
        let Some(file) = self.file.as_mut() else {
            return Vec::new();
        };

        let len = match file.metadata() {
            Ok(meta) => meta.len(),
            Err(_) => return Vec::new(),
        };
        if len < self.offset {
            // File was truncated externally; restart from beginning.
            self.offset = 0;
        }
        if len == self.offset {
            return Vec::new();
        }
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }

        let to_read = (len - self.offset).min(MAX_POLL_READ_BYTES as u64) as usize;
        let mut buf = vec![0u8; to_read];
        let mut total_read = 0;
        while total_read < to_read {
            match file.read(&mut buf[total_read..]) {
                Ok(0) => break,
                Ok(n) => total_read += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        buf.truncate(total_read);
        if buf.is_empty() {
            return Vec::new();
        }

        let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
            // No newline yet: keep offset so we read it once the writer finishes,
            // unless the incomplete chunk exceeds our safety bound.
            if buf.len() >= MAX_INCOMPLETE_LINE_BYTES {
                self.offset += buf.len() as u64;
            }
            return Vec::new();
        };

        self.offset += (last_nl + 1) as u64;
        buf[..=last_nl]
            .split(|&b| b == b'\n')
            .filter_map(|raw| {
                let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
                if raw.is_empty() {
                    return None;
                }
                std::str::from_utf8(raw).ok().map(ToOwned::to_owned)
            })
            .collect()
    }

    /// Tail complete lines and parse valid v1 [`LiveEvent`]s, ignoring
    /// malformed lines, unknown types, and unsupported versions.
    pub fn poll_events(&mut self) -> Vec<LiveEvent> {
        self.poll_lines()
            .into_iter()
            .filter_map(|line| LiveEvent::parse_line(&line))
            .collect()
    }
}

impl Drop for LiveFile {
    fn drop(&mut self) {
        // Close our handle before removing so Windows deletes cleanly.
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn event_json_matches_design_schema_exactly() {
        let job = LiveEvent {
            v: 1,
            run: "abc".into(),
            at: 1766400000000,
            payload: LivePayload::Job {
                origin: JobOrigin::Cli,
                tool: "merge".into(),
                phase: JobPhase::Started,
                inputs: vec![],
                outputs: vec![],
                done: 0,
                total: 3,
                message: None,
            },
        };
        assert_eq!(
            serde_json::to_value(&job).unwrap(),
            json!({
                "v": 1,
                "run": "abc",
                "at": 1766400000000u64,
                "type": "job",
                "origin": "cli",
                "tool": "merge",
                "phase": "started",
                "inputs": [],
                "outputs": [],
                "done": 0,
                "total": 3,
                "message": null
            })
        );

        let open = LiveEvent {
            v: 1,
            run: "abc".into(),
            at: 0,
            payload: LivePayload::Open {
                path: "/abs/a.pdf".into(),
                page: Some(3),
            },
        };
        assert_eq!(
            serde_json::to_value(&open).unwrap(),
            json!({
                "v": 1,
                "run": "abc",
                "at": 0,
                "type": "open",
                "path": "/abs/a.pdf",
                "page": 3
            })
        );

        let show = LiveEvent {
            v: 1,
            run: "abc".into(),
            at: 0,
            payload: LivePayload::Show {
                tool: "protect-pdf".into(),
                files: vec!["/abs/a.pdf".into()],
            },
        };
        assert_eq!(
            serde_json::to_value(&show).unwrap(),
            json!({
                "v": 1,
                "run": "abc",
                "at": 0,
                "type": "show",
                "tool": "protect-pdf",
                "files": ["/abs/a.pdf"]
            })
        );

        let flows = LiveEvent {
            v: 1,
            run: "abc".into(),
            at: 0,
            payload: LivePayload::Flows {
                id: Some("f1".into()),
                change: Some(FlowChange::Added),
            },
        };
        assert_eq!(
            serde_json::to_value(&flows).unwrap(),
            json!({
                "v": 1,
                "run": "abc",
                "at": 0,
                "type": "flows",
                "id": "f1",
                "change": "added"
            })
        );

        let run = LiveEvent {
            v: 1,
            run: "abc".into(),
            at: 0,
            payload: LivePayload::Run {
                origin: JobOrigin::Cli,
                flow: "f1".into(),
                files: vec!["/abs/a.pdf".into()],
            },
        };
        let json = json!({
            "v": 1,
            "run": "abc",
            "at": 0,
            "type": "run",
            "origin": "cli",
            "flow": "f1",
            "files": ["/abs/a.pdf"]
        });
        assert_eq!(serde_json::to_value(&run).unwrap(), json);
        assert_eq!(LiveEvent::parse_line(&json.to_string()), Some(run));
    }

    #[test]
    fn origin_falls_back_to_automation_when_unknown_or_missing_in_json() {
        assert_eq!(JobOrigin::parse_safe("app"), JobOrigin::App);
        assert_eq!(JobOrigin::parse_safe("cli"), JobOrigin::Cli);
        assert_eq!(JobOrigin::parse_safe("chat"), JobOrigin::Chat);
        assert_eq!(JobOrigin::parse_safe("automation"), JobOrigin::Automation);
        assert_eq!(JobOrigin::parse_safe("weird"), JobOrigin::Automation);
        assert_eq!(JobOrigin::parse_safe(""), JobOrigin::Automation);

        let unknown_origin = LiveEvent::parse_line(
            r#"{"v":1,"run":"x","at":1,"type":"job","origin":"mystery","tool":"merge","phase":"done"}"#,
        )
        .unwrap();
        assert!(matches!(
            unknown_origin.payload,
            LivePayload::Job {
                origin: JobOrigin::Automation,
                ..
            }
        ));

        let missing_origin = LiveEvent::parse_line(
            r#"{"v":1,"run":"x","at":1,"type":"job","tool":"merge","phase":"done"}"#,
        )
        .unwrap();
        assert!(matches!(
            missing_origin.payload,
            LivePayload::Job {
                origin: JobOrigin::Automation,
                ..
            }
        ));
    }

    #[test]
    fn parse_line_ignores_unknown_versions_types_and_bad_json() {
        assert!(LiveEvent::parse_line("").is_none());
        assert!(LiveEvent::parse_line("not json").is_none());
        assert!(LiveEvent::parse_line(r#"{"v":2,"run":"x","at":0,"type":"flows"}"#).is_none());
        assert!(LiveEvent::parse_line(r#"{"v":1,"run":"x","at":0,"type":"future_event"}"#).is_none());
        assert!(LiveEvent::parse_line(
            r#"{"v":1,"run":"x","at":0,"type":"open","path":"/a.pdf","extra":true}"#
        )
        .is_some());
    }

    #[test]
    fn live_file_creates_with_0600_cleans_stale_tails_complete_lines_and_deletes_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let stale_pid = 4_000_000u32;
        assert!(!is_pid_alive(stale_pid));
        let stale = dir.path().join(format!("{stale_pid}-deadbeef.jsonl"));
        fs::write(&stale, "").unwrap();

        let path;
        {
            let mut live = LiveFile::create_in(dir.path()).unwrap();
            path = live.path().to_path_buf();
            assert!(path.is_file());
            assert!(!stale.exists(), "stale live file should be cleaned on create");

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }

            {
                let mut f = OpenOptions::new().append(true).open(&path).unwrap();
                f.write_all(br#"{"v":1,"run":"r1","at":1,"type":"flo"#).unwrap();
            }
            assert!(live.poll_events().is_empty(), "incomplete line must wait");

            {
                let mut f = OpenOptions::new().append(true).open(&path).unwrap();
                f.write_all(
                    b"ws\"}\n{\"v\":1,\"run\":\"r1\",\"at\":2,\"type\":\"open\",\"path\":\"/a.pdf\",\"page\":2}\n",
                )
                .unwrap();
            }
            let events = live.poll_events();
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].payload, LivePayload::Flows { id: None, change: None });
            assert_eq!(
                events[1].payload,
                LivePayload::Open {
                    path: "/a.pdf".into(),
                    page: Some(2),
                }
            );
            assert!(live.poll_events().is_empty());
        }
        assert!(!path.exists(), "live file must be deleted on drop");
    }

    #[test]
    fn writer_appends_to_every_live_file_and_creates_nothing_when_none_open() {
        let dir = tempfile::tempdir().unwrap();
        let writer = LiveWriter::in_dir(dir.path().to_path_buf())
            .with_origin(JobOrigin::Chat)
            .with_progress_interval(Duration::from_millis(50));

        assert_eq!(writer.emit(LivePayload::Flows { id: None, change: None }), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        let mut app1 = LiveFile::create_in(dir.path()).unwrap();
        let mut app2 = LiveFile::create_in(dir.path()).unwrap();
        assert_eq!(writer.job_started("merge", vec!["/a.pdf".into()], 2), 2);
        let e1 = app1.poll_events();
        assert_eq!(e1.len(), 1);
        assert!(matches!(
            e1[0].payload,
            LivePayload::Job {
                origin: JobOrigin::Chat,
                ..
            }
        ));
        assert_eq!(app2.poll_events().len(), 1);

        assert_eq!(writer.job_progress("merge", vec![], vec![], 1, 2), 2);
        assert_eq!(writer.job_progress("merge", vec![], vec![], 2, 2), 0);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(writer.job_progress("merge", vec![], vec![], 2, 2), 2);
        assert_eq!(app1.poll_events().len(), 2);
    }
}
