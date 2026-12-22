//! Persistent store of flows, shared by the CLI and the desktop app.
//!
//! - `<config>/folio/flows.json`: the flows, as the editor and the CLI write them.
//! - `<config>/folio/flow-state.json`: what running them left behind (why one was
//!   turned off, when it last fired).
//! - `<config>/folio/flow-runs/<id>.json`: the last runs of each flow.
//!
//! Runs never rewrite `flows.json`, except to turn a flow off, so they cannot
//! undo what is being edited. Every change is made under a lock file shared by
//! all processes, and replaces the file atomically.

use crate::config;
use crate::live::{generate_id, is_pid_alive, now_epoch_ms};
use folio_flow::{
    is_valid_id, mark_interrupted_runs, step_spec, validate, CreatedBy, Flow, Position, RunRecord,
    ValidationProblem, FLOW_VERSION, MAIN_OUTPUT, MAX_ITEMS_PER_STEP, MAX_RUNS_PER_HOUR,
    MAX_RUN_HISTORY,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub const STORE_VERSION: u32 = 1;
/// Most flows kept at once.
pub const MAX_FLOWS: usize = 500;
/// Largest flow accepted as text.
pub const MAX_FLOW_BYTES: usize = 1024 * 1024;
/// Longest AI answer kept with a run (in Unicode scalar values).
pub const MAX_ANSWER_CHARS: usize = 8_000;
/// Items of one step whose texts are kept in the history; the others keep only their names.
const MAX_ITEMS_WITH_TEXT: usize = 50;

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const STALE_LOCK_PID_GRACE: Duration = Duration::from_millis(100);
const STALE_LOCK_MAX_AGE: Duration = Duration::from_secs(30);

/// Why Folio itself turned a flow off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisabledReason {
    /// It fired more than [`MAX_RUNS_PER_HOUR`] times in an hour.
    TooManyRuns,
    /// Three runs in a row failed.
    Failures,
    /// It was changed into something that cannot run.
    Invalid,
}

/// Which daily run was the last one, as local `YYYY-MM-DD HH:MM`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyMark {
    /// The time the flow was set to when this was written.
    pub at: String,
    pub done: String,
}

/// What running a flow left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowState {
    /// When it was last turned on (Unix milliseconds).
    pub enabled_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<DisabledReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily: Option<DailyMark>,
    /// When its trigger fired in the last hour (Unix milliseconds).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fired_at_ms: Vec<u64>,
}

impl FlowState {
    /// Notes one more firing. `false` when it is one too many in an hour.
    pub fn fire(&mut self, now_ms: u64) -> bool {
        const HOUR_MS: u64 = 3_600_000;
        self.fired_at_ms.retain(|at| *at <= now_ms && now_ms - at < HOUR_MS);
        if self.fired_at_ms.len() >= MAX_RUNS_PER_HOUR {
            return false;
        }
        self.fired_at_ms.push(now_ms);
        true
    }
}

/// What started a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunTrigger {
    /// `event`, `folder`, `daily`, `manual` or `test`.
    pub kind: String,
    /// For events: the tool of the job and how it ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    pub files: Vec<String>,
}

/// The last answer an AI step got, to read it whole or go on in the chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepAnswer {
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub session_id: Option<String>,
    pub text: String,
}

/// A run as it is kept in the history of its flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredRun {
    #[serde(flatten)]
    pub record: RunRecord,
    #[serde(default)]
    pub trigger: RunTrigger,
    /// By step id.
    #[serde(default)]
    pub answers: BTreeMap<String, StepAnswer>,
}

/// Who is changing a flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editor {
    User,
    /// An AI agent: it may not change a flow that is on.
    Agent,
}

#[derive(Debug)]
pub enum FlowError {
    NotFound(String),
    Invalid(String),
    /// The flow cannot be turned on or run as it is.
    Problems(Vec<ValidationProblem>),
    Forbidden(String),
    LockTimeout(PathBuf),
    Io(io::Error),
    Parse(String),
}

impl FlowError {
    /// Stable code shared by the CLI and the app.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) => "invalid_args",
            Self::Problems(_) => "invalid_flow",
            Self::Forbidden(_) => "forbidden",
            Self::LockTimeout(_) => "busy",
            Self::Io(_) => "io_error",
            Self::Parse(_) => "invalid_store",
        }
    }
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "flow not found: {id}"),
            Self::Invalid(msg) | Self::Forbidden(msg) => write!(f, "{msg}"),
            Self::Problems(problems) => {
                write!(f, "the flow has {} problem(s): ", problems.len())?;
                let list: Vec<String> = problems.iter().take(10).map(describe_problem).collect();
                write!(f, "{}", list.join("; "))
            }
            Self::LockTimeout(path) => {
                write!(f, "timed out waiting for the flow store lock: {}", path.display())
            }
            Self::Io(err) => write!(f, "{err}"),
            Self::Parse(msg) => write!(f, "invalid flow store: {msg}"),
        }
    }
}

impl std::error::Error for FlowError {}

impl From<io::Error> for FlowError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// One problem as `code at step.field (detail)`.
pub fn describe_problem(problem: &ValidationProblem) -> String {
    let code = serde_json::to_value(problem.code)
        .ok()
        .and_then(|v| v.as_str().map(ToOwned::to_owned))
        .unwrap_or_default();
    let place = [&problem.node_id, &problem.field]
        .into_iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>()
        .join(".");
    let mut text = code;
    if !place.is_empty() {
        text.push_str(&format!(" at {place}"));
    }
    if let Some(detail) = &problem.detail {
        text.push_str(&format!(" ({detail})"));
    }
    text
}

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    flows: Vec<Flow>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    flows: BTreeMap<String, FlowState>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RunsFile {
    version: u32,
    /// Oldest first.
    runs: Vec<StoredRun>,
}

/// Default path `<config>/folio/flows.json`.
pub fn default_path() -> Option<PathBuf> {
    Some(config::config_dir()?.join("flows.json"))
}

/// Cuts `text` to `max` Unicode scalar values, marking the cut.
pub fn bound_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Reads a flow written by a person or an agent. Missing `v`, `id`, `edges`,
/// outputs (`main`) and positions are filled in; `enabled` and `createdBy` are
/// not taken from the text.
pub fn parse_flow(raw: &str) -> Result<Flow, FlowError> {
    if raw.len() > MAX_FLOW_BYTES {
        return Err(FlowError::Invalid("the flow is too large".into()));
    }
    let bad = |msg: String| FlowError::Invalid(format!("not a flow: {msg}"));
    let mut value: Value = serde_json::from_str(raw).map_err(|e| bad(e.to_string()))?;
    let flow = value.as_object_mut().ok_or_else(|| bad("expected a JSON object".into()))?;
    flow.entry("v").or_insert(json!(FLOW_VERSION));
    flow.entry("id").or_insert(json!("new"));
    flow.entry("edges").or_insert(json!([]));
    flow.insert("enabled".into(), json!(false));
    flow.insert("createdBy".into(), json!("user"));

    if let Some(edges) = flow.get_mut("edges").and_then(Value::as_array_mut) {
        for edge in edges.iter_mut().filter_map(Value::as_object_mut) {
            edge.entry("output").or_insert(json!(MAIN_OUTPUT));
        }
    }
    let mut unplaced = HashSet::new();
    if let Some(nodes) = flow.get_mut("nodes").and_then(Value::as_array_mut) {
        for (index, node) in nodes.iter_mut().enumerate() {
            let Some(node) = node.as_object_mut() else { continue };
            if node.get("position").is_none_or(Value::is_null) {
                node.remove("position");
                unplaced.insert(index);
            }
        }
    }
    let mut flow: Flow = serde_json::from_value(value).map_err(|e| bad(e.to_string()))?;
    lay_out(&mut flow, &unplaced);
    Ok(flow)
}

/// Places the nodes in `unplaced` (by index): each to the right of the steps
/// before it, below anything already there. The others stay where they are.
fn lay_out(flow: &mut Flow, unplaced: &HashSet<usize>) {
    const COLUMN: f64 = 300.0;
    const ROW: f64 = 140.0;

    let index: HashMap<&str, usize> =
        flow.nodes.iter().enumerate().map(|(i, node)| (node.id.as_str(), i)).collect();
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); flow.nodes.len()];
    for edge in &flow.edges {
        if let (Some(&from), Some(&to)) = (index.get(edge.from.as_str()), index.get(edge.to.as_str())) {
            before[to].push(from);
        }
    }
    let mut placed: Vec<Option<Position>> = flow
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (!unplaced.contains(&i)).then_some(node.position))
        .collect();
    let mut waiting: Vec<usize> = (0..flow.nodes.len()).filter(|i| unplaced.contains(i)).collect();
    while !waiting.is_empty() {
        // A cycle never gets ready; its first step goes anyway.
        let next = waiting
            .iter()
            .position(|&i| before[i].iter().all(|&b| placed[b].is_some()))
            .unwrap_or(0);
        let node = waiting.remove(next);
        let sources: Vec<Position> = before[node].iter().filter_map(|&b| placed[b]).collect();
        let x = sources.iter().map(|p| p.x + COLUMN).fold(0.0, f64::max);
        let mut y = sources.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        if !y.is_finite() {
            y = 0.0;
        }
        while placed
            .iter()
            .flatten()
            .any(|p| (p.x - x).abs() < COLUMN - 1.0 && (p.y - y).abs() < ROW - 1.0)
        {
            y += ROW;
        }
        placed[node] = Some(Position { x, y });
    }
    for (node, position) in flow.nodes.iter_mut().zip(placed) {
        node.position = position.unwrap_or_default();
    }
}

/// The trigger step of a flow, if it has one.
pub fn trigger_of(flow: &Flow) -> Option<&folio_flow::FlowNode> {
    flow.nodes.iter().find(|n| step_spec(&n.kind).is_some_and(|s| s.is_trigger()))
}

/// Lock-protected, atomically replaced store of flows, their state and runs.
#[derive(Debug, Clone)]
pub struct FlowStore {
    path: PathBuf,
}

impl FlowStore {
    pub fn default_store() -> Result<Self, FlowError> {
        let path = default_path().ok_or_else(|| {
            FlowError::Invalid(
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

    fn state_path(&self) -> PathBuf {
        self.path.with_file_name("flow-state.json")
    }

    fn runs_path(&self, id: &str) -> Result<PathBuf, FlowError> {
        if !is_valid_id(id) {
            return Err(FlowError::NotFound(id.to_string()));
        }
        Ok(self.path.with_file_name("flow-runs").join(format!("{id}.json")))
    }

    /// All flows, in the order they were made. A missing file yields none.
    pub fn list(&self) -> Result<Vec<Flow>, FlowError> {
        let Some(file) = read_json::<StoreFile>(&self.path)? else {
            return Ok(Vec::new());
        };
        check_version(file.version)?;
        Ok(file.flows)
    }

    pub fn get(&self, id: &str) -> Result<Flow, FlowError> {
        self.list()?
            .into_iter()
            .find(|flow| flow.id == id)
            .ok_or_else(|| FlowError::NotFound(id.to_string()))
    }

    fn update<R>(&self, change: impl FnOnce(&mut Vec<Flow>) -> Result<R, FlowError>) -> Result<R, FlowError> {
        let _lock = StoreLock::acquire(&self.path)?;
        let mut flows = self.list()?;
        let out = change(&mut flows)?;
        write_json(&self.path, &StoreFile { version: STORE_VERSION, flows })?;
        Ok(out)
    }

    /// Saves a new flow: always off, with an id of its own.
    pub fn create(&self, mut flow: Flow, editor: Editor) -> Result<Flow, FlowError> {
        tidy_names(&mut flow)?;
        flow.enabled = false;
        flow.created_by = CreatedBy::User;
        if editor == Editor::Agent {
            folio_flow::prepare_chat_flow(&mut flow);
        }
        self.update(|flows| {
            if flows.len() >= MAX_FLOWS {
                return Err(FlowError::Invalid(format!("there are already {MAX_FLOWS} flows")));
            }
            loop {
                flow.id = generate_id()[..12].to_string();
                if !flows.iter().any(|f| f.id == flow.id) {
                    break;
                }
            }
            flows.push(flow.clone());
            Ok(flow)
        })
    }

    /// Replaces the flow with the same id. Whether it is on is not changed by
    /// `flow.enabled`, but a flow that became invalid is turned off.
    pub fn save(&self, mut flow: Flow, editor: Editor) -> Result<Flow, FlowError> {
        tidy_names(&mut flow)?;
        let (flow, turned_off) = self.update(|flows| {
            let slot = find(flows, &flow.id)?;
            if editor == Editor::Agent && slot.enabled {
                return Err(FlowError::Forbidden(
                    "agents cannot change a flow that is on; ask the user to turn it off in Folio".into(),
                ));
            }
            flow.enabled = slot.enabled && validate(&flow).is_empty();
            flow.created_by = match editor {
                Editor::User => slot.created_by,
                Editor::Agent => CreatedBy::Chat,
            };
            let turned_off = slot.enabled && !flow.enabled;
            *slot = flow.clone();
            Ok((flow, turned_off))
        })?;
        if turned_off {
            self.update_state(&flow.id, |state| state.disabled_reason = Some(DisabledReason::Invalid))?;
        }
        Ok(flow)
    }

    /// Turns a flow on or off. Only a valid one can be turned on, which also
    /// forgives its past failures.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Flow, FlowError> {
        self.update(|flows| {
            let flow = find(flows, id)?;
            if enabled {
                let problems = validate(flow);
                if !problems.is_empty() {
                    return Err(FlowError::Problems(problems));
                }
            }
            let was_enabled = flow.enabled;
            // Before the flow itself: nobody may see it on with its old state.
            self.update_state(id, |state| {
                state.disabled_reason = None;
                if enabled && !was_enabled {
                    *state = FlowState { enabled_at_ms: now_epoch_ms(), ..FlowState::default() };
                }
            })?;
            flow.enabled = enabled;
            Ok(flow.clone())
        })
    }

    /// Turns a flow off for a reason the user should know about.
    pub fn turn_off(&self, id: &str, reason: DisabledReason) -> Result<Flow, FlowError> {
        self.update(|flows| {
            let flow = find(flows, id)?;
            self.update_state(id, |state| state.disabled_reason = Some(reason))?;
            flow.enabled = false;
            Ok(flow.clone())
        })
    }

    /// Removes a flow and its history, returning it.
    pub fn remove(&self, id: &str) -> Result<Flow, FlowError> {
        let removed = self.update(|flows| {
            let at = flows
                .iter()
                .position(|flow| flow.id == id)
                .ok_or_else(|| FlowError::NotFound(id.to_string()))?;
            Ok(flows.remove(at))
        })?;
        self.change_states(|states| states.remove(id))?;
        if let Ok(path) = self.runs_path(id) {
            let _lock = StoreLock::acquire(&path)?;
            let _ = fs::remove_file(&path);
        }
        Ok(removed)
    }

    pub fn states(&self) -> Result<BTreeMap<String, FlowState>, FlowError> {
        let Some(file) = read_json::<StateFile>(&self.state_path())? else {
            return Ok(BTreeMap::new());
        };
        check_version(file.version)?;
        Ok(file.flows)
    }

    pub fn update_state<R>(&self, id: &str, change: impl FnOnce(&mut FlowState) -> R) -> Result<R, FlowError> {
        self.change_states(|states| change(states.entry(id.to_string()).or_default()))
    }

    fn change_states<R>(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, FlowState>) -> R,
    ) -> Result<R, FlowError> {
        let path = self.state_path();
        let _lock = StoreLock::acquire(&path)?;
        let mut flows = self.states()?;
        let out = change(&mut flows);
        write_json(&path, &StateFile { version: STORE_VERSION, flows })?;
        Ok(out)
    }

    /// The last runs of a flow, oldest first.
    pub fn runs(&self, id: &str) -> Result<Vec<StoredRun>, FlowError> {
        match self.read_runs(id) {
            Err(err) if is_damage(&err) => {
                let path = self.runs_path(id)?;
                let _lock = StoreLock::acquire(&path)?;
                self.read_or_restart_runs(id)
            }
            read => read,
        }
    }

    /// The history, or an empty one after setting a damaged file aside, so that
    /// new runs are kept. Only with the lock: the file may just have been replaced.
    fn read_or_restart_runs(&self, id: &str) -> Result<Vec<StoredRun>, FlowError> {
        match self.read_runs(id) {
            Err(err) if is_damage(&err) => {
                let path = self.runs_path(id)?;
                let aside = path.with_extension(format!("damaged-{}-{}.json", now_epoch_ms(), generate_id()));
                rename_replace(&path, &aside)?;
                Ok(Vec::new())
            }
            read => read,
        }
    }

    fn read_runs(&self, id: &str) -> Result<Vec<StoredRun>, FlowError> {
        let Some(file) = read_json::<RunsFile>(&self.runs_path(id)?)? else {
            return Ok(Vec::new());
        };
        check_version(file.version)?;
        Ok(file.runs)
    }

    fn update_runs<R>(&self, id: &str, change: impl FnOnce(&mut Vec<StoredRun>) -> R) -> Result<R, FlowError> {
        let path = self.runs_path(id)?;
        let _lock = StoreLock::acquire(&path)?;
        let mut runs = self.read_or_restart_runs(id)?;
        let out = change(&mut runs);
        write_json(&path, &RunsFile { version: STORE_VERSION, runs })?;
        Ok(out)
    }

    /// Writes a run, or what is new about it, and keeps the last
    /// [`MAX_RUN_HISTORY`]. Returns the history.
    pub fn put_run(&self, mut run: StoredRun) -> Result<Vec<StoredRun>, FlowError> {
        let id = run.record.flow_id.clone();
        // A run that outlives its flow leaves nothing behind.
        self.get(&id)?;
        slim(&mut run);
        self.update_runs(&id, |runs| {
            match runs.iter_mut().find(|r| r.record.run_id == run.record.run_id) {
                Some(slot) => *slot = run,
                None => runs.push(run),
            }
            while runs.len() > MAX_RUN_HISTORY {
                // One that still waits for the user must not lose its place.
                let oldest = runs.iter().position(|r| !r.record.status.is_active()).unwrap_or(0);
                runs.remove(oldest);
            }
            runs.clone()
        })
    }

    /// Marks runs cut short by closing the app. Returns how many there were.
    pub fn mark_interrupted(&self, now_ms: u64) -> Result<usize, FlowError> {
        let mut marked = 0;
        for flow in self.list()? {
            if !self.runs(&flow.id)?.iter().any(|r| r.record.status.is_active()) {
                continue;
            }
            marked += self.update_runs(&flow.id, |runs| {
                runs.iter_mut()
                    .map(|run| mark_interrupted_runs(std::slice::from_mut(&mut run.record), now_ms))
                    .sum::<usize>()
            })?;
        }
        Ok(marked)
    }
}

fn find<'a>(flows: &'a mut [Flow], id: &str) -> Result<&'a mut Flow, FlowError> {
    flows
        .iter_mut()
        .find(|flow| flow.id == id)
        .ok_or_else(|| FlowError::NotFound(id.to_string()))
}

/// Trims the name. What else is wrong with a flow is saved as it is: the
/// editor shows it.
fn tidy_names(flow: &mut Flow) -> Result<(), FlowError> {
    flow.name = flow.name.trim().to_string();
    if flow.name.is_empty() {
        return Err(FlowError::Invalid("the flow needs a name".into()));
    }
    let size = serde_json::to_vec(flow).map_or(usize::MAX, |json| json.len());
    if size > MAX_FLOW_BYTES {
        return Err(FlowError::Invalid("the flow is too large".into()));
    }
    Ok(())
}

/// Bounds what a run takes in the history, keeping the number of items.
fn slim(run: &mut StoredRun) {
    run.trigger.files.truncate(MAX_ITEMS_PER_STEP);
    for answer in run.answers.values_mut() {
        answer.text = bound_text(&answer.text, MAX_ANSWER_CHARS);
    }
    for step in run.record.steps.values_mut() {
        for items in std::iter::once(&mut step.inputs).chain(step.outputs.values_mut()) {
            for item in items.iter_mut().skip(MAX_ITEMS_WITH_TEXT) {
                item.text_preview = None;
            }
        }
    }
}

/// Whether a file was read but makes no sense.
fn is_damage(err: &FlowError) -> bool {
    match err {
        FlowError::Parse(_) => true,
        FlowError::Io(err) => err.kind() == io::ErrorKind::InvalidData,
        _ => false,
    }
}

fn check_version(version: u32) -> Result<(), FlowError> {
    if version == STORE_VERSION {
        Ok(())
    } else {
        Err(FlowError::Parse(format!("unsupported version {version}")))
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, FlowError> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(FlowError::Io(e)),
    };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|e| FlowError::Parse(format!("{}: {e}", path.display())))
}

fn write_json(path: &Path, payload: &impl Serialize) -> Result<(), FlowError> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let mut json = serde_json::to_string_pretty(payload).map_err(|e| FlowError::Parse(e.to_string()))?;
    json.push('\n');

    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp_path = path.with_file_name(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .and_then(|mut file| {
            file.write_all(json.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| rename_replace(&tmp_path, path));
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp_path);
        return Err(FlowError::Io(err));
    }
    Ok(())
}

/// On Windows, a file that another program has open (an antivirus, a backup)
/// cannot be replaced until it is let go, so it is worth waiting for.
fn rename_replace(src: &Path, dst: &Path) -> io::Result<()> {
    // Less than others wait for the lock held meanwhile.
    let deadline = Instant::now() + LOCK_TIMEOUT / 2;
    loop {
        match fs::rename(src, dst) {
            Err(err) if is_in_use(&err, cfg!(windows)) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(15));
            }
            done => return done,
        }
    }
}

fn is_in_use(err: &io::Error, windows: bool) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    windows && matches!(err.raw_os_error(), Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION))
}

/// Exclusive sibling lock file (`<store>.lock`) released on drop.
struct StoreLock {
    path: PathBuf,
}

impl StoreLock {
    fn acquire(store_path: &Path) -> Result<Self, FlowError> {
        if let Some(parent) = store_path.parent() {
            fs::create_dir_all(parent)?;
        }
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
                        return Err(FlowError::LockTimeout(lock_path));
                    }
                    std::thread::sleep(LOCK_POLL_INTERVAL);
                }
                // Windows refuses to create a file that is still being deleted.
                Err(e)
                    if cfg!(windows)
                        && e.kind() == io::ErrorKind::PermissionDenied
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(LOCK_POLL_INTERVAL);
                }
                Err(e) => return Err(FlowError::Io(e)),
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
    use folio_flow::{RunOrigin, RunStatus};

    const FLOW: &str = r#"{
        "name": " Numerar ",
        "enabled": true, "createdBy": "nobody",
        "nodes": [
            {"id": "t", "kind": "trigger.manual"},
            {"id": "a", "kind": "pdf.number_pages"},
            {"id": "b", "kind": "pdf.rotate", "params": {"turn": "left"}},
            {"id": "c", "kind": "output.save_copy"}
        ],
        "edges": [{"from": "t", "to": "a"}, {"from": "t", "to": "b"}, {"from": "a", "to": "c"}]
    }"#;

    fn store() -> (tempfile::TempDir, FlowStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FlowStore::new(dir.path().join("folio/flows.json"));
        (dir, store)
    }

    fn run(flow: &str, id: &str, at: u64, status: RunStatus) -> StoredRun {
        StoredRun {
            record: RunRecord {
                run_id: id.into(),
                flow_id: flow.into(),
                origin: RunOrigin::Automation,
                status,
                started_at_ms: at,
                finished_at_ms: None,
                ai_calls: 0,
                steps: BTreeMap::new(),
                saved_files: Vec::new(),
                error: None,
            },
            trigger: RunTrigger::default(),
            answers: BTreeMap::new(),
        }
    }

    #[test]
    fn a_written_flow_is_completed_and_laid_out_without_overlaps() {
        let flow = parse_flow(FLOW).unwrap();
        assert!(!flow.enabled);
        assert_eq!(flow.edges[0].output, "main");
        assert_eq!(validate(&flow), []);
        for (i, a) in flow.nodes.iter().enumerate() {
            for b in &flow.nodes[i + 1..] {
                let (a, b) = (a.position, b.position);
                assert!((a.x - b.x).abs() >= 299.0 || (a.y - b.y).abs() >= 139.0, "{a:?} {b:?}");
            }
        }
        for edge in &flow.edges {
            assert!(flow.node(&edge.from).unwrap().position.x < flow.node(&edge.to).unwrap().position.x);
        }

        // Steps that have a place keep it, also with a cycle around.
        let kept = parse_flow(
            r#"{"name":"x","nodes":[{"id":"a","kind":"pdf.rotate","position":{"x":7,"y":9}},
            {"id":"b","kind":"pdf.rotate"},{"id":"c","kind":"pdf.rotate"}],
            "edges":[{"from":"b","to":"c"},{"from":"c","to":"b"}]}"#,
        )
        .unwrap();
        assert_eq!(kept.nodes[0].position, Position { x: 7.0, y: 9.0 });

        for bad in ["", "[]", "{}", r#"{"name":"x","nodes":3}"#] {
            assert!(matches!(parse_flow(bad), Err(FlowError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn new_flows_are_off_and_saving_neither_turns_on_nor_changes_the_author() {
        let (_dir, store) = store();
        let mut flow = parse_flow(FLOW).unwrap();
        flow.enabled = true;
        let made = store.create(flow.clone(), Editor::Agent).unwrap();
        assert!(!made.enabled);
        assert_eq!((made.name.as_str(), made.created_by), ("Numerar", CreatedBy::Chat));
        assert_ne!(store.create(flow, Editor::User).unwrap().id, made.id);

        let mut edited = Flow { enabled: true, created_by: CreatedBy::User, ..made.clone() };
        edited.name = "Outro".into();
        let saved = store.save(edited, Editor::User).unwrap();
        assert!(!saved.enabled);
        assert_eq!(saved.created_by, CreatedBy::Chat);
        assert!(matches!(
            store.save(Flow { id: "nope".into(), ..made }, Editor::User),
            Err(FlowError::NotFound(_))
        ));
    }

    #[test]
    fn a_flow_that_is_on_stays_valid_and_out_of_reach_of_agents() {
        let (_dir, store) = store();
        let flow = store.create(parse_flow(FLOW).unwrap(), Editor::User).unwrap();
        let on = store.set_enabled(&flow.id, true).unwrap();
        assert!(on.enabled);
        assert!(store.states().unwrap()[&flow.id].enabled_at_ms > 0);
        assert!(matches!(store.save(on.clone(), Editor::Agent), Err(FlowError::Forbidden(_))));
        assert!(store.save(Flow { enabled: false, ..on.clone() }, Editor::User).unwrap().enabled);

        let broken = store.save(Flow { edges: Vec::new(), ..on }, Editor::User).unwrap();
        assert!(!broken.enabled);
        assert_eq!(store.states().unwrap()[&flow.id].disabled_reason, Some(DisabledReason::Invalid));
        assert!(matches!(store.set_enabled(&flow.id, true), Err(FlowError::Problems(_))));
    }

    #[test]
    fn runs_are_bounded_kept_apart_and_marked_when_interrupted() {
        let (dir, store) = store();
        let flow = store.create(parse_flow(FLOW).unwrap(), Editor::User).unwrap();
        let before = fs::read(store.path()).unwrap();
        store.put_run(run(&flow.id, "waiting", 0, RunStatus::Paused)).unwrap();
        for i in 1..=25u64 {
            store.put_run(run(&flow.id, &format!("r{i}"), i, RunStatus::Running)).unwrap();
            store.put_run(run(&flow.id, &format!("r{i}"), i, RunStatus::Failed)).unwrap();
        }
        assert_eq!(fs::read(store.path()).unwrap(), before, "a run rewrote the flows");
        let runs = store.runs(&flow.id).unwrap();
        assert_eq!(runs.len(), MAX_RUN_HISTORY);
        assert_eq!(runs[0].record.run_id, "waiting");
        assert_eq!(runs.last().unwrap().record.run_id, "r25");

        assert_eq!(store.mark_interrupted(99).unwrap(), 1);
        assert_eq!(store.runs(&flow.id).unwrap()[0].record.status, RunStatus::Interrupted);
        assert_eq!(store.mark_interrupted(99).unwrap(), 0);

        store.remove(&flow.id).unwrap();
        assert!(store.put_run(run(&flow.id, "late", 1, RunStatus::Succeeded)).is_err());
        assert!(store.runs(&flow.id).unwrap().is_empty());
        assert!(store.runs("../flows").is_err());
        assert!(fs::read_dir(dir.path().join("folio/flow-runs")).unwrap().next().is_none());
    }

    #[test]
    fn firing_more_than_the_limit_in_an_hour_is_noticed() {
        let mut state = FlowState::default();
        for i in 0..MAX_RUNS_PER_HOUR as u64 {
            assert!(state.fire(1_000 + i));
        }
        assert!(!state.fire(2_000));
        assert!(state.fire(1_000 + 3_600_000));
    }

    #[test]
    fn concurrent_writers_never_lose_updates_or_corrupt_store() {
        let (_dir, store) = store();
        let workers = 8;
        let per_worker = 5;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    for _ in 0..per_worker {
                        let flow = store.create(parse_flow(FLOW).unwrap(), Editor::User).unwrap();
                        store.set_enabled(&flow.id, true).unwrap();
                    }
                });
            }
        });
        let flows = store.list().unwrap();
        assert_eq!(flows.len(), workers * per_worker);
        assert!(flows.iter().all(|f| f.enabled));
        assert_eq!(store.states().unwrap().len(), flows.len());
        // Only the two files: no lock or temporary file is left.
        assert_eq!(fs::read_dir(store.path().parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn recovers_from_stale_dead_pid_lock() {
        let (_dir, store) = store();
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        let lock = lock_file_path(store.path());
        fs::write(&lock, "4000000\n").unwrap();
        std::thread::sleep(STALE_LOCK_PID_GRACE + Duration::from_millis(20));

        store.create(parse_flow(FLOW).unwrap(), Editor::User).unwrap();
        assert!(!lock.exists());
    }

    #[test]
    fn only_windows_waits_for_a_file_in_use() {
        for (code, waits) in [(5, true), (32, true), (2, false), (112, false)] {
            let err = io::Error::from_raw_os_error(code);
            assert_eq!(is_in_use(&err, true), waits, "{code}");
            assert!(!is_in_use(&err, false), "{code}");
        }
    }
}
