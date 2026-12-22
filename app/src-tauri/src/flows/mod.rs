//! Runs the user's flows (`folio-flow`) on Folio's tools and their AI agents.
//!
//! - [`triggers`] decides when a flow starts; [`steps`] does the work of each step.
//! - One run works at a time. While it waits for the user it lets others work.
//! - Only one open Folio runs flows, the one holding `flow-engine.lock`: a job
//!   told to two windows must not start a flow twice.
//! - A run is written when it starts and as it goes, so that closing the app
//!   leaves it marked as interrupted.
//!
//! Passwords come only through [`FlowEngine::answer`] and stay in memory.

pub mod ai;
pub mod clock;
pub mod commands;
pub mod files;
pub mod steps;
pub mod triggers;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use folio_cli::flows::{
    trigger_of, DisabledReason, Editor, FlowError, FlowState, FlowStore, RunTrigger, StoredRun,
};
use folio_cli::live::{generate_id, FlowChange, JobOrigin, LiveEvent, LivePayload, LiveWriter};
use folio_flow::{
    run_flow, should_auto_disable, step_spec, validate, CancelToken, CreatedBy, Flow, FlowEvent, Item,
    ItemKind, ItemSummary, PauseAnswer, PauseChannel, PauseError, PauseHandler, PauseRequest,
    PauseResponder, PauseWaitError, PauseWaiter, RunConfig, RunOrigin, RunRecord, RunStatus,
    StepRecord, StepStatus, ValidationProblem, MAX_ITEMS_PER_STEP,
};
use serde::Serialize;

use crate::agent::{AgentId, AgentManager};
use crate::flows::clock::Clock;
use crate::flows::files::{expand_home, FileSystem, MadeFiles, RunFolders};
use crate::flows::steps::{RunSteps, Tools};
use crate::flows::triggers::{Firing, Triggers};
use crate::live::is_existing_document;

pub const FLOW_EVENT: &str = "flow-event";

const TICK: Duration = Duration::from_millis(500);
const RELOAD_EVERY: Duration = Duration::from_secs(5);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// How long an answer waits for its question: the UI may see one first.
const ANSWER_PATIENCE: Duration = Duration::from_secs(1);
const EXIT_PATIENCE: Duration = Duration::from_secs(1);

/// What the app tells about flows, besides the events of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostEvent {
    /// A flow was added, changed or removed, here or by the CLI.
    FlowsChanged {
        flow_id: Option<String>,
        change: Option<FlowChange>,
        created_by: Option<CreatedBy>,
        /// This window made the change.
        own: bool,
    },
    /// Folio turned a flow off by itself.
    FlowDisabled { flow_id: String, name: String, reason: DisabledReason },
    /// A run is in line.
    RunQueued { run_id: String, flow_id: String, name: String, trigger: RunTrigger, test: bool },
    /// A run left the line without starting.
    RunDropped { run_id: String, flow_id: String },
    /// A run asked for by the CLI could not be accepted.
    RunRefused { flow_id: String, code: &'static str },
    /// The step "Avisar pelo Folio".
    Notify { run_id: String, flow_id: String, node_id: String, message: String, tone: String },
    /// The step "Abrir no painel".
    OpenPanel { run_id: String, node_id: String, path: String, page: Option<u32> },
}

/// Payload of [`FLOW_EVENT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum FlowNotice {
    Run(FlowEvent),
    Host(HostEvent),
}

/// Error of every flow command. `code` is for the UI to word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowCommandError {
    pub code: &'static str,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ValidationProblem>,
}

impl FlowCommandError {
    pub fn new(code: &'static str, detail: impl ToString) -> Self {
        Self { code, detail: Some(detail.to_string()), problems: Vec::new() }
    }
}

impl From<&'static str> for FlowCommandError {
    fn from(code: &'static str) -> Self {
        Self { code, detail: None, problems: Vec::new() }
    }
}

impl From<FlowError> for FlowCommandError {
    fn from(err: FlowError) -> Self {
        let (code, detail) = (err.code(), Some(err.to_string()));
        let problems = match err {
            FlowError::Problems(problems) => problems,
            _ => Vec::new(),
        };
        Self { code, detail, problems }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunBrief {
    pub run_id: String,
    pub status: RunStatus,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub error: Option<String>,
    pub saved_files: Vec<String>,
}

impl From<&StoredRun> for RunBrief {
    fn from(run: &StoredRun) -> Self {
        let record = &run.record;
        Self {
            run_id: record.run_id.clone(),
            status: record.status,
            started_at_ms: record.started_at_ms,
            finished_at_ms: record.finished_at_ms,
            error: record.error.clone(),
            saved_files: record.saved_files.clone(),
        }
    }
}

/// A flow with what the pages show about it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowDetails {
    pub flow: Flow,
    pub problems: Vec<ValidationProblem>,
    pub disabled_reason: Option<DisabledReason>,
    pub last_run: Option<RunBrief>,
}

/// A run that waits for the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingRun {
    pub flow_id: String,
    pub flow_name: String,
    pub test: bool,
    pub request: PauseRequest,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRun {
    pub run_id: String,
    /// Where its results go; [`FlowEngine::is_test_folder`] knows it.
    pub folder: String,
}

/// What the engine is given at the start.
pub struct Setup {
    pub store: FlowStore,
    pub folders: RunFolders,
    pub live_dir: Option<PathBuf>,
    /// Where results go when a flow does not say.
    pub destination: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    pub clock: Arc<dyn Clock>,
    pub disk: Arc<dyn FileSystem>,
    pub agent: Arc<AgentManager>,
    pub rt: tokio::runtime::Handle,
    pub emit: Box<dyn Fn(FlowNotice) + Send + Sync>,
}

struct Queued {
    run_id: String,
    flow_id: String,
    origin: RunOrigin,
    trigger: RunTrigger,
    items: Vec<Item>,
    /// Results of a test go here, and it leaves no history.
    test: Option<PathBuf>,
}

struct Active {
    flow_name: String,
    test: bool,
    cancel: CancelToken,
    pauses: PauseResponder,
    /// The run so far; `None` until it was read.
    run: Option<StoredRun>,
    /// The end is being written: too late to call it interrupted.
    settled: bool,
}

#[derive(Default)]
struct Runs {
    queue: VecDeque<Queued>,
    active: HashMap<String, Active>,
    /// A run is working (not waiting for the user).
    busy: bool,
    /// Runs that got their answer and want to go on, before new ones.
    resuming: usize,
    closing: bool,
}

struct Inner {
    setup: Setup,
    tools: Arc<Tools>,
    /// Marks the live events of this window.
    instance: String,
    runs: Mutex<Runs>,
    turn: Condvar,
    triggers: Mutex<Triggers>,
    reload: Mutex<Option<Instant>>,
    lock: Mutex<Option<File>>,
    stop: (Mutex<bool>, Condvar),
    store_failed: AtomicBool,
}

/// The flows of the app. Cheap to clone.
#[derive(Clone)]
pub struct FlowEngine(Arc<Inner>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FlowEngine {
    /// Nothing runs by itself until [`Self::start`] or [`Self::tick`].
    pub fn new(setup: Setup) -> Self {
        let tools = Arc::new(Tools {
            agent: Arc::clone(&setup.agent),
            rt: setup.rt.clone(),
            live_dir: setup.live_dir.clone(),
            made: Arc::new(MadeFiles::default()),
            default_agent: Mutex::new(None),
        });
        Self(Arc::new(Inner {
            setup,
            tools,
            instance: generate_id(),
            runs: Mutex::default(),
            turn: Condvar::new(),
            triggers: Mutex::default(),
            reload: Mutex::new(None),
            lock: Mutex::new(None),
            stop: (Mutex::new(false), Condvar::new()),
            store_failed: AtomicBool::new(false),
        }))
    }

    /// Watches the triggers in the background until [`Self::shutdown`].
    pub fn start(&self) {
        let engine = self.clone();
        let spawned = std::thread::Builder::new().name("folio-flows".into()).spawn(move || {
            let (stop, wake) = &engine.0.stop;
            loop {
                engine.tick();
                let stopped = lock(stop);
                let (stopped, _) = wake.wait_timeout(stopped, TICK).unwrap_or_else(PoisonError::into_inner);
                if *stopped {
                    return;
                }
            }
        });
        if let Err(err) = spawned {
            eprintln!("folio: flows are not watching: {err}");
        }
    }

    /// One look at the triggers.
    pub fn tick(&self) {
        let inner = &self.0;
        if lock(&inner.runs).closing || !inner.leads() {
            return;
        }
        inner.reload_if_due();
        let firings = {
            let mut triggers = lock(&inner.triggers);
            triggers.tick(&*inner.setup.clock, &*inner.setup.disk, &inner.tools.made)
        };
        for firing in firings {
            if let Err(err) = inner.fire(firing) {
                inner.store_problem(&err);
            }
        }
    }

    /// Takes what the live file brought: jobs, changed flows, runs asked for.
    pub fn on_live(&self, events: &[LiveEvent]) {
        let inner = &self.0;
        for event in events {
            match &event.payload {
                job @ LivePayload::Job { .. } => {
                    let now = inner.setup.clock.now_ms();
                    lock(&inner.triggers).on_job(&event.run, job, &inner.tools.made, now);
                }
                LivePayload::Flows { id, change } => {
                    inner.told_change(id.clone(), *change, event.run == inner.instance);
                }
                LivePayload::Run { origin, flow, files } => {
                    if !inner.leads() {
                        continue;
                    }
                    if let Err(err) = self.request(flow, files.clone(), *origin) {
                        inner.host(HostEvent::RunRefused { flow_id: flow.clone(), code: err.code });
                    }
                }
                _ => {}
            }
        }
    }

    pub fn set_default_agent(&self, agent: Option<AgentId>) {
        *lock(&self.0.tools.default_agent) = agent;
    }

    pub fn list(&self) -> Result<Vec<FlowDetails>, FlowCommandError> {
        let store = &self.0.setup.store;
        let mut states = store.states()?;
        store
            .list()?
            .into_iter()
            .map(|flow| {
                let state = states.remove(&flow.id).unwrap_or_default();
                self.details(flow, state)
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<FlowDetails, FlowCommandError> {
        let store = &self.0.setup.store;
        let flow = store.get(id)?;
        let state = store.states()?.remove(id).unwrap_or_default();
        self.details(flow, state)
    }

    fn details(&self, flow: Flow, state: FlowState) -> Result<FlowDetails, FlowCommandError> {
        Ok(FlowDetails {
            problems: validate(&flow),
            disabled_reason: state.disabled_reason,
            // A damaged history must not hide the flow, nor the others.
            last_run: self.runs(&flow.id).ok().and_then(|runs| runs.first().map(RunBrief::from)),
            flow,
        })
    }

    /// Saves a flow; one without an id is new. Never turns it on.
    pub fn save(&self, flow: Flow) -> Result<FlowDetails, FlowCommandError> {
        let store = &self.0.setup.store;
        let (flow, change) = if flow.id.is_empty() {
            (store.create(flow, Editor::User)?, FlowChange::Added)
        } else {
            (store.save(flow, Editor::User)?, FlowChange::Saved)
        };
        self.0.changed(&flow.id, change);
        self.get(&flow.id)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<FlowDetails, FlowCommandError> {
        self.0.setup.store.set_enabled(id, enabled)?;
        self.0.changed(id, if enabled { FlowChange::Enabled } else { FlowChange::Disabled });
        self.get(id)
    }

    /// Removes a flow with its history, stopping its runs.
    pub fn remove(&self, id: &str) -> Result<(), FlowCommandError> {
        self.0.setup.store.remove(id)?;
        self.0.drop_queued(|queued| queued.flow_id == id);
        for active in lock(&self.0.runs).active.values() {
            if active.run.as_ref().is_some_and(|run| run.record.flow_id == id) {
                active.cancel.cancel();
            }
        }
        self.0.changed(id, FlowChange::Removed);
        Ok(())
    }

    /// "Rodar agora", with the files the user chose. Returns the run's id.
    pub fn run(&self, id: &str, files: Vec<String>) -> Result<String, FlowCommandError> {
        self.request(id, files, JobOrigin::App)
    }

    fn request(&self, id: &str, files: Vec<String>, origin: JobOrigin) -> Result<String, FlowCommandError> {
        let origin = match origin {
            JobOrigin::App => RunOrigin::App,
            JobOrigin::Cli => RunOrigin::Cli,
            JobOrigin::Chat => RunOrigin::Chat,
            JobOrigin::Automation => return Err("forbidden".into()),
        };
        let (flow, items) = self.prepare(id, &files)?;
        // Otherwise an agent could run a flow that nobody reviewed.
        if origin == RunOrigin::Chat && !flow.enabled {
            return Err("not_enabled".into());
        }
        let trigger = RunTrigger { kind: "manual".into(), files, ..RunTrigger::default() };
        Ok(self.0.enqueue(&flow, origin, trigger, items, None))
    }

    /// "Testar": the results go to a folder of their own, and nothing is kept
    /// in the history.
    pub fn test(&self, id: &str, files: Vec<String>) -> Result<TestRun, FlowCommandError> {
        let (flow, items) = self.prepare(id, &files)?;
        let folder = self.0.setup.folders.for_test().map_err(|err| FlowCommandError::new("io_error", err))?;
        let trigger = RunTrigger { kind: "test".into(), files, ..RunTrigger::default() };
        let run_id = self.0.enqueue(&flow, RunOrigin::App, trigger, items, Some(folder.clone()));
        Ok(TestRun { run_id, folder: folder.to_string_lossy().into_owned() })
    }

    pub fn is_test_folder(&self, folder: &Path) -> bool {
        self.0.setup.folders.is_test(folder) && folder.is_dir()
    }

    fn prepare(&self, id: &str, files: &[String]) -> Result<(Flow, Vec<Item>), FlowCommandError> {
        if !self.0.leads() {
            return Err("other_window".into());
        }
        let flow = self.0.setup.store.get(id)?;
        let problems = validate(&flow);
        if !problems.is_empty() {
            return Err(FlowError::Problems(problems).into());
        }
        if files.len() > MAX_ITEMS_PER_STEP {
            return Err(FlowCommandError::new("too_many_files", files.len()));
        }
        if let Some(bad) = files.iter().find(|file| !is_existing_document(file)) {
            return Err(FlowCommandError::new("invalid_file", bad));
        }
        if files.is_empty() && needs_files(&flow) {
            return Err("needs_files".into());
        }
        Ok((flow, items_of(files, "manual")))
    }

    /// Stops a run, or takes it out of the line. Its agent is killed.
    pub fn cancel(&self, run_id: &str) -> bool {
        if self.0.drop_queued(|queued| queued.run_id == run_id) {
            return true;
        }
        let runs = lock(&self.0.runs);
        let Some(active) = runs.active.get(run_id) else { return false };
        active.cancel.cancel();
        true
    }

    /// Answers a run that waits for an approval or a password.
    pub fn answer(&self, run_id: &str, pause_id: &str, answer: PauseAnswer) -> Result<(), FlowCommandError> {
        let deadline = Instant::now() + ANSWER_PATIENCE;
        loop {
            let pauses = lock(&self.0.runs).active.get(run_id).map(|active| active.pauses.clone());
            let result = pauses.ok_or("not_waiting")?.answer(pause_id, answer.clone());
            match result {
                Ok(()) => return Ok(()),
                Err(PauseError::NoPendingPause | PauseError::WrongPauseId { .. }) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(PauseError::PasswordTooShort) => return Err("password_too_short".into()),
                Err(PauseError::WrongAnswerKind) => return Err("wrong_answer".into()),
                Err(_) => return Err("not_waiting".into()),
            }
        }
    }

    /// "Esperando você".
    pub fn waiting(&self) -> Vec<WaitingRun> {
        let runs = lock(&self.0.runs);
        let mut waiting: Vec<(u64, WaitingRun)> = runs
            .active
            .values()
            .filter_map(|active| {
                let record = &active.run.as_ref()?.record;
                let request = active.pauses.pending()?;
                let run = WaitingRun {
                    flow_id: record.flow_id.clone(),
                    flow_name: active.flow_name.clone(),
                    test: active.test,
                    request,
                };
                Some((record.started_at_ms, run))
            })
            .collect();
        waiting.sort_by_key(|(at, _)| *at);
        waiting.into_iter().map(|(_, run)| run).collect()
    }

    /// The last runs of a flow, newest first, with those going on.
    pub fn runs(&self, id: &str) -> Result<Vec<StoredRun>, FlowCommandError> {
        let mut history = self.0.setup.store.runs(id)?;
        for active in lock(&self.0.runs).active.values().filter(|a| !a.test && !a.settled) {
            let Some(run) = active.run.as_ref().filter(|run| run.record.flow_id == id) else { continue };
            match history.iter_mut().find(|r| r.record.run_id == run.record.run_id) {
                Some(slot) => *slot = run.clone(),
                None => history.push(run.clone()),
            }
        }
        history.sort_by_key(|run| std::cmp::Reverse(run.record.started_at_ms));
        Ok(history)
    }

    /// Stops everything because the app is closing. What was running is marked
    /// as interrupted. Waits a moment for the runs to leave their folders.
    pub fn shutdown(&self) {
        let inner = &self.0;
        *lock(&inner.stop.0) = true;
        inner.stop.1.notify_all();
        let interrupted: Vec<StoredRun> = {
            let mut runs = lock(&inner.runs);
            runs.closing = true;
            runs.queue.clear();
            runs.active
                .values_mut()
                .filter_map(|active| {
                    active.cancel.cancel();
                    let settled = std::mem::replace(&mut active.settled, true);
                    active.run.clone().filter(|_| !settled && !active.test)
                })
                .collect()
        };
        for mut run in interrupted {
            folio_flow::mark_interrupted_runs(std::slice::from_mut(&mut run.record), inner.setup.clock.now_ms());
            if let Err(err) = inner.setup.store.put_run(run) {
                inner.store_problem(&err);
            }
        }
        inner.turn.notify_all();
        let runs = lock(&inner.runs);
        drop(inner.turn.wait_timeout_while(runs, EXIT_PATIENCE, |runs| !runs.active.is_empty()));
    }
}

/// Files as the items of a trigger. Without files, one empty text stands for
/// "now", so that the steps after it have something to run on.
fn items_of(files: &[String], source: &str) -> Vec<Item> {
    if files.is_empty() {
        return vec![Item::text("", source)];
    }
    files
        .iter()
        .map(|file| {
            let name = Path::new(file).file_name().unwrap_or_default().to_string_lossy().into_owned();
            if folio_cli::inputs::is_pdf(Path::new(file)) {
                Item::pdf(file, name)
            } else {
                Item::note(file, None, name)
            }
        })
        .collect()
}

/// Whether a step right after the trigger works only on files.
fn needs_files(flow: &Flow) -> bool {
    let Some(trigger) = trigger_of(flow) else { return false };
    flow.edges.iter().filter(|edge| edge.from == trigger.id).any(|edge| {
        flow.node(&edge.to)
            .and_then(|node| step_spec(&node.kind))
            .is_some_and(|spec| !spec.input.accepts.contains(&ItemKind::Text))
    })
}

/// Lets a run wait for the user without keeping others from working.
struct LetOthersWork {
    inner: Arc<Inner>,
    waiter: PauseWaiter,
}

impl PauseHandler for LetOthersWork {
    fn wait_for_answer(&self, request: &PauseRequest, cancel: &CancelToken) -> Result<PauseAnswer, PauseWaitError> {
        self.inner.leave_turn();
        let answer = self.waiter.wait_for_answer(request, cancel);
        let mut runs = lock(&self.inner.runs);
        runs.resuming += 1;
        runs = self
            .inner
            .turn
            .wait_while(runs, |runs| runs.busy)
            .unwrap_or_else(PoisonError::into_inner);
        runs.resuming -= 1;
        runs.busy = true;
        answer
    }
}

impl Inner {
    fn host(&self, event: HostEvent) {
        (self.setup.emit)(FlowNotice::Host(event));
    }

    /// Says a store problem once, not at every tick.
    fn store_problem(&self, err: &FlowError) {
        if !self.store_failed.swap(true, Ordering::Relaxed) {
            eprintln!("folio: flow store: {err}");
        }
    }

    /// Whether this window is the one that runs flows. The first time, it
    /// clears what an earlier one left.
    fn leads(&self) -> bool {
        let mut held = lock(&self.lock);
        if held.is_some() {
            return true;
        }
        let path = self.setup.store.path().with_file_name("flow-engine.lock");
        let opened = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| OpenOptions::new().create(true).truncate(false).write(true).open(&path));
        let Ok(file) = opened else { return false };
        // The system lets go of it when the process ends, however it ends.
        if file.try_lock().is_err() {
            return false;
        }
        *held = Some(file);
        self.setup.folders.clean();
        if let Err(err) = self.setup.store.mark_interrupted(self.setup.clock.now_ms()) {
            self.store_problem(&err);
        }
        true
    }

    fn reload_if_due(&self) {
        let mut last = lock(&self.reload);
        if last.is_some_and(|at| at.elapsed() < RELOAD_EVERY) {
            return;
        }
        let read = self.setup.store.list().and_then(|flows| Ok((flows, self.setup.store.states()?)));
        match read {
            Ok((flows, states)) => {
                let state = |id: &str| states.get(id).cloned().unwrap_or_default();
                lock(&self.triggers).set_flows(&flows, state);
                self.store_failed.store(false, Ordering::Relaxed);
            }
            Err(err) => self.store_problem(&err),
        }
        *last = Some(Instant::now());
    }

    /// Tells every window, this one included, through the live files.
    fn changed(&self, id: &str, change: FlowChange) {
        let payload = LivePayload::Flows { id: Some(id.to_string()), change: Some(change) };
        let told = self
            .setup
            .live_dir
            .clone()
            .map_or(0, |dir| LiveWriter::in_dir(dir).with_run_id(&self.instance).emit(payload));
        *lock(&self.reload) = None;
        if told == 0 {
            self.told_change(Some(id.to_string()), Some(change), true);
        }
    }

    fn told_change(&self, flow_id: Option<String>, change: Option<FlowChange>, own: bool) {
        *lock(&self.reload) = None;
        if change == Some(FlowChange::Disabled) {
            // Turned off: what its trigger had put in line does not run.
            self.drop_queued(|q| Some(&q.flow_id) == flow_id.as_ref() && q.origin == RunOrigin::Automation);
        }
        let created_by = flow_id
            .as_deref()
            .and_then(|id| self.setup.store.get(id).ok())
            .map(|flow| flow.created_by);
        self.host(HostEvent::FlowsChanged { flow_id, change, created_by, own });
    }

    fn turn_off(&self, id: &str, reason: DisabledReason) -> Result<(), FlowError> {
        let flow = self.setup.store.turn_off(id, reason)?;
        self.host(HostEvent::FlowDisabled { flow_id: flow.id, name: flow.name, reason });
        self.changed(id, FlowChange::Disabled);
        Ok(())
    }

    fn fire(self: &Arc<Self>, firing: Firing) -> Result<(), FlowError> {
        let Firing { flow_id, mut trigger, daily } = firing;
        let store = &self.setup.store;
        // Before running: if it cannot be written, it would run again and again.
        if let Some(mark) = daily {
            store.update_state(&flow_id, |state| state.daily = Some(mark))?;
        }
        if trigger.kind.is_empty() {
            return Ok(());
        }
        let had_files = !trigger.files.is_empty();
        trigger.files.retain(|file| is_existing_document(file));
        if had_files && trigger.files.is_empty() {
            return Ok(());
        }
        let flow = store.get(&flow_id)?;
        if !flow.enabled {
            return Ok(());
        }
        let now = self.setup.clock.now_ms();
        if !store.update_state(&flow_id, |state| state.fire(now))? {
            return self.turn_off(&flow_id, DisabledReason::TooManyRuns);
        }
        let items = items_of(&trigger.files, &trigger.kind);
        self.enqueue(&flow, RunOrigin::Automation, trigger, items, None);
        Ok(())
    }

    fn enqueue(
        self: &Arc<Self>,
        flow: &Flow,
        origin: RunOrigin,
        trigger: RunTrigger,
        items: Vec<Item>,
        test: Option<PathBuf>,
    ) -> String {
        let run_id = generate_id();
        self.host(HostEvent::RunQueued {
            run_id: run_id.clone(),
            flow_id: flow.id.clone(),
            name: flow.name.clone(),
            trigger: trigger.clone(),
            test: test.is_some(),
        });
        lock(&self.runs).queue.push_back(Queued {
            run_id: run_id.clone(),
            flow_id: flow.id.clone(),
            origin,
            trigger,
            items,
            test,
        });
        self.next();
        run_id
    }

    fn drop_queued(&self, which: impl Fn(&Queued) -> bool) -> bool {
        let dropped: VecDeque<Queued> = {
            let mut runs = lock(&self.runs);
            let (dropped, kept) = std::mem::take(&mut runs.queue).into_iter().partition(|q| which(q));
            runs.queue = kept;
            dropped
        };
        for queued in &dropped {
            self.host(HostEvent::RunDropped { run_id: queued.run_id.clone(), flow_id: queued.flow_id.clone() });
        }
        !dropped.is_empty()
    }

    /// Starts the next run in line, if none is working.
    fn next(self: &Arc<Self>) {
        let (queued, cancel, waiter) = {
            let mut runs = lock(&self.runs);
            if runs.busy || runs.resuming > 0 || runs.closing {
                return;
            }
            let Some(queued) = runs.queue.pop_front() else { return };
            let (waiter, pauses) = PauseChannel::pair();
            let cancel = CancelToken::new();
            runs.busy = true;
            let active = Active {
                flow_name: String::new(),
                test: queued.test.is_some(),
                cancel: cancel.clone(),
                pauses,
                run: None,
                settled: false,
            };
            runs.active.insert(queued.run_id.clone(), active);
            (queued, cancel, waiter)
        };
        let inner = Arc::clone(self);
        let run_id = queued.run_id.clone();
        let spawned = std::thread::Builder::new().name("folio-flow-run".into()).spawn(move || {
            let run_id = queued.run_id.clone();
            let worked = catch_unwind(AssertUnwindSafe(|| inner.work(queued, cancel, waiter)));
            if worked.is_err() {
                inner.broke(&run_id);
            }
            lock(&inner.runs).active.remove(&run_id);
            inner.leave_turn();
        });
        if let Err(err) = spawned {
            eprintln!("folio: cannot run a flow: {err}");
            lock(&self.runs).active.remove(&run_id);
            lock(&self.runs).busy = false;
        }
    }

    fn leave_turn(self: &Arc<Self>) {
        lock(&self.runs).busy = false;
        self.turn.notify_all();
        self.next();
    }

    fn work(self: &Arc<Self>, queued: Queued, cancel: CancelToken, waiter: PauseWaiter) {
        let Queued { run_id, flow_id, origin, trigger, items, test } = queued;
        let flow = match self.setup.store.get(&flow_id) {
            // Turned off or removed while it was in line.
            Ok(flow) if flow.enabled || origin != RunOrigin::Automation => flow,
            _ => return self.host(HostEvent::RunDropped { run_id, flow_id }),
        };
        let now = self.setup.clock.now_ms();
        let local = self.setup.clock.local(now);
        let steps = flow.nodes.iter().map(|node| (node.id.clone(), waiting_step(&node.id))).collect();
        let started = StoredRun {
            record: RunRecord {
                run_id: run_id.clone(),
                flow_id: flow_id.clone(),
                origin,
                status: RunStatus::Running,
                started_at_ms: now,
                finished_at_ms: None,
                ai_calls: 0,
                steps,
                saved_files: Vec::new(),
                error: None,
            },
            trigger: trigger.clone(),
            answers: BTreeMap::new(),
        };
        {
            let mut runs = lock(&self.runs);
            if runs.closing {
                return;
            }
            let Some(active) = runs.active.get_mut(&run_id) else { return };
            active.flow_name = flow.name.clone();
            active.run = Some(started.clone());
        }
        self.write_run(&started, test.is_some());

        let output = match (&test, flow.output_folder.as_deref().map(str::trim)) {
            (Some(folder), _) => Some(folder.clone()),
            (None, Some(folder)) if expand_home(folder).is_absolute() => Some(expand_home(folder)),
            _ => (self.setup.destination)(),
        };
        let Some(output) = output else {
            return self.settle(&run_id, |run| fail(run, "no_destination"));
        };

        let host = Arc::clone(self);
        let steps = RunSteps::new(Arc::clone(&self.tools), &flow, trigger, test.is_some(), move |event| host.host(event));
        let pauses = LetOthersWork { inner: Arc::clone(self), waiter };
        let config = RunConfig {
            origin,
            temp_parent_dir: Some(self.setup.folders.parent().to_path_buf()),
            date: local.date,
            time: local.time,
            cancel,
            ..RunConfig::new(run_id.clone(), output, &pauses)
        };
        let mut told: Option<Instant> = None;
        let result = run_flow(&flow, items, &config, &steps, |event| {
            match &event {
                FlowEvent::StepDone { saved, .. } => steps.note_saved(saved),
                // Told after it is in the history, with everything that was saved.
                FlowEvent::RunFinished { .. } => return,
                FlowEvent::StepRunning { done, total, .. } if *done > 0 && done < total => {
                    if told.is_some_and(|at| at.elapsed() < PROGRESS_INTERVAL) {
                        return;
                    }
                    told = Some(Instant::now());
                }
                _ => {}
            }
            self.follow(&run_id, &event);
            (self.setup.emit)(FlowNotice::Run(event));
        });
        let (saved, places, answers) = steps.results();
        self.settle(&run_id, move |run| {
            match result {
                Ok(record) => run.record = RunRecord { started_at_ms: run.record.started_at_ms, ..record },
                Err(err) => fail(run, &format!("invalid_flow: {err}")),
            }
            for file in saved {
                if !run.record.saved_files.contains(&file) {
                    run.record.saved_files.push(file);
                }
            }
            run.answers = answers;
            point_at_saved(&mut run.record, config.temp_parent_dir.as_deref(), &places);
        });
    }

    /// Follows a run in memory, and on disk at each step.
    fn follow(&self, run_id: &str, event: &FlowEvent) {
        let (run, test) = {
            let mut runs = lock(&self.runs);
            let Some(active) = runs.active.get_mut(run_id).filter(|active| !active.settled) else { return };
            let Some(run) = active.run.as_mut() else { return };
            if !apply(&mut run.record, event) {
                return;
            }
            (run.clone(), active.test)
        };
        self.write_run(&run, test);
    }

    fn write_run(&self, run: &StoredRun, test: bool) {
        if !test {
            if let Err(err) = self.setup.store.put_run(run.clone()) {
                self.store_problem(&err);
            }
        }
    }

    /// Ends a run: history first, then the news. Does nothing if the app is
    /// closing and already called it interrupted.
    fn settle(&self, run_id: &str, end: impl FnOnce(&mut StoredRun)) {
        let (mut run, test) = {
            let mut runs = lock(&self.runs);
            let Some(active) = runs.active.get_mut(run_id) else { return };
            if std::mem::replace(&mut active.settled, true) {
                return;
            }
            let Some(run) = active.run.clone() else { return };
            (run, active.test)
        };
        end(&mut run);
        let now = self.setup.clock.now_ms();
        run.record.finished_at_ms = Some(now);
        let mut off = false;
        if !test {
            match self.setup.store.put_run(run.clone()) {
                Ok(history) => off = self.failed_too_often(&run.record.flow_id, history),
                Err(err) => self.store_problem(&err),
            }
        }
        (self.setup.emit)(FlowNotice::Run(FlowEvent::RunFinished {
            run_id: run.record.run_id.clone(),
            flow_id: run.record.flow_id.clone(),
            status: run.record.status,
            at_ms: now,
            saved_files: run.record.saved_files.clone(),
            error: run.record.error.clone(),
        }));
        if off {
            if let Err(err) = self.turn_off(&run.record.flow_id, DisabledReason::Failures) {
                self.store_problem(&err);
            }
        }
    }

    /// Whether a flow that is on failed three times in a row since it was turned on.
    fn failed_too_often(&self, id: &str, history: Vec<StoredRun>) -> bool {
        let store = &self.setup.store;
        let enabled = store.get(id).is_ok_and(|flow| flow.enabled);
        let since = store.states().ok().and_then(|states| states.get(id).map(|s| s.enabled_at_ms)).unwrap_or(0);
        let records: Vec<RunRecord> = history
            .into_iter()
            .map(|run| run.record)
            .filter(|record| record.started_at_ms >= since)
            .collect();
        enabled && should_auto_disable(&records)
    }

    fn broke(&self, run_id: &str) {
        self.settle(run_id, |run| fail(run, "internal"));
    }
}

fn fail(run: &mut StoredRun, error: &str) {
    run.record.status = RunStatus::Failed;
    run.record.error = Some(error.to_string());
}

fn waiting_step(node_id: &str) -> StepRecord {
    StepRecord {
        node_id: node_id.to_string(),
        status: StepStatus::Waiting,
        inputs: Vec::new(),
        outputs: BTreeMap::new(),
        response_preview: None,
        error_count: 0,
        error: None,
        retries_used: 0,
    }
}

/// Brings `record` up to `event`. `false` when nothing worth writing changed.
fn apply(record: &mut RunRecord, event: &FlowEvent) -> bool {
    let (node, status) = match event {
        FlowEvent::StepRunning { node_id, .. } => (node_id, StepStatus::Running),
        FlowEvent::StepNeedsApproval { node_id, .. } => (node_id, StepStatus::NeedsApproval),
        FlowEvent::StepNeedsPassword { node_id, .. } => (node_id, StepStatus::NeedsPassword),
        FlowEvent::StepDone { node_id, .. } => (node_id, StepStatus::Done),
        FlowEvent::StepSkipped { node_id, .. } => (node_id, StepStatus::Skipped),
        FlowEvent::StepFailed { node_id, .. } => (node_id, StepStatus::Failed),
        FlowEvent::RunStarted { .. } | FlowEvent::StepWaiting { .. } | FlowEvent::RunFinished { .. } => return false,
    };
    record.status = match status {
        StepStatus::NeedsApproval | StepStatus::NeedsPassword => RunStatus::Paused,
        _ => RunStatus::Running,
    };
    let step = record.steps.entry(node.clone()).or_insert_with(|| waiting_step(node));
    let changed = step.status != status;
    step.status = status;
    match event {
        FlowEvent::StepDone { inputs, outputs, error_count, saved, .. } => {
            step.inputs = inputs.clone();
            step.outputs = outputs.clone();
            step.error_count = *error_count;
            record.saved_files.extend(saved.values().cloned());
        }
        FlowEvent::StepFailed { error, .. } => step.error = Some(error.clone()),
        _ => {}
    }
    changed
}

/// The run's folder is gone: items point at where their file was saved, or at
/// nothing.
fn point_at_saved(record: &mut RunRecord, run_folders: Option<&Path>, places: &HashMap<String, String>) {
    let fix = |item: &mut ItemSummary| {
        let Some(file) = &item.file else { return };
        if let Some(place) = places.get(file) {
            item.file = Some(place.clone());
        } else if run_folders.is_some_and(|parent| Path::new(file).starts_with(parent)) && !Path::new(file).exists() {
            item.file = None;
        }
    };
    for step in record.steps.values_mut() {
        step.inputs.iter_mut().for_each(fix);
        step.outputs.values_mut().flatten().for_each(fix);
    }
}

#[cfg(test)]
mod tests;
