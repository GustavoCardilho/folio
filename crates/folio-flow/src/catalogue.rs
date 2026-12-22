//! Step catalogue: single source of truth for every flow step's metadata,
//! parameters, defaults, limits, inputs, outputs, and connection rules.
//!
//! Serializable directly to JSON for both the desktop editor UI and
//! `folio-pdf workflow steps`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::{
    Edge, ErrorPolicy, Flow, FlowNode, ItemKind, ERROR_OUTPUT, MAIN_OUTPUT, MAX_AI_CHOICES,
    MIN_AI_CHOICES, UNKNOWN_OUTPUT,
};

/// Visual and functional group of a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepGroup {
    Trigger,
    Pdf,
    Ai,
    Logic,
    Output,
}

/// Whether a step processes incoming items one by one or as a single batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchMode {
    /// Entry-point trigger; does not take incoming edges.
    None,
    /// Invoked once for each incoming item.
    PerItem,
    /// Invoked once with all incoming items together.
    AllItems,
    /// Controlled by the step's `"mode"` param (`"each"` or `"all"`).
    Configurable,
}

/// Kind of password pause required by a step or requested at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasswordKind {
    /// Current password to open or unlock an encrypted PDF.
    Unlock,
    /// New password to encrypt a PDF (minimum 4 characters).
    Protect,
}

/// Input specification for a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputSpec {
    /// Item kinds this step accepts. Empty for triggers.
    pub accepts: &'static [ItemKind],
}

/// Output item types produced by an output port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "types", rename_all = "snake_case")]
pub enum OutputKind {
    /// Always produces these item kinds.
    Fixed(&'static [ItemKind]),
    /// Passes incoming item kinds through unchanged.
    PassThrough,
}

/// Description of one static output port on a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputSpec {
    pub id: &'static str,
    pub produces: OutputKind,
}

/// Output port schema for a step kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OutputSchema {
    Fixed {
        ports: &'static [OutputSpec],
    },
    DynamicChoices {
        param: &'static str,
        fallback_id: &'static str,
        produces: OutputKind,
    },
}

/// Concrete output port resolved for a specific [`FlowNode`] instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeOutputPort {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub is_error: bool,
    pub produces: Vec<ItemKind>,
}

/// Named choice item inside `ai.decide`'s `choices` parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceSpec {
    pub id: String,
    pub label: String,
}

/// Parameter value type used by validation and UI form generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    String,
    Multiline,
    Path,
    Filename,
    Subfolder,
    Integer,
    Number,
    Boolean,
    Enum,
    StringList,
    ChoiceList,
    PageRanges,
    Color,
    TimeHm,
}

/// Simple visibility condition for a parameter in forms and validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamCondition {
    pub param: &'static str,
    pub equals: &'static str,
}

/// Static default value for a parameter, serialized as its native JSON value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamDefault {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'static str),
    EmptyList,
}

impl ParamDefault {
    /// Converts this static default to a [`serde_json::Value`].
    pub fn to_json(self) -> Value {
        match self {
            ParamDefault::Null => Value::Null,
            ParamDefault::Bool(b) => Value::Bool(b),
            ParamDefault::Int(i) => json!(i),
            ParamDefault::Float(f) => json!(f),
            ParamDefault::Str(s) => Value::String(s.to_string()),
            ParamDefault::EmptyList => Value::Array(Vec::new()),
        }
    }
}

impl Serialize for ParamDefault {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_json().serialize(serializer)
    }
}

/// Specification of one parameter on a step.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamType,
    pub required: bool,
    pub default: ParamDefault,
    pub supports_templates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    pub enum_values: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<ParamCondition>,
}

fn slice_is_empty(slice: &&'static [&'static str]) -> bool {
    slice.is_empty()
}

/// Full catalogue entry for a step kind.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepSpec {
    pub kind: &'static str,
    pub group: StepGroup,
    pub batch_mode: BatchMode,
    pub is_ai: bool,
    pub can_pause: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_password: Option<PasswordKind>,
    pub input: InputSpec,
    pub outputs: OutputSchema,
    pub params: &'static [ParamSpec],
}

impl StepSpec {
    /// Returns true if this step is a trigger.
    pub const fn is_trigger(&self) -> bool {
        matches!(self.group, StepGroup::Trigger)
    }

    /// Finds a parameter spec by name.
    pub fn param(&self, name: &str) -> Option<&'static ParamSpec> {
        self.params.iter().find(|p| p.name == name)
    }

    /// Returns whether a concrete node instance runs in batch (all-items) mode.
    pub fn runs_as_batch(&self, node: &FlowNode) -> bool {
        match self.batch_mode {
            BatchMode::AllItems => true,
            BatchMode::Configurable => node
                .params
                .get("mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m == "all"),
            BatchMode::None | BatchMode::PerItem => false,
        }
    }

    /// Builds a default parameter object for a new node of this kind.
    pub fn default_params(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        for p in self.params {
            map.insert(p.name.to_string(), p.default.to_json());
        }
        map
    }
}

/// Tools recognized by `trigger.event`.
pub const EVENT_TOOLS: &[&str] = &[
    "convert",
    "merge",
    "split",
    "extract_pages",
    "rotate",
    "organize",
    "watermark",
    "number",
    "protect",
    "unlock",
];

const OUTCOMES: &[&str] = &["done", "failed"];
const SPLIT_MODES: &[&str] = &["every", "ranges", "each_page"];
const TURNS: &[&str] = &["right", "half", "left"];
const WATERMARK_MODES: &[&str] = &["text", "image"];
const WATERMARK_POSITIONS: &[&str] = &[
    "top-left",
    "top-center",
    "top-right",
    "middle-left",
    "center",
    "middle-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
    "tiled",
];
const WATERMARK_LAYERS: &[&str] = &["over", "under"];
const NUMBER_POSITIONS: &[&str] = &[
    "top-left",
    "top-center",
    "top-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
];
const AGENTS: &[&str] = &["default", "claude", "codex", "agy"];
const AI_MODES: &[&str] = &["each", "all"];
const IF_FIELDS: &[&str] = &["name", "type", "pages", "size", "text"];
const IF_OPS: &[&str] = &[
    "contains",
    "not_contains",
    "starts_with",
    "ends_with",
    "equals",
    "not_equals",
    "gt",
    "gte",
    "lt",
    "lte",
];
const NOTIFY_TONES: &[&str] = &["info", "success", "celebrate", "warning"];

const PDF_ONLY: &[ItemKind] = &[ItemKind::Pdf];
const NOTE_ONLY: &[ItemKind] = &[ItemKind::Note];
const TEXT_ONLY: &[ItemKind] = &[ItemKind::Text];
const EVENT_OUT: &[ItemKind] = &[ItemKind::Pdf, ItemKind::Note];

const OUT_MAIN_PDF: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::Fixed(PDF_ONLY),
}];
const OUT_MAIN_NOTE: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::Fixed(NOTE_ONLY),
}];
const OUT_MAIN_TEXT: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::Fixed(TEXT_ONLY),
}];
const OUT_MAIN_ANY: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::Fixed(ItemKind::ALL),
}];
const OUT_MAIN_EVENT: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::Fixed(EVENT_OUT),
}];
const OUT_MAIN_PASSTHROUGH: &[OutputSpec] = &[OutputSpec {
    id: MAIN_OUTPUT,
    produces: OutputKind::PassThrough,
}];
const OUT_IF: &[OutputSpec] = &[
    OutputSpec {
        id: "yes",
        produces: OutputKind::PassThrough,
    },
    OutputSpec {
        id: "no",
        produces: OutputKind::PassThrough,
    },
];
const OUT_APPROVAL: &[OutputSpec] = &[
    OutputSpec {
        id: "approved",
        produces: OutputKind::PassThrough,
    },
    OutputSpec {
        id: "rejected",
        produces: OutputKind::PassThrough,
    },
];

// --- Step parameter tables ---

const PARAMS_TRIGGER_EVENT: &[ParamSpec] = &[
    ParamSpec {
        name: "tools",
        kind: ParamType::StringList,
        required: false,
        default: ParamDefault::EmptyList,
        supports_templates: false,
        min: Some(0.0),
        max: Some(20.0),
        max_length: Some(32),
        enum_values: EVENT_TOOLS,
        visible_when: None,
    },
    ParamSpec {
        name: "outcome",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("done"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: OUTCOMES,
        visible_when: None,
    },
    ParamSpec {
        name: "nameContains",
        kind: ParamType::String,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(200),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_TRIGGER_FOLDER: &[ParamSpec] = &[ParamSpec {
    name: "path",
    kind: ParamType::Path,
    required: true,
    default: ParamDefault::Str(""),
    supports_templates: false,
    min: None,
    max: None,
    max_length: Some(512),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_TRIGGER_DAILY: &[ParamSpec] = &[ParamSpec {
    name: "at",
    kind: ParamType::TimeHm,
    required: true,
    default: ParamDefault::Str("09:00"),
    supports_templates: false,
    min: None,
    max: None,
    max_length: Some(5),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_PDF_CONVERT: &[ParamSpec] = &[
    ParamSpec {
        name: "includeFigures",
        kind: ParamType::Boolean,
        required: false,
        default: ParamDefault::Bool(true),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "keepAlignment",
        kind: ParamType::Boolean,
        required: false,
        default: ParamDefault::Bool(false),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_PDF_MERGE: &[ParamSpec] = &[ParamSpec {
    name: "filename",
    kind: ParamType::Filename,
    required: false,
    default: ParamDefault::Str("mesclado.pdf"),
    supports_templates: true,
    min: None,
    max: None,
    max_length: Some(180),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_PDF_SPLIT: &[ParamSpec] = &[
    ParamSpec {
        name: "mode",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("every"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: SPLIT_MODES,
        visible_when: None,
    },
    ParamSpec {
        name: "every",
        kind: ParamType::Integer,
        required: false,
        default: ParamDefault::Int(10),
        supports_templates: false,
        min: Some(1.0),
        max: Some(1000.0),
        max_length: None,
        enum_values: &[],
        visible_when: Some(ParamCondition {
            param: "mode",
            equals: "every",
        }),
    },
    ParamSpec {
        name: "ranges",
        kind: ParamType::PageRanges,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: Some(ParamCondition {
            param: "mode",
            equals: "ranges",
        }),
    },
];

const PARAMS_PDF_EXTRACT_PAGES: &[ParamSpec] = &[ParamSpec {
    name: "ranges",
    kind: ParamType::PageRanges,
    required: true,
    default: ParamDefault::Str("1"),
    supports_templates: false,
    min: None,
    max: None,
    max_length: Some(500),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_PDF_ROTATE: &[ParamSpec] = &[
    ParamSpec {
        name: "turn",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("right"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: TURNS,
        visible_when: None,
    },
    ParamSpec {
        name: "pages",
        kind: ParamType::PageRanges,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_PDF_WATERMARK: &[ParamSpec] = &[
    ParamSpec {
        name: "mode",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("text"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: WATERMARK_MODES,
        visible_when: None,
    },
    ParamSpec {
        name: "text",
        kind: ParamType::String,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(200),
        enum_values: &[],
        visible_when: Some(ParamCondition {
            param: "mode",
            equals: "text",
        }),
    },
    ParamSpec {
        name: "image",
        kind: ParamType::Path,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(512),
        enum_values: &[],
        visible_when: Some(ParamCondition {
            param: "mode",
            equals: "image",
        }),
    },
    ParamSpec {
        name: "position",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("center"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: WATERMARK_POSITIONS,
        visible_when: None,
    },
    ParamSpec {
        name: "opacity",
        kind: ParamType::Number,
        required: false,
        default: ParamDefault::Float(0.25),
        supports_templates: false,
        min: Some(0.05),
        max: Some(1.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "angle",
        kind: ParamType::Number,
        required: false,
        default: ParamDefault::Float(-45.0),
        supports_templates: false,
        min: Some(-180.0),
        max: Some(180.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "size",
        kind: ParamType::Number,
        required: false,
        default: ParamDefault::Float(48.0),
        supports_templates: false,
        min: Some(6.0),
        max: Some(200.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "color",
        kind: ParamType::Color,
        required: false,
        default: ParamDefault::Str("#888888"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(7),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "layer",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("over"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: WATERMARK_LAYERS,
        visible_when: None,
    },
    ParamSpec {
        name: "pages",
        kind: ParamType::PageRanges,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_PDF_NUMBER_PAGES: &[ParamSpec] = &[
    ParamSpec {
        name: "position",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("bottom-right"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: NUMBER_POSITIONS,
        visible_when: None,
    },
    ParamSpec {
        name: "format",
        kind: ParamType::String,
        required: false,
        default: ParamDefault::Str("{n} de {total}"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(100),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "startAt",
        kind: ParamType::Integer,
        required: false,
        default: ParamDefault::Int(1),
        supports_templates: false,
        min: Some(1.0),
        max: Some(100_000.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "pages",
        kind: ParamType::PageRanges,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "size",
        kind: ParamType::Number,
        required: false,
        default: ParamDefault::Float(10.0),
        supports_templates: false,
        min: Some(6.0),
        max: Some(72.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "margin",
        kind: ParamType::Number,
        required: false,
        default: ParamDefault::Float(24.0),
        supports_templates: false,
        min: Some(4.0),
        max: Some(200.0),
        max_length: None,
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "color",
        kind: ParamType::Color,
        required: false,
        default: ParamDefault::Str("#444444"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(7),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_PDF_EXTRACT_TEXT: &[ParamSpec] = &[ParamSpec {
    name: "pages",
    kind: ParamType::PageRanges,
    required: false,
    default: ParamDefault::Str(""),
    supports_templates: false,
    min: None,
    max: None,
    max_length: Some(500),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_AI_ASK: &[ParamSpec] = &[
    ParamSpec {
        name: "instruction",
        kind: ParamType::Multiline,
        required: true,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(10_000),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "agent",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("default"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: AGENTS,
        visible_when: None,
    },
    ParamSpec {
        name: "mode",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("each"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: AI_MODES,
        visible_when: None,
    },
];

const PARAMS_AI_DECIDE: &[ParamSpec] = &[
    ParamSpec {
        name: "question",
        kind: ParamType::Multiline,
        required: true,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(4_000),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "choices",
        kind: ParamType::ChoiceList,
        required: true,
        default: ParamDefault::EmptyList,
        supports_templates: false,
        min: Some(MIN_AI_CHOICES as f64),
        max: Some(MAX_AI_CHOICES as f64),
        max_length: Some(80),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "agent",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("default"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: AGENTS,
        visible_when: None,
    },
];

const PARAMS_LOGIC_IF: &[ParamSpec] = &[
    ParamSpec {
        name: "field",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("name"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: IF_FIELDS,
        visible_when: None,
    },
    ParamSpec {
        name: "op",
        kind: ParamType::Enum,
        required: true,
        default: ParamDefault::Str("contains"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: IF_OPS,
        visible_when: None,
    },
    ParamSpec {
        name: "value",
        kind: ParamType::String,
        required: true,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_LOGIC_APPROVAL: &[ParamSpec] = &[ParamSpec {
    name: "message",
    kind: ParamType::Multiline,
    required: false,
    default: ParamDefault::Str(""),
    supports_templates: true,
    min: None,
    max: None,
    max_length: Some(500),
    enum_values: &[],
    visible_when: None,
}];

const PARAMS_OUTPUT_SAVE_COPY: &[ParamSpec] = &[
    ParamSpec {
        name: "folder",
        kind: ParamType::Path,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(512),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "subfolder",
        kind: ParamType::Subfolder,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(200),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "filename",
        kind: ParamType::Filename,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(180),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_OUTPUT_SAVE_NOTE: &[ParamSpec] = &[
    ParamSpec {
        name: "title",
        kind: ParamType::Filename,
        required: true,
        default: ParamDefault::Str("{{file.stem}}"),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(180),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "folder",
        kind: ParamType::Path,
        required: false,
        default: ParamDefault::Str(""),
        supports_templates: false,
        min: None,
        max: None,
        max_length: Some(512),
        enum_values: &[],
        visible_when: None,
    },
];

const PARAMS_OUTPUT_NOTIFY: &[ParamSpec] = &[
    ParamSpec {
        name: "message",
        kind: ParamType::String,
        required: true,
        default: ParamDefault::Str(""),
        supports_templates: true,
        min: None,
        max: None,
        max_length: Some(500),
        enum_values: &[],
        visible_when: None,
    },
    ParamSpec {
        name: "tone",
        kind: ParamType::Enum,
        required: false,
        default: ParamDefault::Str("success"),
        supports_templates: false,
        min: None,
        max: None,
        max_length: None,
        enum_values: NOTIFY_TONES,
        visible_when: None,
    },
];

const PARAMS_OUTPUT_OPEN_PANEL: &[ParamSpec] = &[ParamSpec {
    name: "page",
    kind: ParamType::Integer,
    required: false,
    default: ParamDefault::Null,
    supports_templates: false,
    min: Some(1.0),
    max: Some(100_000.0),
    max_length: None,
    enum_values: &[],
    visible_when: None,
}];

// --- Complete catalogue (23 steps) ---

static CATALOGUE: &[StepSpec] = &[
    // Triggers (Quando)
    StepSpec {
        kind: "trigger.event",
        group: StepGroup::Trigger,
        batch_mode: BatchMode::None,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: &[] },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_EVENT,
        },
        params: PARAMS_TRIGGER_EVENT,
    },
    StepSpec {
        kind: "trigger.folder",
        group: StepGroup::Trigger,
        batch_mode: BatchMode::None,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: &[] },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_TRIGGER_FOLDER,
    },
    StepSpec {
        kind: "trigger.daily",
        group: StepGroup::Trigger,
        batch_mode: BatchMode::None,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: &[] },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_ANY,
        },
        params: PARAMS_TRIGGER_DAILY,
    },
    StepSpec {
        kind: "trigger.manual",
        group: StepGroup::Trigger,
        batch_mode: BatchMode::None,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: &[] },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_ANY,
        },
        params: &[],
    },
    // PDF steps
    StepSpec {
        kind: "pdf.convert",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_NOTE,
        },
        params: PARAMS_PDF_CONVERT,
    },
    StepSpec {
        kind: "pdf.merge",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::AllItems,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_MERGE,
    },
    StepSpec {
        kind: "pdf.split",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_SPLIT,
    },
    StepSpec {
        kind: "pdf.extract_pages",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_EXTRACT_PAGES,
    },
    StepSpec {
        kind: "pdf.rotate",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_ROTATE,
    },
    StepSpec {
        kind: "pdf.watermark",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_WATERMARK,
    },
    StepSpec {
        kind: "pdf.number_pages",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: PARAMS_PDF_NUMBER_PAGES,
    },
    StepSpec {
        kind: "pdf.protect",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: true,
        requires_password: Some(PasswordKind::Protect),
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: &[],
    },
    StepSpec {
        kind: "pdf.unlock",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: true,
        requires_password: Some(PasswordKind::Unlock),
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PDF,
        },
        params: &[],
    },
    StepSpec {
        kind: "pdf.extract_text",
        group: StepGroup::Pdf,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec { accepts: PDF_ONLY },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_TEXT,
        },
        params: PARAMS_PDF_EXTRACT_TEXT,
    },
    // AI steps (IA)
    StepSpec {
        kind: "ai.ask",
        group: StepGroup::Ai,
        batch_mode: BatchMode::Configurable,
        is_ai: true,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_ANY,
        },
        params: PARAMS_AI_ASK,
    },
    StepSpec {
        kind: "ai.decide",
        group: StepGroup::Ai,
        batch_mode: BatchMode::PerItem,
        is_ai: true,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::DynamicChoices {
            param: "choices",
            fallback_id: UNKNOWN_OUTPUT,
            produces: OutputKind::PassThrough,
        },
        params: PARAMS_AI_DECIDE,
    },
    // Logic steps (Lógica)
    StepSpec {
        kind: "logic.if",
        group: StepGroup::Logic,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed { ports: OUT_IF },
        params: PARAMS_LOGIC_IF,
    },
    StepSpec {
        kind: "logic.merge_all",
        group: StepGroup::Logic,
        batch_mode: BatchMode::AllItems,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PASSTHROUGH,
        },
        params: &[],
    },
    StepSpec {
        kind: "logic.approval",
        group: StepGroup::Logic,
        batch_mode: BatchMode::AllItems,
        is_ai: false,
        can_pause: true,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_APPROVAL,
        },
        params: PARAMS_LOGIC_APPROVAL,
    },
    // Output steps (Saída)
    StepSpec {
        kind: "output.save_copy",
        group: StepGroup::Output,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::FILES,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PASSTHROUGH,
        },
        params: PARAMS_OUTPUT_SAVE_COPY,
    },
    StepSpec {
        kind: "output.save_note",
        group: StepGroup::Output,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_NOTE,
        },
        params: PARAMS_OUTPUT_SAVE_NOTE,
    },
    StepSpec {
        kind: "output.notify",
        group: StepGroup::Output,
        batch_mode: BatchMode::AllItems,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::ALL,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PASSTHROUGH,
        },
        params: PARAMS_OUTPUT_NOTIFY,
    },
    StepSpec {
        kind: "output.open_panel",
        group: StepGroup::Output,
        batch_mode: BatchMode::PerItem,
        is_ai: false,
        can_pause: false,
        requires_password: None,
        input: InputSpec {
            accepts: ItemKind::FILES,
        },
        outputs: OutputSchema::Fixed {
            ports: OUT_MAIN_PASSTHROUGH,
        },
        params: PARAMS_OUTPUT_OPEN_PANEL,
    },
];

/// Returns the complete step catalogue.
pub fn catalogue() -> &'static [StepSpec] {
    CATALOGUE
}

/// Looks up a step specification by its `kind` identifier.
pub fn step_spec(kind: &str) -> Option<&'static StepSpec> {
    CATALOGUE.iter().find(|s| s.kind == kind)
}

/// Extracts parsed `choices` from an `ai.decide` node, returning `None` if malformed.
pub fn parse_node_choices(node: &FlowNode) -> Option<Vec<ChoiceSpec>> {
    let arr = node.params.get("choices")?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let obj = entry.as_object()?;
        let id = obj.get("id")?.as_str()?.to_string();
        let label = obj.get("label")?.as_str()?.to_string();
        out.push(ChoiceSpec { id, label });
    }
    Some(out)
}

/// Computes the concrete output ports of a node instance, given its inferred input item kinds.
pub fn node_outputs(node: &FlowNode, incoming_kinds: &[ItemKind]) -> Vec<NodeOutputPort> {
    let Some(spec) = step_spec(&node.kind) else {
        return Vec::new();
    };

    let passthrough = if incoming_kinds.is_empty() {
        ItemKind::ALL.to_vec()
    } else {
        incoming_kinds.to_vec()
    };

    let mut ports = match spec.outputs {
        OutputSchema::Fixed { ports } => ports
            .iter()
            .map(|p| {
                let produces = match p.produces {
                    OutputKind::Fixed(types) => types.to_vec(),
                    OutputKind::PassThrough => narrow_if_output(node, p.id, &passthrough),
                };
                NodeOutputPort {
                    id: p.id.to_string(),
                    label: None,
                    is_error: false,
                    produces,
                }
            })
            .collect(),
        OutputSchema::DynamicChoices {
            fallback_id,
            produces,
            ..
        } => {
            let kinds = match produces {
                OutputKind::Fixed(types) => types.to_vec(),
                OutputKind::PassThrough => passthrough.clone(),
            };
            let mut result = Vec::new();
            if let Some(choices) = parse_node_choices(node) {
                for choice in choices {
                    result.push(NodeOutputPort {
                        id: choice.id,
                        label: Some(choice.label),
                        is_error: false,
                        produces: kinds.clone(),
                    });
                }
            }
            result.push(NodeOutputPort {
                id: fallback_id.to_string(),
                label: None,
                is_error: false,
                produces: kinds,
            });
            result
        }
    };

    if !spec.is_trigger() && node.on_error == ErrorPolicy::Branch {
        ports.push(NodeOutputPort {
            id: ERROR_OUTPUT.to_string(),
            label: None,
            is_error: true,
            produces: passthrough,
        });
    }

    ports
}

/// Narrow pass-through output item kinds for `logic.if` when checking `field == "type"`.
fn narrow_if_output(node: &FlowNode, port_id: &str, incoming: &[ItemKind]) -> Vec<ItemKind> {
    if node.kind != "logic.if" {
        return incoming.to_vec();
    }
    let field = node.params.get("field").and_then(Value::as_str);
    let op = node.params.get("op").and_then(Value::as_str);
    let value = node.params.get("value").and_then(Value::as_str);

    if field != Some("type") {
        return incoming.to_vec();
    }
    let target = match value {
        Some("pdf") => ItemKind::Pdf,
        Some("note") => ItemKind::Note,
        Some("text") => ItemKind::Text,
        _ => return incoming.to_vec(),
    };

    let want_match = match (op, port_id) {
        (Some("equals"), "yes") | (Some("not_equals"), "no") => true,
        (Some("equals"), "no") | (Some("not_equals"), "yes") => false,
        _ => return incoming.to_vec(),
    };

    let filtered: Vec<ItemKind> = incoming
        .iter()
        .copied()
        .filter(|k| (*k == target) == want_match)
        .collect();

    if filtered.is_empty() {
        incoming.to_vec()
    } else {
        filtered
    }
}

/// Infers the possible input item kinds for every node in a flow using a fixed-point pass.
pub(crate) fn infer_input_kinds(flow: &Flow) -> HashMap<String, Vec<ItemKind>> {
    let nodes: HashMap<&str, &FlowNode> = flow.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut incoming: HashMap<String, BTreeSet<ItemKind>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), BTreeSet::new()))
        .collect();

    // Fixed-point propagation bounded by node count so cycles never loop forever.
    let max_rounds = flow.nodes.len().saturating_add(1);
    for _ in 0..max_rounds {
        let mut changed = false;
        for edge in &flow.edges {
            let Some(src_node) = nodes.get(edge.from.as_str()) else {
                continue;
            };
            let src_in: Vec<ItemKind> = incoming
                .get(&edge.from)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default();
            let ports = node_outputs(src_node, &src_in);
            let Some(port) = ports.iter().find(|p| p.id == edge.output) else {
                continue;
            };
            if let Some(target_set) = incoming.get_mut(&edge.to) {
                for &kind in &port.produces {
                    if target_set.insert(kind) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    incoming
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect()
}

/// Reason a proposed connection between two steps is rejected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ConnectionError {
    #[error("source step not found: {id}")]
    MissingSource { id: String },
    #[error("target step not found: {id}")]
    MissingTarget { id: String },
    #[error("unknown step kind: {kind}")]
    UnknownStepKind { kind: String },
    #[error("cannot connect a step to itself")]
    SelfLoop,
    #[error("cannot connect into a trigger step")]
    TargetIsTrigger,
    #[error("unknown output port '{output}' on step '{from}'")]
    UnknownOutput { from: String, output: String },
    #[error("connection already exists")]
    DuplicateEdge,
    #[error("connection would create a cycle")]
    WouldCreateCycle,
    #[error("incompatible item types")]
    IncompatibleTypes {
        produced: Vec<ItemKind>,
        accepted: Vec<ItemKind>,
    },
}

/// Checks whether adding an edge `(from, output) -> to` to `flow` is valid.
pub fn can_connect(
    flow: &Flow,
    from: &str,
    output: &str,
    to: &str,
) -> Result<(), ConnectionError> {
    let src = flow
        .node(from)
        .ok_or_else(|| ConnectionError::MissingSource {
            id: from.to_string(),
        })?;
    let dst = flow
        .node(to)
        .ok_or_else(|| ConnectionError::MissingTarget { id: to.to_string() })?;

    if from == to {
        return Err(ConnectionError::SelfLoop);
    }

    let _src_spec = step_spec(&src.kind).ok_or_else(|| ConnectionError::UnknownStepKind {
        kind: src.kind.clone(),
    })?;
    let dst_spec = step_spec(&dst.kind).ok_or_else(|| ConnectionError::UnknownStepKind {
        kind: dst.kind.clone(),
    })?;

    if dst_spec.is_trigger() {
        return Err(ConnectionError::TargetIsTrigger);
    }

    if flow
        .edges
        .iter()
        .any(|e| e.from == from && e.output == output && e.to == to)
    {
        return Err(ConnectionError::DuplicateEdge);
    }

    let inferred = infer_input_kinds(flow);
    let src_in = inferred.get(from).map(Vec::as_slice).unwrap_or(&[]);
    let ports = node_outputs(src, src_in);
    let port = ports
        .iter()
        .find(|p| p.id == output)
        .ok_or_else(|| ConnectionError::UnknownOutput {
            from: from.to_string(),
            output: output.to_string(),
        })?;

    let compatible = port
        .produces
        .iter()
        .any(|k| dst_spec.input.accepts.contains(k));
    if !compatible {
        return Err(ConnectionError::IncompatibleTypes {
            produced: port.produces.clone(),
            accepted: dst_spec.input.accepts.to_vec(),
        });
    }

    if would_create_cycle(&flow.edges, from, to) {
        return Err(ConnectionError::WouldCreateCycle);
    }

    Ok(())
}

/// Returns every non-trigger step kind that can connect after `(from, output)`.
/// Used by the editor's "+" menu on each output port.
pub fn compatible_next_steps(flow: &Flow, from: &str, output: &str) -> Vec<&'static StepSpec> {
    let Some(src) = flow.node(from) else {
        return Vec::new();
    };
    let inferred = infer_input_kinds(flow);
    let src_in = inferred.get(from).map(Vec::as_slice).unwrap_or(&[]);
    let ports = node_outputs(src, src_in);
    let Some(port) = ports.iter().find(|p| p.id == output) else {
        return Vec::new();
    };

    CATALOGUE
        .iter()
        .filter(|spec| {
            !spec.is_trigger()
                && port
                    .produces
                    .iter()
                    .any(|k| spec.input.accepts.contains(k))
        })
        .collect()
}

/// Returns true if adding `from -> to` would form a cycle (i.e. `from` is reachable from `to`).
fn would_create_cycle(edges: &[Edge], from: &str, to: &str) -> bool {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(to);
    visited.insert(to);
    while let Some(cur) = queue.pop_front() {
        if cur == from {
            return true;
        }
        for edge in edges {
            if edge.from == cur && visited.insert(edge.to.as_str()) {
                queue.push_back(edge.to.as_str());
            }
        }
    }
    false
}
