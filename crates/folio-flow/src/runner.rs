//! Pure flow runner with [`StepRunner`], cancellation, external pauses,
//! error policies, retries, limits, and temporary run directories.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use tempfile::TempDir;

use crate::catalogue::{
    parse_node_choices, step_spec, ParamType, PasswordKind, StepSpec,
};
use crate::model::{
    ErrorPolicy, Flow, FlowNode, Item, ItemKind, RunOrigin, ERROR_OUTPUT, MAIN_OUTPUT,
    MAX_ITEMS_PER_STEP, UNKNOWN_OUTPUT,
};
use crate::plan::{plan, PlanError};
use crate::records::{
    truncate_utf8, FlowEvent, ItemSummary, PauseAnswer, PauseRequest, RunRecord, RunStatus,
    StepRecord, StepStatus, MAX_TEXT_PREVIEW_BYTES,
};
use crate::template::{
    render_ai_template, render_template, sanitize_filename, sanitize_relative_subfolder, TemplateContext,
};

/// Prefix used for per-run temporary directories so leftovers can be cleaned at startup.
pub const RUN_DIR_PREFIX: &str = "folio-flow-run-";

/// Minimum password length required for `pdf.protect`.
pub const MIN_PROTECT_PASSWORD_LEN: usize = 4;

/// Maximum times a single step may re-prompt after [`StepError::WrongPassword`].
const MAX_PASSWORD_ATTEMPTS: usize = 3;

static NEXT_PAUSE_SEQ: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Cancellation token
// ---------------------------------------------------------------------------

/// State shared by both halves of a [`PauseChannel`].
type SharedPause = Arc<(Mutex<PauseChannelState>, Condvar)>;

struct CancelInner {
    cancelled: AtomicBool,
    listeners: Mutex<Vec<SharedPause>>,
}

/// Cooperative cancellation token shared between the runner, [`StepRunner`],
/// and any active [`PauseChannel`].
#[derive(Clone)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    /// Creates a new active (non-cancelled) token.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(CancelInner {
                cancelled: AtomicBool::new(false),
                listeners: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Cancels the run and wakes any blocked pause waiters immediately.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        let listeners = self.inner.listeners.lock().unwrap();
        for pair in listeners.iter() {
            let _guard = pair.0.lock().unwrap();
            pair.1.notify_all();
        }
    }

    /// Returns `true` if cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    fn register_pause_state(&self, pair: SharedPause) {
        let mut listeners = self.inner.listeners.lock().unwrap();
        listeners.push(pair.clone());
        drop(listeners);
        if self.is_cancelled() {
            let _guard = pair.0.lock().unwrap();
            pair.1.notify_all();
        }
    }
}

// ---------------------------------------------------------------------------
// External pause mechanism (approvals and passwords)
// ---------------------------------------------------------------------------

/// Error returned when answering a pause from outside.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PauseError {
    #[error("no pause is currently waiting")]
    NoPendingPause,
    #[error("pause id mismatch: expected '{expected}', got '{got}'")]
    WrongPauseId { expected: String, got: String },
    #[error("answer kind does not match the pending pause")]
    WrongAnswerKind,
    #[error("protection password must be at least {MIN_PROTECT_PASSWORD_LEN} characters")]
    PasswordTooShort,
}

/// Returned by [`PauseHandler::wait_for_answer`] when a pause cannot be answered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PauseWaitError {
    #[error("run cancelled while waiting for user input")]
    Cancelled,
    #[error("step requires interactive input, but no pause handler is attached")]
    Unavailable,
}

/// Strategy used by the runner to obtain answers to approval and password pauses.
pub trait PauseHandler: Send + Sync {
    fn wait_for_answer(
        &self,
        request: &PauseRequest,
        cancel: &CancelToken,
    ) -> Result<PauseAnswer, PauseWaitError>;
}

/// Default handler when no interactive UI is connected; fails any pause cleanly.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPauseHandler;

impl PauseHandler for NoPauseHandler {
    fn wait_for_answer(
        &self,
        _request: &PauseRequest,
        cancel: &CancelToken,
    ) -> Result<PauseAnswer, PauseWaitError> {
        if cancel.is_cancelled() {
            Err(PauseWaitError::Cancelled)
        } else {
            Err(PauseWaitError::Unavailable)
        }
    }
}

struct PauseChannelState {
    pending: Option<PauseRequest>,
    answer: Option<(String, PauseAnswer)>,
}

/// Blocking, cancellation-aware bridge for answering pauses from another thread
/// (e.g. a Tauri command answering a waiting flow run).
pub struct PauseChannel;

impl PauseChannel {
    /// Creates a connected `(PauseWaiter, PauseResponder)` pair.
    pub fn pair() -> (PauseWaiter, PauseResponder) {
        let shared = Arc::new((
            Mutex::new(PauseChannelState {
                pending: None,
                answer: None,
            }),
            Condvar::new(),
        ));
        (
            PauseWaiter {
                shared: shared.clone(),
            },
            PauseResponder { shared },
        )
    }
}

/// Runner-side half of a [`PauseChannel`]; implements [`PauseHandler`].
#[derive(Clone)]
pub struct PauseWaiter {
    shared: SharedPause,
}

/// External half of a [`PauseChannel`] held by the app or test to inspect and answer pauses.
#[derive(Clone)]
pub struct PauseResponder {
    shared: SharedPause,
}

impl PauseResponder {
    /// Returns the currently pending pause request, if any.
    pub fn pending(&self) -> Option<PauseRequest> {
        self.shared.0.lock().unwrap().pending.clone()
    }

    /// Blocks until a pause request becomes pending and returns it.
    pub fn wait_for_pending(&self) -> PauseRequest {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap();
        loop {
            if let Some(ref req) = state.pending {
                return req.clone();
            }
            state = cv.wait(state).unwrap();
        }
    }

    /// Submits an answer for the pending pause, waking the paused runner immediately.
    pub fn answer(&self, pause_id: &str, answer: PauseAnswer) -> Result<(), PauseError> {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap();
        let Some(ref req) = state.pending else {
            return Err(PauseError::NoPendingPause);
        };
        if req.pause_id() != pause_id {
            return Err(PauseError::WrongPauseId {
                expected: req.pause_id().to_string(),
                got: pause_id.to_string(),
            });
        }
        match (req, &answer) {
            (PauseRequest::Approval { .. }, PauseAnswer::Approval(_)) => {}
            (
                PauseRequest::Password {
                    password_kind: PasswordKind::Protect,
                    ..
                },
                PauseAnswer::Password(Some(pw)),
            ) => {
                if pw.chars().count() < MIN_PROTECT_PASSWORD_LEN {
                    return Err(PauseError::PasswordTooShort);
                }
            }
            (PauseRequest::Password { .. }, PauseAnswer::Password(_)) => {}
            _ => return Err(PauseError::WrongAnswerKind),
        }

        state.answer = Some((pause_id.to_string(), answer));
        // Answered: nobody may see this pause again or answer it twice, even if
        // the runner takes a while to wake up.
        state.pending = None;
        cv.notify_all();
        Ok(())
    }
}

impl PauseHandler for PauseWaiter {
    fn wait_for_answer(
        &self,
        request: &PauseRequest,
        cancel: &CancelToken,
    ) -> Result<PauseAnswer, PauseWaitError> {
        cancel.register_pause_state(self.shared.clone());

        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap();
        if cancel.is_cancelled() {
            return Err(PauseWaitError::Cancelled);
        }

        state.pending = Some(request.clone());
        state.answer = None;
        cv.notify_all();

        loop {
            if cancel.is_cancelled() {
                state.pending = None;
                state.answer = None;
                return Err(PauseWaitError::Cancelled);
            }
            if let Some((ref id, _)) = state.answer {
                if id == request.pause_id() {
                    let (_, ans) = state.answer.take().unwrap();
                    state.pending = None;
                    return Ok(ans);
                }
            }
            state = cv.wait(state).unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// StepRunner trait and execution contracts
// ---------------------------------------------------------------------------

/// Metadata used by built-in `logic.if` conditions (`pages`, `size`, `text`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemMeta {
    pub pages: Option<u32>,
    pub size_bytes: Option<u64>,
    pub text: Option<String>,
}

/// Output produced by one [`StepRunner::execute`] call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepOutput {
    /// Emitted items grouped by output port name (`"main"`, a choice id, `"unknown"`, etc.).
    pub ports: BTreeMap<String, Vec<Item>>,
    /// Optional text response recorded for downstream `{{step.<id>}}` references.
    pub response: Option<String>,
}

impl StepOutput {
    /// Emits `items` on the default `"main"` output port.
    pub fn main(items: Vec<Item>) -> Self {
        let mut ports = BTreeMap::new();
        if !items.is_empty() {
            ports.insert(MAIN_OUTPUT.to_string(), items);
        }
        Self {
            ports,
            response: None,
        }
    }

    /// Emits `items` on a named output port (e.g. a choice id on `ai.decide`).
    pub fn port(port: impl Into<String>, items: Vec<Item>) -> Self {
        let mut ports = BTreeMap::new();
        if !items.is_empty() {
            ports.insert(port.into(), items);
        }
        Self {
            ports,
            response: None,
        }
    }

    /// Attaches a step response string for `{{step.<id>}}` templates and run records.
    pub fn with_response(mut self, response: impl Into<String>) -> Self {
        self.response = Some(response.into());
        self
    }
}

/// Error returned by [`StepRunner::execute`] or [`StepRunner::inspect_item`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StepError {
    /// Transient file-access failure; eligible for retries on any step.
    #[error("file access error: {0}")]
    FileAccess(String),
    /// AI step failure; eligible for retries on AI steps.
    #[error("AI error: {0}")]
    Ai(String),
    /// Step encountered an encrypted PDF and needs a password from the user.
    #[error("password required")]
    NeedsPassword {
        kind: PasswordKind,
        file: Option<String>,
    },
    /// Supplied password did not unlock the PDF.
    #[error("wrong password")]
    WrongPassword,
    /// Step noticed cancellation and stopped.
    #[error("cancelled")]
    Cancelled,
    /// Non-retryable failure on non-AI steps (still retryable on AI steps).
    #[error("{0}")]
    Failed(String),
}

/// Context passed into [`StepRunner::execute`].
pub struct StepContext<'a> {
    pub run_id: &'a str,
    pub flow: &'a Flow,
    pub node: &'a FlowNode,
    /// Effective parameters with defaults filled and templates already rendered.
    pub params: &'a Map<String, Value>,
    /// Temporary directory created for this run; removed when the run finishes.
    pub run_dir: &'a Path,
    /// Destination folder for persisted results and `output.*` steps.
    pub output_folder: &'a Path,
    /// Password supplied by the user during this run, if any. Never log or persist it.
    pub password: Option<&'a str>,
    /// Cooperative cancellation token.
    pub cancel: &'a CancelToken,
    /// Upstream step text responses keyed by `node.id`.
    pub step_responses: &'a BTreeMap<String, String>,
}

/// Host implementation of PDF, AI, and output steps.
///
/// `folio-flow` handles triggers, DAG scheduling, `logic.if`, `logic.merge_all`,
/// `logic.approval`, templating, error policies, retries, limits, pauses,
/// cancellation, and output persistence. Downstream hosts (`folio-app`, `folio-cli`,
/// tests) implement this trait for `pdf.*`, `ai.*`, and `output.*` steps.
pub trait StepRunner: Send + Sync {
    /// Executes `ctx.node` on `items` (a single-item slice for per-item steps,
    /// or the full incoming slice for batch steps).
    fn execute(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError>;

    /// Returns metadata used by `logic.if` (`pages`, `size`, `text`).
    ///
    /// The default reads file size from disk and file contents for `note` items.
    /// Hosts with a PDF engine should override this to populate `pages` and PDF `text`.
    fn inspect_item(&self, item: &Item) -> Result<ItemMeta, StepError> {
        let mut meta = ItemMeta {
            text: item.text.clone(),
            ..ItemMeta::default()
        };
        if let Some(path) = item.file_path() {
            if let Ok(md) = fs::metadata(path) {
                meta.size_bytes = Some(md.len());
            }
            if meta.text.is_none() && item.kind == ItemKind::Note {
                if let Ok(content) = fs::read_to_string(path) {
                    meta.text = Some(content);
                }
            }
        }
        Ok(meta)
    }
}

/// Configuration for executing a single flow run.
pub struct RunConfig<'a> {
    pub run_id: String,
    pub origin: RunOrigin,
    /// Output folder where terminal results and `keep: true` outputs are copied.
    pub output_folder: PathBuf,
    /// Optional parent directory for the per-run temporary folder (defaults to OS temp dir).
    pub temp_parent_dir: Option<PathBuf>,
    /// Formatted run date (`YYYY-MM-DD`) for `{{date}}`, `{{year}}`, `{{month}}`, `{{day}}`.
    pub date: String,
    /// Formatted run time (`HH:MM`) for `{{time}}`.
    pub time: String,
    /// Current wall-clock timestamp in Unix milliseconds (defaults to system clock if `None`).
    pub now_ms: Option<u64>,
    pub cancel: CancelToken,
    pub pause_handler: &'a dyn PauseHandler,
}

impl<'a> RunConfig<'a> {
    /// Creates a minimal [`RunConfig`] with defaults suitable for tests and simple callers.
    pub fn new(
        run_id: impl Into<String>,
        output_folder: impl Into<PathBuf>,
        pause_handler: &'a dyn PauseHandler,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            origin: RunOrigin::App,
            output_folder: output_folder.into(),
            temp_parent_dir: None,
            date: "2026-12-22".to_string(),
            time: "12:00".to_string(),
            now_ms: None,
            cancel: CancelToken::new(),
            pause_handler,
        }
    }
}

/// Error returned before a flow run can start.
#[derive(Debug, thiserror::Error)]
pub enum RunStartError {
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error("failed to create temporary run folder: {0}")]
    TempDir(#[from] io::Error),
}

// ---------------------------------------------------------------------------
// Core execution engine
// ---------------------------------------------------------------------------

/// Validates, plans, and executes `flow` to completion, emitting live [`FlowEvent`]s
/// and returning a persistent [`RunRecord`].
///
/// The temporary working folder is always deleted before this function returns.
pub fn run_flow<F>(
    flow: &Flow,
    initial_items: Vec<Item>,
    config: &RunConfig<'_>,
    runner: &dyn StepRunner,
    mut on_event: F,
) -> Result<RunRecord, RunStartError>
where
    F: FnMut(FlowEvent),
{
    let run_plan = plan(flow)?;
    let temp_dir = create_run_dir(config.temp_parent_dir.as_deref())?;
    let run_dir = temp_dir.path().to_path_buf();

    let started_at_ms = config.now_ms.unwrap_or_else(now_unix_ms);
    let ai_limit = flow.effective_max_ai_calls();

    let mut steps_record: BTreeMap<String, StepRecord> = BTreeMap::new();
    for id in &run_plan.order {
        steps_record.insert(
            id.clone(),
            StepRecord {
                node_id: id.clone(),
                status: StepStatus::Waiting,
                inputs: Vec::new(),
                outputs: BTreeMap::new(),
                response_preview: None,
                error_count: 0,
                error: None,
                retries_used: 0,
            },
        );
    }

    on_event(FlowEvent::RunStarted {
        run_id: config.run_id.clone(),
        flow_id: flow.id.clone(),
        at_ms: started_at_ms,
    });
    for id in &run_plan.order {
        on_event(FlowEvent::StepWaiting {
            run_id: config.run_id.clone(),
            node_id: id.clone(),
        });
    }

    // Per-node emitted outputs: node_id -> port -> Vec<Item>
    let mut node_port_items: HashMap<String, BTreeMap<String, Vec<Item>>> = HashMap::new();
    let mut step_responses: BTreeMap<String, String> = BTreeMap::new();
    let mut cached_passwords: HashMap<PasswordKind, String> = HashMap::new();
    let mut persisted_sources: HashSet<PathBuf> = HashSet::new();
    let mut saved_files: Vec<String> = Vec::new();
    let mut ai_calls: u32 = 0;

    let mut final_status = RunStatus::Succeeded;
    let mut final_error: Option<String> = None;

    for node_id in &run_plan.order {
        if config.cancel.is_cancelled() {
            mark_remaining_cancelled(&run_plan.order, node_id, &mut steps_record);
            final_status = RunStatus::Cancelled;
            break;
        }

        let node = flow.node(node_id).expect("planned node exists");
        let spec = step_spec(&node.kind).expect("planned node kind exists");

        // Trigger node seeds initial items.
        if spec.is_trigger() {
            if initial_items.len() > MAX_ITEMS_PER_STEP {
                let msg = format!(
                    "step '{}' received {} items (limit {})",
                    node.id,
                    initial_items.len(),
                    MAX_ITEMS_PER_STEP
                );
                fail_step(&config.run_id, &node.id, &msg, &mut steps_record, &mut on_event);
                final_status = RunStatus::LimitReached;
                final_error = Some(msg);
                break;
            }

            let total = initial_items.len();
            on_event(FlowEvent::StepRunning {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
                done: 0,
                total,
            });

            let mut ports = BTreeMap::new();
            if !initial_items.is_empty() {
                ports.insert(MAIN_OUTPUT.to_string(), initial_items.clone());
            }

            let out_summaries = summarize_ports(&ports);
            let rec = steps_record.get_mut(&node.id).unwrap();
            rec.status = StepStatus::Done;
            rec.outputs = out_summaries.clone();

            node_port_items.insert(node.id.clone(), ports);
            on_event(FlowEvent::StepDone {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
                inputs: Vec::new(),
                outputs: out_summaries,
                error_count: 0,
                saved: BTreeMap::new(),
            });
            continue;
        }

        // Gather incoming items in exact flow edge order.
        let mut incoming: Vec<Item> = Vec::new();
        for edge in run_plan.incoming_edges(&node.id) {
            if let Some(items) = node_port_items
                .get(&edge.from)
                .and_then(|ports| ports.get(&edge.output))
            {
                incoming.extend(items.iter().cloned());
            }
        }

        if incoming.is_empty() {
            let rec = steps_record.get_mut(&node.id).unwrap();
            rec.status = StepStatus::Skipped;
            node_port_items.insert(node.id.clone(), BTreeMap::new());
            on_event(FlowEvent::StepSkipped {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
            });
            continue;
        }

        if incoming.len() > MAX_ITEMS_PER_STEP {
            let msg = format!(
                "step '{}' received {} items (limit {})",
                node.id,
                incoming.len(),
                MAX_ITEMS_PER_STEP
            );
            fail_step(&config.run_id, &node.id, &msg, &mut steps_record, &mut on_event);
            final_status = RunStatus::LimitReached;
            final_error = Some(msg);
            break;
        }

        let input_summaries: Vec<ItemSummary> = incoming.iter().map(ItemSummary::from_item).collect();
        {
            let rec = steps_record.get_mut(&node.id).unwrap();
            rec.status = StepStatus::Running;
            rec.inputs = input_summaries.clone();
        }

        let exec_result = execute_node(
            flow,
            node,
            spec,
            &incoming,
            config,
            &run_dir,
            runner,
            &step_responses,
            &mut cached_passwords,
            &mut ai_calls,
            ai_limit,
            &mut on_event,
        );

        match exec_result {
            NodeOutcome::Done {
                mut ports,
                response,
                error_count,
                retries_used,
            } => {
                // Enforce AI answer safety on `ai.decide`: only declared choices or `unknown`.
                if node.kind == "ai.decide" {
                    ports = constrain_decide_ports(node, ports);
                }

                let total_out: usize = ports.values().map(Vec::len).sum();
                if total_out > MAX_ITEMS_PER_STEP {
                    let msg = format!(
                        "step '{}' produced {} items (limit {})",
                        node.id, total_out, MAX_ITEMS_PER_STEP
                    );
                    fail_step(&config.run_id, &node.id, &msg, &mut steps_record, &mut on_event);
                    final_status = RunStatus::LimitReached;
                    final_error = Some(msg);
                    break;
                }

                // Persist results of `keep: true` steps and terminal ports.
                let mut saved: BTreeMap<String, String> = BTreeMap::new();
                if let Err(err) = persist_step_outputs(
                    node,
                    &ports,
                    &run_plan,
                    &run_dir,
                    &config.output_folder,
                    &mut persisted_sources,
                    &mut saved_files,
                    &mut saved,
                ) {
                    let msg = format!("failed to copy output to folder: {err}");
                    fail_step(&config.run_id, &node.id, &msg, &mut steps_record, &mut on_event);
                    final_status = RunStatus::Failed;
                    final_error = Some(msg);
                    break;
                }

                if let Some(ref resp) = response {
                    step_responses.insert(node.id.clone(), resp.clone());
                }

                let out_summaries = summarize_ports(&ports);
                let rec = steps_record.get_mut(&node.id).unwrap();
                rec.status = StepStatus::Done;
                rec.outputs = out_summaries.clone();
                rec.response_preview = response
                    .as_deref()
                    .map(|r| truncate_utf8(r, MAX_TEXT_PREVIEW_BYTES));
                rec.error_count = error_count;
                rec.retries_used = retries_used;

                node_port_items.insert(node.id.clone(), ports);
                on_event(FlowEvent::StepDone {
                    run_id: config.run_id.clone(),
                    node_id: node.id.clone(),
                    inputs: input_summaries,
                    outputs: out_summaries,
                    error_count,
                    saved,
                });
            }
            NodeOutcome::Failed {
                error,
                retries_used,
            } => {
                let rec = steps_record.get_mut(&node.id).unwrap();
                rec.retries_used = retries_used;
                fail_step(&config.run_id, &node.id, &error, &mut steps_record, &mut on_event);
                final_status = RunStatus::Failed;
                final_error = Some(error);
                break;
            }
            NodeOutcome::LimitReached { error } => {
                fail_step(&config.run_id, &node.id, &error, &mut steps_record, &mut on_event);
                final_status = RunStatus::LimitReached;
                final_error = Some(error);
                break;
            }
            NodeOutcome::Cancelled => {
                mark_remaining_cancelled(&run_plan.order, node_id, &mut steps_record);
                final_status = RunStatus::Cancelled;
                break;
            }
        }
    }

    // Clear in-memory passwords explicitly before returning.
    cached_passwords.clear();
    // Explicitly drop temp_dir before emitting RunFinished so the folder is already gone.
    drop(temp_dir);

    let finished_at_ms = config.now_ms.unwrap_or_else(now_unix_ms);
    on_event(FlowEvent::RunFinished {
        run_id: config.run_id.clone(),
        flow_id: flow.id.clone(),
        status: final_status,
        at_ms: finished_at_ms,
        saved_files: saved_files.clone(),
        error: final_error.clone(),
    });

    Ok(RunRecord {
        run_id: config.run_id.clone(),
        flow_id: flow.id.clone(),
        origin: config.origin,
        status: final_status,
        started_at_ms,
        finished_at_ms: Some(finished_at_ms),
        ai_calls,
        steps: steps_record,
        saved_files,
        error: final_error,
    })
}

enum NodeOutcome {
    Done {
        ports: BTreeMap<String, Vec<Item>>,
        response: Option<String>,
        error_count: usize,
        retries_used: u32,
    },
    Failed {
        error: String,
        retries_used: u32,
    },
    LimitReached {
        error: String,
    },
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
fn execute_node<F>(
    flow: &Flow,
    node: &FlowNode,
    spec: &'static StepSpec,
    incoming: &[Item],
    config: &RunConfig<'_>,
    run_dir: &Path,
    runner: &dyn StepRunner,
    step_responses: &BTreeMap<String, String>,
    cached_passwords: &mut HashMap<PasswordKind, String>,
    ai_calls: &mut u32,
    ai_limit: u32,
    on_event: &mut F,
) -> NodeOutcome
where
    F: FnMut(FlowEvent),
{
    // Built-in logic steps executed directly by folio-flow.
    match node.kind.as_str() {
        "logic.merge_all" => {
            on_event(FlowEvent::StepRunning {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
                done: 0,
                total: incoming.len(),
            });
            on_event(FlowEvent::StepRunning {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
                done: incoming.len(),
                total: incoming.len(),
            });
            let mut ports = BTreeMap::new();
            ports.insert(MAIN_OUTPUT.to_string(), incoming.to_vec());
            return NodeOutcome::Done {
                ports,
                response: None,
                error_count: 0,
                retries_used: 0,
            };
        }
        "logic.approval" => {
            return execute_approval(flow, node, spec, incoming, config, step_responses, on_event);
        }
        "logic.if" => {
            return execute_if(flow, node, spec, incoming, config, runner, step_responses, on_event);
        }
        _ => {}
    }

    // If step statically requires a password (pdf.protect / pdf.unlock), ask once per run.
    if let Some(pw_kind) = spec.requires_password {
        if let Entry::Vacant(slot) = cached_passwords.entry(pw_kind) {
            let file_hint = incoming.first().and_then(|i| i.file.clone());
            match request_password(node, pw_kind, file_hint, config, on_event) {
                PasswordPrompt::Provided(pw) => {
                    slot.insert(pw);
                }
                PasswordPrompt::Declined => {
                    return handle_batch_failure(
                        node,
                        incoming,
                        "password not provided".to_string(),
                        0,
                    );
                }
                PasswordPrompt::Cancelled => return NodeOutcome::Cancelled,
                PasswordPrompt::Unavailable(err) => {
                    return NodeOutcome::Failed {
                        error: err,
                        retries_used: 0,
                    };
                }
            }
        }
    }

    if spec.runs_as_batch(node) {
        on_event(FlowEvent::StepRunning {
            run_id: config.run_id.clone(),
            node_id: node.id.clone(),
            done: 0,
            total: 1,
        });

        let resolved = match resolve_node_params(
            flow,
            node,
            spec,
            incoming.first(),
            incoming.len(),
            config,
            step_responses,
        ) {
            Ok(p) => p,
            Err(e) => {
                return NodeOutcome::Failed {
                    error: e,
                    retries_used: 0,
                };
            }
        };

        let call = invoke_with_retries_and_passwords(
            flow,
            node,
            spec,
            &resolved,
            incoming,
            run_dir,
            config,
            runner,
            step_responses,
            cached_passwords,
            ai_calls,
            ai_limit,
            on_event,
        );

        match call {
            CallOutcome::Ok { output, retries } => {
                on_event(FlowEvent::StepRunning {
                    run_id: config.run_id.clone(),
                    node_id: node.id.clone(),
                    done: 1,
                    total: 1,
                });
                NodeOutcome::Done {
                    ports: output.ports,
                    response: output.response,
                    error_count: 0,
                    retries_used: retries,
                }
            }
            CallOutcome::Err { error, retries } => {
                handle_batch_failure(node, incoming, error, retries)
            }
            CallOutcome::LimitReached(error) => NodeOutcome::LimitReached { error },
            CallOutcome::Cancelled => NodeOutcome::Cancelled,
        }
    } else {
        // Per-item execution
        let total = incoming.len();
        let mut combined_ports: BTreeMap<String, Vec<Item>> = BTreeMap::new();
        let mut last_response: Option<String> = None;
        let mut error_count = 0usize;
        let mut total_retries = 0u32;

        for (idx, item) in incoming.iter().enumerate() {
            if config.cancel.is_cancelled() {
                return NodeOutcome::Cancelled;
            }
            on_event(FlowEvent::StepRunning {
                run_id: config.run_id.clone(),
                node_id: node.id.clone(),
                done: idx,
                total,
            });

            let resolved = match resolve_node_params(
                flow,
                node,
                spec,
                Some(item),
                total,
                config,
                step_responses,
            ) {
                Ok(p) => p,
                Err(e) => {
                    return NodeOutcome::Failed {
                        error: e,
                        retries_used: total_retries,
                    };
                }
            };

            let single = std::slice::from_ref(item);
            let call = invoke_with_retries_and_passwords(
                flow,
                node,
                spec,
                &resolved,
                single,
                run_dir,
                config,
                runner,
                step_responses,
                cached_passwords,
                ai_calls,
                ai_limit,
                on_event,
            );

            match call {
                CallOutcome::Ok { output, retries } => {
                    total_retries += retries;
                    for (port, mut out_items) in output.ports {
                        combined_ports.entry(port).or_default().append(&mut out_items);
                    }
                    if output.response.is_some() {
                        last_response = output.response;
                    }
                }
                CallOutcome::Err { error, retries } => {
                    total_retries += retries;
                    match node.on_error {
                        ErrorPolicy::Stop => {
                            return NodeOutcome::Failed {
                                error,
                                retries_used: total_retries,
                            };
                        }
                        ErrorPolicy::Continue => {
                            error_count += 1;
                        }
                        ErrorPolicy::Branch => {
                            error_count += 1;
                            combined_ports
                                .entry(ERROR_OUTPUT.to_string())
                                .or_default()
                                .push(item.clone());
                        }
                    }
                }
                CallOutcome::LimitReached(error) => return NodeOutcome::LimitReached { error },
                CallOutcome::Cancelled => return NodeOutcome::Cancelled,
            }
        }

        on_event(FlowEvent::StepRunning {
            run_id: config.run_id.clone(),
            node_id: node.id.clone(),
            done: total,
            total,
        });

        NodeOutcome::Done {
            ports: combined_ports,
            response: last_response,
            error_count,
            retries_used: total_retries,
        }
    }
}

fn handle_batch_failure(
    node: &FlowNode,
    incoming: &[Item],
    error: String,
    retries_used: u32,
) -> NodeOutcome {
    match node.on_error {
        ErrorPolicy::Stop => NodeOutcome::Failed {
            error,
            retries_used,
        },
        ErrorPolicy::Continue => NodeOutcome::Done {
            ports: BTreeMap::new(),
            response: None,
            error_count: incoming.len(),
            retries_used,
        },
        ErrorPolicy::Branch => {
            let mut ports = BTreeMap::new();
            ports.insert(ERROR_OUTPUT.to_string(), incoming.to_vec());
            NodeOutcome::Done {
                ports,
                response: None,
                error_count: incoming.len(),
                retries_used,
            }
        }
    }
}

enum CallOutcome {
    Ok { output: StepOutput, retries: u32 },
    Err { error: String, retries: u32 },
    LimitReached(String),
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
fn invoke_with_retries_and_passwords<F>(
    flow: &Flow,
    node: &FlowNode,
    spec: &'static StepSpec,
    resolved_params: &Map<String, Value>,
    items: &[Item],
    run_dir: &Path,
    config: &RunConfig<'_>,
    runner: &dyn StepRunner,
    step_responses: &BTreeMap<String, String>,
    cached_passwords: &mut HashMap<PasswordKind, String>,
    ai_calls: &mut u32,
    ai_limit: u32,
    on_event: &mut F,
) -> CallOutcome
where
    F: FnMut(FlowEvent),
{
    let mut retries_used: u32 = 0;
    let mut password_attempts: usize = 0;
    let mut active_pw_kind = spec.requires_password;

    loop {
        if config.cancel.is_cancelled() {
            return CallOutcome::Cancelled;
        }

        if spec.is_ai {
            if *ai_calls >= ai_limit {
                return CallOutcome::LimitReached(format!(
                    "AI call limit reached ({ai_limit} calls per run)"
                ));
            }
            *ai_calls += 1;
        }

        let password = active_pw_kind
            .or(Some(PasswordKind::Unlock))
            .and_then(|k| cached_passwords.get(&k).map(String::as_str));

        let ctx = StepContext {
            run_id: &config.run_id,
            flow,
            node,
            params: resolved_params,
            run_dir,
            output_folder: &config.output_folder,
            password,
            cancel: &config.cancel,
            step_responses,
        };

        match runner.execute(&ctx, items) {
            Ok(output) => {
                return CallOutcome::Ok {
                    output,
                    retries: retries_used,
                };
            }
            Err(StepError::Cancelled) => return CallOutcome::Cancelled,
            Err(StepError::NeedsPassword { kind, file }) => {
                active_pw_kind = Some(kind);
                if cached_passwords.contains_key(&kind) && password.is_none() {
                    // Retry immediately using the already-cached password for this run.
                    continue;
                }
                password_attempts += 1;
                if password_attempts > MAX_PASSWORD_ATTEMPTS {
                    return CallOutcome::Err {
                        error: "too many password attempts".to_string(),
                        retries: retries_used,
                    };
                }
                let file_hint = file.or_else(|| items.first().and_then(|i| i.file.clone()));
                match request_password(node, kind, file_hint, config, on_event) {
                    PasswordPrompt::Provided(pw) => {
                        cached_passwords.insert(kind, pw);
                        continue;
                    }
                    PasswordPrompt::Declined => {
                        return CallOutcome::Err {
                            error: "password not provided".to_string(),
                            retries: retries_used,
                        };
                    }
                    PasswordPrompt::Cancelled => return CallOutcome::Cancelled,
                    PasswordPrompt::Unavailable(err) => {
                        return CallOutcome::Err {
                            error: err,
                            retries: retries_used,
                        };
                    }
                }
            }
            Err(StepError::WrongPassword) => {
                let kind = active_pw_kind.unwrap_or(PasswordKind::Unlock);
                cached_passwords.remove(&kind);
                password_attempts += 1;
                if password_attempts > MAX_PASSWORD_ATTEMPTS {
                    return CallOutcome::Err {
                        error: "wrong password".to_string(),
                        retries: retries_used,
                    };
                }
                let file_hint = items.first().and_then(|i| i.file.clone());
                match request_password(node, kind, file_hint, config, on_event) {
                    PasswordPrompt::Provided(pw) => {
                        cached_passwords.insert(kind, pw);
                        continue;
                    }
                    PasswordPrompt::Declined => {
                        return CallOutcome::Err {
                            error: "password not provided".to_string(),
                            retries: retries_used,
                        };
                    }
                    PasswordPrompt::Cancelled => return CallOutcome::Cancelled,
                    PasswordPrompt::Unavailable(err) => {
                        return CallOutcome::Err {
                            error: err,
                            retries: retries_used,
                        };
                    }
                }
            }
            Err(err) => {
                let retryable = match &err {
                    StepError::FileAccess(_) => true,
                    StepError::Ai(_) | StepError::Failed(_) => spec.is_ai,
                    StepError::NeedsPassword { .. }
                    | StepError::WrongPassword
                    | StepError::Cancelled => false,
                };
                if retryable && retries_used < u32::from(node.retries) {
                    retries_used += 1;
                    continue;
                }
                return CallOutcome::Err {
                    error: err.to_string(),
                    retries: retries_used,
                };
            }
        }
    }
}

enum PasswordPrompt {
    Provided(String),
    Declined,
    Cancelled,
    Unavailable(String),
}

fn request_password<F>(
    node: &FlowNode,
    password_kind: PasswordKind,
    file: Option<String>,
    config: &RunConfig<'_>,
    on_event: &mut F,
) -> PasswordPrompt
where
    F: FnMut(FlowEvent),
{
    let pause_id = next_pause_id(&config.run_id);
    on_event(FlowEvent::StepNeedsPassword {
        run_id: config.run_id.clone(),
        node_id: node.id.clone(),
        pause_id: pause_id.clone(),
        password_kind,
        file: file.clone(),
    });

    let request = PauseRequest::Password {
        pause_id,
        run_id: config.run_id.clone(),
        node_id: node.id.clone(),
        password_kind,
        file,
    };

    match config.pause_handler.wait_for_answer(&request, &config.cancel) {
        Ok(PauseAnswer::Password(Some(pw))) => {
            if password_kind == PasswordKind::Protect
                && pw.chars().count() < MIN_PROTECT_PASSWORD_LEN
            {
                PasswordPrompt::Unavailable(format!(
                    "protection password must be at least {MIN_PROTECT_PASSWORD_LEN} characters"
                ))
            } else {
                PasswordPrompt::Provided(pw)
            }
        }
        Ok(PauseAnswer::Password(None)) => PasswordPrompt::Declined,
        Ok(PauseAnswer::Approval(_)) => {
            PasswordPrompt::Unavailable("received approval answer for password prompt".to_string())
        }
        Err(PauseWaitError::Cancelled) => PasswordPrompt::Cancelled,
        Err(PauseWaitError::Unavailable) => {
            PasswordPrompt::Unavailable(PauseWaitError::Unavailable.to_string())
        }
    }
}

fn execute_approval<F>(
    flow: &Flow,
    node: &FlowNode,
    spec: &'static StepSpec,
    incoming: &[Item],
    config: &RunConfig<'_>,
    step_responses: &BTreeMap<String, String>,
    on_event: &mut F,
) -> NodeOutcome
where
    F: FnMut(FlowEvent),
{
    let resolved = match resolve_node_params(
        flow,
        node,
        spec,
        incoming.first(),
        incoming.len(),
        config,
        step_responses,
    ) {
        Ok(p) => p,
        Err(e) => {
            return NodeOutcome::Failed {
                error: e,
                retries_used: 0,
            };
        }
    };

    let message = resolved
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let summaries: Vec<ItemSummary> = incoming.iter().map(ItemSummary::from_item).collect();
    let pause_id = next_pause_id(&config.run_id);

    on_event(FlowEvent::StepNeedsApproval {
        run_id: config.run_id.clone(),
        node_id: node.id.clone(),
        pause_id: pause_id.clone(),
        message: message.clone(),
        items: summaries.clone(),
    });

    let request = PauseRequest::Approval {
        pause_id,
        run_id: config.run_id.clone(),
        node_id: node.id.clone(),
        message,
        items: summaries,
    };

    match config.pause_handler.wait_for_answer(&request, &config.cancel) {
        Ok(PauseAnswer::Approval(approved)) => {
            let port = if approved { "approved" } else { "rejected" };
            let mut ports = BTreeMap::new();
            ports.insert(port.to_string(), incoming.to_vec());
            NodeOutcome::Done {
                ports,
                response: Some(port.to_string()),
                error_count: 0,
                retries_used: 0,
            }
        }
        Ok(PauseAnswer::Password(_)) => NodeOutcome::Failed {
            error: "received password answer for approval prompt".to_string(),
            retries_used: 0,
        },
        Err(PauseWaitError::Cancelled) => NodeOutcome::Cancelled,
        Err(PauseWaitError::Unavailable) => NodeOutcome::Failed {
            error: PauseWaitError::Unavailable.to_string(),
            retries_used: 0,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_if<F>(
    flow: &Flow,
    node: &FlowNode,
    spec: &'static StepSpec,
    incoming: &[Item],
    config: &RunConfig<'_>,
    runner: &dyn StepRunner,
    step_responses: &BTreeMap<String, String>,
    on_event: &mut F,
) -> NodeOutcome
where
    F: FnMut(FlowEvent),
{
    let total = incoming.len();
    let mut ports: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    let mut error_count = 0usize;

    for (idx, item) in incoming.iter().enumerate() {
        if config.cancel.is_cancelled() {
            return NodeOutcome::Cancelled;
        }
        on_event(FlowEvent::StepRunning {
            run_id: config.run_id.clone(),
            node_id: node.id.clone(),
            done: idx,
            total,
        });

        let resolved = match resolve_node_params(
            flow,
            node,
            spec,
            Some(item),
            total,
            config,
            step_responses,
        ) {
            Ok(p) => p,
            Err(e) => {
                return NodeOutcome::Failed {
                    error: e,
                    retries_used: 0,
                };
            }
        };

        let field = resolved.get("field").and_then(Value::as_str).unwrap_or("name");
        let op = resolved
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or("contains");
        let target = resolved.get("value").and_then(Value::as_str).unwrap_or("");

        match eval_if_condition(item, field, op, target, runner) {
            Ok(matched) => {
                let port = if matched { "yes" } else { "no" };
                ports.entry(port.to_string()).or_default().push(item.clone());
            }
            Err(err) => match node.on_error {
                ErrorPolicy::Stop => {
                    return NodeOutcome::Failed {
                        error: err,
                        retries_used: 0,
                    };
                }
                ErrorPolicy::Continue => {
                    error_count += 1;
                }
                ErrorPolicy::Branch => {
                    error_count += 1;
                    ports
                        .entry(ERROR_OUTPUT.to_string())
                        .or_default()
                        .push(item.clone());
                }
            },
        }
    }

    on_event(FlowEvent::StepRunning {
        run_id: config.run_id.clone(),
        node_id: node.id.clone(),
        done: total,
        total,
    });

    NodeOutcome::Done {
        ports,
        response: None,
        error_count,
        retries_used: 0,
    }
}

fn eval_if_condition(
    item: &Item,
    field: &str,
    op: &str,
    target: &str,
    runner: &dyn StepRunner,
) -> Result<bool, String> {
    match field {
        "name" => Ok(eval_string_op(&item.display_name(), op, target)),
        "type" => Ok(eval_string_op(item.kind.as_str(), op, target)),
        "text" => {
            let text = if let Some(ref t) = item.text {
                t.clone()
            } else {
                runner
                    .inspect_item(item)
                    .map_err(|e| e.to_string())?
                    .text
                    .unwrap_or_default()
            };
            Ok(eval_string_op(&text, op, target))
        }
        "pages" => {
            let pages = runner
                .inspect_item(item)
                .map_err(|e| e.to_string())?
                .pages
                .unwrap_or(0) as u64;
            let rhs: u64 = target
                .trim()
                .parse()
                .map_err(|_| format!("invalid page threshold '{target}'"))?;
            Ok(eval_num_op(pages, op, rhs))
        }
        "size" => {
            let size = runner
                .inspect_item(item)
                .map_err(|e| e.to_string())?
                .size_bytes
                .unwrap_or(0);
            let rhs: u64 = target
                .trim()
                .parse()
                .map_err(|_| format!("invalid size threshold '{target}'"))?;
            Ok(eval_num_op(size, op, rhs))
        }
        other => Err(format!("unsupported condition field '{other}'")),
    }
}

fn eval_string_op(lhs: &str, op: &str, rhs: &str) -> bool {
    let lhs_l = lhs.to_lowercase();
    let rhs_l = rhs.to_lowercase();
    match op {
        "contains" => lhs_l.contains(&rhs_l),
        "not_contains" => !lhs_l.contains(&rhs_l),
        "starts_with" => lhs_l.starts_with(&rhs_l),
        "ends_with" => lhs_l.ends_with(&rhs_l),
        "equals" => lhs_l == rhs_l,
        "not_equals" => lhs_l != rhs_l,
        _ => false,
    }
}

fn eval_num_op(lhs: u64, op: &str, rhs: u64) -> bool {
    match op {
        "equals" => lhs == rhs,
        "not_equals" => lhs != rhs,
        "gt" => lhs > rhs,
        "gte" => lhs >= rhs,
        "lt" => lhs < rhs,
        "lte" => lhs <= rhs,
        _ => false,
    }
}

fn resolve_node_params(
    flow: &Flow,
    node: &FlowNode,
    spec: &'static StepSpec,
    item: Option<&Item>,
    count: usize,
    config: &RunConfig<'_>,
    step_responses: &BTreeMap<String, String>,
) -> Result<Map<String, Value>, String> {
    let mut resolved = spec.default_params();
    for (k, v) in &node.params {
        resolved.insert(k.clone(), v.clone());
    }

    let tctx = TemplateContext {
        flow_name: &flow.name,
        item,
        count,
        date: &config.date,
        time: &config.time,
        step_responses,
    };

    for param in spec.params {
        if !param.supports_templates {
            continue;
        }
        let Some(Value::String(raw)) = resolved.get(param.name).cloned() else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        let render = if spec.is_ai { render_ai_template } else { render_template };
        let rendered = render(&raw, &tctx)
            .map_err(|e| format!("template error in '{}': {e}", param.name))?;

        let safe_val = match param.kind {
            ParamType::Filename => sanitize_filename(&rendered),
            ParamType::Subfolder => sanitize_relative_subfolder(&rendered)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default(),
            _ => rendered,
        };
        resolved.insert(param.name.to_string(), Value::String(safe_val));
    }

    Ok(resolved)
}

/// Ensures an `ai.decide` step can only emit items on its declared choice ports or `"unknown"`.
fn constrain_decide_ports(
    node: &FlowNode,
    ports: BTreeMap<String, Vec<Item>>,
) -> BTreeMap<String, Vec<Item>> {
    let allowed: HashSet<String> = parse_node_choices(node)
        .unwrap_or_default()
        .into_iter()
        .map(|c| c.id)
        .collect();

    let mut clean: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for (port, mut items) in ports {
        let dest = if allowed.contains(&port) || port == UNKNOWN_OUTPUT || port == ERROR_OUTPUT {
            port
        } else {
            UNKNOWN_OUTPUT.to_string()
        };
        clean.entry(dest).or_default().append(&mut items);
    }
    clean
}

#[allow(clippy::too_many_arguments)]
fn persist_step_outputs(
    node: &FlowNode,
    ports: &BTreeMap<String, Vec<Item>>,
    run_plan: &crate::plan::RunPlan,
    run_dir: &Path,
    output_folder: &Path,
    persisted_sources: &mut HashSet<PathBuf>,
    saved_files: &mut Vec<String>,
    saved: &mut BTreeMap<String, String>,
) -> io::Result<()> {
    for (port, items) in ports {
        let is_terminal_port = !run_plan.has_outgoing_on(&node.id, port);
        if !node.keep && !is_terminal_port {
            continue;
        }
        for item in items {
            // A text only names the file it is about; that file is not its result.
            if item.kind == ItemKind::Text {
                continue;
            }
            let Some(src) = item.file_path() else {
                continue;
            };
            // Only copy files generated inside the run's temp directory.
            if !is_inside_dir(src, run_dir) || !src.is_file() {
                continue;
            }
            let src_buf = src.to_path_buf();
            if !persisted_sources.insert(src_buf) {
                continue;
            }
            let dest = copy_without_overwrite(src, output_folder, None)?;
            let dest = dest.to_string_lossy().into_owned();
            saved.insert(src.to_string_lossy().into_owned(), dest.clone());
            saved_files.push(dest);
        }
    }
    Ok(())
}

fn is_inside_dir(path: &Path, dir: &Path) -> bool {
    if path.starts_with(dir) {
        return true;
    }
    match (fs::canonicalize(path), fs::canonicalize(dir)) {
        (Ok(p), Ok(d)) => p.starts_with(d),
        _ => false,
    }
}

/// Copies `src` into `dest_dir` without ever replacing an existing file.
///
/// When `name.ext` already exists, tries `name (2).ext`, `name (3).ext`, etc.
/// Uses atomic `create_new(true)` so concurrent runs cannot overwrite each other.
pub fn copy_without_overwrite(
    src: &Path,
    dest_dir: &Path,
    desired_name: Option<&str>,
) -> io::Result<PathBuf> {
    // First: a source that cannot be read must not leave an empty file behind.
    let mut src_file = fs::File::open(src)?;
    fs::create_dir_all(dest_dir)?;

    let raw_name = desired_name.map(str::to_string).unwrap_or_else(|| {
        src.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("arquivo")
            .to_string()
    });
    let safe_name = sanitize_filename(&raw_name);
    let (stem, ext) = match safe_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s.to_string(), Some(e.to_string())),
        _ => (safe_name, None),
    };

    for attempt in 1u32..=10_000 {
        let candidate_name = match (attempt, &ext) {
            (1, Some(e)) => format!("{stem}.{e}"),
            (1, None) => stem.clone(),
            (n, Some(e)) => format!("{stem} ({n}).{e}"),
            (n, None) => format!("{stem} ({n})"),
        };
        let candidate = dest_dir.join(&candidate_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut dst_file) => {
                if let Err(err) = io::copy(&mut src_file, &mut dst_file) {
                    drop(dst_file);
                    let _ = fs::remove_file(&candidate);
                    return Err(err);
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not find an unused output file name",
    ))
}

/// Removes leftover `folio-flow-run-*` directories in `parent_dir` (called on app startup).
/// Returns the number of directories removed.
pub fn cleanup_leftover_run_dirs(parent_dir: &Path) -> io::Result<usize> {
    if !parent_dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in fs::read_dir(parent_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with(RUN_DIR_PREFIX) && entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn create_run_dir(parent: Option<&Path>) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(RUN_DIR_PREFIX);
    match parent {
        Some(dir) => {
            fs::create_dir_all(dir)?;
            builder.tempdir_in(dir)
        }
        None => builder.tempdir(),
    }
}

fn summarize_ports(ports: &BTreeMap<String, Vec<Item>>) -> BTreeMap<String, Vec<ItemSummary>> {
    ports
        .iter()
        .map(|(k, v)| (k.clone(), v.iter().map(ItemSummary::from_item).collect()))
        .collect()
}

fn fail_step<F>(
    run_id: &str,
    node_id: &str,
    error: &str,
    steps_record: &mut BTreeMap<String, StepRecord>,
    on_event: &mut F,
) where
    F: FnMut(FlowEvent),
{
    if let Some(rec) = steps_record.get_mut(node_id) {
        rec.status = StepStatus::Failed;
        rec.error = Some(error.to_string());
    }
    on_event(FlowEvent::StepFailed {
        run_id: run_id.to_string(),
        node_id: node_id.to_string(),
        error: error.to_string(),
    });
}

fn mark_remaining_cancelled(
    order: &[String],
    from_node: &str,
    steps_record: &mut BTreeMap<String, StepRecord>,
) {
    let mut marking = false;
    for id in order {
        if id == from_node {
            marking = true;
        }
        if marking {
            if let Some(rec) = steps_record.get_mut(id) {
                if matches!(rec.status, StepStatus::Waiting | StepStatus::Running) {
                    rec.status = StepStatus::Cancelled;
                }
            }
        }
    }
}

fn next_pause_id(run_id: &str) -> String {
    let seq = NEXT_PAUSE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{run_id}-pause-{seq}")
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
