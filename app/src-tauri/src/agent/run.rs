//! Single-turn process execution for Claude Code, Codex, and Antigravity ACP.
//!
//! Each turn runs in an isolated child process with its own process group /
//! Windows Job Object, bounded stderr, sanitized environment, and prompt sent
//! strictly through stdin or ACP JSON-RPC (never through a shell string).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::agent::detect::AgentId;
use crate::agent::mapping::{
    classify_error, AgentErrorCode, AgentEvent, AgyParser, ClaudeParser, CodexParser,
};
use crate::agent::policy::{decide_acp_permission, PermissionDecision};
use crate::agent::process::{
    apply_agent_env, configure_agent_command, read_bounded, AgentOrigin, ProcessTreeGuard,
    MAX_STDERR_BYTES,
};
use crate::agent::workspace::PreparedWorkspace;

const ACP_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const ACP_PROMPT_ID: u64 = 6;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDocumentContext {
    /// `"pdf"` or `"note"`.
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub page: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerContext {
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub destination: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentContext {
    #[serde(default)]
    pub open_document: Option<OpenDocumentContext>,
    #[serde(default)]
    pub current_tool: Option<String>,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub trigger: Option<TriggerContext>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSendRequest {
    pub chat_id: String,
    pub agent: AgentId,
    pub text: String,
    #[serde(default)]
    pub context: AgentContext,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcome {
    pub text: String,
    pub session_id: Option<String>,
    pub error: Option<(AgentErrorCode, String)>,
    pub cancelled: bool,
}

/// Shared cancellation handle for a running turn.
pub struct TurnCancel {
    cancelled: AtomicBool,
    notify: Notify,
    guard: Mutex<Option<Arc<ProcessTreeGuard>>>,
}

impl TurnCancel {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            notify: Notify::new(),
            guard: Mutex::new(None),
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn attach_guard(&self, guard: Arc<ProcessTreeGuard>) {
        if let Ok(mut slot) = self.guard.lock() {
            *slot = Some(Arc::clone(&guard));
        }
        if self.is_cancelled() {
            guard.kill_now();
        }
    }

    /// Cancel the turn and kill its process tree immediately.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
        if let Ok(slot) = self.guard.lock() {
            if let Some(guard) = slot.as_ref() {
                guard.kill_now();
            }
        }
    }

    pub async fn wait_cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.notify.notified().await;
    }
}

/// Format the turn prompt with Folio context and attachments. Sent via stdin or
/// ACP JSON-RPC, never on a shell command line.
pub fn build_prompt(text: &str, context: &AgentContext, attachments: &[String]) -> String {
    let mut lines = Vec::new();
    if let Some(tool) = context.current_tool.as_deref().filter(|s| !s.trim().is_empty()) {
        lines.push(format!("Current tool: {tool}"));
    }
    if let Some(dest) = context.destination.as_deref().filter(|s| !s.trim().is_empty()) {
        lines.push(format!("Destination folder: {dest}"));
    }
    if let Some(doc) = &context.open_document {
        match doc.page {
            Some(page) => lines.push(format!(
                "Open document ({}, page {}): {}",
                doc.kind, page, doc.path
            )),
            None => lines.push(format!("Open document ({}): {}", doc.kind, doc.path)),
        }
    }
    if let Some(trigger) = &context.trigger {
        if let Some(tool) = trigger.tool.as_deref().filter(|s| !s.trim().is_empty()) {
            lines.push(format!("Trigger tool: {tool}"));
        }
        if let Some(outcome) = trigger.outcome.as_deref().filter(|s| !s.trim().is_empty()) {
            lines.push(format!("Trigger outcome: {outcome}"));
        }
        if !trigger.files.is_empty() {
            lines.push("Trigger files:".to_string());
            for path in &trigger.files {
                lines.push(format!("- {path}"));
            }
        }
    }
    if !attachments.is_empty() {
        lines.push("Attached files:".to_string());
        for path in attachments {
            lines.push(format!("- {path}"));
        }
    }

    if lines.is_empty() {
        text.to_string()
    } else {
        format!(
            "<folio_context>\n{}\n</folio_context>\n\n{}",
            lines.join("\n"),
            text
        )
    }
}

/// Collect unique existing directories from context and attachments for
/// `--add-dir` flags.
pub fn collect_context_dirs(
    context: &AgentContext,
    attachments: &[String],
    include_live_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();

    let mut push_dir = |candidate: PathBuf| {
        if candidate.is_dir() && seen.insert(candidate.clone()) {
            dirs.push(candidate);
        }
    };

    if let Some(live) = include_live_dir {
        push_dir(live.to_path_buf());
    }
    if let Some(dest) = context.destination.as_deref().filter(|s| !s.is_empty()) {
        push_dir(PathBuf::from(dest));
    }
    if let Some(doc) = &context.open_document {
        let p = Path::new(&doc.path);
        if p.is_dir() {
            push_dir(p.to_path_buf());
        } else if let Some(parent) = p.parent() {
            push_dir(parent.to_path_buf());
        }
    }
    if let Some(trigger) = &context.trigger {
        if let Some(dest) = trigger.destination.as_deref().filter(|s| !s.is_empty()) {
            push_dir(PathBuf::from(dest));
        }
        for file in &trigger.files {
            let p = Path::new(file);
            if p.is_dir() {
                push_dir(p.to_path_buf());
            } else if let Some(parent) = p.parent() {
                push_dir(parent.to_path_buf());
            }
        }
    }
    for att in attachments {
        let p = Path::new(att);
        if p.is_dir() {
            push_dir(p.to_path_buf());
        } else if let Some(parent) = p.parent() {
            push_dir(parent.to_path_buf());
        }
    }

    dirs
}

/// Execute one turn against the resolved agent binary and stream events via `emit`.
#[allow(clippy::too_many_arguments)]
pub async fn run_turn<F>(
    binary: &Path,
    request: &AgentSendRequest,
    turn: u64,
    workspace: &PreparedWorkspace,
    live_dir: Option<&Path>,
    origin: AgentOrigin,
    cancel: Arc<TurnCancel>,
    emit: &F,
) -> TurnOutcome
where
    F: Fn(AgentEvent) + Send + Sync,
{
    let prompt = build_prompt(&request.text, &request.context, &request.attachments);
    match request.agent {
        AgentId::Claude => {
            run_claude(binary, request, turn, &prompt, workspace, live_dir, origin, cancel, emit).await
        }
        AgentId::Codex => {
            run_codex(binary, request, turn, &prompt, workspace, live_dir, origin, cancel, emit).await
        }
        AgentId::Agy => {
            run_agy_acp(binary, request, turn, &prompt, workspace, live_dir, origin, cancel, emit).await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_claude<F>(
    binary: &Path,
    request: &AgentSendRequest,
    turn: u64,
    prompt: &str,
    workspace: &PreparedWorkspace,
    live_dir: Option<&Path>,
    origin: AgentOrigin,
    cancel: Arc<TurnCancel>,
    emit: &F,
) -> TurnOutcome
where
    F: Fn(AgentEvent) + Send + Sync,
{
    let mut cmd = Command::new(binary);
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--tools",
        "Bash,Read,Glob,Grep",
        "--allowedTools",
        "Bash(folio-pdf *)",
        "--permission-mode",
        "dontAsk",
        "--append-system-prompt-file",
    ]);
    cmd.arg(&workspace.claude_md);

    if let Some(sid) = request.session_id.as_deref().filter(|s| !s.trim().is_empty()) {
        cmd.args(["--resume", sid]);
    }
    if let Some(model) = request.model.as_deref().filter(|s| !s.trim().is_empty()) {
        cmd.args(["--model", model]);
    }
    for dir in collect_context_dirs(&request.context, &request.attachments, None) {
        cmd.arg("--add-dir").arg(dir);
    }

    cmd.current_dir(&workspace.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_agent_env(&mut cmd, workspace.cli_bin_dir.as_deref(), live_dir, origin);
    configure_agent_command(&mut cmd);

    let mut parser = ClaudeParser::new(&request.chat_id, turn);
    run_streaming_cli(cmd, prompt, cancel, &mut parser, &request.chat_id, turn, emit).await
}

#[allow(clippy::too_many_arguments)]
async fn run_codex<F>(
    binary: &Path,
    request: &AgentSendRequest,
    turn: u64,
    prompt: &str,
    workspace: &PreparedWorkspace,
    live_dir: Option<&Path>,
    origin: AgentOrigin,
    cancel: Arc<TurnCancel>,
    emit: &F,
) -> TurnOutcome
where
    F: Fn(AgentEvent) + Send + Sync,
{
    let mut cmd = Command::new(binary);
    cmd.args([
        "exec",
        "--json",
        "--skip-git-repo-check",
        "--ignore-user-config",
        "-c",
        r#"approval_policy="never""#,
        "-c",
        "sandbox_workspace_write.exclude_slash_tmp=true",
        "-c",
        "sandbox_workspace_write.exclude_tmpdir_env_var=true",
        "-s",
        "workspace-write",
        "-C",
    ]);
    cmd.arg(&workspace.root);

    for dir in collect_context_dirs(&request.context, &request.attachments, live_dir) {
        cmd.arg("--add-dir").arg(dir);
    }
    if let Some(model) = request.model.as_deref().filter(|s| !s.trim().is_empty()) {
        cmd.args(["--model", model]);
    }

    if let Some(sid) = request.session_id.as_deref().filter(|s| !s.trim().is_empty()) {
        cmd.args(["resume", sid, "-"]);
    } else {
        cmd.arg("-");
    }

    cmd.current_dir(&workspace.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_agent_env(&mut cmd, workspace.cli_bin_dir.as_deref(), live_dir, origin);
    configure_agent_command(&mut cmd);

    let mut parser = CodexParser::new(&request.chat_id, turn);
    run_streaming_cli(cmd, prompt, cancel, &mut parser, &request.chat_id, turn, emit).await
}

trait StreamParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent>;
    fn final_text(&self) -> &str;
    fn session_id(&self) -> Option<&str>;
    fn saw_terminal(&self) -> bool;
}

impl StreamParser for ClaudeParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        ClaudeParser::parse_line(self, line)
    }
    fn final_text(&self) -> &str {
        ClaudeParser::final_text(self)
    }
    fn session_id(&self) -> Option<&str> {
        ClaudeParser::session_id(self)
    }
    fn saw_terminal(&self) -> bool {
        ClaudeParser::saw_terminal(self)
    }
}

impl StreamParser for CodexParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        CodexParser::parse_line(self, line)
    }
    fn final_text(&self) -> &str {
        CodexParser::final_text(self)
    }
    fn session_id(&self) -> Option<&str> {
        CodexParser::session_id(self)
    }
    fn saw_terminal(&self) -> bool {
        CodexParser::saw_terminal(self)
    }
}

async fn run_streaming_cli<P, F>(
    mut cmd: Command,
    prompt: &str,
    cancel: Arc<TurnCancel>,
    parser: &mut P,
    chat_id: &str,
    turn: u64,
    emit: &F,
) -> TurnOutcome
where
    P: StreamParser,
    F: Fn(AgentEvent) + Send + Sync,
{
    if cancel.is_cancelled() {
        emit(AgentEvent::done(chat_id, turn, None));
        return TurnOutcome {
            text: String::new(),
            session_id: None,
            error: None,
            cancelled: true,
        };
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let code = if err.kind() == std::io::ErrorKind::NotFound {
                AgentErrorCode::NotInstalled
            } else {
                AgentErrorCode::Failed
            };
            let detail = format!("failed to start agent: {err}");
            emit(AgentEvent::error(chat_id, turn, code, &detail));
            return TurnOutcome {
                text: String::new(),
                session_id: None,
                error: Some((code, detail)),
                cancelled: false,
            };
        }
    };

    let guard = Arc::new(ProcessTreeGuard::attach(&child));
    cancel.attach_guard(Arc::clone(&guard));

    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // Deliver prompt on stdin, then close stdin so the CLI runs the turn.
    if let Some(mut stdin) = stdin {
        let prompt_bytes = prompt.as_bytes().to_vec();
        tokio::spawn(async move {
            let _ = stdin.write_all(&prompt_bytes).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stderr_task = tokio::spawn(async move {
        match stderr {
            Some(err) => read_bounded(err, MAX_STDERR_BYTES).await,
            None => String::new(),
        }
    });

    let mut last_error: Option<(AgentErrorCode, String)> = None;

    if let Some(stdout) = stdout {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            tokio::select! {
                biased;
                _ = cancel.wait_cancelled() => {
                    guard.terminate_graceful().await;
                    break;
                }
                next = lines.next_line() => {
                    match next {
                        Ok(Some(line)) => {
                            for ev in parser.parse_line(&line) {
                                if let crate::agent::mapping::AgentEventKind::Error { code, detail } = &ev.kind {
                                    last_error = Some((*code, detail.clone()));
                                }
                                emit(ev);
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
            }
        }
    }

    let status = child.wait().await.ok();
    guard.disarm();
    let stderr_text = stderr_task.await.unwrap_or_default();

    let text = parser.final_text().to_string();
    let session_id = parser.session_id().map(ToOwned::to_owned);
    let saw_terminal = parser.saw_terminal();
    if cancel.is_cancelled() {
        if !saw_terminal {
            emit(AgentEvent::done(chat_id, turn, session_id.clone()));
        }
        return TurnOutcome {
            text,
            session_id,
            error: None,
            cancelled: true,
        };
    }

    if !saw_terminal {
        let exited_ok = status.is_some_and(|s| s.success());
        if exited_ok {
            emit(AgentEvent::done(chat_id, turn, session_id.clone()));
        } else {
            let detail = if !stderr_text.trim().is_empty() {
                stderr_text.trim().to_string()
            } else {
                format!(
                    "agent exited with status {}",
                    status
                        .and_then(|s| s.code())
                        .map_or_else(|| "signal".to_string(), |c| c.to_string())
                )
            };
            let code = classify_error(&detail);
            last_error = Some((code, detail.clone()));
            emit(AgentEvent::error(chat_id, turn, code, detail));
        }
    }

    TurnOutcome {
        text,
        session_id,
        error: last_error,
        cancelled: false,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_agy_acp<F>(
    binary: &Path,
    request: &AgentSendRequest,
    turn: u64,
    prompt: &str,
    workspace: &PreparedWorkspace,
    live_dir: Option<&Path>,
    origin: AgentOrigin,
    cancel: Arc<TurnCancel>,
    emit: &F,
) -> TurnOutcome
where
    F: Fn(AgentEvent) + Send + Sync,
{
    if cancel.is_cancelled() {
        emit(AgentEvent::done(&request.chat_id, turn, None));
        return TurnOutcome {
            text: String::new(),
            session_id: None,
            error: None,
            cancelled: true,
        };
    }

    let mut cmd = Command::new(binary);
    cmd.args(["acp", "--include-default-customizations=false"]);
    for dir in collect_context_dirs(&request.context, &request.attachments, None) {
        cmd.arg("--add-dir").arg(dir);
    }

    cmd.current_dir(&workspace.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_agent_env(&mut cmd, workspace.cli_bin_dir.as_deref(), live_dir, origin);
    configure_agent_command(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let code = if err.kind() == std::io::ErrorKind::NotFound {
                AgentErrorCode::NotInstalled
            } else {
                AgentErrorCode::Failed
            };
            let detail = format!("failed to start agy acp: {err}");
            emit(AgentEvent::error(&request.chat_id, turn, code, &detail));
            return TurnOutcome {
                text: String::new(),
                session_id: None,
                error: Some((code, detail)),
                cancelled: false,
            };
        }
    };

    let guard = Arc::new(ProcessTreeGuard::attach(&child));
    cancel.attach_guard(Arc::clone(&guard));

    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        match stderr {
            Some(err) => read_bounded(err, MAX_STDERR_BYTES).await,
            None => String::new(),
        }
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut parser = AgyParser::new(&request.chat_id, turn, ACP_PROMPT_ID);
    let mut last_error: Option<(AgentErrorCode, String)> = None;

    let session_result = acp_handshake(
        &mut stdin,
        &mut lines,
        request,
        &workspace.root,
        &cancel,
    )
    .await;

    let session_id = match session_result {
        Ok(sid) => {
            parser.set_session_id(sid.clone());
            Some(sid)
        }
        Err(AcpHandshakeError::Cancelled) => {
            guard.terminate_graceful().await;
            let _ = child.wait().await;
            guard.disarm();
            emit(AgentEvent::done(&request.chat_id, turn, None));
            return TurnOutcome {
                text: String::new(),
                session_id: None,
                error: None,
                cancelled: true,
            };
        }
        Err(AcpHandshakeError::Failed(detail)) => {
            guard.terminate_graceful().await;
            let _ = child.wait().await;
            guard.disarm();
            let stderr_text = stderr_task.await.unwrap_or_default();
            let full_detail = if !stderr_text.trim().is_empty() && detail.contains("EOF") {
                stderr_text.trim().to_string()
            } else {
                detail
            };
            let code = classify_error(&full_detail);
            emit(AgentEvent::error(&request.chat_id, turn, code, &full_detail));
            return TurnOutcome {
                text: String::new(),
                session_id: None,
                error: Some((code, full_detail)),
                cancelled: false,
            };
        }
    };

    if let Some(sid) = session_id.as_deref() {
        let prompt_msg = json!({
            "jsonrpc": "2.0",
            "id": ACP_PROMPT_ID,
            "method": "session/prompt",
            "params": {
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": prompt }]
            }
        });
        if let Err(err) = write_json_line(&mut stdin, &prompt_msg).await {
            let detail = format!("failed to send ACP prompt: {err}");
            let code = AgentErrorCode::Failed;
            last_error = Some((code, detail.clone()));
            emit(AgentEvent::error(&request.chat_id, turn, code, detail));
        } else {
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.wait_cancelled() => {
                        guard.terminate_graceful().await;
                        break;
                    }
                    next = lines.next_line() => {
                        match next {
                            Ok(Some(line)) => {
                                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                                    // Handle server -> client JSON-RPC requests (has both id & method).
                                    if msg.get("id").is_some() && msg.get("method").is_some() {
                                        handle_acp_server_request(&mut stdin, &msg, &mut parser).await;
                                        continue;
                                    }
                                }
                                for ev in parser.parse_line(&line) {
                                    if let crate::agent::mapping::AgentEventKind::Error { code, detail } = &ev.kind {
                                        last_error = Some((*code, detail.clone()));
                                    }
                                    emit(ev);
                                }
                                if parser.saw_terminal() {
                                    break;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                }
            }
        }
    }

    // Close stdin and shut down the ACP server cleanly (one process per turn).
    drop(stdin);
    let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
    guard.terminate_graceful().await;
    let _ = child.wait().await;
    guard.disarm();
    let stderr_text = stderr_task.await.unwrap_or_default();

    let final_sid = parser.session_id().map(ToOwned::to_owned).or(session_id);
    let final_text = parser.final_text().to_string();

    if cancel.is_cancelled() {
        if !parser.saw_terminal() {
            emit(AgentEvent::done(&request.chat_id, turn, final_sid.clone()));
        }
        return TurnOutcome {
            text: final_text,
            session_id: final_sid,
            error: None,
            cancelled: true,
        };
    }

    if !parser.saw_terminal() && last_error.is_none() {
        let detail = if !stderr_text.trim().is_empty() {
            stderr_text.trim().to_string()
        } else {
            "Antigravity ACP process ended before completing the turn".to_string()
        };
        let code = classify_error(&detail);
        last_error = Some((code, detail.clone()));
        emit(AgentEvent::error(&request.chat_id, turn, code, detail));
    }

    TurnOutcome {
        text: final_text,
        session_id: final_sid,
        error: last_error,
        cancelled: false,
    }
}

enum AcpHandshakeError {
    Cancelled,
    Failed(String),
}

async fn acp_handshake(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    request: &AgentSendRequest,
    workspace_root: &Path,
    cancel: &TurnCancel,
) -> Result<String, AcpHandshakeError> {
    // 1. Initialize
    write_json_line(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "folio", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
    )
    .await
    .map_err(|e| AcpHandshakeError::Failed(format!("ACP initialize write failed: {e}")))?;

    let init_resp = acp_wait_response(stdin, lines, 1, cancel).await?;
    if let Some(err) = init_resp.get("error") {
        return Err(AcpHandshakeError::Failed(acp_error_message(err)));
    }

    // 2. Resume or create session
    let cwd = workspace_root.to_string_lossy().into_owned();
    let session_id = if let Some(existing) = request
        .session_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        write_json_line(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/resume",
                "params": {
                    "sessionId": existing,
                    "cwd": cwd,
                    "mcpServers": []
                }
            }),
        )
        .await
        .map_err(|e| AcpHandshakeError::Failed(format!("ACP session/resume write failed: {e}")))?;

        let resp = acp_wait_response(stdin, lines, 2, cancel).await?;
        if let Some(err) = resp.get("error") {
            let msg = acp_error_message(err);
            if classify_error(&msg) == AgentErrorCode::SignedOut {
                return Err(AcpHandshakeError::Failed(msg));
            }
            // Fall back to a fresh session if the previous one is gone.
            write_json_line(
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "session/new",
                    "params": { "cwd": cwd, "mcpServers": [] }
                }),
            )
            .await
            .map_err(|e| AcpHandshakeError::Failed(format!("ACP session/new write failed: {e}")))?;
            let new_resp = acp_wait_response(stdin, lines, 3, cancel).await?;
            if let Some(err2) = new_resp.get("error") {
                return Err(AcpHandshakeError::Failed(acp_error_message(err2)));
            }
            new_resp
                .get("result")
                .and_then(|r| r.get("sessionId"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| AcpHandshakeError::Failed("ACP session/new missing sessionId".into()))?
        } else {
            resp.get("result")
                .and_then(|r| r.get("sessionId"))
                .and_then(Value::as_str)
                .unwrap_or(existing)
                .to_string()
        }
    } else {
        write_json_line(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/new",
                "params": { "cwd": cwd, "mcpServers": [] }
            }),
        )
        .await
        .map_err(|e| AcpHandshakeError::Failed(format!("ACP session/new write failed: {e}")))?;

        let resp = acp_wait_response(stdin, lines, 2, cancel).await?;
        if let Some(err) = resp.get("error") {
            return Err(AcpHandshakeError::Failed(acp_error_message(err)));
        }
        resp.get("result")
            .and_then(|r| r.get("sessionId"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| AcpHandshakeError::Failed("ACP session/new missing sessionId".into()))?
    };

    // 3. Enforce `default` mode (never `auto` or `accept-edits`).
    let _ = write_json_line(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "session/set_mode",
            "params": { "sessionId": session_id, "modeId": "default" }
        }),
    )
    .await;
    let _ = acp_wait_response(stdin, lines, 4, cancel).await;

    // 4. Optional model override.
    if let Some(model) = request.model.as_deref().filter(|s| !s.trim().is_empty()) {
        write_json_line(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "session/set_model",
                "params": { "sessionId": session_id, "modelId": model }
            }),
        )
        .await
        .map_err(|e| AcpHandshakeError::Failed(format!("ACP session/set_model write failed: {e}")))?;
        let resp = acp_wait_response(stdin, lines, 5, cancel).await?;
        if let Some(err) = resp.get("error") {
            let msg = acp_error_message(err);
            if classify_error(&msg) == AgentErrorCode::Model {
                return Err(AcpHandshakeError::Failed(msg));
            }
        }
    }

    Ok(session_id)
}

async fn acp_wait_response(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    expected_id: u64,
    cancel: &TurnCancel,
) -> Result<Value, AcpHandshakeError> {
    let deadline = tokio::time::Instant::now() + ACP_HANDSHAKE_TIMEOUT;
    loop {
        tokio::select! {
            biased;
            _ = cancel.wait_cancelled() => return Err(AcpHandshakeError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => {
                return Err(AcpHandshakeError::Failed(
                    format!("timed out waiting for ACP response {expected_id}")
                ));
            }
            next = lines.next_line() => {
                match next {
                    Ok(Some(line)) => {
                        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                            continue;
                        };
                        if msg.get("id").is_some() && msg.get("method").is_some() {
                            // Reject any unexpected request during handshake.
                            if let Some(req_id) = msg.get("id") {
                                let _ = write_json_line(stdin, &json!({
                                    "jsonrpc": "2.0",
                                    "id": req_id,
                                    "error": { "code": -32601, "message": "not ready" }
                                })).await;
                            }
                            continue;
                        }
                        if msg.get("id").and_then(Value::as_u64) == Some(expected_id) {
                            return Ok(msg);
                        }
                    }
                    Ok(None) => return Err(AcpHandshakeError::Failed("unexpected EOF during ACP handshake".into())),
                    Err(err) => return Err(AcpHandshakeError::Failed(format!("ACP read error: {err}"))),
                }
            }
        }
    }
}

async fn handle_acp_server_request(
    stdin: &mut tokio::process::ChildStdin,
    msg: &Value,
    parser: &mut AgyParser,
) {
    let Some(req_id) = msg.get("id") else {
        return;
    };
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    if method != "session/request_permission" {
        let _ = write_json_line(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32601, "message": "unsupported client method" }
            }),
        )
        .await;
        return;
    }

    let params = msg.get("params").unwrap_or(&Value::Null);
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let decision = decide_acp_permission(tool_call);
    let chosen = match decision {
        PermissionDecision::Allow => find_option_id(options, "allow_once", "allow"),
        PermissionDecision::Deny => {
            if let Some(tc_id) = tool_call.get("toolCallId").and_then(Value::as_str) {
                parser.mark_denied(tc_id);
            }
            find_option_id(options, "reject_once", "deny")
        }
    };

    let _ = write_json_line(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "outcome": {
                    "outcome": "selected",
                    "optionId": chosen
                }
            }
        }),
    )
    .await;
}

fn find_option_id(options: &[Value], wanted_kind: &str, fallback: &str) -> String {
    options
        .iter()
        .find(|opt| opt.get("kind").and_then(Value::as_str) == Some(wanted_kind))
        .and_then(|opt| opt.get("optionId").and_then(Value::as_str))
        .unwrap_or(fallback)
        .to_string()
}

fn acp_error_message(err: &Value) -> String {
    err.get("message")
        .and_then(Value::as_str)
        .unwrap_or("Antigravity ACP error")
        .to_string()
}

async fn write_json_line(
    stdin: &mut tokio::process::ChildStdin,
    value: &Value,
) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    bytes.push(b'\n');
    stdin.write_all(&bytes).await?;
    stdin.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::mapping::{AgentEventKind, ToolStatus};
    use crate::agent::workspace;
    use tempfile::tempdir;

    #[test]
    fn build_prompt_includes_context_and_attachments() {
        assert_eq!(
            build_prompt("oi", &AgentContext::default(), &[]),
            "oi"
        );

        let ctx = AgentContext {
            open_document: Some(OpenDocumentContext {
                kind: "pdf".into(),
                path: "/tmp/doc.pdf".into(),
                page: Some(3),
            }),
            current_tool: Some("merge-pdf".into()),
            destination: Some("/tmp/notes".into()),
            trigger: None,
        };
        let prompt = build_prompt("mescle isso", &ctx, &["/tmp/a.pdf".into()]);
        assert!(prompt.contains("Current tool: merge-pdf"));
        assert!(prompt.contains("Destination folder: /tmp/notes"));
        assert!(prompt.contains("Open document (pdf, page 3): /tmp/doc.pdf"));
        assert!(prompt.contains("- /tmp/a.pdf"));
        assert!(prompt.ends_with("mescle isso"));
    }

    #[cfg(unix)]
    fn write_exec_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_claude_receives_stdin_env_and_streams_events() {
        let dir = tempdir().unwrap();
        let fake_cli = dir.path().join("folio");
        write_exec_script(&fake_cli, "#!/bin/sh\necho 'folio-pdf fake'\n");

        let live_dir = dir.path().join("live");
        std::fs::create_dir_all(&live_dir).unwrap();
        let ws = workspace::prepare(&dir.path().join("ws"), "# Skill", Some(&fake_cli)).unwrap();

        let captured_env = dir.path().join("env.txt");
        let captured_stdin = dir.path().join("stdin.txt");
        let fake_claude = dir.path().join("fake-claude");
        write_exec_script(
            &fake_claude,
            &format!(
                r#"#!/bin/sh
cat > "{stdin}"
printf 'FOLIO_AGENT=%s\nFOLIO_ORIGIN=%s\nFOLIO_LIVE_DIR=%s\nCLAUDECODE=%s\nFIRST_PATH=%s\n' \
  "$FOLIO_AGENT" "$FOLIO_ORIGIN" "$FOLIO_LIVE_DIR" "$CLAUDECODE" "${{PATH%%:*}}" > "{env}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"sess-claude-1"}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Pronto!"}}}}}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"sess-claude-1","result":"Pronto!"}}'
"#,
                stdin = captured_stdin.display(),
                env = captured_env.display()
            ),
        );

        let req = AgentSendRequest {
            chat_id: "c1".into(),
            agent: AgentId::Claude,
            text: "Oi com $(echo perigo) e ; touch x".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let outcome = run_turn(
            &fake_claude,
            &req,
            1,
            &ws,
            Some(&live_dir),
            AgentOrigin::Chat,
            TurnCancel::new(),
            &move |ev| {
                events_ref.lock().unwrap().push(ev);
            },
        )
        .await;

        assert!(!outcome.cancelled);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.text, "Pronto!");
        assert_eq!(outcome.session_id.as_deref(), Some("sess-claude-1"));

        let stdin_got = std::fs::read_to_string(&captured_stdin).unwrap();
        assert_eq!(stdin_got, "Oi com $(echo perigo) e ; touch x");

        let env_got = std::fs::read_to_string(&captured_env).unwrap();
        assert!(env_got.contains("FOLIO_AGENT=1"));
        assert!(env_got.contains("FOLIO_ORIGIN=chat"));
        assert!(env_got.contains(&format!("FOLIO_LIVE_DIR={}", live_dir.display())));
        assert!(env_got.contains("CLAUDECODE=\n"));
        assert!(env_got.contains(&format!(
            "FIRST_PATH={}",
            ws.cli_bin_dir.as_ref().unwrap().display()
        )));

        let collected = events.lock().unwrap();
        assert!(matches!(
            collected.last().map(|e| &e.kind),
            Some(AgentEventKind::Done {
                session_id: Some(s)
            }) if s == "sess-claude-1"
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_codex_runs_resume_and_maps_model_error() {
        let dir = tempdir().unwrap();
        let ws = workspace::prepare(&dir.path().join("ws"), "# Skill", None).unwrap();

        let args_file = dir.path().join("args.txt");
        let fake_codex = dir.path().join("fake-codex");
        write_exec_script(
            &fake_codex,
            &format!(
                r#"#!/bin/sh
printf '%s\n' "$@" > "{args}"
cat > /dev/null
printf '%s\n' '{{"type":"thread.started","thread_id":"thr-1"}}'
printf '%s\n' '{{"type":"turn.failed","error":{{"message":"model is not supported when using Codex with a ChatGPT account"}}}}'
"#,
                args = args_file.display()
            ),
        );

        let req = AgentSendRequest {
            chat_id: "c2".into(),
            agent: AgentId::Codex,
            text: "oi".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: Some("thr-prev".into()),
            model: Some("bad-model".into()),
        };

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let outcome = run_turn(
            &fake_codex,
            &req,
            2,
            &ws,
            None,
            AgentOrigin::Chat,
            TurnCancel::new(),
            &move |ev| {
                events_ref.lock().unwrap().push(ev);
            },
        )
        .await;

        assert_eq!(
            outcome.error.as_ref().map(|(c, _)| *c),
            Some(AgentErrorCode::Model)
        );
        let args_text = std::fs::read_to_string(&args_file).unwrap();
        assert!(args_text.contains("--ignore-user-config"));
        assert!(args_text.contains("workspace-write"));
        assert!(args_text.contains("resume\nthr-prev\n-"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_agy_acp_enforces_permission_policy() {
        let dir = tempdir().unwrap();
        let ws = workspace::prepare(&dir.path().join("ws"), "# Skill", None).unwrap();
        let decisions_file = dir.path().join("decisions.txt");

        let fake_agy = dir.path().join("fake-agy");
        write_exec_script(
            &fake_agy,
            &format!(
                r#"#!/usr/bin/env python3
import json, sys

decisions = []
def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def ask(req_id, tc):
    send({{"jsonrpc":"2.0","id":req_id,"method":"session/request_permission","params":{{"sessionId":"agy-sess-1","toolCall":tc,"options":[{{"optionId":"allow","kind":"allow_once"}},{{"optionId":"deny","kind":"reject_once"}}]}}}})
    line = sys.stdin.readline()
    resp = json.loads(line)
    opt = resp["result"]["outcome"]["optionId"]
    decisions.append((tc["toolCallId"], opt))
    return opt

for raw in sys.stdin:
    msg = json.loads(raw)
    m = msg.get("method")
    mid = msg.get("id")
    if m == "initialize":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1}}}})
    elif m == "session/new":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"agy-sess-1"}}}})
    elif m == "session/set_mode":
        send({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
    elif m == "session/prompt":
        c1 = {{"toolCallId":"c1","name":"run_command","kind":"execute","rawInput":{{"CommandLine":"folio-pdf --version"}}}}
        o1 = ask("p1", c1)
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sess-1","update":{{"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute","status":"completed","rawInput":{{"CommandLine":"folio-pdf --version"}}}}}}}})

        c2 = {{"toolCallId":"c2","name":"run_command","kind":"execute","rawInput":{{"CommandLine":"folio-pdf --version; touch x"}}}}
        o2 = ask("p2", c2)
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sess-1","update":{{"sessionUpdate":"tool_call_update","toolCallId":"c2","name":"run_command","kind":"execute","status":"failed","rawInput":{{"CommandLine":"folio-pdf --version; touch x"}}}}}}}})

        c3 = {{"toolCallId":"c3","name":"write_file","kind":"edit","rawInput":{{"Path":"/tmp/bad.txt"}}}}
        o3 = ask("p3", c3)

        c4 = {{"toolCallId":"c4","name":"read_file","kind":"read","rawInput":{{"Path":"/tmp/ok.txt"}}}}
        o4 = ask("p4", c4)

        with open("{decisions}", "w") as f:
            json.dump(decisions, f)

        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sess-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"Feito!"}}}}}}}})
        send({{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}})
        break
"#,
                decisions = decisions_file.display()
            ),
        );

        let req = AgentSendRequest {
            chat_id: "c3".into(),
            agent: AgentId::Agy,
            text: "teste".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let outcome = run_turn(
            &fake_agy,
            &req,
            1,
            &ws,
            None,
            AgentOrigin::Chat,
            TurnCancel::new(),
            &move |ev| {
                events_ref.lock().unwrap().push(ev);
            },
        )
        .await;

        assert!(outcome.error.is_none());
        assert_eq!(outcome.text, "Feito!");
        assert_eq!(outcome.session_id.as_deref(), Some("agy-sess-1"));

        let got_decisions: Vec<(String, String)> =
            serde_json::from_str(&std::fs::read_to_string(&decisions_file).unwrap()).unwrap();
        assert_eq!(
            got_decisions,
            vec![
                ("c1".into(), "allow".into()),
                ("c2".into(), "deny".into()),
                ("c3".into(), "deny".into()),
                ("c4".into(), "allow".into()),
            ]
        );

        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(
            &e.kind,
            AgentEventKind::Tool { id, status: ToolStatus::Denied, .. } if id == "c2"
        )));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_a_turn_kills_the_entire_process_tree() {
        let dir = tempdir().unwrap();
        let ws = workspace::prepare(&dir.path().join("ws"), "# Skill", None).unwrap();
        let pid_file = dir.path().join("grandchild.pid");

        let fake_agent = dir.path().join("slow-claude");
        write_exec_script(
            &fake_agent,
            &format!(
                r#"#!/bin/sh
sleep 60 &
echo $! > "{pid}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"slow-1"}}'
wait
"#,
                pid = pid_file.display()
            ),
        );

        let req = AgentSendRequest {
            chat_id: "c-stop".into(),
            agent: AgentId::Claude,
            text: "devagar".into(),
            context: AgentContext::default(),
            attachments: vec![],
            session_id: None,
            model: None,
        };

        let cancel = TurnCancel::new();
        let cancel_clone = Arc::clone(&cancel);
        let pid_file_wait = pid_file.clone();
        tokio::spawn(async move {
            for _ in 0..50 {
                if pid_file_wait.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            cancel_clone.cancel();
        });

        let outcome = run_turn(
            &fake_agent,
            &req,
            1,
            &ws,
            None,
            AgentOrigin::Chat,
            cancel,
            &|_| {},
        )
        .await;
        assert!(outcome.cancelled);

        let grandchild_pid: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_ne!(unsafe { libc::kill(grandchild_pid, 0) }, 0);
    }
}
