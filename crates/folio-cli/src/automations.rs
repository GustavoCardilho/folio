//! Persistent automation (trigger rule) store shared by the CLI and desktop app.
//!
//! Stored at `<config>/folio/automations.json`. Mutations coordinate across
//! processes with an exclusive lock file and atomic temp-file replacement so
//! two writers can never corrupt or lose updates.

use crate::config;
use crate::live::{generate_id, is_pid_alive, VALID_JOB_TOOLS};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub const AUTOMATIONS_VERSION: u32 = 1;
/// Consecutive failures after which a rule is automatically disabled.
pub const MAX_CONSECUTIVE_FAILURES: u32 = 3;
/// Maximum number of recent runs retained per rule.
pub const MAX_RUN_HISTORY: usize = 10;
/// Maximum length (in Unicode scalar values) kept for a run's `summary`.
pub const MAX_SUMMARY_CHARS: usize = 2_000;

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const STALE_LOCK_PID_GRACE: Duration = Duration::from_millis(100);
const STALE_LOCK_MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventOutcome {
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    Event {
        /// Tool names to match; empty matches any Folio job tool.
        #[serde(default)]
        tools: Vec<String>,
        outcome: EventOutcome,
        #[serde(
            rename = "nameContains",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        name_contains: Option<String>,
    },
    Folder {
        path: String,
    },
    Daily {
        at: String,
    },
    Manual,
}

impl Trigger {
    /// Normalize and validate trigger parameters.
    pub fn normalized(self) -> Result<Self, AutomationError> {
        match self {
            Trigger::Event {
                tools,
                outcome,
                name_contains,
            } => {
                let mut clean_tools = Vec::with_capacity(tools.len());
                for raw in tools {
                    let tool = raw.trim().to_string();
                    if tool.is_empty() || !VALID_JOB_TOOLS.contains(&tool.as_str()) {
                        return Err(AutomationError::Invalid(format!(
                            "unknown event tool '{tool}'; expected one of: {}",
                            VALID_JOB_TOOLS.join(", ")
                        )));
                    }
                    if !clean_tools.contains(&tool) {
                        clean_tools.push(tool);
                    }
                }
                let clean_name = match name_contains {
                    Some(raw) => {
                        let trimmed = raw.trim().to_string();
                        if trimmed.is_empty() {
                            return Err(AutomationError::Invalid(
                                "nameContains filter must not be empty".into(),
                            ));
                        }
                        Some(trimmed)
                    }
                    None => None,
                };
                Ok(Trigger::Event {
                    tools: clean_tools,
                    outcome,
                    name_contains: clean_name,
                })
            }
            Trigger::Folder { path } => {
                let trimmed = path.trim().to_string();
                if trimmed.is_empty() {
                    Err(AutomationError::Invalid(
                        "folder trigger requires a non-empty folder path".into(),
                    ))
                } else {
                    Ok(Trigger::Folder { path: trimmed })
                }
            }
            Trigger::Daily { at } => {
                let trimmed = at.trim().to_string();
                if is_valid_hhmm(&trimmed) {
                    Ok(Trigger::Daily { at: trimmed })
                } else {
                    Err(AutomationError::Invalid(format!(
                        "daily trigger must use 24-hour HH:MM format (got '{trimmed}')"
                    )))
                }
            }
            Trigger::Manual => Ok(Trigger::Manual),
        }
    }
}

/// Returns `true` iff `value` is strictly `HH:MM` with `00 <= HH <= 23` and `00 <= MM <= 59`.
pub fn is_valid_hhmm(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    if !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return false;
    }
    let hour = (bytes[0] - b'0') * 10 + (bytes[1] - b'0');
    let minute = (bytes[3] - b'0') * 10 + (bytes[4] - b'0');
    hour < 24 && minute < 60
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreatedBy {
    #[default]
    User,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Ok,
    Failed,
    Cancelled,
}

/// One execution recorded in an automation's run history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    /// Unix timestamp in milliseconds.
    pub at: u64,
    /// What fired this run (e.g. `"event:merge"`, `"folder"`, `"daily"`, `"manual"`).
    pub trigger: String,
    #[serde(default)]
    pub files: Vec<String>,
    pub status: RunStatus,
    pub summary: String,
    #[serde(default)]
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    pub id: String,
    pub name: String,
    pub prompt: String,
    #[serde(default)]
    pub agent: Option<String>,
    pub trigger: Trigger,
    pub enabled: bool,
    /// Why the app automatically turned this rule off (e.g. failure streak or loop guard).
    #[serde(default)]
    pub disabled_reason: Option<String>,
    #[serde(default)]
    pub created_by: CreatedBy,
    /// Most recent runs, newest first (at most [`MAX_RUN_HISTORY`]).
    #[serde(default)]
    pub runs: Vec<RunRecord>,
    #[serde(default)]
    pub failures: u32,
}

/// Input parameters for creating a new automation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAutomation {
    pub name: String,
    pub prompt: String,
    pub agent: Option<String>,
    pub trigger: Trigger,
    pub enabled: bool,
    pub created_by: CreatedBy,
}

#[derive(Debug)]
pub enum AutomationError {
    NotFound(String),
    Invalid(String),
    LockTimeout(PathBuf),
    Io(io::Error),
    Parse(String),
}

impl fmt::Display for AutomationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "automation not found: {id}"),
            Self::Invalid(msg) => write!(f, "{msg}"),
            Self::LockTimeout(path) => {
                write!(
                    f,
                    "timed out waiting for automation store lock: {}",
                    path.display()
                )
            }
            Self::Io(err) => write!(f, "{err}"),
            Self::Parse(msg) => write!(f, "invalid automations store: {msg}"),
        }
    }
}

impl std::error::Error for AutomationError {}

impl From<io::Error> for AutomationError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    automations: Vec<Automation>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StorePayload {
    Versioned(StoreFile),
    Bare(Vec<Automation>),
}

/// Default path `<config>/folio/automations.json`.
pub fn default_path() -> Option<PathBuf> {
    Some(config::config_dir()?.join("automations.json"))
}

/// Truncate a run summary safely at a Unicode scalar value boundary.
pub fn bound_summary(summary: &str) -> String {
    let mut chars = summary.chars();
    let bounded: String = chars.by_ref().take(MAX_SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        let mut out: String = bounded
            .chars()
            .take(MAX_SUMMARY_CHARS.saturating_sub(1))
            .collect();
        out.push('…');
        out
    } else {
        bounded
    }
}

/// Lock-protected, atomically-replaced store for [`Automation`] records.
#[derive(Debug, Clone)]
pub struct AutomationStore {
    path: PathBuf,
}

impl AutomationStore {
    pub fn default_store() -> Result<Self, AutomationError> {
        let path = default_path().ok_or_else(|| {
            AutomationError::Invalid(
                "could not determine config directory (HOME/XDG_CONFIG_HOME/APPDATA not set)".into(),
            )
        })?;
        Ok(Self::new(path))
    }

    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read all saved automations. A missing file yields an empty list.
    pub fn list(&self) -> Result<Vec<Automation>, AutomationError> {
        read_automations(&self.path)
    }

    /// Look up one automation by `id`.
    pub fn get(&self, id: &str) -> Result<Option<Automation>, AutomationError> {
        let items = self.list()?;
        Ok(items.into_iter().find(|a| a.id == id))
    }

    /// Run a read-modify-write closure under the cross-process lock, atomically
    /// replacing the store file if the closure returns `Ok`.
    pub fn update<F, R>(&self, f: F) -> Result<R, AutomationError>
    where
        F: FnOnce(&mut Vec<Automation>) -> Result<R, AutomationError>,
    {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let _lock = StoreLock::acquire(&self.path)?;
        let mut items = read_automations(&self.path)?;
        let out = f(&mut items)?;
        write_automations_atomic(&self.path, &items)?;
        Ok(out)
    }

    /// Validate and append a new automation, returning the saved record.
    pub fn add(&self, new: NewAutomation) -> Result<Automation, AutomationError> {
        let name = new.name.trim().to_string();
        if name.is_empty() {
            return Err(AutomationError::Invalid(
                "automation name must not be empty".into(),
            ));
        }
        let prompt = new.prompt.trim().to_string();
        if prompt.is_empty() {
            return Err(AutomationError::Invalid(
                "automation prompt must not be empty".into(),
            ));
        }
        let agent = match new.agent {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    return Err(AutomationError::Invalid(
                        "agent name must not be empty".into(),
                    ));
                }
                Some(trimmed)
            }
            None => None,
        };
        let trigger = new.trigger.normalized()?;

        self.update(|items| {
            let id = allocate_unique_id(items);
            let record = Automation {
                id,
                name,
                prompt,
                agent,
                trigger,
                enabled: new.enabled,
                disabled_reason: None,
                created_by: new.created_by,
                runs: Vec::new(),
                failures: 0,
            };
            items.push(record.clone());
            Ok(record)
        })
    }

    /// Enable or disable an automation by `id`. Enabling resets `failures` and
    /// clears `disabled_reason`; manual disabling clears `disabled_reason`.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Automation, AutomationError> {
        self.update(|items| {
            let item = items
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| AutomationError::NotFound(id.to_string()))?;
            item.enabled = enabled;
            item.disabled_reason = None;
            if enabled {
                item.failures = 0;
            }
            Ok(item.clone())
        })
    }

    /// Disable an automation and store the reason (used by the app when turning
    /// a rule off automatically, e.g. loop guard or failure limit).
    pub fn disable_with_reason(
        &self,
        id: &str,
        reason: impl Into<String>,
    ) -> Result<Automation, AutomationError> {
        let reason = bound_summary(reason.into().trim());
        self.update(|items| {
            let item = items
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| AutomationError::NotFound(id.to_string()))?;
            item.enabled = false;
            item.disabled_reason = if reason.is_empty() {
                None
            } else {
                Some(reason)
            };
            Ok(item.clone())
        })
    }

    /// Remove an automation by `id`, returning the removed record.
    pub fn remove(&self, id: &str) -> Result<Automation, AutomationError> {
        self.update(|items| {
            let pos = items
                .iter()
                .position(|a| a.id == id)
                .ok_or_else(|| AutomationError::NotFound(id.to_string()))?;
            Ok(items.remove(pos))
        })
    }

    /// Record the outcome of an automation run.
    ///
    /// Bounds `run.summary` to [`MAX_SUMMARY_CHARS`], keeps at most the
    /// [`MAX_RUN_HISTORY`] (10) most recent runs (newest first), resets
    /// `failures` on [`RunStatus::Ok`], and disables the rule with a
    /// `disabled_reason` after [`MAX_CONSECUTIVE_FAILURES`] consecutive failures.
    pub fn record_run(&self, id: &str, mut run: RunRecord) -> Result<Automation, AutomationError> {
        run.summary = bound_summary(&run.summary);
        self.update(|items| {
            let item = items
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| AutomationError::NotFound(id.to_string()))?;
            match run.status {
                RunStatus::Ok => item.failures = 0,
                RunStatus::Failed => {
                    item.failures = item.failures.saturating_add(1);
                    if item.failures >= MAX_CONSECUTIVE_FAILURES {
                        item.enabled = false;
                        item.disabled_reason = Some(format!(
                            "disabled after {MAX_CONSECUTIVE_FAILURES} consecutive failures"
                        ));
                    }
                }
                RunStatus::Cancelled => {}
            }
            item.runs.insert(0, run);
            item.runs.truncate(MAX_RUN_HISTORY);
            Ok(item.clone())
        })
    }
}

fn allocate_unique_id(existing: &[Automation]) -> String {
    loop {
        let full = generate_id();
        let candidate = full[..12].to_string();
        if !existing.iter().any(|a| a.id == candidate) {
            return candidate;
        }
    }
}

fn read_automations(path: &Path) -> Result<Vec<Automation>, AutomationError> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(AutomationError::Io(e)),
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let parsed: StorePayload =
        serde_json::from_str(&raw).map_err(|e| AutomationError::Parse(e.to_string()))?;
    match parsed {
        StorePayload::Versioned(file) => {
            if file.version != AUTOMATIONS_VERSION {
                return Err(AutomationError::Parse(format!(
                    "unsupported automations store version {}",
                    file.version
                )));
            }
            Ok(file.automations)
        }
        StorePayload::Bare(items) => Ok(items),
    }
}

fn write_automations_atomic(path: &Path, items: &[Automation]) -> Result<(), AutomationError> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let payload = StoreFile {
        version: AUTOMATIONS_VERSION,
        automations: items.to_vec(),
    };
    let mut json =
        serde_json::to_string_pretty(&payload).map_err(|e| AutomationError::Parse(e.to_string()))?;
    json.push('\n');

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "automations.json".into());
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));

    let write_res: io::Result<()> = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(AutomationError::Io(err));
    }

    if let Err(err) = rename_replace(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AutomationError::Io(err));
    }
    Ok(())
}

fn rename_replace(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        for attempt in 0..8 {
            match fs::rename(src, dst) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < 7 => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => return Err(e),
            }
        }
        fs::rename(src, dst)
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst)
    }
}

/// Exclusive sibling lock file (`<store>.lock`) released on drop.
struct StoreLock {
    path: PathBuf,
}

impl StoreLock {
    fn acquire(store_path: &Path) -> Result<Self, AutomationError> {
        let lock_path = lock_file_path(store_path);
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path: lock_path });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if is_stale_lock(&lock_path) {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(AutomationError::LockTimeout(lock_path));
                    }
                    std::thread::sleep(LOCK_POLL_INTERVAL);
                }
                Err(e) => return Err(AutomationError::Io(e)),
            }
        }
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_file_path(store_path: &Path) -> PathBuf {
    let mut os = store_path.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

fn is_stale_lock(lock_path: &Path) -> bool {
    let Ok(meta) = fs::metadata(lock_path) else {
        return false;
    };
    let age = meta
        .modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .unwrap_or(Duration::ZERO);
    if age >= STALE_LOCK_MAX_AGE {
        return true;
    }
    if age < STALE_LOCK_PID_GRACE {
        return false;
    }
    let Ok(mut file) = File::open(lock_path) else {
        return false;
    };
    let mut text = String::new();
    if io::Read::read_to_string(&mut file, &mut text).is_err() {
        return false;
    }
    match text.trim().parse::<u32>() {
        Ok(pid) => !is_pid_alive(pid),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_new(name: &str, trigger: Trigger) -> NewAutomation {
        NewAutomation {
            name: name.into(),
            prompt: "Convert incoming PDFs".into(),
            agent: Some("claude".into()),
            trigger,
            enabled: false,
            created_by: CreatedBy::User,
        }
    }

    #[test]
    fn json_shape_matches_tagged_trigger_runs_and_disabled_reason() {
        let item = Automation {
            id: "a1b2c3d4e5f6".into(),
            name: "Number merged PDFs".into(),
            prompt: "Add page numbers".into(),
            agent: Some("claude".into()),
            trigger: Trigger::Event {
                tools: vec!["merge".into()],
                outcome: EventOutcome::Done,
                name_contains: Some("relatorio".into()),
            },
            enabled: false,
            disabled_reason: Some("rate limit exceeded".into()),
            created_by: CreatedBy::Agent,
            runs: vec![RunRecord {
                at: 1766400000000,
                trigger: "event:merge".into(),
                files: vec!["/docs/relatorio.pdf".into()],
                status: RunStatus::Ok,
                summary: "Numbered 12 pages".into(),
                outputs: vec!["/docs/relatorio-numbered.pdf".into()],
            }],
            failures: 0,
        };
        assert_eq!(
            serde_json::to_value(&item).unwrap(),
            json!({
                "id": "a1b2c3d4e5f6",
                "name": "Number merged PDFs",
                "prompt": "Add page numbers",
                "agent": "claude",
                "trigger": {
                    "type": "event",
                    "tools": ["merge"],
                    "outcome": "done",
                    "nameContains": "relatorio"
                },
                "enabled": false,
                "disabledReason": "rate limit exceeded",
                "createdBy": "agent",
                "runs": [{
                    "at": 1766400000000u64,
                    "trigger": "event:merge",
                    "files": ["/docs/relatorio.pdf"],
                    "status": "ok",
                    "summary": "Numbered 12 pages",
                    "outputs": ["/docs/relatorio-numbered.pdf"]
                }],
                "failures": 0
            })
        );

        assert_eq!(
            serde_json::to_value(Trigger::Event {
                tools: vec![],
                outcome: EventOutcome::Failed,
                name_contains: None,
            })
            .unwrap(),
            json!({ "type": "event", "tools": [], "outcome": "failed" })
        );
        assert_eq!(
            serde_json::to_value(Trigger::Folder {
                path: "/tmp/inbox".into()
            })
            .unwrap(),
            json!({ "type": "folder", "path": "/tmp/inbox" })
        );
        assert_eq!(
            serde_json::to_value(Trigger::Daily { at: "08:30".into() }).unwrap(),
            json!({ "type": "daily", "at": "08:30" })
        );
        assert_eq!(
            serde_json::to_value(Trigger::Manual).unwrap(),
            json!({ "type": "manual" })
        );
    }

    #[test]
    fn validates_triggers_and_required_fields() {
        assert!(is_valid_hhmm("00:00"));
        assert!(is_valid_hhmm("09:05"));
        assert!(is_valid_hhmm("23:59"));
        for bad in ["", "9:00", "24:00", "12:60", "ab:cd", "12:00:00", "-1:00"] {
            assert!(!is_valid_hhmm(bad), "should reject {bad}");
        }

        let dir = tempfile::tempdir().unwrap();
        let store = AutomationStore::new(dir.path().join("automations.json"));
        assert!(store.add(sample_new("  ", Trigger::Manual)).is_err());
        assert!(store
            .add(sample_new("Bad", Trigger::Daily { at: "25:00".into() }))
            .is_err());
        assert!(store
            .add(sample_new("Bad", Trigger::Folder { path: "   ".into() }))
            .is_err());
        assert!(store
            .add(sample_new(
                "Bad tool",
                Trigger::Event {
                    tools: vec!["not-a-tool".into()],
                    outcome: EventOutcome::Done,
                    name_contains: None,
                }
            ))
            .is_err());
        assert!(store
            .add(sample_new(
                "Bad filter",
                Trigger::Event {
                    tools: vec![],
                    outcome: EventOutcome::Done,
                    name_contains: Some("   ".into()),
                }
            ))
            .is_err());
    }

    #[test]
    fn keeps_last_ten_runs_bounds_summary_and_records_disabled_reason() {
        let dir = tempfile::tempdir().unwrap();
        let store = AutomationStore::new(dir.path().join("folio/automations.json"));

        let added = store.add(sample_new("Summarise", Trigger::Manual)).unwrap();
        store.set_enabled(&added.id, true).unwrap();

        let huge_summary = "é".repeat(MAX_SUMMARY_CHARS + 500);
        for i in 1..=12u64 {
            store
                .record_run(
                    &added.id,
                    RunRecord {
                        at: i,
                        trigger: "manual".into(),
                        files: vec![format!("/f/{i}.pdf")],
                        status: RunStatus::Ok,
                        summary: if i == 12 {
                            huge_summary.clone()
                        } else {
                            format!("run {i}")
                        },
                        outputs: vec![],
                    },
                )
                .unwrap();
        }

        let loaded = store.get(&added.id).unwrap().unwrap();
        assert_eq!(loaded.runs.len(), MAX_RUN_HISTORY);
        assert_eq!(loaded.runs[0].at, 12);
        assert_eq!(loaded.runs[9].at, 3);
        assert_eq!(loaded.runs[0].summary.chars().count(), MAX_SUMMARY_CHARS);
        assert!(loaded.runs[0].summary.ends_with('…'));

        // Three consecutive failures disable the rule with a reason.
        for i in 101..=103u64 {
            store
                .record_run(
                    &added.id,
                    RunRecord {
                        at: i,
                        trigger: "manual".into(),
                        files: vec![],
                        status: RunStatus::Failed,
                        summary: "boom".into(),
                        outputs: vec![],
                    },
                )
                .unwrap();
        }
        let failed = store.get(&added.id).unwrap().unwrap();
        assert!(!failed.enabled);
        assert_eq!(failed.failures, 3);
        assert!(failed.disabled_reason.is_some());

        // Re-enabling clears both failures and disabledReason.
        let reenabled = store.set_enabled(&added.id, true).unwrap();
        assert!(reenabled.enabled);
        assert_eq!(reenabled.failures, 0);
        assert_eq!(reenabled.disabled_reason, None);

        // App-initiated disable_with_reason stores the explanation.
        let throttled = store
            .disable_with_reason(&added.id, "fired more than 20 times in an hour")
            .unwrap();
        assert!(!throttled.enabled);
        assert_eq!(
            throttled.disabled_reason.as_deref(),
            Some("fired more than 20 times in an hour")
        );

        let removed = store.remove(&added.id).unwrap();
        assert_eq!(removed.id, added.id);
        assert!(store.list().unwrap().is_empty());
        assert!(matches!(
            store.remove(&added.id),
            Err(AutomationError::NotFound(_))
        ));
    }

    #[test]
    fn concurrent_writers_never_lose_updates_or_corrupt_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("automations.json");
        let workers = 8;
        let per_worker = 5;

        std::thread::scope(|scope| {
            for w in 0..workers {
                let path = path.clone();
                scope.spawn(move || {
                    let store = AutomationStore::new(path);
                    for i in 0..per_worker {
                        store
                            .add(sample_new(&format!("w{w}-{i}"), Trigger::Manual))
                            .unwrap();
                    }
                });
            }
        });

        let store = AutomationStore::new(path);
        let items = store.list().unwrap();
        assert_eq!(items.len(), workers * per_worker);
        let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn recovers_from_stale_dead_pid_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("automations.json");
        let lock = lock_file_path(&path);
        fs::write(&lock, "4000000\n").unwrap();
        std::thread::sleep(STALE_LOCK_PID_GRACE + Duration::from_millis(20));

        let store = AutomationStore::new(path);
        let added = store.add(sample_new("After Crash", Trigger::Manual)).unwrap();
        assert_eq!(added.name, "After Crash");
        assert!(!lock.exists());
    }
}
