//! Run records, live events, pause contracts, and flow execution guards.
//!
//! Records keep per-step status, item names, short texts, and errors for the
//! last 20 runs so the UI can replay any past run on the canvas.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::catalogue::PasswordKind;
use crate::model::{
    CreatedBy, Flow, Item, ItemKind, RunOrigin, MAX_CONSECUTIVE_FAILURES, MAX_RUNS_PER_HOUR,
    MAX_RUN_HISTORY,
};

/// Maximum UTF-8 byte length kept for item text previews in run records.
pub const MAX_TEXT_PREVIEW_BYTES: usize = 240;

/// Compact, serializable summary of an [`Item`] stored in events and run records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemSummary {
    pub name: String,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_preview: Option<String>,
    pub source: String,
}

impl ItemSummary {
    /// Creates a bounded summary from an [`Item`].
    pub fn from_item(item: &Item) -> Self {
        Self {
            name: item.display_name(),
            kind: item.kind,
            file: item.file.clone(),
            text_preview: item
                .text
                .as_deref()
                .map(|t| truncate_utf8(t, MAX_TEXT_PREVIEW_BYTES)),
            source: item.source.clone(),
        }
    }
}

/// Overall lifecycle status of a flow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Paused,
    Succeeded,
    Failed,
    Cancelled,
    LimitReached,
    Interrupted,
}

impl RunStatus {
    /// Returns true if the run has not reached a final state.
    pub const fn is_active(self) -> bool {
        matches!(self, RunStatus::Running | RunStatus::Paused)
    }
}

/// Lifecycle status of one step within a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Waiting,
    Running,
    Done,
    Skipped,
    Failed,
    NeedsApproval,
    NeedsPassword,
    Cancelled,
}

/// Recorded execution details for a single step in a [`RunRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepRecord {
    pub node_id: String,
    pub status: StepStatus,
    #[serde(default)]
    pub inputs: Vec<ItemSummary>,
    #[serde(default)]
    pub outputs: BTreeMap<String, Vec<ItemSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_preview: Option<String>,
    #[serde(default)]
    pub error_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub retries_used: u32,
}

/// Persistent summary of one flow run (last 20 kept per flow).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub run_id: String,
    pub flow_id: String,
    pub origin: RunOrigin,
    pub status: RunStatus,
    pub started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    pub ai_calls: u32,
    #[serde(default)]
    pub steps: BTreeMap<String, StepRecord>,
    #[serde(default)]
    pub saved_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Live events emitted while a flow runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FlowEvent {
    RunStarted {
        run_id: String,
        flow_id: String,
        at_ms: u64,
    },
    StepWaiting {
        run_id: String,
        node_id: String,
    },
    StepRunning {
        run_id: String,
        node_id: String,
        done: usize,
        total: usize,
    },
    StepNeedsApproval {
        run_id: String,
        node_id: String,
        pause_id: String,
        message: String,
        items: Vec<ItemSummary>,
    },
    StepNeedsPassword {
        run_id: String,
        node_id: String,
        pause_id: String,
        password_kind: PasswordKind,
        file: Option<String>,
    },
    StepDone {
        run_id: String,
        node_id: String,
        inputs: Vec<ItemSummary>,
        outputs: BTreeMap<String, Vec<ItemSummary>>,
        error_count: usize,
        /// Results already copied to the output folder: file in the run folder -> its copy.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        saved: BTreeMap<String, String>,
    },
    StepSkipped {
        run_id: String,
        node_id: String,
    },
    StepFailed {
        run_id: String,
        node_id: String,
        error: String,
    },
    RunFinished {
        run_id: String,
        flow_id: String,
        status: RunStatus,
        at_ms: u64,
        saved_files: Vec<String>,
        error: Option<String>,
    },
}

/// Request sent outside the runner when a step pauses for user input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PauseRequest {
    Approval {
        pause_id: String,
        run_id: String,
        node_id: String,
        message: String,
        items: Vec<ItemSummary>,
    },
    Password {
        pause_id: String,
        run_id: String,
        node_id: String,
        password_kind: PasswordKind,
        file: Option<String>,
    },
}

impl PauseRequest {
    /// Returns the unique pause identifier for this request.
    pub fn pause_id(&self) -> &str {
        match self {
            PauseRequest::Approval { pause_id, .. } | PauseRequest::Password { pause_id, .. } => {
                pause_id
            }
        }
    }
}

/// Answer provided from outside to resume a paused flow step.
///
/// The `Debug` implementation redacts passwords so they never leak into logs.
#[derive(Clone, PartialEq, Eq)]
pub enum PauseAnswer {
    Approval(bool),
    /// `Some(password)` to continue, or `None` if the user declined/cancelled.
    Password(Option<String>),
}

impl fmt::Debug for PauseAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PauseAnswer::Approval(ok) => f.debug_tuple("Approval").field(ok).finish(),
            PauseAnswer::Password(Some(_)) => f.write_str("Password(Some(\"[REDACTED]\"))"),
            PauseAnswer::Password(None) => f.write_str("Password(None)"),
        }
    }
}

// ---------------------------------------------------------------------------
// Safety guards from section 7 (loop prevention, rate limit, history, chat)
// ---------------------------------------------------------------------------

/// Reason a flow run is refused by safety guards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum GuardError {
    #[error("automation-origin events cannot trigger flows")]
    AutomationLoop,
    #[error("hourly run limit reached ({limit} runs/hour)")]
    RateLimitExceeded { limit: usize },
}

/// Returns `true` if work from `origin` is allowed to fire a flow trigger or `workflow run`.
pub const fn origin_may_trigger(origin: RunOrigin) -> bool {
    !matches!(origin, RunOrigin::Automation)
}

/// Checks whether `origin` is allowed to trigger a flow, returning [`GuardError::AutomationLoop`]
/// if `origin == RunOrigin::Automation`.
pub fn check_origin(origin: RunOrigin) -> Result<(), GuardError> {
    if origin_may_trigger(origin) {
        Ok(())
    } else {
        Err(GuardError::AutomationLoop)
    }
}

/// Checks the 20-runs-per-hour rolling limit against recorded runs for one flow.
pub fn check_hourly_limit(history: &[RunRecord], now_ms: u64) -> Result<(), GuardError> {
    const ONE_HOUR_MS: u64 = 3_600_000;
    let cutoff = now_ms.saturating_sub(ONE_HOUR_MS);
    let recent = history
        .iter()
        .filter(|r| r.started_at_ms >= cutoff && r.started_at_ms <= now_ms)
        .count();
    if recent >= MAX_RUNS_PER_HOUR {
        Err(GuardError::RateLimitExceeded {
            limit: MAX_RUNS_PER_HOUR,
        })
    } else {
        Ok(())
    }
}

/// Counts trailing consecutive failed runs (newest last).
pub fn consecutive_failures(history: &[RunRecord]) -> usize {
    history
        .iter()
        .rev()
        .take_while(|r| matches!(r.status, RunStatus::Failed | RunStatus::LimitReached))
        .count()
}

/// Returns `true` when a flow should be automatically turned off after 3 failures in a row.
pub fn should_auto_disable(history: &[RunRecord]) -> bool {
    consecutive_failures(history) >= MAX_CONSECUTIVE_FAILURES
}

/// Appends `record` to a flow's history and retains only the latest [`MAX_RUN_HISTORY`] runs.
pub fn push_run_history(history: &mut Vec<RunRecord>, record: RunRecord) {
    history.push(record);
    if history.len() > MAX_RUN_HISTORY {
        let excess = history.len() - MAX_RUN_HISTORY;
        history.drain(0..excess);
    }
}

/// Marks any unfinished runs (left open when the app closed) as [`RunStatus::Interrupted`].
/// Returns the number of runs updated.
pub fn mark_interrupted_runs(history: &mut [RunRecord], at_ms: u64) -> usize {
    let mut updated = 0;
    for run in history.iter_mut() {
        if run.status.is_active() {
            run.status = RunStatus::Interrupted;
            run.finished_at_ms = Some(at_ms);
            for step in run.steps.values_mut() {
                if matches!(
                    step.status,
                    StepStatus::Running | StepStatus::NeedsApproval | StepStatus::NeedsPassword
                ) {
                    step.status = StepStatus::Cancelled;
                }
            }
            updated += 1;
        }
    }
    updated
}

/// Normalizes a flow created through Folio chat so it always arrives disabled.
pub fn prepare_chat_flow(flow: &mut Flow) {
    flow.created_by = CreatedBy::Chat;
    flow.enabled = false;
}

pub(crate) fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}
