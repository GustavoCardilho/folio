use crate::commands::{abs_path_string, print_json, CliError};
use clap::{Args, Subcommand, ValueEnum};
use folio_cli::automations::{
    Automation, AutomationError, AutomationStore, CreatedBy, EventOutcome, NewAutomation, Trigger,
};
use folio_cli::live::{LivePayload, LiveWriter};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct AutomationArgs {
    /// Print one JSON object to stdout instead of human-readable output.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: AutomationCommand,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum EventOutcomeArg {
    Done,
    Failed,
}

impl From<EventOutcomeArg> for EventOutcome {
    fn from(value: EventOutcomeArg) -> Self {
        match value {
            EventOutcomeArg::Done => EventOutcome::Done,
            EventOutcomeArg::Failed => EventOutcome::Failed,
        }
    }
}

#[derive(Subcommand)]
pub enum AutomationCommand {
    /// Save a new automation (always created disabled).
    Add {
        /// Human-readable name for the automation.
        #[arg(long)]
        name: String,
        /// Instruction for the agent to run.
        #[arg(long)]
        prompt: String,
        /// Preferred agent (`claude`, `codex`, `agy`). Omit for default.
        #[arg(long)]
        agent: Option<String>,
        /// Trigger only when run manually (default).
        #[arg(long, conflicts_with_all = ["folder", "daily", "on_event", "tools", "name_contains"])]
        manual: bool,
        /// Trigger when a new PDF appears in this folder.
        #[arg(long, conflicts_with_all = ["manual", "daily", "on_event", "tools", "name_contains"])]
        folder: Option<PathBuf>,
        /// Trigger once per day at HH:MM (24-hour local time).
        #[arg(long, value_name = "HH:MM", conflicts_with_all = ["manual", "folder", "on_event", "tools", "name_contains"])]
        daily: Option<String>,
        /// Trigger when a Folio job finishes (`done`) or fails (`failed`).
        #[arg(long, value_enum, conflicts_with_all = ["manual", "folder", "daily"])]
        on_event: Option<EventOutcomeArg>,
        /// Filter `--on-event` to specific Folio tool(s) (repeatable; omit for any tool).
        #[arg(long = "tool", requires = "on_event")]
        tools: Vec<String>,
        /// Filter `--on-event` to jobs whose file name contains this text.
        #[arg(long, requires = "on_event")]
        name_contains: Option<String>,
    },
    /// List all saved automations.
    List,
    /// Show details for one automation.
    Show { id: String },
    /// Enable a saved automation (refused inside agent sessions).
    Enable { id: String },
    /// Disable a saved automation.
    Disable { id: String },
    /// Remove a saved automation (refused inside agent sessions).
    Remove { id: String },
}

#[derive(Serialize)]
struct AutomationItemOutput {
    ok: bool,
    automation: Automation,
}

#[derive(Serialize)]
struct AutomationListOutput {
    ok: bool,
    automations: Vec<Automation>,
}

#[derive(Serialize)]
struct AutomationRemovedOutput {
    ok: bool,
    removed: Automation,
}

pub fn run(args: AutomationArgs) -> Result<(), CliError> {
    let json = args.json;
    let store = AutomationStore::default_store().map_err(map_error)?;
    match args.command {
        AutomationCommand::Add {
            name,
            prompt,
            agent,
            manual: _,
            folder,
            daily,
            on_event,
            tools,
            name_contains,
        } => {
            let trigger = if let Some(outcome) = on_event {
                Trigger::Event {
                    tools,
                    outcome: outcome.into(),
                    name_contains,
                }
            } else if let Some(dir) = folder {
                Trigger::Folder {
                    path: abs_path_string(&dir),
                }
            } else if let Some(at) = daily {
                Trigger::Daily { at }
            } else {
                Trigger::Manual
            };
            let created_by = if is_agent_session() {
                CreatedBy::Agent
            } else {
                CreatedBy::User
            };
            let automation = store
                .add(NewAutomation {
                    name,
                    prompt,
                    agent,
                    trigger,
                    enabled: false,
                    created_by,
                })
                .map_err(map_error)?;
            notify_automations_changed();
            if json {
                print_json(&AutomationItemOutput {
                    ok: true,
                    automation,
                })?;
            } else {
                println!(
                    "   added  {}  {} (disabled)",
                    automation.id, automation.name
                );
            }
            Ok(())
        }
        AutomationCommand::List => {
            let automations = store.list().map_err(map_error)?;
            if json {
                print_json(&AutomationListOutput {
                    ok: true,
                    automations,
                })?;
            } else if automations.is_empty() {
                println!("no automations");
            } else {
                for a in &automations {
                    let state = if a.enabled { "enabled " } else { "disabled" };
                    println!(
                        "  {}  {state}  {:24}  {}",
                        a.id,
                        format_trigger(&a.trigger),
                        a.name
                    );
                }
            }
            Ok(())
        }
        AutomationCommand::Show { id } => {
            let automation = store
                .get(&id)
                .map_err(map_error)?
                .ok_or_else(|| CliError::new("not_found", format!("automation not found: {id}")))?;
            if json {
                print_json(&AutomationItemOutput {
                    ok: true,
                    automation,
                })?;
            } else {
                println!("id:         {}", automation.id);
                println!("name:       {}", automation.name);
                println!(
                    "status:     {}",
                    if automation.enabled {
                        "enabled"
                    } else {
                        "disabled"
                    }
                );
                if let Some(reason) = &automation.disabled_reason {
                    println!("reason:     {reason}");
                }
                println!("trigger:    {}", format_trigger(&automation.trigger));
                println!(
                    "agent:      {}",
                    automation.agent.as_deref().unwrap_or("default")
                );
                println!(
                    "created_by: {}",
                    match automation.created_by {
                        CreatedBy::User => "user",
                        CreatedBy::Agent => "agent",
                    }
                );
                println!("failures:   {}", automation.failures);
                println!("runs:       {}", automation.runs.len());
                println!("prompt:     {}", automation.prompt);
            }
            Ok(())
        }
        AutomationCommand::Enable { id } => {
            if is_agent_session() {
                return Err(CliError::new(
                    "forbidden",
                    "agents cannot enable automations; ask the user to enable it in Folio",
                ));
            }
            let automation = store.set_enabled(&id, true).map_err(map_error)?;
            notify_automations_changed();
            if json {
                print_json(&AutomationItemOutput {
                    ok: true,
                    automation,
                })?;
            } else {
                println!(" enabled  {}  {}", automation.id, automation.name);
            }
            Ok(())
        }
        AutomationCommand::Disable { id } => {
            let automation = store.set_enabled(&id, false).map_err(map_error)?;
            notify_automations_changed();
            if json {
                print_json(&AutomationItemOutput {
                    ok: true,
                    automation,
                })?;
            } else {
                println!("disabled  {}  {}", automation.id, automation.name);
            }
            Ok(())
        }
        AutomationCommand::Remove { id } => {
            if is_agent_session() {
                return Err(CliError::new(
                    "forbidden",
                    "agents cannot remove automations; ask the user to remove it in Folio",
                ));
            }
            let removed = store.remove(&id).map_err(map_error)?;
            notify_automations_changed();
            if json {
                print_json(&AutomationRemovedOutput { ok: true, removed })?;
            } else {
                println!(" removed  {}  {}", removed.id, removed.name);
            }
            Ok(())
        }
    }
}

fn is_agent_session() -> bool {
    std::env::var("FOLIO_AGENT").ok().is_some_and(|v| {
        let trimmed = v.trim();
        !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
    })
}

fn notify_automations_changed() {
    LiveWriter::new().emit(LivePayload::Automations);
}

fn format_trigger(trigger: &Trigger) -> String {
    match trigger {
        Trigger::Event {
            tools,
            outcome,
            name_contains,
        } => {
            let out = match outcome {
                EventOutcome::Done => "done",
                EventOutcome::Failed => "failed",
            };
            let tool_part = if tools.is_empty() {
                "*".to_string()
            } else {
                tools.join(",")
            };
            match name_contains {
                Some(filter) => format!("event:{tool_part}:{out}~{filter}"),
                None => format!("event:{tool_part}:{out}"),
            }
        }
        Trigger::Folder { path } => format!("folder:{path}"),
        Trigger::Daily { at } => format!("daily:{at}"),
        Trigger::Manual => "manual".to_string(),
    }
}

fn map_error(err: AutomationError) -> CliError {
    let code = match &err {
        AutomationError::NotFound(_) => "not_found",
        AutomationError::Invalid(_) => "invalid_args",
        AutomationError::LockTimeout(_) => "busy",
        AutomationError::Io(_) => "io_error",
        AutomationError::Parse(_) => "invalid_store",
    };
    CliError::new(code, err.to_string())
}
