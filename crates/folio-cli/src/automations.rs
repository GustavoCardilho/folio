//! Persistent automation store shared by the CLI and desktop app.
//!
//! Stored at `<config>/folio/automations.json`. Mutations coordinate across
//! processes with an exclusive lock file and atomic temp-file replacement so
//! two writers can never corrupt or lose updates.

use crate::config;
use crate::live::{generate_id, is_pid_alive};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub const AUTOMATIONS_VERSION: u32 = 1;
/// Consecutive failures after which an automation is automatically disabled.
pub const MAX_CONSECUTIVE_FAILURES: u32 = 3;

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const STALE_LOCK_PID_GRACE: Duration = Duration::from_millis(100);
const STALE_LOCK_MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    Folder(String),
    Daily(String),
}

impl Trigger {
    /// Validate trigger parameters (non-empty folder path, valid 24-hour `HH:MM`).
    pub fn validate(&self) -> Result<(), AutomationError> {
        match self {
            Trigger::Manual => Ok(()),
            Trigger::Folder(path) => {
                if path.trim().is_empty() {
                    Err(AutomationError::Invalid(
                        "folder trigger requires a non-empty folder path".into(),
                    ))
                } else {
                    Ok(())
                }
            }
            Trigger::Daily(time) => {
                if is_valid_hhmm(time) {
                    Ok(())
                } else {
                    Err(AutomationError::Invalid(format!(
                        "daily trigger must use 24-hour HH:MM format (got '{time}')"
                    )))
                }
            }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    /// Unix timestamp in milliseconds.
    pub at: u64,
    pub status: RunStatus,
    pub summary: String,
    #[serde(default)]
    pub output: Option<String>,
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
    #[serde(default)]
    pub created_by: CreatedBy,
    #[serde(default)]
    pub last_run: Option<LastRun>,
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
                write!(f, "timed out waiting for automation store lock: {}", path.display())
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
        let trigger = match new.trigger {
            Trigger::Manual => Trigger::Manual,
            Trigger::Folder(dir) => Trigger::Folder(dir.trim().to_string()),
            Trigger::Daily(time) => Trigger::Daily(time.trim().to_string()),
        };
        trigger.validate()?;

        self.update(|items| {
            let id = allocate_unique_id(items);
            let record = Automation {
                id,
                name,
                prompt,
                agent,
                trigger,
                enabled: new.enabled,
                created_by: new.created_by,
                last_run: None,
                failures: 0,
            };
            items.push(record.clone());
            Ok(record)
        })
    }

    /// Enable or disable an automation by `id`. Enabling resets consecutive `failures`.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Automation, AutomationError> {
        self.update(|items| {
            let item = items
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| AutomationError::NotFound(id.to_string()))?;
            item.enabled = enabled;
            if enabled {
                item.failures = 0;
            }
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
    /// Resets `failures` to `0` on [`RunStatus::Ok`]; increments `failures` on
    /// [`RunStatus::Failed`] and disables the automation once it reaches
    /// [`MAX_CONSECUTIVE_FAILURES`].
    pub fn record_run(&self, id: &str, run: LastRun) -> Result<Automation, AutomationError> {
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
                    }
                }
                RunStatus::Cancelled => {}
            }
            item.last_run = Some(run);
            Ok(item.clone())
        })
    }
}

fn allocate_unique_id(existing: &[Automation]) -> String {
    loop {
        // 12 lowercase hex characters: compact to type in CLI, 48 bits of entropy.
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
    fn json_shape_matches_spec_fields_and_triggers() {
        let item = Automation {
            id: "a1b2c3d4e5f6".into(),
            name: "Inbox".into(),
            prompt: "Convert PDFs".into(),
            agent: Some("claude".into()),
            trigger: Trigger::Daily("08:30".into()),
            enabled: false,
            created_by: CreatedBy::Agent,
            last_run: Some(LastRun {
                at: 1766400000000,
                status: RunStatus::Ok,
                summary: "Converted 2 files".into(),
                output: Some("/notes/a.md".into()),
            }),
            failures: 0,
        };
        let v = serde_json::to_value(&item).unwrap();
        assert_eq!(
            v,
            json!({
                "id": "a1b2c3d4e5f6",
                "name": "Inbox",
                "prompt": "Convert PDFs",
                "agent": "claude",
                "trigger": { "daily": "08:30" },
                "enabled": false,
                "createdBy": "agent",
                "lastRun": {
                    "at": 1766400000000u64,
                    "status": "ok",
                    "summary": "Converted 2 files",
                    "output": "/notes/a.md"
                },
                "failures": 0
            })
        );

        assert_eq!(serde_json::to_value(Trigger::Manual).unwrap(), json!("manual"));
        assert_eq!(
            serde_json::to_value(Trigger::Folder("/tmp/inbox".into())).unwrap(),
            json!({ "folder": "/tmp/inbox" })
        );
    }

    #[test]
    fn validates_daily_hhmm_and_required_fields() {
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
            .add(sample_new("Bad", Trigger::Daily("25:00".into())))
            .is_err());
        assert!(store
            .add(sample_new("Bad", Trigger::Folder("   ".into())))
            .is_err());
    }

    #[test]
    fn crud_enable_disable_remove_and_three_failures_disable() {
        let dir = tempfile::tempdir().unwrap();
        let store = AutomationStore::new(dir.path().join("folio/automations.json"));
        assert!(store.list().unwrap().is_empty());

        let added = store.add(sample_new("Daily", Trigger::Manual)).unwrap();
        assert!(!added.enabled);
        assert_eq!(store.get(&added.id).unwrap(), Some(added.clone()));

        let enabled = store.set_enabled(&added.id, true).unwrap();
        assert!(enabled.enabled);

        // Two failures keep it enabled; third disables it.
        for expected in 1..=2 {
            let after = store
                .record_run(
                    &added.id,
                    LastRun {
                        at: expected as u64,
                        status: RunStatus::Failed,
                        summary: "boom".into(),
                        output: None,
                    },
                )
                .unwrap();
            assert_eq!(after.failures, expected);
            assert!(after.enabled);
        }
        let disabled = store
            .record_run(
                &added.id,
                LastRun {
                    at: 3,
                    status: RunStatus::Failed,
                    summary: "boom 3".into(),
                    output: None,
                },
            )
            .unwrap();
        assert_eq!(disabled.failures, 3);
        assert!(!disabled.enabled);

        // Re-enabling resets the failure streak.
        let reenabled = store.set_enabled(&added.id, true).unwrap();
        assert_eq!(reenabled.failures, 0);
        assert!(reenabled.enabled);

        let removed = store.remove(&added.id).unwrap();
        assert_eq!(removed.id, added.id);
        assert!(store.list().unwrap().is_empty());
        assert!(matches!(store.remove(&added.id), Err(AutomationError::NotFound(_))));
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
        // No leftover lock or temp files.
        let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn recovers_from_stale_dead_pid_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("automations.json");
        let lock = lock_file_path(&path);
        fs::write(&lock, "4000000\n").unwrap();
        // Wait past the PID grace period so stale-lock recovery triggers.
        std::thread::sleep(STALE_LOCK_PID_GRACE + Duration::from_millis(20));

        let store = AutomationStore::new(path);
        let added = store.add(sample_new("After Crash", Trigger::Manual)).unwrap();
        assert_eq!(added.name, "After Crash");
        assert!(!lock.exists());
    }
}
