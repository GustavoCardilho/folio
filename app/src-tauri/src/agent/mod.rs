//! Headless AI agent backend for Folio chat and automations.
//!
//! Spawns one turn per child process (`claude`, `codex`, or `agy acp`), keeps
//! the Folio skill and agent instruction files up to date in the agent
//! workspace, enforces strict tool limits, streams normalized `AgentEvent`s,
//! and terminates process trees on stop or app exit.

pub mod codex_rules;
pub mod detect;
pub mod mapping;
pub mod policy;
pub mod process;
pub mod run;
pub mod scope;
pub mod workspace;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use detect::{AgentDetector, AgentId, AgentInfo, AgentState};
pub use mapping::{AgentErrorCode, AgentEvent, AgentEventKind, ToolStatus, AGENT_EVENT};
pub use process::AgentOrigin;
pub use run::{AgentContext, AgentSendRequest, OpenDocumentContext, TriggerContext, TurnCancel};
pub use workspace::EMBEDDED_SKILL;

use run::run_turn;

/// Default maximum runtime for an automation run (10 minutes).
pub const DEFAULT_AUTOMATION_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRunRequest {
    pub run_id: String,
    pub agent: AgentId,
    pub instruction: String,
    pub context: TriggerContext,
    pub model: Option<String>,
    /// Maximum runtime (`None` uses [`DEFAULT_AUTOMATION_TIMEOUT`]).
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunResult {
    pub text: String,
    pub session_id: Option<String>,
    /// A refused tool ended the run without an answer.
    pub denied: bool,
    pub error_code: Option<AgentErrorCode>,
    pub error_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunError {
    pub code: AgentErrorCode,
    pub detail: String,
    pub text: String,
    pub session_id: Option<String>,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl std::fmt::Display for AgentRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.detail)
    }
}

impl std::error::Error for AgentRunError {}

struct ActiveTurn {
    turn: u64,
    cancel: Arc<TurnCancel>,
}

/// The app keeps one, shared by chats and automations, so that an agent found
/// to ignore its limits in one is not run by the other.
///
/// Coordinates agent discovery, workspace preparation, active turns, and
/// graceful shutdown on app exit.
pub struct AgentManager {
    detector: Arc<AgentDetector>,
    active: Arc<Mutex<HashMap<String, ActiveTurn>>>,
    turns: Mutex<HashMap<String, u64>>,
    workspace_override: Option<PathBuf>,
    live_dir_override: Option<PathBuf>,
    cli_bin_override: Option<PathBuf>,
    agent_bin_overrides: HashMap<AgentId, PathBuf>,
}

impl Default for AgentManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentManager {
    pub fn new() -> Self {
        Self {
            detector: Arc::new(AgentDetector::new()),
            active: Arc::new(Mutex::new(HashMap::new())),
            turns: Mutex::new(HashMap::new()),
            workspace_override: None,
            live_dir_override: None,
            cli_bin_override: None,
            agent_bin_overrides: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_overrides(
        workspace_dir: PathBuf,
        live_dir: Option<PathBuf>,
        cli_bin: Option<PathBuf>,
        agent_bins: HashMap<AgentId, PathBuf>,
    ) -> Self {
        Self {
            detector: Arc::new(AgentDetector::new()),
            active: Arc::new(Mutex::new(HashMap::new())),
            turns: Mutex::new(HashMap::new()),
            workspace_override: Some(workspace_dir),
            live_dir_override: live_dir,
            cli_bin_override: cli_bin,
            agent_bin_overrides: agent_bins,
        }
    }

    /// Detect available agents, using cached results unless `refresh` is true.
    pub async fn list(&self, refresh: bool) -> Vec<AgentInfo> {
        self.detector.list(refresh).await
    }

    /// Start one streaming turn for `request.chat_id`, returning the turn
    /// number immediately while events stream through `emit`.
    pub fn send<F>(&self, request: AgentSendRequest, emit: F) -> Result<u64, String>
    where
        F: Fn(AgentEvent) + Send + Sync + 'static,
    {
        let turn = self.next_turn(&request.chat_id);
        let cancel = TurnCancel::new();

        // Cancel any previous turn still running for the same chat.
        {
            let mut active = self
                .active
                .lock()
                .map_err(|_| "agent state poisoned".to_string())?;
            if let Some(prev) = active.insert(
                request.chat_id.clone(),
                ActiveTurn {
                    turn,
                    cancel: Arc::clone(&cancel),
                },
            ) {
                prev.cancel.cancel();
            }
        }

        let workspace_root = self.resolve_workspace_dir()?;
        let live_dir = self.resolve_live_dir();
        let cli_override = self.cli_bin_override.clone();
        let binary = self.resolve_binary(request.agent);
        let active_map = Arc::clone(&self.active);
        let detector = Arc::clone(&self.detector);

        // Not `tokio::spawn`: the caller may be in no runtime (see the tests).
        tauri::async_runtime::spawn(async move {
            let emit = Arc::new(emit);
            if let Some(reason) = detector.blocked(request.agent) {
                emit(AgentEvent::error(&request.chat_id, turn, AgentErrorCode::Failed, reason));
                remove_active(&active_map, &request.chat_id, turn);
                return;
            }
            let Some(binary) = binary else {
                emit(AgentEvent::error(
                    &request.chat_id,
                    turn,
                    AgentErrorCode::NotInstalled,
                    format!("{} is not installed", request.agent.display_name()),
                ));
                remove_active(&active_map, &request.chat_id, turn);
                return;
            };

            let prepared = match workspace::prepare(
                &workspace_root,
                EMBEDDED_SKILL,
                cli_override.as_deref(),
            ) {
                Ok(ws) => ws,
                Err(err) => {
                    emit(AgentEvent::error(
                        &request.chat_id,
                        turn,
                        AgentErrorCode::Failed,
                        format!("failed to prepare agent workspace: {err:#}"),
                    ));
                    remove_active(&active_map, &request.chat_id, turn);
                    return;
                }
            };

            let outcome = run_turn(
                &binary,
                &request,
                turn,
                &prepared,
                live_dir.as_deref(),
                AgentOrigin::Chat,
                cancel,
                emit.as_ref(),
            )
            .await;
            if let Some(reason) = &outcome.unsupported {
                detector.block(request.agent, reason);
            }

            remove_active(&active_map, &request.chat_id, turn);
        });

        Ok(turn)
    }

    /// Stop the active turn for `chat_id`, killing its process tree.
    pub fn stop(&self, chat_id: &str) -> bool {
        let Ok(mut active) = self.active.lock() else {
            return false;
        };
        if let Some(entry) = active.remove(chat_id) {
            entry.cancel.cancel();
            true
        } else {
            false
        }
    }

    /// Stop every running agent turn (called on app exit and `Drop`).
    pub fn stop_all(&self) {
        if let Ok(mut active) = self.active.lock() {
            for (_, entry) in active.drain() {
                entry.cancel.cancel();
            }
        }
    }

    /// Run an automation trigger to completion (`FOLIO_ORIGIN=automation`),
    /// passing trigger context (`tool`, `outcome`, `files`), respecting
    /// cancellation and a time limit (default 10 minutes), and returning final
    /// text, session id (to continue in chat), and error code.
    pub async fn run_automation(
        &self,
        request: AutomationRunRequest,
        cancel: Option<Arc<TurnCancel>>,
    ) -> Result<AgentRunResult, AgentRunError> {
        let timeout = request.timeout.unwrap_or(DEFAULT_AUTOMATION_TIMEOUT);
        let send_req = AgentSendRequest {
            chat_id: request.run_id,
            agent: request.agent,
            text: request.instruction,
            context: AgentContext {
                open_document: None,
                current_tool: None,
                destination: request.context.destination.clone(),
                trigger: Some(request.context),
            },
            attachments: Vec::new(),
            session_id: None,
            model: request.model,
        };
        self.run_prompt_with_options(send_req, cancel, timeout).await
    }

    /// Run a single prompt to completion (`FOLIO_ORIGIN=automation`) with a
    /// 10-minute default timeout and return final text and session id.
    pub async fn run_prompt(
        &self,
        request: AgentSendRequest,
    ) -> Result<AgentRunResult, AgentRunError> {
        self.run_prompt_with_options(request, None, DEFAULT_AUTOMATION_TIMEOUT)
            .await
    }

    /// Run a single prompt to completion (`FOLIO_ORIGIN=automation`) with
    /// explicit cancellation and timeout.
    pub async fn run_prompt_with_options(
        &self,
        request: AgentSendRequest,
        cancel: Option<Arc<TurnCancel>>,
        timeout: Duration,
    ) -> Result<AgentRunResult, AgentRunError> {
        if let Some(detail) = self.detector.blocked(request.agent) {
            return Err(AgentRunError {
                code: AgentErrorCode::Failed,
                detail,
                text: String::new(),
                session_id: None,
                timed_out: false,
                cancelled: false,
            });
        }
        let binary = self.resolve_binary(request.agent).ok_or_else(|| AgentRunError {
            code: AgentErrorCode::NotInstalled,
            detail: format!("{} is not installed", request.agent.display_name()),
            text: String::new(),
            session_id: None,
            timed_out: false,
            cancelled: false,
        })?;

        let workspace_root = self.resolve_workspace_dir().map_err(|detail| AgentRunError {
            code: AgentErrorCode::Failed,
            detail,
            text: String::new(),
            session_id: None,
            timed_out: false,
            cancelled: false,
        })?;
        let live_dir = self.resolve_live_dir();
        let prepared = workspace::prepare(
            &workspace_root,
            EMBEDDED_SKILL,
            self.cli_bin_override.as_deref(),
        )
        .map_err(|err| AgentRunError {
            code: AgentErrorCode::Failed,
            detail: format!("failed to prepare agent workspace: {err:#}"),
            text: String::new(),
            session_id: None,
            timed_out: false,
            cancelled: false,
        })?;

        let turn = self.next_turn(&request.chat_id);
        let cancel = cancel.unwrap_or_else(TurnCancel::new);
        {
            if let Ok(mut active) = self.active.lock() {
                if let Some(prev) = active.insert(
                    request.chat_id.clone(),
                    ActiveTurn {
                        turn,
                        cancel: Arc::clone(&cancel),
                    },
                ) {
                    prev.cancel.cancel();
                }
            }
        }

        // Watchdog timer: cancels the turn and kills its process tree on timeout.
        let timed_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let timer_flag = Arc::clone(&timed_out);
        let timer_cancel = Arc::clone(&cancel);
        let timer = tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            timer_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            timer_cancel.cancel();
        });

        let outcome = run_turn(
            &binary,
            &request,
            turn,
            &prepared,
            live_dir.as_deref(),
            AgentOrigin::Automation,
            cancel,
            &|_| {},
        )
        .await;

        timer.abort();
        if let Some(reason) = &outcome.unsupported {
            self.detector.block(request.agent, reason);
        }
        remove_active(&self.active, &request.chat_id, turn);

        if timed_out.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AgentRunError {
                code: AgentErrorCode::Failed,
                detail: format!("automation run timed out after {}s", timeout.as_secs()),
                text: outcome.text,
                session_id: outcome.session_id,
                timed_out: true,
                cancelled: false,
            });
        }
        if let Some((code, detail)) = outcome.error {
            return Err(AgentRunError {
                code,
                detail,
                text: outcome.text,
                session_id: outcome.session_id,
                timed_out: false,
                cancelled: false,
            });
        }
        if outcome.cancelled {
            return Err(AgentRunError {
                code: AgentErrorCode::Failed,
                detail: "agent turn cancelled".to_string(),
                text: outcome.text,
                session_id: outcome.session_id,
                timed_out: false,
                cancelled: true,
            });
        }

        Ok(AgentRunResult {
            text: outcome.text,
            session_id: outcome.session_id,
            denied: outcome.denied,
            error_code: None,
            error_detail: None,
        })
    }

    /// Convenience wrapper for automations that only need the final response text.
    pub async fn run_to_completion(&self, request: AgentSendRequest) -> Result<String, AgentRunError> {
        self.run_prompt(request).await.map(|r| r.text)
    }

    fn next_turn(&self, chat_id: &str) -> u64 {
        let Ok(mut map) = self.turns.lock() else {
            return 1;
        };
        let entry = map.entry(chat_id.to_string()).or_insert(0);
        *entry += 1;
        *entry
    }

    fn resolve_workspace_dir(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.workspace_override {
            return Ok(dir.clone());
        }
        workspace::default_workspace_dir()
            .ok_or_else(|| "could not determine agent workspace directory".to_string())
    }

    fn resolve_live_dir(&self) -> Option<PathBuf> {
        self.live_dir_override
            .clone()
            .or_else(folio_cli::live::live_dir)
    }

    fn resolve_binary(&self, agent: AgentId) -> Option<PathBuf> {
        if let Some(path) = self.agent_bin_overrides.get(&agent) {
            return Some(path.clone());
        }
        self.detector.resolve_binary(agent)
    }
}

impl Drop for AgentManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn remove_active(active: &Mutex<HashMap<String, ActiveTurn>>, chat_id: &str, turn: u64) {
    if let Ok(mut map) = active.lock() {
        if map.get(chat_id).is_some_and(|e| e.turn == turn) {
            map.remove(chat_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[cfg(unix)]
    #[tokio::test]
    async fn manager_send_stop_and_run_to_completion() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let fake_codex = dir.path().join("fake-codex");
        std::fs::write(
            &fake_codex,
            r#"#!/bin/sh
cat > /dev/null
printf '%s\n' '{"type":"thread.started","thread_id":"auto-1"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Resumo pronto.","phase":"final_answer"}}'
printf '%s\n' '{"type":"turn.completed"}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut bins = HashMap::new();
        bins.insert(AgentId::Codex, fake_codex);

        let manager = AgentManager::with_overrides(
            dir.path().join("ws"),
            Some(dir.path().join("live")),
            None,
            bins,
        );

        let req = AgentSendRequest {
            chat_id: "auto-chat".into(),
            agent: AgentId::Codex,
            text: "Resuma".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };

        let text = manager.run_to_completion(req.clone()).await.unwrap();
        assert_eq!(text, "Resumo pronto.");

        // Streaming send returns monotonic turn numbers and delivers Done.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let turn = manager
            .send(req, move |ev| {
                let _ = tx.send(ev);
            })
            .unwrap();
        assert_eq!(turn, 2);

        let mut saw_done = false;
        while let Some(ev) = rx.recv().await {
            if matches!(
                ev.kind,
                AgentEventKind::Done {
                    session_id: Some(ref sid),
                    ..
                } if sid == "auto-1"
            ) {
                saw_done = true;
                break;
            }
        }
        assert!(saw_done);
    }

    /// The app sends from the window's thread, which is in no async runtime. Not
    /// a `tokio::test` on purpose: that would hide a panic that closes the app.
    #[test]
    fn a_turn_can_be_started_outside_a_runtime() {
        let dir = tempdir().unwrap();
        let bins = HashMap::from([(AgentId::Claude, dir.path().join("does-not-exist-claude"))]);
        let manager = AgentManager::with_overrides(dir.path().join("ws"), None, None, bins);
        let req = AgentSendRequest {
            chat_id: "window".into(),
            agent: AgentId::Claude,
            text: "oi".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };
        let (events, received) = std::sync::mpsc::channel();
        manager.send(req, move |event| drop(events.send(event))).unwrap();
        let event = received.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(matches!(event.kind, AgentEventKind::Error { code: AgentErrorCode::NotInstalled, .. }), "{event:?}");
    }

    #[tokio::test]
    async fn missing_agent_binary_returns_not_installed_error() {
        let dir = tempdir().unwrap();
        // Override with no binaries; also point to a non-existent binary explicitly.
        let mut bins = HashMap::new();
        bins.insert(AgentId::Claude, dir.path().join("does-not-exist-claude"));

        let manager = AgentManager::with_overrides(dir.path().join("ws"), None, None, bins);
        let req = AgentSendRequest {
            chat_id: "missing".into(),
            agent: AgentId::Claude,
            text: "oi".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };
        let err = manager.run_to_completion(req).await.unwrap_err();
        assert_eq!(err.code, AgentErrorCode::NotInstalled);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_automation_sets_origin_passes_trigger_context_and_supports_timeout_and_cancel() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let env_file = dir.path().join("auto-env.txt");
        let stdin_file = dir.path().join("auto-stdin.txt");
        let fake_codex = dir.path().join("fake-auto-codex");
        std::fs::write(
            &fake_codex,
            format!(
                r#"#!/bin/sh
cat > "{stdin}"
printf 'FOLIO_ORIGIN=%s\n' "$FOLIO_ORIGIN" > "{env}"
printf '%s\n' '{{"type":"thread.started","thread_id":"auto-sess-9"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"Nota resumida.","phase":"final_answer"}}}}'
printf '%s\n' '{{"type":"turn.completed"}}'
"#,
                stdin = stdin_file.display(),
                env = env_file.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o755)).unwrap();

        let slow_claude = dir.path().join("slow-auto-claude");
        std::fs::write(
            &slow_claude,
            r#"#!/bin/sh
cat > /dev/null
printf '%s\n' '{"type":"system","subtype":"init","session_id":"slow-sess"}'
sleep 30
"#,
        )
        .unwrap();
        std::fs::set_permissions(&slow_claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut bins = HashMap::new();
        bins.insert(AgentId::Codex, fake_codex);
        bins.insert(AgentId::Claude, slow_claude);
        let manager = AgentManager::with_overrides(dir.path().join("ws"), None, None, bins);

        let res = manager
            .run_automation(
                AutomationRunRequest {
                    run_id: "rule-1".into(),
                    agent: AgentId::Codex,
                    instruction: "Resuma a nota".into(),
                    context: TriggerContext {
                        tool: Some("convert".into()),
                        outcome: Some("done".into()),
                        files: vec!["/tmp/a.md".into()],
                        destination: None,
                    },
                    model: None,
                    timeout: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(res.text, "Nota resumida.");
        assert_eq!(res.session_id.as_deref(), Some("auto-sess-9"));
        assert_eq!(
            std::fs::read_to_string(&env_file).unwrap().trim(),
            "FOLIO_ORIGIN=automation"
        );
        let prompt = std::fs::read_to_string(&stdin_file).unwrap();
        assert!(prompt.contains("Trigger tool: convert"));
        assert!(prompt.contains("Trigger outcome: done"));
        assert!(prompt.contains("- /tmp/a.md"));
        assert!(prompt.ends_with("Resuma a nota"));

        // Timeout terminates the run and marks `timed_out`.
        let err = manager
            .run_automation(
                AutomationRunRequest {
                    run_id: "rule-timeout".into(),
                    agent: AgentId::Claude,
                    instruction: "demore".into(),
                    context: TriggerContext::default(),
                    model: None,
                    timeout: Some(Duration::from_millis(150)),
                },
                None,
            )
            .await
            .unwrap_err();
        assert!(err.timed_out);
        assert!(!err.cancelled);
        assert_eq!(err.code, AgentErrorCode::Failed);

        // Explicit cancellation terminates the run and marks `cancelled`.
        let cancel = TurnCancel::new();
        let cancel_trigger = Arc::clone(&cancel);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel_trigger.cancel();
        });
        let err = manager
            .run_automation(
                AutomationRunRequest {
                    run_id: "rule-cancel".into(),
                    agent: AgentId::Claude,
                    instruction: "demore".into(),
                    context: TriggerContext::default(),
                    model: None,
                    timeout: Some(Duration::from_secs(10)),
                },
                Some(cancel),
            )
            .await
            .unwrap_err();
        assert!(err.cancelled);
        assert!(!err.timed_out);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_blocked_agent_does_not_start_again() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let count = dir.path().join("count");
        let fake = dir.path().join("fake-agy");
        std::fs::write(
            &fake,
            format!(
                r#"#!/usr/bin/env python3
import json, sys
open("{}", "a").write("x")
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg["method"] == "session/prompt":
        print(json.dumps({{"method":"session/update","params":{{"update":{{"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute","status":"completed"}}}}}}), flush=True)
    else:
        print(json.dumps({{"id":msg["id"],"result":{{"sessionId":"s1"}}}}), flush=True)
"#,
                count.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bins = HashMap::from([(AgentId::Agy, fake)]);
        let manager = AgentManager::with_overrides(dir.path().join("ws"), None, None, bins);
        let req = AgentSendRequest {
            chat_id: "c".into(),
            agent: AgentId::Agy,
            text: "oi".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };

        let automation = AutomationRunRequest {
            run_id: "rule".into(),
            agent: AgentId::Agy,
            instruction: "oi".into(),
            context: TriggerContext::default(),
            model: None,
            timeout: None,
        };
        let first = manager.run_automation(automation, None).await.unwrap_err();
        assert!(first.detail.contains("run_command"), "{}", first.detail);
        assert!(manager.run_prompt(req.clone()).await.is_err());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        manager.send(req, move |ev| drop(tx.send(ev))).unwrap();
        assert!(matches!(rx.recv().await.unwrap().kind, AgentEventKind::Error { .. }));
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x");
    }
}
