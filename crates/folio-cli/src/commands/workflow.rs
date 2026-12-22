//! `workflow`: the flows the desktop app runs (see `folio_cli::flows`).

use crate::commands::common::is_agent_session;
use crate::commands::{abs_path_string, print_json, CliError};
use clap::{Args, Subcommand};
use folio_cli::flows::{describe_problem, parse_flow, trigger_of, Editor, FlowError, FlowStore};
use folio_cli::live::{FlowChange, JobOrigin, LivePayload, LiveWriter};
use folio_flow::{catalogue, validate, Flow, BUILTIN_TEMPLATE_VARS, MAX_ITEMS_PER_STEP};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct WorkflowArgs {
    #[command(subcommand)]
    pub command: WorkflowCommand,
}

/// A flow, given as text or in a file.
#[derive(Args)]
pub struct FlowInput {
    /// The flow as JSON. With or without it, print one JSON object to stdout.
    #[arg(long, value_name = "FLOW", num_args = 0..=1, default_missing_value = "")]
    pub json: Option<String>,
    /// Read the flow from a file (`-` for standard input).
    #[arg(long, value_name = "PATH")]
    pub file: Option<PathBuf>,
}

#[derive(Args)]
pub struct JsonFlag {
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum WorkflowCommand {
    /// List all saved flows.
    List {
        #[command(flatten)]
        out: JsonFlag,
    },
    /// Show one flow, its problems and its last runs.
    Show {
        id: String,
        #[command(flatten)]
        out: JsonFlag,
    },
    /// Save a new flow (always created off).
    Add {
        #[command(flatten)]
        flow: FlowInput,
    },
    /// Replace a saved flow (inside agent sessions, only one that is off).
    Update {
        id: String,
        #[command(flatten)]
        flow: FlowInput,
    },
    /// List what is wrong with a saved flow, or with one given as JSON.
    Validate {
        id: Option<String>,
        #[command(flatten)]
        flow: FlowInput,
    },
    /// Remove a saved flow (refused inside agent sessions).
    Remove {
        id: String,
        #[command(flatten)]
        out: JsonFlag,
    },
    /// Ask the open Folio app to run a flow now, with these files.
    Run {
        id: String,
        files: Vec<PathBuf>,
        #[command(flatten)]
        out: JsonFlag,
    },
    /// Turn a flow on (refused inside agent sessions).
    Enable {
        id: String,
        #[command(flatten)]
        out: JsonFlag,
    },
    /// Turn a flow off.
    Disable {
        id: String,
        #[command(flatten)]
        out: JsonFlag,
    },
    /// List the steps a flow can have, with their inputs, outputs and parameters.
    Steps {
        #[command(flatten)]
        out: JsonFlag,
    },
}

impl WorkflowArgs {
    pub fn wants_json(&self) -> bool {
        match &self.command {
            WorkflowCommand::Add { flow }
            | WorkflowCommand::Update { flow, .. }
            | WorkflowCommand::Validate { flow, .. } => flow.json.is_some(),
            WorkflowCommand::List { out }
            | WorkflowCommand::Show { out, .. }
            | WorkflowCommand::Remove { out, .. }
            | WorkflowCommand::Run { out, .. }
            | WorkflowCommand::Enable { out, .. }
            | WorkflowCommand::Disable { out, .. }
            | WorkflowCommand::Steps { out } => out.json,
        }
    }
}

impl FlowInput {
    fn read(&self) -> Result<Option<Flow>, CliError> {
        let text = self.json.as_deref().unwrap_or("").trim();
        let raw = match (&self.file, text) {
            (Some(_), text) if !text.is_empty() => {
                return Err(CliError::new("invalid_args", "pass the flow in --json or in --file, not in both"));
            }
            (Some(path), _) => read_file(path)?,
            (None, "") => return Ok(None),
            (None, text) => text.to_string(),
        };
        parse_flow(&raw).map(Some).map_err(map_error)
    }

    fn require(&self) -> Result<Flow, CliError> {
        self.read()?
            .ok_or_else(|| CliError::new("invalid_args", "pass the flow with --json '<flow>' or --file <path>"))
    }
}

fn read_file(path: &Path) -> Result<String, CliError> {
    let read = if path == Path::new("-") {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map(|_| text)
    } else {
        std::fs::read_to_string(path)
    };
    read.map_err(|e| CliError::new("io_error", format!("cannot read {}: {e}", path.display())))
}

pub fn run(args: WorkflowArgs) -> Result<(), CliError> {
    let json = args.wants_json();
    let store = FlowStore::default_store().map_err(map_error)?;
    let editor = if is_agent_session() { Editor::Agent } else { Editor::User };
    match args.command {
        WorkflowCommand::List { .. } => list(&store, json),
        WorkflowCommand::Show { id, .. } => show(&store, &id, json),
        WorkflowCommand::Add { flow } => {
            let flow = store.create(flow.require()?, editor).map_err(map_error)?;
            changed(&flow.id, FlowChange::Added);
            print_flow("added", &flow, json)
        }
        WorkflowCommand::Update { id, flow } => {
            let flow = store.save(Flow { id, ..flow.require()? }, editor).map_err(map_error)?;
            changed(&flow.id, FlowChange::Saved);
            print_flow("updated", &flow, json)
        }
        WorkflowCommand::Validate { id, flow } => {
            let flow = match (id, flow.read()?) {
                (Some(_), Some(_)) => {
                    return Err(CliError::new("invalid_args", "pass a flow id or a flow, not both"));
                }
                (Some(id), None) => store.get(&id).map_err(map_error)?,
                (None, Some(flow)) => flow,
                (None, None) => {
                    return Err(CliError::new("invalid_args", "pass a flow id, --json '<flow>' or --file <path>"));
                }
            };
            let problems = validate(&flow);
            if json {
                print_json(&json!({ "ok": true, "valid": problems.is_empty(), "problems": problems }))?;
            } else if problems.is_empty() {
                println!("   valid  {}", flow.name);
            } else {
                print_problems(&flow);
            }
            Ok(())
        }
        WorkflowCommand::Remove { id, .. } => {
            refuse_agent(editor, "remove flows; ask the user to remove it in Folio")?;
            let removed = store.remove(&id).map_err(map_error)?;
            changed(&id, FlowChange::Removed);
            if json {
                print_json(&json!({ "ok": true, "removed": removed }))
            } else {
                println!(" removed  {}  {}", removed.id, removed.name);
                Ok(())
            }
        }
        WorkflowCommand::Enable { id, .. } => {
            refuse_agent(editor, "turn flows on; ask the user to review it and turn it on in Folio")?;
            let flow = store.set_enabled(&id, true).map_err(map_error)?;
            changed(&id, FlowChange::Enabled);
            print_flow("enabled", &flow, json)
        }
        WorkflowCommand::Disable { id, .. } => {
            let flow = store.set_enabled(&id, false).map_err(map_error)?;
            changed(&id, FlowChange::Disabled);
            print_flow("disabled", &flow, json)
        }
        WorkflowCommand::Run { id, files, .. } => run_flow(&store, editor, &id, &files, json),
        WorkflowCommand::Steps { .. } => steps(json),
    }
}

fn refuse_agent(editor: Editor, what: &str) -> Result<(), CliError> {
    match editor {
        Editor::Agent => Err(CliError::new("forbidden", format!("agents cannot {what}"))),
        Editor::User => Ok(()),
    }
}

/// Tells the open apps. Never fails: they also look at the store by themselves.
fn changed(id: &str, change: FlowChange) {
    LiveWriter::new().emit(LivePayload::Flows { id: Some(id.to_string()), change: Some(change) });
}

fn list(store: &FlowStore, json: bool) -> Result<(), CliError> {
    let flows = store.list().map_err(map_error)?;
    if json {
        let flows: Vec<Value> = flows
            .iter()
            .map(|flow| {
                json!({
                    "id": flow.id,
                    "name": flow.name,
                    "enabled": flow.enabled,
                    "createdBy": flow.created_by,
                    "trigger": trigger_of(flow).map(|t| json!({ "kind": t.kind, "params": t.params })),
                    "steps": flow.nodes.len(),
                    "valid": validate(flow).is_empty(),
                })
            })
            .collect();
        return print_json(&json!({ "ok": true, "flows": flows }));
    }
    if flows.is_empty() {
        println!("no flows");
    }
    for flow in &flows {
        let trigger = trigger_of(flow).map_or("no trigger", |t| t.kind.as_str());
        println!("  {}  {:3}  {trigger:16}  {}", flow.id, if flow.enabled { "on" } else { "off" }, flow.name);
    }
    Ok(())
}

fn show(store: &FlowStore, id: &str, json: bool) -> Result<(), CliError> {
    let flow = store.get(id).map_err(map_error)?;
    let state = store.states().map_err(map_error)?.remove(id).unwrap_or_default();
    let runs = store.runs(id).map_err(map_error)?;
    if json {
        // Newest first, and only what tells how they went: the app shows the rest.
        let runs: Vec<Value> = runs
            .iter()
            .rev()
            .map(|run| {
                json!({
                    "runId": run.record.run_id,
                    "status": run.record.status,
                    "startedAtMs": run.record.started_at_ms,
                    "finishedAtMs": run.record.finished_at_ms,
                    "error": run.record.error,
                    "savedFiles": run.record.saved_files,
                })
            })
            .collect();
        return print_json(&json!({
            "ok": true,
            "problems": validate(&flow),
            "disabledReason": state.disabled_reason,
            "runs": runs,
            "flow": flow,
        }));
    }
    println!("id:      {}", flow.id);
    println!("name:    {}", flow.name);
    println!("status:  {}", if flow.enabled { "on" } else { "off" });
    if let Some(reason) = state.disabled_reason {
        println!("reason:  {}", json!(reason).as_str().unwrap_or_default());
    }
    for node in &flow.nodes {
        println!("step:    {}  {}", node.id, node.kind);
    }
    println!("runs:    {}", runs.len());
    print_problems(&flow);
    Ok(())
}

fn run_flow(
    store: &FlowStore,
    editor: Editor,
    id: &str,
    files: &[PathBuf],
    json: bool,
) -> Result<(), CliError> {
    let origin = match (JobOrigin::from_env(), editor) {
        (JobOrigin::Cli, Editor::Agent) => JobOrigin::Chat,
        (origin, _) => origin,
    };
    if origin == JobOrigin::Automation {
        return Err(CliError::new("forbidden", "a flow cannot run another flow"));
    }
    let flow = store.get(id).map_err(map_error)?;
    let problems = validate(&flow);
    if !problems.is_empty() {
        return Err(map_error(FlowError::Problems(problems)));
    }
    // Otherwise an agent could write a flow and run it before anyone saw it.
    if origin == JobOrigin::Chat && !flow.enabled {
        return Err(CliError::new(
            "needs_user",
            "agents can only run flows that are on; ask the user to review it and turn it on in Folio",
        ));
    }
    if files.len() > MAX_ITEMS_PER_STEP {
        return Err(CliError::new("invalid_args", format!("at most {MAX_ITEMS_PER_STEP} files")));
    }
    for file in files {
        let document = file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("md"));
        if !document || !file.is_file() {
            return Err(CliError::new(
                "invalid_args",
                format!("only existing .pdf or .md files can be used: {}", file.display()),
            ));
        }
    }
    let files: Vec<String> = files.iter().map(|file| abs_path_string(file)).collect();
    let asked = LiveWriter::new().emit(LivePayload::Run { origin, flow: flow.id.clone(), files: files.clone() });
    if asked == 0 {
        return Err(CliError::new("no_app", "no open Folio app found; start Folio first"));
    }
    if json {
        print_json(&json!({ "ok": true, "asked": flow.id, "files": files }))
    } else {
        println!("   asked  {}  {}", flow.id, flow.name);
        Ok(())
    }
}

fn steps(json: bool) -> Result<(), CliError> {
    if json {
        return print_json(&json!({
            "ok": true,
            "steps": catalogue(),
            "variables": BUILTIN_TEMPLATE_VARS,
        }));
    }
    for step in catalogue() {
        let params: Vec<&str> = step.params.iter().map(|p| p.name).collect();
        println!("  {:18}  {}", step.kind, params.join(", "));
    }
    Ok(())
}

fn print_flow(verb: &str, flow: &Flow, json: bool) -> Result<(), CliError> {
    if json {
        return print_json(&json!({ "ok": true, "flow": flow, "problems": validate(flow) }));
    }
    println!("{verb:>8}  {}  {} ({})", flow.id, flow.name, if flow.enabled { "on" } else { "off" });
    print_problems(flow);
    Ok(())
}

fn print_problems(flow: &Flow) {
    for problem in validate(flow) {
        println!(" problem  {}", describe_problem(&problem));
    }
}

fn map_error(err: FlowError) -> CliError {
    CliError::new(err.code(), err.to_string())
}
