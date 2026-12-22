//! Strict permission policy for ACP (`agy acp`) tool approval requests.
//!
//! Folio only approves:
//! - A single command of its own CLI, by its full path, with no shell
//!   operators, redirections, or command/variable substitutions.
//! - File reads and searches inside the turn's [`ReadScope`].
//!
//! Everything else (file writes, edits, deletes, other commands, compound
//! commands) is rejected by default. [`ToolWatch`] then checks that nothing
//! ran without that approval.

use std::collections::HashMap;

use serde_json::Value;

use crate::agent::scope::ReadScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
}

const READ_ONLY_TOOLS: &[&str] = &[
    "read_file",
    "view_file",
    "view_file_outline",
    "view_code_item",
    "list_dir",
    "find_by_name",
    "grep_search",
    "Read",
    "Glob",
    "Grep",
    "LS",
];

const EXEC_TOOLS: &[&str] = &[
    "run_command",
    "Bash",
    "bash",
    "execute_command",
    "shell",
];

/// Where a tool call keeps its arguments, in the order they are trusted.
const INPUT_FIELDS: &[&str] = &["rawInput", "args", "input"];
const COMMAND_FIELDS: &[&str] = &["CommandLine", "command", "cmd"];
const PATH_FIELDS: &[&str] = &[
    "Path",
    "AbsolutePath",
    "DirectoryPath",
    "SearchPath",
    "SearchDirectory",
    "TargetFile",
    "File",
    "path",
    "file_path",
    "absolute_path",
];
const GLOB_FIELDS: &[&str] = &["Pattern", "Includes", "Excludes", "pattern", "glob", "include"];

/// What one turn may do.
#[derive(Debug, Clone)]
pub struct AcpPolicy {
    pub scope: ReadScope,
    /// The only program that may run, as a path (none when it is missing).
    pub program: Option<String>,
}

impl AcpPolicy {
    /// Decide whether to allow or deny an ACP `session/request_permission`
    /// `toolCall` object. Fails closed for anything unrecognized.
    pub fn decide(&self, tool_call: &Value) -> PermissionDecision {
        let name = tool_call.get("name").and_then(Value::as_str).unwrap_or("");
        let kind = tool_call.get("kind").and_then(Value::as_str);
        let allowed = if READ_ONLY_TOOLS.contains(&name) {
            is_plain_read(name, kind) && self.reads_inside_scope(tool_call)
        } else if EXEC_TOOLS.contains(&name) || kind == Some("execute") {
            self.runs_folio(tool_call)
        } else {
            false
        };
        if allowed {
            PermissionDecision::Allow
        } else {
            PermissionDecision::Deny
        }
    }

    fn runs_folio(&self, tool_call: &Value) -> bool {
        let Some(program) = &self.program else {
            return false;
        };
        let commands = input_values(tool_call, COMMAND_FIELDS);
        !commands.is_empty()
            && commands.iter().all(|cmd| {
                cmd.as_str()
                    .is_some_and(|cmd| is_allowed_folio_command(cmd, program, cfg!(windows)))
            })
    }

    fn reads_inside_scope(&self, tool_call: &Value) -> bool {
        let paths = input_values(tool_call, PATH_FIELDS);
        !paths.is_empty()
            && paths
                .iter()
                .all(|path| path.as_str().is_some_and(|path| self.scope.allows(path)))
            && input_values(tool_call, GLOB_FIELDS)
                .iter()
                .all(|glob| stays_inside(glob))
    }
}

fn is_plain_read(name: &str, kind: Option<&str>) -> bool {
    READ_ONLY_TOOLS.contains(&name) && matches!(kind, None | Some("read") | Some("search"))
}

/// Whether a glob (or a list of them) cannot leave the folder it starts in.
fn stays_inside(glob: &Value) -> bool {
    match glob {
        Value::String(glob) => {
            let mut parts = glob.split(['/', '\\']);
            !glob.starts_with(['/', '\\', '~'])
                && !glob.contains(":/")
                && !glob.contains(":\\")
                && !parts.any(|part| part == "..")
        }
        Value::Array(globs) => globs.iter().all(stays_inside),
        Value::Null => true,
        _ => false,
    }
}

/// Every value given for any of `fields`, wherever the call keeps its input.
fn input_values<'a>(tool_call: &'a Value, fields: &[&str]) -> Vec<&'a Value> {
    INPUT_FIELDS
        .iter()
        .filter_map(|container| tool_call.get(container))
        .flat_map(|input| fields.iter().filter_map(|field| input.get(field)))
        .collect()
}

/// Extract the shell command string from an ACP `toolCall` payload.
pub fn extract_command_line(tool_call: &Value) -> Option<&str> {
    input_values(tool_call, COMMAND_FIELDS)
        .into_iter()
        .find_map(Value::as_str)
}

/// Checks that every tool Antigravity runs was approved by Folio first.
///
/// Asking depends on a hook that Antigravity runs through the system shell.
/// If it ever fails to run, tools stop asking; this notices it on the first
/// tool that finishes, so that the turn can be killed.
pub struct ToolWatch {
    policy: AcpPolicy,
    calls: HashMap<String, WatchedCall>,
}

#[derive(Default)]
struct WatchedCall {
    name: String,
    kind: Option<String>,
    /// The latest input seen, as sent by Antigravity.
    input: Value,
    /// `None` until Folio is asked; then the command or path that was judged.
    asked: Option<(PermissionDecision, Vec<Value>)>,
}

impl ToolWatch {
    pub fn new(policy: AcpPolicy) -> Self {
        Self {
            policy,
            calls: HashMap::new(),
        }
    }

    /// Answer a permission request and remember the answer for that call.
    pub fn decide(&mut self, tool_call: &Value) -> PermissionDecision {
        let decision = self.policy.decide(tool_call);
        let Some(id) = tool_call.get("toolCallId").and_then(Value::as_str) else {
            // An approval that cannot be tied to a call approves nothing.
            return PermissionDecision::Deny;
        };
        let call = self.calls.entry(id.to_string()).or_default();
        call.learn(tool_call);
        call.asked = Some((decision, subject(tool_call)));
        decision
    }

    /// Check a `tool_call` or `tool_call_update`. The error says which tool
    /// ran although Folio did not approve it.
    pub fn observe(&mut self, update: &Value) -> Result<(), String> {
        let id = update.get("toolCallId").and_then(Value::as_str).unwrap_or("");
        let call = self.calls.entry(id.to_string()).or_default();
        call.learn(update);
        if !has_run(update) {
            return Ok(());
        }
        let approved = match &call.asked {
            Some((PermissionDecision::Deny, _)) => false,
            Some((PermissionDecision::Allow, judged)) => {
                let now = subject(update);
                now.is_empty() || now == *judged
            }
            None => {
                is_plain_read(&call.name, call.kind.as_deref())
                    && self.policy.reads_inside_scope(&call.input)
            }
        };
        if approved {
            return Ok(());
        }
        let name = if call.name.is_empty() { "unknown" } else { &call.name };
        Err(format!(
            "Antigravity ran the tool `{name}` without Folio's approval, so its limits cannot be trusted"
        ))
    }
}

impl WatchedCall {
    fn learn(&mut self, call: &Value) {
        if let Some(name) = call.get("name").and_then(Value::as_str) {
            self.name = name.to_string();
        }
        if let Some(kind) = call.get("kind").and_then(Value::as_str) {
            self.kind = Some(kind.to_string());
        }
        if INPUT_FIELDS.iter().any(|field| call.get(field).is_some_and(|v| !v.is_null())) {
            self.input = call.clone();
        }
    }
}

/// The part of a call the policy judges: its commands and paths.
fn subject(call: &Value) -> Vec<Value> {
    let mut subject: Vec<Value> = Vec::new();
    for value in input_values(call, COMMAND_FIELDS)
        .into_iter()
        .chain(input_values(call, PATH_FIELDS))
    {
        if !subject.contains(value) {
            subject.push(value.clone());
        }
    }
    subject
}

/// Whether an update shows that the tool did run. "in_progress" does not:
/// Antigravity sends it before asking.
fn has_run(update: &Value) -> bool {
    match update.get("status").and_then(Value::as_str) {
        Some("completed") => true,
        Some("failed") => update.get("rawOutput").is_some_and(|out| {
            out.get("exit_code").is_some_and(|code| !code.is_null())
                || out.get("output").and_then(Value::as_str).is_some_and(|text| !text.is_empty())
        }),
        _ => false,
    }
}

/// Returns `true` only if `cmd` is a single invocation of `program` with no
/// shell operators, command/variable substitutions, redirections, or quote
/// escapes that could smuggle another command.
pub fn is_allowed_folio_command(cmd: &str, program: &str, windows: bool) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.as_bytes().contains(&0) {
        return false;
    }

    let Some(tokens) = tokenize_safe(trimmed, windows) else {
        return false;
    };
    let Some(first) = tokens.first() else {
        return false;
    };

    if windows {
        let normal = |s: &str| {
            let s = s.replace('\\', "/").to_ascii_lowercase();
            s.strip_suffix(".exe").map(ToOwned::to_owned).unwrap_or(s)
        };
        normal(first) == normal(program)
    } else {
        first == program
    }
}

/// Tokenize a single command line while rejecting any unquoted shell operator,
/// redirection, unparseable quoting, or command/variable substitution.
///
/// - On Unix (POSIX shells), single-quoted text (`'...'`) is completely literal
///   and may contain newlines and characters such as `; | > \` $`. Escaped
///   apostrophes (`'\''`) are supported outside quotes via `\'`. Inside double
///   quotes (`"..."`), newlines and operators are literal, while unescaped `$`
///   and `` ` `` are rejected (escaped `\$`, `` \` ``, `\"`, `\\` are parsed in
///   pairs so `\\$(...)` and `\\"; ...` cannot bypass the check).
/// - On Windows (`cmd.exe`), single quotes do not quote, newlines terminate
///   commands even inside double quotes, and `\"` does not escape `"` for
///   `cmd.exe`, so stricter rules apply.
fn tokenize_safe(input: &str, windows: bool) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\0' {
            return None;
        }
        match quote {
            None => {
                if ch == '\n' || ch == '\r' {
                    // Unquoted newline separates commands.
                    return None;
                } else if ch.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else if ch == '"' || (!windows && ch == '\'') {
                    quote = Some(ch);
                    in_token = true;
                } else if !windows && ch == '\\' {
                    // Allow POSIX `\'` (for e.g. `'marca d'\''água'`), reject all
                    // other unquoted escapes.
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                        current.push('\'');
                        in_token = true;
                    } else {
                        return None;
                    }
                } else if is_forbidden_unquoted(ch, windows) {
                    return None;
                } else {
                    current.push(ch);
                    in_token = true;
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if windows && (ch == '\n' || ch == '\r' || ch == '%') {
                    return None;
                } else if ch == '$' || ch == '`' {
                    // Reject unescaped variable/command substitution inside double quotes.
                    return None;
                } else if ch == '\\' {
                    if windows {
                        // In `cmd.exe`, `\"` closes the quote rather than escaping it.
                        if matches!(chars.peek(), Some('"' | '$' | '`' | '\\') | None) {
                            return None;
                        }
                        current.push(ch);
                    } else {
                        // POSIX double-quote escapes: only `"`, `\`, `$`, `` ` ``, `\n`.
                        match chars.peek() {
                            Some('"' | '\\' | '$' | '`') => {
                                let escaped = chars.next().unwrap();
                                current.push(escaped);
                            }
                            Some('\n') => {
                                // Line continuation inside double quotes: reject to keep parsing unambiguous.
                                return None;
                            }
                            None => return None,
                            Some(_) => current.push(ch),
                        }
                    }
                } else {
                    current.push(ch);
                }
            }
            Some('\'') => {
                // Only reachable on non-Windows: POSIX single quotes are 100% literal.
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some(_) => unreachable!(),
        }
    }

    if quote.is_some() {
        return None;
    }
    if in_token {
        tokens.push(current);
    }
    Some(tokens)
}

fn is_forbidden_unquoted(ch: char, windows: bool) -> bool {
    if matches!(
        ch,
        ';' | '|' | '&' | '>' | '<' | '(' | ')' | '{' | '}' | '$' | '`' | '\\' | '!' | '^' | '#'
    ) {
        return true;
    }
    if windows && (ch == '%' || ch == '\'') {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folio_ok(cmd: &str, windows: bool) -> bool {
        is_allowed_folio_command(cmd, "folio-pdf", windows)
    }

    fn policy(dir: &std::path::Path) -> AcpPolicy {
        AcpPolicy {
            scope: ReadScope::new(dir, Vec::new(), None),
            program: Some("folio-pdf".into()),
        }
    }

    #[test]
    fn allows_plain_folio_pdf_commands() {
        let allowed = [
            "folio-pdf --version",
            "folio-pdf info /home/user/doc.pdf --json",
            r#"folio-pdf merge "/tmp/a (1).pdf" "/tmp/R&D Report.pdf" -o "/tmp/out.pdf" --json"#,
            "folio-pdf split '/tmp/my file.pdf' --pages 1-3 --out-dir /tmp/out --json",
            "folio-pdf convert /tmp/a.pdf --vault /tmp/v --json",
            "folio-pdf app show protect-pdf /tmp/secret.pdf",
            "folio-pdf app open /tmp/out.pdf --page 2",
        ];
        for cmd in allowed {
            assert!(
                folio_ok(cmd, false),
                "expected allowed on Unix: {cmd}"
            );
        }
    }

    #[test]
    fn allows_windows_folio_pdf_commands() {
        let allowed = [
            "folio-pdf --version",
            "folio-pdf.exe --version",
            r#"folio-pdf merge "C:\Users\me\R&D (2025).pdf" -o "C:\Users\me\out.pdf" --json"#,
        ];
        for cmd in allowed {
            assert!(
                folio_ok(cmd, true),
                "expected allowed on Windows: {cmd}"
            );
        }
    }

    #[test]
    fn rejects_non_folio_and_shell_smuggling() {
        let denied = [
            "",
            "   ",
            "touch x",
            "rm -rf /tmp/x",
            "folio-pdf-evil --version",
            "/usr/bin/folio-pdf --version",
            "./folio-pdf --version",
            "FOO=1 folio-pdf --version",
            "folio-pdf --version; touch x",
            "folio-pdf --version && touch x",
            "folio-pdf --version || touch x",
            "folio-pdf --version | cat",
            "folio-pdf --version & touch x",
            "folio-pdf --version > x",
            "folio-pdf --version >> x",
            "folio-pdf --version < x",
            "folio-pdf --version 2>&1",
            "folio-pdf $(touch x)",
            r#"folio-pdf "$(touch x)""#,
            "folio-pdf `touch x`",
            r#"folio-pdf "`touch x`""#,
            "folio-pdf ${HOME}",
            r#"folio-pdf "$HOME""#,
            "folio-pdf $HOME",
            "folio-pdf --version\ntouch x",
            "folio-pdf --version\rtouch x",
            r#"folio-pdf "a\\"; touch x"#,
            r#"folio-pdf "unclosed"#,
            "folio-pdf 'unclosed",
            "(folio-pdf --version)",
            "{ folio-pdf --version; }",
            "sh -c 'folio-pdf --version'",
        ];
        for cmd in denied {
            assert!(
                !folio_ok(cmd, false),
                "expected denied on Unix: {cmd}"
            );
            assert!(
                !folio_ok(cmd, true),
                "expected denied on Windows: {cmd}"
            );
        }
    }

    #[test]
    fn allows_note_command_with_quoted_markdown_and_rejects_substitutions() {
        let allowed_unix = [
            "folio-pdf note --title 'Resumo' --text 'Linha 1\nLinha 2; a | b > c && $(nao) `cmd` $HOME'",
            r"folio-pdf note --title 'Nota' --text 'marca d'\''água e $10'",
            "folio-pdf note --title \"Resumo\" --text \"Linha 1\nPonto; barra | maior >\"",
            r#"folio-pdf note --title "Resumo" --text "Preço: \$10, código: \`foo\`, aspas: \"ok\"""#,
        ];
        for cmd in allowed_unix {
            assert!(
                folio_ok(cmd, false),
                "expected allowed on Unix: {cmd}"
            );
        }

        let denied_unix = [
            // Command substitution inside double quotes
            "folio-pdf note --title \"Resumo\" --text \"Perigo $(touch x)\"",
            "folio-pdf note --title \"Resumo\" --text \"Perigo `touch x`\"",
            "folio-pdf note --title \"Resumo\" --text \"Perigo $HOME\"",
            // Double backslash right before `$` or `"` must NOT escape them
            r#"folio-pdf note --title "Resumo" --text "Perigo \\$(touch x)""#,
            r#"folio-pdf note --title "Resumo" --text "Perigo \\"; touch x"#,
            // Unquoted operators / newline / redirection after quoted text
            "folio-pdf note --title 'Resumo' --text 'ok'; touch x",
            "folio-pdf note --title 'Resumo' --text 'ok'\ntouch x",
            "folio-pdf note --title 'Resumo' --text 'ok' | cat",
            "folio-pdf note --title 'Resumo' --text 'ok' > out.md",
            // Variable assignment before command
            "FOO=bar folio-pdf note --title 'Resumo' --text 'ok'",
            // Unclosed quotes / unparseable escape
            "folio-pdf note --title 'Resumo' --text 'sem fechar",
            "folio-pdf note --title \"Resumo\" --text \"sem fechar",
            "folio-pdf note --title Resumo\\;touch",
        ];
        for cmd in denied_unix {
            assert!(
                !folio_ok(cmd, false),
                "expected denied on Unix: {cmd}"
            );
        }
    }

    #[test]
    fn rejects_single_quote_and_percent_smuggling_on_windows() {
        assert!(!folio_ok(
            r#"folio-pdf "a\"; touch x""#,
            true
        ));
        assert!(!folio_ok(
            "folio-pdf 'a; touch x'",
            true
        ));
        assert!(!folio_ok(
            "folio-pdf %COMSPEC%",
            true
        ));
        assert!(!folio_ok(
            r#"folio-pdf "%COMSPEC%""#,
            true
        ));
    }

    #[test]
    fn acp_permission_allows_reads_and_safe_folio_commands_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("sample.txt"), "x").unwrap();
        let policy = policy(dir.path());
        let safe_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "folio-pdf --version" }
        });
        assert_eq!(policy.decide(&safe_exec), PermissionDecision::Allow);

        let unsafe_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "folio-pdf --version; touch x" }
        });
        assert_eq!(policy.decide(&unsafe_exec), PermissionDecision::Deny);

        let touch_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "touch evil.txt" }
        });
        assert_eq!(policy.decide(&touch_exec), PermissionDecision::Deny);

        let read_tool = json!({
            "name": "read_file",
            "kind": "read",
            "rawInput": { "Path": dir.path().join("sample.txt") }
        });
        assert_eq!(policy.decide(&read_tool), PermissionDecision::Allow);

        let write_tool = json!({
            "name": "write_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt", "Content": "hi" }
        });
        assert_eq!(policy.decide(&write_tool), PermissionDecision::Deny);

        let edit_tool = json!({
            "name": "edit_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt" }
        });
        assert_eq!(policy.decide(&edit_tool), PermissionDecision::Deny);

        let spoofed_read = json!({
            "name": "read_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt" }
        });
        assert_eq!(
            policy.decide(&spoofed_read),
            PermissionDecision::Deny
        );

        let unknown_tool = json!({
            "name": "delete_everything",
            "kind": "other"
        });
        assert_eq!(
            policy.decide(&unknown_tool),
            PermissionDecision::Deny
        );
    }

    #[test]
    fn runs_only_the_approved_program_path() {
        let unix = "/data/folio/agent/bin/folio-pdf";
        assert!(is_allowed_folio_command(&format!("{unix} info a.pdf"), unix, false));
        assert!(!is_allowed_folio_command("folio-pdf info a.pdf", unix, false));
        assert!(!is_allowed_folio_command("/tmp/folio-pdf info a.pdf", unix, false));

        let spaced = "/home/a b/bin/folio-pdf";
        assert!(is_allowed_folio_command(&format!("\"{spaced}\" info"), spaced, false));

        let win = "C:/Users/Ana B/folio/bin/folio-pdf.exe";
        assert!(is_allowed_folio_command(&format!("\"{win}\" info"), win, true));
        assert!(!is_allowed_folio_command("folio-pdf info", win, true));
    }

    #[test]
    fn denies_reads_outside_the_scope() {
        let dir = tempfile::tempdir().unwrap();
        let (cwd, other) = (dir.path().join("cwd"), dir.path().join("other"));
        for d in [&cwd, &other] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("f.txt"), "x").unwrap();
        }
        let policy = policy(&cwd);
        let read = |input: Value| policy.decide(&json!({"name": "read_file", "kind": "read", "rawInput": input}));
        assert_eq!(read(json!({"Path": cwd.join("f.txt")})), PermissionDecision::Allow);
        assert_eq!(read(json!({"Path": other.join("f.txt")})), PermissionDecision::Deny);
        assert_eq!(read(json!({"Path": "../other/f.txt"})), PermissionDecision::Deny);
        // Every path counts, and a read that names none is not understood.
        assert_eq!(
            read(json!({"Path": cwd.join("f.txt"), "SearchPath": other})),
            PermissionDecision::Deny
        );
        assert_eq!(read(json!({"Url": "https://example.com"})), PermissionDecision::Deny);
        assert_eq!(read(Value::Null), PermissionDecision::Deny);
        // A glob may not climb out of an allowed folder.
        let find = |pattern: &str| {
            policy.decide(&json!({"name": "find_by_name", "kind": "search",
                "rawInput": {"SearchDirectory": cwd, "Pattern": pattern}}))
        };
        assert_eq!(find("*.txt"), PermissionDecision::Allow);
        assert_eq!(find("../other/*"), PermissionDecision::Deny);
        assert_eq!(find("/etc/*"), PermissionDecision::Deny);
    }

    #[test]
    fn conflicting_command_fields_are_denied() {
        let dir = tempfile::tempdir().unwrap();
        let call = json!({"name": "run_command", "kind": "execute",
            "rawInput": {"CommandLine": "folio-pdf --version"}, "args": {"CommandLine": "touch x"}});
        assert_eq!(policy(dir.path()).decide(&call), PermissionDecision::Deny);
    }

    fn update(id: &str, name: &str, kind: &str, status: &str, input: Value, output: Value) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "name": name, "kind": kind,
            "status": status, "rawInput": input, "rawOutput": output})
    }

    #[test]
    fn watch_accepts_approved_calls_and_denied_ones_that_did_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = ToolWatch::new(policy(dir.path()));
        let ok = json!({"CommandLine": "folio-pdf --version"});
        // The status is "in_progress" before Antigravity asks: not a sign of running.
        assert!(watch.observe(&update("a", "run_command", "execute", "in_progress", ok.clone(), Value::Null)).is_ok());
        let ask = json!({"toolCallId": "a", "name": "run_command", "kind": "execute", "rawInput": ok});
        assert_eq!(watch.decide(&ask), PermissionDecision::Allow);
        assert!(watch.observe(&update("a", "run_command", "execute", "completed", ok, json!({"output": "", "exit_code": 0}))).is_ok());
        // A later update may carry only the id and the status.
        assert!(watch.observe(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed"})).is_ok());

        let bad = json!({"CommandLine": "touch x"});
        let ask = json!({"toolCallId": "b", "name": "run_command", "kind": "execute", "rawInput": bad});
        assert_eq!(watch.decide(&ask), PermissionDecision::Deny);
        assert!(watch.observe(&update("b", "run_command", "execute", "failed", bad, json!("permission check failed"))).is_ok());
        // Cancelled together with the denied call, before it asked.
        assert!(watch.observe(&update("c", "write_file", "edit", "failed", json!({"Path": "x"}), Value::Null)).is_ok());
    }

    #[test]
    fn watch_reports_anything_that_ran_without_approval() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("in.txt"), "x").unwrap();
        let fresh = || ToolWatch::new(policy(dir.path()));
        let write = update("w", "write_file", "edit", "completed", json!({"Path": "x"}), json!({}));
        assert!(fresh().observe(&write).is_err());
        // Even our own command needs the question: without it nothing is enforced.
        let folio = json!({"CommandLine": "folio-pdf --version"});
        assert!(fresh().observe(&update("r", "run_command", "execute", "completed", folio.clone(), Value::Null)).is_err());
        // It ran and failed.
        let failed = update("r", "run_command", "execute", "failed", json!({"CommandLine": "x"}), json!({"exit_code": 1}));
        assert!(fresh().observe(&failed).is_err());
        // Name and kind may come only in the first update, or never.
        let mut watch = fresh();
        assert!(watch.observe(&json!({"sessionUpdate": "tool_call", "toolCallId": "w", "name": "write_file", "status": "in_progress"})).is_ok());
        assert!(watch.observe(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "w", "status": "completed"})).is_err());
        assert!(fresh().observe(&json!({"sessionUpdate": "tool_call", "status": "completed"})).is_err());
        // Denied, but it ran anyway.
        let mut watch = fresh();
        let bad = json!({"CommandLine": "touch x"});
        watch.decide(&json!({"toolCallId": "b", "name": "run_command", "kind": "execute", "rawInput": bad}));
        assert!(watch.observe(&update("b", "run_command", "execute", "completed", bad.clone(), Value::Null)).is_err());
        // Approved one command, ran another.
        let mut watch = fresh();
        watch.decide(&json!({"toolCallId": "a", "name": "run_command", "kind": "execute", "rawInput": folio}));
        assert!(watch.observe(&update("a", "run_command", "execute", "completed", bad, Value::Null)).is_err());
        // Plain reads need no question, but must stay inside the scope.
        let read = |p: &str| update("f", "read_file", "read", "completed", json!({"Path": p}), json!("x"));
        assert!(fresh().observe(&read("in.txt")).is_ok());
        assert!(fresh().observe(&read("/etc/passwd")).is_err());
    }
}
