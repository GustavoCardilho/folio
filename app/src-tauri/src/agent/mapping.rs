//! Pure stream parsers for Claude Code, Codex, and Antigravity ACP.
//!
//! Each parser converts lines from an agent's JSON stream into Folio's unified
//! `AgentEvent` contract, turning raw tool invocations into friendly Brazilian
//! Portuguese labels and classifying provider errors.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::policy::extract_command_line;

pub const AGENT_EVENT: &str = "agent-event";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Done,
    Failed,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentErrorCode {
    SignedOut,
    NotInstalled,
    Limit,
    Model,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentEvent {
    pub chat_id: String,
    pub turn: u64,
    #[serde(flatten)]
    pub kind: AgentEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEventKind {
    Text {
        delta: String,
    },
    Tool {
        id: String,
        label: String,
        status: ToolStatus,
    },
    #[serde(rename_all = "camelCase")]
    Done {
        session_id: Option<String>,
        /// A refused tool ended the turn without an answer after it.
        denied: bool,
    },
    Error {
        code: AgentErrorCode,
        detail: String,
    },
}

impl AgentEvent {
    pub fn text(chat_id: impl Into<String>, turn: u64, delta: impl Into<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            kind: AgentEventKind::Text {
                delta: delta.into(),
            },
        }
    }

    pub fn tool(
        chat_id: impl Into<String>,
        turn: u64,
        id: impl Into<String>,
        label: impl Into<String>,
        status: ToolStatus,
    ) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            kind: AgentEventKind::Tool {
                id: id.into(),
                label: label.into(),
                status,
            },
        }
    }

    pub fn done(chat_id: impl Into<String>, turn: u64, session_id: Option<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            kind: AgentEventKind::Done {
                session_id,
                denied: false,
            },
        }
    }

    pub fn error(
        chat_id: impl Into<String>,
        turn: u64,
        code: AgentErrorCode,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            kind: AgentEventKind::Error {
                code,
                detail: detail.into(),
            },
        }
    }
}

/// Produce a friendly Brazilian Portuguese label for a shell command.
/// Never returns the raw command line.
pub fn tool_label_for_command(raw_command: &str) -> &'static str {
    let inner = unwrap_shell_wrapper(raw_command);
    // The program may be a quoted path with spaces.
    let (first, rest) = match inner.strip_prefix('"').and_then(|quoted| quoted.split_once('"')) {
        Some(split) => split,
        None => inner.split_once(char::is_whitespace).unwrap_or((inner, "")),
    };
    if first.is_empty() {
        return "Executando comando";
    }
    let mut parts = rest.split_whitespace();

    let program = first
        .trim_matches('\'')
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(first);

    let is_folio = program == "folio-pdf"
        || program.eq_ignore_ascii_case("folio-pdf.exe")
        || program == "folio"
        || program.eq_ignore_ascii_case("folio.exe");

    if !is_folio {
        return "Executando comando";
    }

    let sub = parts
        .next()
        .map(|s| s.trim_matches(|c| c == '"' || c == '\''))
        .unwrap_or("");
    match sub {
        "merge" => "Mesclando PDFs",
        "split" => "Dividindo PDF",
        "convert" => "Convertendo para nota",
        "protect" => "Protegendo PDF",
        "unlock" => "Removendo a senha",
        "rotate" => "Girando páginas",
        "organize" => "Organizando páginas",
        "watermark" => "Colocando marca d'água",
        "number" => "Numerando páginas",
        "note" => "Escrevendo uma nota",
        "info" => "Lendo informações do PDF",
        "text" => "Extraindo texto do PDF",
        "inspect" => "Analisando PDF",
        "app" => match parts.next().unwrap_or("") {
            "show" => "Abrindo ferramenta no Folio",
            _ => "Abrindo no Folio",
        },
        "automation" => "Gerenciando automações",
        "skill" => "Lendo instruções do Folio",
        _ => "Usando o Folio",
    }
}

/// Strip common shell wrappers like `/usr/bin/zsh -lc 'folio-pdf merge ...'`
/// or `cmd /c folio-pdf ...` so `tool_label_for_command` sees the actual command.
fn unwrap_shell_wrapper(cmd: &str) -> &str {
    let trimmed = cmd.trim();
    for flag in [" -lc ", " -c ", " /c ", " /C ", " -Command "] {
        if let Some(idx) = trimmed.find(flag) {
            let prefix = &trimmed[..idx];
            let shell = prefix.rsplit(['/', '\\']).next().unwrap_or(prefix).trim();
            let shell_lower = shell.to_ascii_lowercase();
            let is_shell = matches!(
                shell_lower.as_str(),
                "sh" | "bash" | "zsh" | "fish" | "dash" | "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe"
            );
            if is_shell {
                let rest = trimmed[idx + flag.len()..].trim();
                return strip_matching_outer_quotes(rest);
            }
        }
    }
    trimmed
}

fn strip_matching_outer_quotes(s: &str) -> &str {
    if s.len() >= 2 {
        let bytes = s.as_bytes();
        if (bytes[0] == b'\'' && bytes[s.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[s.len() - 1] == b'"')
        {
            return &s[1..s.len() - 1];
        }
    }
    s
}

/// Produce a friendly Brazilian Portuguese label for a tool call by name and
/// structured input.
pub fn tool_label_for_tool(name: &str, input: &Value) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "bash" | "run_command" | "execute_command" | "shell" | "exec"
    ) {
        let cmd = input
            .get("command")
            .or_else(|| input.get("CommandLine"))
            .or_else(|| input.get("cmd"))
            .and_then(Value::as_str);
        return cmd.map(tool_label_for_command).unwrap_or("Executando comando");
    }

    match lower.as_str() {
        "read" | "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
            "Lendo arquivo"
        }
        "glob" | "grep" | "list_dir" | "find_by_name" | "grep_search" | "ls" => {
            "Procurando arquivos"
        }
        "write" | "write_file" | "edit" | "edit_file" | "replace_file_content"
        | "multi_replace_file_content" => "Editando arquivo",
        _ => "Usando ferramenta",
    }
}

/// Classify a provider or CLI error message into Folio's error codes.
pub fn classify_error(detail: &str) -> AgentErrorCode {
    let lower = detail.to_ascii_lowercase();

    if lower.contains("model is not supported")
        || lower.contains("unsupported model")
        || lower.contains("invalid model")
        || lower.contains("model not found")
        || lower.contains("model_not_found")
        || lower.contains("unknown model")
        || lower.contains("does not have access to model")
    {
        return AgentErrorCode::Model;
    }

    if lower.contains("not logged in")
        || lower.contains("login required")
        || lower.contains("please run `claude")
        || lower.contains("claude auth login")
        || lower.contains("codex login")
        || lower.contains("agy login")
        || lower.contains("unauthenticated")
        || lower.contains("unauthorized")
        || lower.contains("authentication failed")
        || lower.contains("invalid api key")
        || lower.contains("sign in")
        || lower.contains("logged out")
        || lower.contains("401")
    {
        return AgentErrorCode::SignedOut;
    }

    if lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("usage limit")
        || lower.contains("quota")
        || lower.contains("too many requests")
        || lower.contains("429")
        || lower.contains("overloaded")
        || lower.contains("capacity")
        || lower.contains("credit")
        || lower.contains("billing")
    {
        return AgentErrorCode::Limit;
    }

    AgentErrorCode::Failed
}

fn looks_like_permission_denial(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("permission") && lower.contains("denied")
        || lower.contains("user denied")
        || lower.contains("read-only file system")
        || lower.contains("operation not permitted")
        || lower.contains("access is denied")
        || lower.contains("don't ask mode")
        || lower.contains("policy forbids")
}

/// Pure parser for Claude Code's `--output-format stream-json --verbose
/// --include-partial-messages` JSONL stream.
pub struct ClaudeParser {
    chat_id: String,
    turn: u64,
    session_id: Option<String>,
    tools: HashMap<String, String>,
    denied_tools: HashSet<String>,
    streamed_in_message: bool,
    emitted_any_text: bool,
    final_text: String,
    saw_terminal: bool,
}

impl ClaudeParser {
    pub fn new(chat_id: impl Into<String>, turn: u64) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            session_id: None,
            tools: HashMap::new(),
            denied_tools: HashSet::new(),
            streamed_in_message: false,
            emitted_any_text: false,
            final_text: String::new(),
            saw_terminal: false,
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn final_text(&self) -> &str {
        &self.final_text
    }

    pub fn saw_terminal(&self) -> bool {
        self.saw_terminal
    }

    pub fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            return Vec::new();
        };

        if let Some(sid) = obj.get("session_id").and_then(Value::as_str) {
            if !sid.is_empty() {
                self.session_id = Some(sid.to_string());
            }
        }

        let mut events = Vec::new();
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return events;
        };

        match kind {
            "system" => {
                if obj.get("subtype").and_then(Value::as_str) == Some("permission_denied") {
                    if let Some(id) = obj.get("tool_use_id").and_then(Value::as_str) {
                        let label = self
                            .tools
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| {
                                let name =
                                    obj.get("tool_name").and_then(Value::as_str).unwrap_or("");
                                tool_label_for_tool(name, &Value::Null).to_string()
                            });
                        self.denied_tools.insert(id.to_string());
                        events.push(AgentEvent::tool(
                            &self.chat_id,
                            self.turn,
                            id,
                            label,
                            ToolStatus::Denied,
                        ));
                    }
                }
            }
            "stream_event" => {
                if let Some(ev) = obj.get("event") {
                    match ev.get("type").and_then(Value::as_str) {
                        Some("message_start") => {
                            self.streamed_in_message = false;
                        }
                        Some("content_block_delta") => {
                            let delta = ev.get("delta");
                            if delta.and_then(|d| d.get("type")).and_then(Value::as_str)
                                == Some("text_delta")
                            {
                                if let Some(text) =
                                    delta.and_then(|d| d.get("text")).and_then(Value::as_str)
                                {
                                    if !text.is_empty() {
                                        self.streamed_in_message = true;
                                        self.emitted_any_text = true;
                                        self.final_text.push_str(text);
                                        events.push(AgentEvent::text(
                                            &self.chat_id,
                                            self.turn,
                                            text,
                                        ));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "assistant" => {
                if let Some(items) = obj
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    for item in items {
                        match item.get("type").and_then(Value::as_str) {
                            Some("tool_use") => {
                                if let Some(id) = item.get("id").and_then(Value::as_str) {
                                    let name =
                                        item.get("name").and_then(Value::as_str).unwrap_or("");
                                    let input = item.get("input").unwrap_or(&Value::Null);
                                    let label = tool_label_for_tool(name, input).to_string();
                                    self.tools.insert(id.to_string(), label.clone());
                                    events.push(AgentEvent::tool(
                                        &self.chat_id,
                                        self.turn,
                                        id,
                                        label,
                                        ToolStatus::Running,
                                    ));
                                }
                            }
                            Some("text") if !self.streamed_in_message => {
                                if let Some(text) = item.get("text").and_then(Value::as_str) {
                                    if !text.is_empty() {
                                        self.emitted_any_text = true;
                                        self.final_text.push_str(text);
                                        events.push(AgentEvent::text(
                                            &self.chat_id,
                                            self.turn,
                                            text,
                                        ));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                self.streamed_in_message = false;
            }
            "user" => {
                if let Some(items) = obj
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    for item in items {
                        if item.get("type").and_then(Value::as_str) == Some("tool_result") {
                            if let Some(id) = item.get("tool_use_id").and_then(Value::as_str) {
                                if self.denied_tools.contains(id) {
                                    continue;
                                }
                                let label = self
                                    .tools
                                    .get(id)
                                    .cloned()
                                    .unwrap_or_else(|| "Usando ferramenta".to_string());
                                let is_error = item
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let content_str = extract_text_field(item.get("content"));
                                let status = if !is_error {
                                    ToolStatus::Done
                                } else if looks_like_permission_denial(&content_str) {
                                    self.denied_tools.insert(id.to_string());
                                    ToolStatus::Denied
                                } else {
                                    ToolStatus::Failed
                                };
                                events.push(AgentEvent::tool(
                                    &self.chat_id,
                                    self.turn,
                                    id,
                                    label,
                                    status,
                                ));
                            }
                        }
                    }
                }
            }
            "result" => {
                self.saw_terminal = true;
                let is_error = obj
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || obj
                        .get("subtype")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.starts_with("error"));

                if is_error {
                    let detail = obj
                        .get("result")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            obj.get("errors")
                                .and_then(Value::as_array)
                                .and_then(|arr| arr.first())
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("Claude Code failed")
                        .to_string();
                    let code = classify_error(&detail);
                    events.push(AgentEvent::error(&self.chat_id, self.turn, code, detail));
                } else {
                    if !self.emitted_any_text {
                        if let Some(text) = obj.get("result").and_then(Value::as_str) {
                            if !text.is_empty() {
                                self.emitted_any_text = true;
                                self.final_text.push_str(text);
                                events.push(AgentEvent::text(&self.chat_id, self.turn, text));
                            }
                        }
                    }
                    events.push(AgentEvent::done(
                        &self.chat_id,
                        self.turn,
                        self.session_id.clone(),
                    ));
                }
            }
            _ => {}
        }

        events
    }
}

/// Pure parser for Codex's `codex exec --json` JSONL stream.
pub struct CodexParser {
    chat_id: String,
    turn: u64,
    session_id: Option<String>,
    tools: HashMap<String, String>,
    emitted_text: bool,
    all_text: String,
    final_answer: Option<String>,
    saw_terminal: bool,
}

impl CodexParser {
    pub fn new(chat_id: impl Into<String>, turn: u64) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            session_id: None,
            tools: HashMap::new(),
            emitted_text: false,
            all_text: String::new(),
            final_answer: None,
            saw_terminal: false,
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Returns the final answer when present, otherwise all emitted text.
    pub fn final_text(&self) -> &str {
        self.final_answer.as_deref().unwrap_or(&self.all_text)
    }

    pub fn saw_terminal(&self) -> bool {
        self.saw_terminal
    }

    pub fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            return Vec::new();
        };

        let mut events = Vec::new();
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return events;
        };

        match kind {
            "thread.started" => {
                if let Some(tid) = obj.get("thread_id").and_then(Value::as_str) {
                    if !tid.is_empty() {
                        self.session_id = Some(tid.to_string());
                    }
                }
            }
            "item.started" => {
                if let Some(item) = obj.get("item") {
                    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                    match item.get("type").and_then(Value::as_str) {
                        Some("command_execution") if !id.is_empty() => {
                            let cmd = item.get("command").and_then(Value::as_str).unwrap_or("");
                            let label = tool_label_for_command(cmd).to_string();
                            self.tools.insert(id.to_string(), label.clone());
                            events.push(AgentEvent::tool(
                                &self.chat_id,
                                self.turn,
                                id,
                                label,
                                ToolStatus::Running,
                            ));
                        }
                        Some("tool_call") if !id.is_empty() => {
                            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("");
                            // Codex emits `tool_call` ("exec") alongside `command_execution`;
                            // skip it so each command shows once.
                            if tool != "exec" && !tool.is_empty() {
                                let label = tool_label_for_tool(tool, item).to_string();
                                self.tools.insert(id.to_string(), label.clone());
                                events.push(AgentEvent::tool(
                                    &self.chat_id,
                                    self.turn,
                                    id,
                                    label,
                                    ToolStatus::Running,
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "item.completed" => {
                if let Some(item) = obj.get("item") {
                    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                    match item.get("type").and_then(Value::as_str) {
                        Some("command_execution") if !id.is_empty() => {
                            let cmd = item.get("command").and_then(Value::as_str).unwrap_or("");
                            let label = self
                                .tools
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| tool_label_for_command(cmd).to_string());
                            let exit_code = item.get("exit_code").and_then(Value::as_i64);
                            let status_str =
                                item.get("status").and_then(Value::as_str).unwrap_or("");
                            let output = item
                                .get("aggregated_output")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let status = if status_str == "completed" && exit_code == Some(0) {
                                ToolStatus::Done
                            } else if looks_like_permission_denial(output) {
                                ToolStatus::Denied
                            } else {
                                ToolStatus::Failed
                            };
                            events.push(AgentEvent::tool(
                                &self.chat_id,
                                self.turn,
                                id,
                                label,
                                status,
                            ));
                        }
                        Some("tool_call") if !id.is_empty() => {
                            if let Some(label) = self.tools.get(id).cloned() {
                                let status_str =
                                    item.get("status").and_then(Value::as_str).unwrap_or("");
                                let status = if status_str == "failed" {
                                    ToolStatus::Failed
                                } else {
                                    ToolStatus::Done
                                };
                                events.push(AgentEvent::tool(
                                    &self.chat_id,
                                    self.turn,
                                    id,
                                    label,
                                    status,
                                ));
                            }
                        }
                        Some("agent_message") => {
                            if let Some(text) = item.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    let delta = if self.emitted_text {
                                        format!("\n\n{text}")
                                    } else {
                                        text.to_string()
                                    };
                                    self.emitted_text = true;
                                    self.all_text.push_str(&delta);
                                    if item.get("phase").and_then(Value::as_str)
                                        == Some("final_answer")
                                    {
                                        self.final_answer = Some(text.to_string());
                                    }
                                    events.push(AgentEvent::text(&self.chat_id, self.turn, delta));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "turn.completed" => {
                self.saw_terminal = true;
                events.push(AgentEvent::done(
                    &self.chat_id,
                    self.turn,
                    self.session_id.clone(),
                ));
            }
            "turn.failed" => {
                self.saw_terminal = true;
                let detail = obj
                    .get("error")
                    .and_then(|e| e.get("message").and_then(Value::as_str).or_else(|| e.as_str()))
                    .or_else(|| obj.get("message").and_then(Value::as_str))
                    .unwrap_or("Codex turn failed")
                    .to_string();
                let code = classify_error(&detail);
                events.push(AgentEvent::error(&self.chat_id, self.turn, code, detail));
            }
            "error" => {
                self.saw_terminal = true;
                let detail = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        obj.get("error")
                            .and_then(|e| e.get("message").and_then(Value::as_str))
                    })
                    .unwrap_or("Codex error")
                    .to_string();
                let code = classify_error(&detail);
                events.push(AgentEvent::error(&self.chat_id, self.turn, code, detail));
            }
            _ => {}
        }

        events
    }
}

/// Pure parser for Antigravity's ACP (`agy acp`) JSON-RPC stream.
pub struct AgyParser {
    chat_id: String,
    turn: u64,
    prompt_request_id: u64,
    session_id: Option<String>,
    tools: HashMap<String, String>,
    tool_statuses: HashMap<String, ToolStatus>,
    denied_tools: HashSet<String>,
    final_text: String,
    saw_terminal: bool,
}

impl AgyParser {
    pub fn new(chat_id: impl Into<String>, turn: u64, prompt_request_id: u64) -> Self {
        Self {
            chat_id: chat_id.into(),
            turn,
            prompt_request_id,
            session_id: None,
            tools: HashMap::new(),
            tool_statuses: HashMap::new(),
            denied_tools: HashSet::new(),
            final_text: String::new(),
            saw_terminal: false,
        }
    }

    pub fn set_session_id(&mut self, session_id: String) {
        self.session_id = Some(session_id);
    }

    pub fn mark_denied(&mut self, tool_call_id: &str) {
        self.denied_tools.insert(tool_call_id.to_string());
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn final_text(&self) -> &str {
        &self.final_text
    }

    pub fn saw_terminal(&self) -> bool {
        self.saw_terminal
    }

    pub fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            return Vec::new();
        };

        let mut events = Vec::new();

        // Capture sessionId from session/new or session/resume responses.
        if let Some(sid) = obj
            .get("result")
            .and_then(|r| r.get("sessionId"))
            .and_then(Value::as_str)
        {
            if !sid.is_empty() {
                self.session_id = Some(sid.to_string());
            }
        }

        // Check if this is the response to our `session/prompt` request.
        if obj.get("method").is_none()
            && obj.get("id").and_then(Value::as_u64) == Some(self.prompt_request_id)
        {
            self.saw_terminal = true;
            if let Some(err) = obj.get("error") {
                let detail = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Antigravity ACP error")
                    .to_string();
                let code = classify_error(&detail);
                events.push(AgentEvent::error(&self.chat_id, self.turn, code, detail));
            } else {
                events.push(AgentEvent::done(
                    &self.chat_id,
                    self.turn,
                    self.session_id.clone(),
                ));
            }
            return events;
        }

        if obj.get("method").and_then(Value::as_str) != Some("session/update") {
            return events;
        }

        if let Some(sid) = obj
            .get("params")
            .and_then(|p| p.get("sessionId"))
            .and_then(Value::as_str)
        {
            if !sid.is_empty() && self.session_id.is_none() {
                self.session_id = Some(sid.to_string());
            }
        }

        let Some(update) = obj.get("params").and_then(|p| p.get("update")) else {
            return events;
        };

        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if let Some(text) = update
                    .get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                {
                    if !text.is_empty() {
                        self.final_text.push_str(text);
                        events.push(AgentEvent::text(&self.chat_id, self.turn, text));
                    }
                }
            }
            Some("tool_call" | "tool_call_update") => {
                let Some(id) = update.get("toolCallId").and_then(Value::as_str) else {
                    return events;
                };
                let name = update.get("name").and_then(Value::as_str).unwrap_or("");
                let label = if let Some(existing) = self.tools.get(id) {
                    existing.clone()
                } else {
                    let computed = if let Some(cmd) = extract_command_line(update) {
                        tool_label_for_command(cmd)
                    } else {
                        let input = update
                            .get("rawInput")
                            .or_else(|| update.get("args"))
                            .unwrap_or(&Value::Null);
                        tool_label_for_tool(name, input)
                    };
                    let s = computed.to_string();
                    self.tools.insert(id.to_string(), s.clone());
                    s
                };

                let status_str = update.get("status").and_then(Value::as_str).unwrap_or("");
                let status = match status_str {
                    "pending" | "in_progress" => ToolStatus::Running,
                    "completed" => ToolStatus::Done,
                    "failed" => {
                        let raw_out = extract_text_field(update.get("rawOutput"));
                        if self.denied_tools.contains(id) || looks_like_permission_denial(&raw_out)
                        {
                            self.denied_tools.insert(id.to_string());
                            ToolStatus::Denied
                        } else {
                            ToolStatus::Failed
                        }
                    }
                    _ => return events,
                };

                if self.tool_statuses.get(id) == Some(&status) {
                    return events;
                }
                self.tool_statuses.insert(id.to_string(), status);
                events.push(AgentEvent::tool(&self.chat_id, self.turn, id, label, status));
            }
            _ => {}
        }

        events
    }
}

fn extract_text_field(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(map)) => map
            .get("output")
            .or_else(|| map.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_FIXTURE: &str = include_str!("fixtures/claude_turn.jsonl");
    const CODEX_FIXTURE: &str = include_str!("fixtures/codex_turn.jsonl");
    const AGY_FIXTURE: &str = include_str!("fixtures/agy_turn.jsonl");

    #[test]
    fn labels_understand_the_full_path_of_the_cli() {
        for cmd in [
            "/data/agent/bin/folio-pdf merge a.pdf b.pdf",
            r#""/home/a b/bin/folio-pdf" merge a.pdf"#,
            r#"/usr/bin/zsh -lc '"/home/a b/bin/folio-pdf" merge a.pdf'"#,
            r#""C:/Users/Ana B/bin/folio-pdf.exe" merge a.pdf"#,
        ] {
            assert_eq!(tool_label_for_command(cmd), "Mesclando PDFs", "{cmd}");
        }
    }

    #[test]
    fn friendly_portuguese_labels_never_leak_raw_commands() {
        assert_eq!(
            tool_label_for_command("folio-pdf merge a.pdf b.pdf -o out.pdf"),
            "Mesclando PDFs"
        );
        assert_eq!(
            tool_label_for_command("/usr/bin/zsh -lc 'folio-pdf split doc.pdf --pages 1-3'"),
            "Dividindo PDF"
        );
        assert_eq!(
            tool_label_for_command(r#"cmd /c "folio-pdf convert paper.pdf --json""#),
            "Convertendo para nota"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf info doc.pdf --json"),
            "Lendo informações do PDF"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf rotate doc.pdf --angle 90"),
            "Girando páginas"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf organize doc.pdf --pages 2,1"),
            "Organizando páginas"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf watermark doc.pdf --text Rascunho"),
            "Colocando marca d'água"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf number doc.pdf"),
            "Numerando páginas"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf unlock secret.pdf"),
            "Removendo a senha"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf note --title 'Resumo' --text 'Linha 1\nLinha 2'"),
            "Escrevendo uma nota"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf future-cmd arg"),
            "Usando o Folio"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf app show protect-pdf secret.pdf"),
            "Abrindo ferramenta no Folio"
        );
        assert_eq!(
            tool_label_for_command("folio-pdf app open out.pdf --page 2"),
            "Abrindo no Folio"
        );
        assert_eq!(
            tool_label_for_command("touch /tmp/secret.txt"),
            "Executando comando"
        );
    }

    #[test]
    fn classifies_provider_errors() {
        assert_eq!(
            classify_error("model is not supported when using Codex with a ChatGPT account"),
            AgentErrorCode::Model
        );
        assert_eq!(
            classify_error("Error: Not logged in. Please run `claude auth login`."),
            AgentErrorCode::SignedOut
        );
        assert_eq!(
            classify_error("429 Too Many Requests: rate limit exceeded"),
            AgentErrorCode::Limit
        );
        assert_eq!(
            classify_error("unexpected internal failure"),
            AgentErrorCode::Failed
        );
    }

    #[test]
    fn claude_fixture_maps_allowed_denied_text_and_session_id() {
        let mut parser = ClaudeParser::new("chat-1", 1);
        let events: Vec<AgentEvent> = CLAUDE_FIXTURE
            .lines()
            .flat_map(|line| parser.parse_line(line))
            .collect();

        // First tool ran (`folio-pdf --version`) -> Running then Done.
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            AgentEventKind::Tool { id, label, status: ToolStatus::Running }
            if id == "toolu_001" && label == "Usando o Folio"
        )));
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            AgentEventKind::Tool { id, status: ToolStatus::Done, .. }
            if id == "toolu_001"
        )));

        // Denied commands (`touch`, compound `;`, redirect `>`) -> Denied, never raw cmd.
        let denied_ids: Vec<&str> = events
            .iter()
            .filter_map(|e| match &e.kind {
                AgentEventKind::Tool {
                    id,
                    label,
                    status: ToolStatus::Denied,
                } => {
                    assert!(!label.contains("touch"));
                    assert!(!label.contains("evil"));
                    Some(id.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(denied_ids.len(), 3);

        // Streamed text arrived without duplication.
        assert!(parser.final_text().contains("mangaba"));
        assert_eq!(parser.final_text().matches("mangaba").count(), 1);

        // Done carries session_id.
        assert!(matches!(
            events.last().map(|e| &e.kind),
            Some(AgentEventKind::Done {
                session_id: Some(sid),
                ..
            }) if sid == "00000000-0000-4000-8000-000000000001"
        ));
    }

    #[test]
    fn codex_fixture_maps_commands_text_and_thread_id() {
        let mut parser = CodexParser::new("chat-2", 2);
        let events: Vec<AgentEvent> = CODEX_FIXTURE
            .lines()
            .flat_map(|line| parser.parse_line(line))
            .collect();

        // `tool_call` ("exec") is skipped, leaving only the two `command_execution` tools.
        let running: Vec<&str> = events
            .iter()
            .filter_map(|e| match &e.kind {
                AgentEventKind::Tool {
                    label,
                    status: ToolStatus::Running,
                    ..
                } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(running, vec!["Usando o Folio", "Executando comando"]);

        // Final answer preferred for automations.
        assert!(parser.final_text().contains("caju"));
        assert!(!parser.final_text().contains("Vou executar"));

        assert!(matches!(
            events.last().map(|e| &e.kind),
            Some(AgentEventKind::Done {
                session_id: Some(sid),
                ..
            }) if sid == "00000000-0000-4000-8000-000000000001"
        ));
    }

    #[test]
    fn codex_maps_model_error_and_sandbox_denial() {
        let mut parser = CodexParser::new("chat-err", 1);
        let events = parser.parse_line(
            r#"{"type":"turn.failed","error":{"message":"The model is not supported when using Codex with a ChatGPT account."}}"#,
        );
        assert_eq!(
            events,
            vec![AgentEvent::error(
                "chat-err",
                1,
                AgentErrorCode::Model,
                "The model is not supported when using Codex with a ChatGPT account."
            )]
        );

        let mut p2 = CodexParser::new("chat-ro", 1);
        let denied = p2.parse_line(
            r#"{"type":"item.completed","item":{"id":"item_3","type":"command_execution","command":"/bin/sh -lc 'touch /tmp/x'","aggregated_output":"touch: cannot touch '/tmp/x': Read-only file system\n","exit_code":1,"status":"failed"}}"#,
        );
        assert_eq!(
            denied,
            vec![AgentEvent::tool(
                "chat-ro",
                1,
                "item_3",
                "Executando comando",
                ToolStatus::Denied
            )]
        );
    }

    #[test]
    fn agy_fixture_maps_merge_denied_text_and_done() {
        let mut parser = AgyParser::new("chat-3", 1, 3);
        let events: Vec<AgentEvent> = AGY_FIXTURE
            .lines()
            .flat_map(|line| parser.parse_line(line))
            .collect();

        // Deduplicated tool statuses: call_001 -> Running, Done ("Mesclando PDFs");
        // call_002 -> Running, Denied.
        let tool_events: Vec<(&str, &str, ToolStatus)> = events
            .iter()
            .filter_map(|e| match &e.kind {
                AgentEventKind::Tool { id, label, status } => {
                    Some((id.as_str(), label.as_str(), *status))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tool_events,
            vec![
                ("call_001", "Mesclando PDFs", ToolStatus::Running),
                ("call_001", "Mesclando PDFs", ToolStatus::Done),
                ("call_002", "Usando o Folio", ToolStatus::Running),
                ("call_002", "Usando o Folio", ToolStatus::Denied),
            ]
        );

        // Thought chunk ignored; message chunks concatenated.
        assert_eq!(parser.final_text(), "Pronto! Mesclei os dois PDFs.");

        assert!(matches!(
            events.last().map(|e| &e.kind),
            Some(AgentEventKind::Done {
                session_id: Some(sid),
                ..
            }) if sid == "00000000-0000-4000-8000-000000000001"
        ));
    }

    #[test]
    fn agent_event_serializes_matching_typescript_contract() {
        let done_json = serde_json::to_value(AgentEvent::done(
            "c1",
            2,
            Some("sess-9".to_string()),
        ))
        .unwrap();
        assert_eq!(
            done_json,
            serde_json::json!({
                "chatId": "c1",
                "turn": 2,
                "type": "done",
                "sessionId": "sess-9",
                "denied": false
            })
        );

        let tool_json = serde_json::to_value(AgentEvent::tool(
            "c1",
            2,
            "t1",
            "Mesclando PDFs",
            ToolStatus::Running,
        ))
        .unwrap();
        assert_eq!(
            tool_json,
            serde_json::json!({
                "chatId": "c1",
                "turn": 2,
                "type": "tool",
                "id": "t1",
                "label": "Mesclando PDFs",
                "status": "running"
            })
        );

        let err_json = serde_json::to_value(AgentEvent::error(
            "c1",
            2,
            AgentErrorCode::SignedOut,
            "not logged in",
        ))
        .unwrap();
        assert_eq!(
            err_json,
            serde_json::json!({
                "chatId": "c1",
                "turn": 2,
                "type": "error",
                "code": "signed_out",
                "detail": "not logged in"
            })
        );
    }
}
