//! Pure Rust visual flow engine for Folio.
//!
//! `folio-flow` defines the flow JSON schema, the single-source-of-truth step
//! catalogue, validation, single-pass `{{var}}` templating, topological run
//! planning, and the step-by-step runner with pauses, cancellation, retries,
//! error policies, limits, and run history records.
//!
//! It has **no** dependency on MuPDF, Tauri, AI agents, networking, or
//! persistent disk stores. Hosts plug in concrete PDF tools, agents, and
//! output actions by implementing [`StepRunner`].
//!
//! # Implementing [`StepRunner`]
//!
//! ```rust
//! use std::fs;
//! use folio_flow::{
//!     run_flow, CreatedBy, Edge, ErrorPolicy, Flow, FlowNode, Item, NoPauseHandler,
//!     Position, RunConfig, RunStatus, StepContext, StepError, StepOutput, StepRunner,
//! };
//! use serde_json::json;
//!
//! struct DemoRunner;
//!
//! impl StepRunner for DemoRunner {
//!     fn execute(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
//!         match ctx.node.kind.as_str() {
//!             "pdf.convert" => {
//!                 let item = &items[0];
//!                 let note_path = ctx.run_dir.join("article.md");
//!                 fs::write(&note_path, "# Converted note\n")
//!                     .map_err(|e| StepError::FileAccess(e.to_string()))?;
//!                 Ok(StepOutput::main(vec![Item::note(
//!                     note_path.to_string_lossy(),
//!                     Some("# Converted note\n".into()),
//!                     item.source.clone(),
//!                 )]))
//!             }
//!             other => Err(StepError::Failed(format!("unhandled step {other}"))),
//!         }
//!     }
//! }
//!
//! let out_dir = tempfile::tempdir().unwrap();
//! let flow = Flow {
//!     v: 1,
//!     id: "demo".into(),
//!     name: "Demo convert".into(),
//!     enabled: true,
//!     created_by: CreatedBy::User,
//!     output_folder: None,
//!     max_ai_calls: None,
//!     nodes: vec![
//!         FlowNode {
//!             id: "t".into(),
//!             kind: "trigger.manual".into(),
//!             name: None,
//!             params: Default::default(),
//!             position: Position::default(),
//!             on_error: ErrorPolicy::Stop,
//!             retries: 0,
//!             keep: false,
//!         },
//!         FlowNode {
//!             id: "conv".into(),
//!             kind: "pdf.convert".into(),
//!             name: None,
//!             params: json!({ "includeFigures": true }).as_object().unwrap().clone(),
//!             position: Position { x: 240.0, y: 0.0 },
//!             on_error: ErrorPolicy::Stop,
//!             retries: 0,
//!             keep: false,
//!         },
//!     ],
//!     edges: vec![Edge { from: "t".into(), output: "main".into(), to: "conv".into() }],
//! };
//!
//! let config = RunConfig::new("run-1", out_dir.path(), &NoPauseHandler);
//! let mut events = Vec::new();
//! let record = run_flow(
//!     &flow,
//!     vec![Item::pdf("/tmp/paper.pdf", "paper.pdf")],
//!     &config,
//!     &DemoRunner,
//!     |ev| events.push(ev),
//! ).unwrap();
//!
//! assert_eq!(record.status, RunStatus::Succeeded);
//! assert_eq!(record.saved_files.len(), 1);
//! ```

pub mod catalogue;
pub mod model;
pub mod plan;
pub mod ranges;
pub mod records;
pub mod runner;
pub mod template;
pub mod templates;
pub mod validate;

pub use catalogue::{
    can_connect, catalogue, compatible_next_steps, node_outputs, parse_node_choices, step_spec,
    BatchMode, ChoiceSpec, ConnectionError, InputSpec, NodeOutputPort, OutputKind, OutputSchema,
    OutputSpec, ParamCondition, ParamDefault, ParamSpec, ParamType, PasswordKind, StepGroup,
    StepSpec, EVENT_TOOLS,
};
pub use model::{
    CreatedBy, Edge, ErrorPolicy, Flow, FlowNode, Item, ItemKind, Position, RunOrigin,
    DEFAULT_MAX_AI_CALLS, ERROR_OUTPUT, FLOW_VERSION, MAIN_OUTPUT, MAX_AI_CALLS_CAP,
    MAX_AI_CHOICES, MAX_CONSECUTIVE_FAILURES, MAX_EDGES, MAX_ID_LEN, MAX_ITEMS_PER_STEP,
    MAX_NAME_LEN, MAX_NODES, MAX_RETRIES, MAX_RUNS_PER_HOUR, MAX_RUN_HISTORY, MIN_AI_CHOICES,
    UNKNOWN_OUTPUT,
};
pub use plan::{plan, PlanError, RunPlan};
pub use ranges::{parse_page_ranges, PageRangeError, PageRangeSpec};
pub use records::{
    check_hourly_limit, check_origin, consecutive_failures, mark_interrupted_runs,
    origin_may_trigger, prepare_chat_flow, push_run_history, should_auto_disable, FlowEvent,
    GuardError, ItemSummary, PauseAnswer, PauseRequest, RunRecord, RunStatus, StepRecord,
    StepStatus, MAX_TEXT_PREVIEW_BYTES,
};
pub use runner::{
    cleanup_leftover_run_dirs, copy_without_overwrite, run_flow, CancelToken, ItemMeta,
    NoPauseHandler, PauseChannel, PauseError, PauseHandler, PauseResponder, PauseWaitError,
    PauseWaiter, RunConfig, RunStartError, StepContext, StepError, StepOutput, StepRunner,
    MIN_PROTECT_PASSWORD_LEN, RUN_DIR_PREFIX,
};
pub use template::{
    check_safe_filename_template, check_safe_folder_path, check_safe_subfolder_template,
    is_valid_id, parse_template, quote_content, render_ai_template, render_template, sanitize_filename, sanitize_relative_subfolder,
    template_vars, PathSafetyError, TemplateContext, TemplateError, TemplateSegment, TemplateVar,
    BUILTIN_TEMPLATE_VARS,
};
pub use templates::{
    builtin_template, builtin_templates, FlowTemplate, FlowTemplateEntry, BUILTIN_TEMPLATE_ENTRIES,
};
pub use validate::{is_valid, validate, ProblemCode, ValidationProblem};
