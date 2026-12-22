//! Tauri commands of the flow pages. They only pass things on to
//! [`FlowEngine`], away from the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_cli::flows::{FlowStore, StoredRun};
use folio_flow::{
    builtin_templates, catalogue, validate, Flow, FlowTemplate, PauseAnswer, StepSpec,
    ValidationProblem, BUILTIN_TEMPLATE_VARS,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::agent::{AgentId, AgentManager};
use crate::flows::clock::SystemClock;
use crate::flows::files::{Disk, RunFolders};
use crate::flows::{FlowCommandError, FlowDetails, FlowEngine, Setup, TestRun, WaitingRun, FLOW_EVENT};

/// The engine of the app, or `None` without a configuration folder.
pub fn engine(app: &AppHandle, agent: Arc<AgentManager>) -> Option<FlowEngine> {
    let store = FlowStore::default_store()
        .map_err(|err| eprintln!("folio: flows disabled: {err}"))
        .ok()?;
    let folders = RunFolders::new(&std::env::temp_dir(), store.path());
    let documents = app.path().document_dir().ok().map(|dir| dir.join("Folio"));
    let emit_app = app.clone();
    Some(FlowEngine::new(Setup {
        store,
        folders,
        live_dir: folio_cli::live::live_dir(),
        destination: Box::new(move || crate::destination().ok().flatten().or_else(|| documents.clone())),
        clock: Arc::new(SystemClock),
        disk: Arc::new(Disk),
        agent,
        rt: tauri::async_runtime::handle().inner().clone(),
        emit: Box::new(move |notice| {
            let _ = emit_app.emit(FLOW_EVENT, notice);
        }),
    }))
}

/// Managed apart from the rest of the app's state.
pub struct Flows(pub Option<FlowEngine>);

type Answer<T> = Result<T, FlowCommandError>;

async fn with<T: Send + 'static>(
    flows: State<'_, Flows>,
    work: impl FnOnce(FlowEngine) -> Answer<T> + Send + 'static,
) -> Answer<T> {
    let engine = flows.0.clone().ok_or("unavailable")?;
    tauri::async_runtime::spawn_blocking(move || work(engine))
        .await
        .map_err(|err| FlowCommandError::new("internal", err))?
}

#[derive(Serialize)]
pub struct Catalogue {
    steps: &'static [StepSpec],
    variables: &'static [&'static str],
}

#[tauri::command]
pub fn flow_catalogue() -> Catalogue {
    Catalogue { steps: catalogue(), variables: BUILTIN_TEMPLATE_VARS }
}

/// The ready-made flows, without an id: saving one makes a new flow.
#[tauri::command]
pub fn flow_templates() -> Vec<FlowTemplate> {
    let mut templates = builtin_templates();
    for template in &mut templates {
        template.flow.id.clear();
    }
    templates
}

#[tauri::command]
pub fn flow_validate(flow: Flow) -> Vec<ValidationProblem> {
    let id = if flow.id.is_empty() { "new".to_string() } else { flow.id.clone() };
    validate(&Flow { id, ..flow })
}

#[tauri::command]
pub async fn flow_list(flows: State<'_, Flows>) -> Answer<Vec<FlowDetails>> {
    with(flows, |engine| engine.list()).await
}

#[tauri::command]
pub async fn flow_get(flows: State<'_, Flows>, id: String) -> Answer<FlowDetails> {
    with(flows, move |engine| engine.get(&id)).await
}

#[tauri::command]
pub async fn flow_save(flows: State<'_, Flows>, flow: Flow) -> Answer<FlowDetails> {
    with(flows, move |engine| engine.save(flow)).await
}

#[tauri::command]
pub async fn flow_remove(flows: State<'_, Flows>, id: String) -> Answer<()> {
    with(flows, move |engine| engine.remove(&id)).await
}

#[tauri::command]
pub async fn flow_enable(flows: State<'_, Flows>, id: String, enabled: bool) -> Answer<FlowDetails> {
    with(flows, move |engine| engine.set_enabled(&id, enabled)).await
}

#[tauri::command]
pub async fn flow_run(flows: State<'_, Flows>, id: String, files: Vec<String>) -> Answer<String> {
    with(flows, move |engine| engine.run(&id, files)).await
}

#[tauri::command]
pub async fn flow_test(flows: State<'_, Flows>, id: String, files: Vec<String>) -> Answer<TestRun> {
    with(flows, move |engine| engine.test(&id, files)).await
}

#[tauri::command]
pub async fn flow_open_test_folder(app: AppHandle, flows: State<'_, Flows>, folder: PathBuf) -> Answer<()> {
    with(flows, move |engine| {
        if !engine.is_test_folder(Path::new(&folder)) {
            return Err("not_found".into());
        }
        app.opener()
            .open_path(folder.to_string_lossy(), None::<&str>)
            .map_err(|err| FlowCommandError::new("io_error", err))
    })
    .await
}

#[tauri::command]
pub async fn flow_cancel(flows: State<'_, Flows>, run_id: String) -> Answer<bool> {
    with(flows, move |engine| Ok(engine.cancel(&run_id))).await
}

/// What the user answers to a run that waits. The only way a password comes
/// in; it has no `Debug` on purpose.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnswerInput {
    Approval { approved: bool },
    /// `None`: the user does not want to give it.
    Password { password: Option<String> },
}

#[tauri::command]
pub async fn flow_answer(
    flows: State<'_, Flows>,
    run_id: String,
    pause_id: String,
    answer: AnswerInput,
) -> Answer<()> {
    let answer = match answer {
        AnswerInput::Approval { approved } => PauseAnswer::Approval(approved),
        AnswerInput::Password { password } => PauseAnswer::Password(password),
    };
    with(flows, move |engine| engine.answer(&run_id, &pause_id, answer)).await
}

#[tauri::command]
pub async fn flow_waiting(flows: State<'_, Flows>) -> Answer<Vec<WaitingRun>> {
    with(flows, |engine| Ok(engine.waiting())).await
}

#[tauri::command]
pub async fn flow_runs(flows: State<'_, Flows>, id: String) -> Answer<Vec<StoredRun>> {
    with(flows, move |engine| engine.runs(&id)).await
}

/// The agent of steps set to "default"; `None` for the first one ready.
#[tauri::command]
pub fn flow_set_default_agent(flows: State<'_, Flows>, agent: Option<AgentId>) {
    if let Some(engine) = &flows.0 {
        engine.set_default_agent(agent);
    }
}
