//! Core flow data model and engine limits.
//!
//! These types define the exact JSON contract shared by the flow runner,
//! the CLI (`folio-pdf workflow`), and the desktop editor.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Current schema version for serialized flows.
pub const FLOW_VERSION: u32 = 1;

/// Maximum number of steps allowed in a single flow.
pub const MAX_NODES: usize = 100;

/// Maximum number of edges allowed in a single flow.
pub const MAX_EDGES: usize = 500;

/// Maximum number of items a single step may receive or emit in one run.
pub const MAX_ITEMS_PER_STEP: usize = 2_000;

/// Default maximum AI calls allowed per run (overridable per flow).
pub const DEFAULT_MAX_AI_CALLS: u32 = 50;

/// Upper bound for per-flow `maxAiCalls` overrides.
pub const MAX_AI_CALLS_CAP: u32 = 500;

/// Maximum retry count allowed on a step (`0..=3`).
pub const MAX_RETRIES: u8 = 3;

/// Number of completed runs retained per flow in history.
pub const MAX_RUN_HISTORY: usize = 20;

/// Maximum number of runs allowed per flow in a rolling one-hour window.
pub const MAX_RUNS_PER_HOUR: usize = 20;

/// Consecutive failures after which an enabled flow is automatically disabled.
pub const MAX_CONSECUTIVE_FAILURES: usize = 3;

/// Maximum length for flow and node names.
pub const MAX_NAME_LEN: usize = 200;

/// Maximum length for flow and node identifiers.
pub const MAX_ID_LEN: usize = 64;

/// Minimum number of named choices on an `ai.decide` step.
pub const MIN_AI_CHOICES: usize = 2;

/// Maximum number of named choices on an `ai.decide` step.
pub const MAX_AI_CHOICES: usize = 6;

/// Output port name used for normal single-output steps.
pub const MAIN_OUTPUT: &str = "main";

/// Output port name used when `onError` is `"branch"`.
pub const ERROR_OUTPUT: &str = "error";

/// Fallback output port name on `ai.decide` ("Não sei").
pub const UNKNOWN_OUTPUT: &str = "unknown";

/// A visual flow definition (schema v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    pub v: u32,
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub created_by: CreatedBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_ai_calls: Option<u32>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<Edge>,
}

impl Flow {
    /// Returns the effective AI call limit for this flow.
    pub fn effective_max_ai_calls(&self) -> u32 {
        self.max_ai_calls.unwrap_or(DEFAULT_MAX_AI_CALLS)
    }

    /// Finds a node by its identifier.
    pub fn node(&self, id: &str) -> Option<&FlowNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

/// Who created the flow. Flows created via chat always arrive disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatedBy {
    User,
    Chat,
}

/// A single step placed on the flow canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub params: Map<String, Value>,
    #[serde(default)]
    pub position: Position,
    #[serde(default)]
    pub on_error: ErrorPolicy,
    #[serde(default)]
    pub retries: u8,
    #[serde(default)]
    pub keep: bool,
}

/// Canvas coordinates of a step card.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

/// How a step handles an item failure after retries are exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorPolicy {
    /// Stop the entire run immediately.
    #[default]
    Stop,
    /// Drop the failed item and continue with the remaining items.
    Continue,
    /// Route the failed item to the `"error"` output port and continue.
    Branch,
}

/// Directed connection from one step's output port to another step's input.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub output: String,
    pub to: String,
}

/// Kind of data carried by an [`Item`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Pdf,
    Note,
    Text,
}

impl ItemKind {
    /// All item kinds supported by the engine.
    pub const ALL: &'static [ItemKind] = &[ItemKind::Pdf, ItemKind::Note, ItemKind::Text];

    /// File-backed item kinds (`pdf` and `note`).
    pub const FILES: &'static [ItemKind] = &[ItemKind::Pdf, ItemKind::Note];

    /// Returns the lowercase wire name of this item kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            ItemKind::Pdf => "pdf",
            ItemKind::Note => "note",
            ItemKind::Text => "text",
        }
    }
}

/// A unit of data flowing along edges between steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub source: String,
}

impl Item {
    /// Creates a file-backed PDF item.
    pub fn pdf(file: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            file: Some(file.into()),
            kind: ItemKind::Pdf,
            text: None,
            source: source.into(),
        }
    }

    /// Creates a file-backed Markdown note item.
    pub fn note(
        file: impl Into<String>,
        text: Option<String>,
        source: impl Into<String>,
    ) -> Self {
        Self {
            file: Some(file.into()),
            kind: ItemKind::Note,
            text,
            source: source.into(),
        }
    }

    /// Creates a plain-text item.
    pub fn text(text: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            file: None,
            kind: ItemKind::Text,
            text: Some(text.into()),
            source: source.into(),
        }
    }

    /// Returns the file path if this item references a file.
    pub fn file_path(&self) -> Option<&Path> {
        self.file.as_deref().map(Path::new)
    }

    /// Returns a short display label for this item (file name if present, else source).
    pub fn display_name(&self) -> String {
        if let Some(ref f) = self.file {
            // Split on both `/` and `\` so Windows paths work cleanly on Linux too.
            let name = f.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(f);
            name.to_string()
        } else {
            self.source.clone()
        }
    }
}

/// Origin of a job or run request, used to prevent automation loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunOrigin {
    App,
    Cli,
    Chat,
    Automation,
}
