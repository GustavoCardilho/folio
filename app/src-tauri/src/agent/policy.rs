//! Strict permission policy for ACP (`agy acp`) tool approval requests.
//!
//! Folio only approves:
//! - A single `folio-pdf` command with no shell operators, redirections, or
//!   command/variable substitutions.
//! - Read-only file inspection / search tools.
//!
//! Everything else (file writes, edits, deletes, other commands, compound
//! commands) is rejected by default.

use serde_json::Value;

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

/// Decide whether to allow or deny an ACP `session/request_permission`
/// `toolCall` object. Fails closed for anything unrecognized.
pub fn decide_acp_permission(tool_call: &Value) -> PermissionDecision {
    let name = tool_call.get("name").and_then(Value::as_str).unwrap_or("");
    let kind = tool_call.get("kind").and_then(Value::as_str);

    if READ_ONLY_TOOLS.contains(&name) {
        let kind_ok = matches!(kind, None | Some("read") | Some("search"));
        return if kind_ok {
            PermissionDecision::Allow
        } else {
            PermissionDecision::Deny
        };
    }

    if EXEC_TOOLS.contains(&name) || kind == Some("execute") {
        if let Some(cmd) = extract_command_line(tool_call) {
            if is_allowed_folio_command(cmd) {
                return PermissionDecision::Allow;
            }
        }
        return PermissionDecision::Deny;
    }

    PermissionDecision::Deny
}

/// Extract the shell command string from an ACP `toolCall` payload.
pub fn extract_command_line(tool_call: &Value) -> Option<&str> {
    for container in ["rawInput", "args", "input"] {
        if let Some(obj) = tool_call.get(container) {
            for key in ["CommandLine", "command", "cmd"] {
                if let Some(s) = obj.get(key).and_then(Value::as_str) {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Returns `true` only if `cmd` is a single `folio-pdf` invocation with no
/// shell operators, command/variable substitutions, redirections, or quote
/// escapes that could smuggle another command.
pub fn is_allowed_folio_command(cmd: &str) -> bool {
    is_allowed_folio_command_for_platform(cmd, cfg!(windows))
}

pub(crate) fn is_allowed_folio_command_for_platform(cmd: &str, windows: bool) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.as_bytes().contains(&0) {
        return false;
    }

    let Some(tokens) = tokenize_safe(trimmed, windows) else {
        return false;
    };
    let Some(program) = tokens.first() else {
        return false;
    };

    if windows {
        program.eq_ignore_ascii_case("folio-pdf")
            || program.eq_ignore_ascii_case("folio-pdf.exe")
    } else {
        program == "folio-pdf"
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
                is_allowed_folio_command_for_platform(cmd, false),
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
                is_allowed_folio_command_for_platform(cmd, true),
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
                !is_allowed_folio_command_for_platform(cmd, false),
                "expected denied on Unix: {cmd}"
            );
            assert!(
                !is_allowed_folio_command_for_platform(cmd, true),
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
                is_allowed_folio_command_for_platform(cmd, false),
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
                !is_allowed_folio_command_for_platform(cmd, false),
                "expected denied on Unix: {cmd}"
            );
        }
    }

    #[test]
    fn rejects_single_quote_and_percent_smuggling_on_windows() {
        assert!(!is_allowed_folio_command_for_platform(
            r#"folio-pdf "a\"; touch x""#,
            true
        ));
        assert!(!is_allowed_folio_command_for_platform(
            "folio-pdf 'a; touch x'",
            true
        ));
        assert!(!is_allowed_folio_command_for_platform(
            "folio-pdf %COMSPEC%",
            true
        ));
        assert!(!is_allowed_folio_command_for_platform(
            r#"folio-pdf "%COMSPEC%""#,
            true
        ));
    }

    #[test]
    fn acp_permission_allows_reads_and_safe_folio_commands_only() {
        let safe_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "folio-pdf --version" }
        });
        assert_eq!(decide_acp_permission(&safe_exec), PermissionDecision::Allow);

        let unsafe_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "folio-pdf --version; touch x" }
        });
        assert_eq!(decide_acp_permission(&unsafe_exec), PermissionDecision::Deny);

        let touch_exec = json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": { "CommandLine": "touch evil.txt" }
        });
        assert_eq!(decide_acp_permission(&touch_exec), PermissionDecision::Deny);

        let read_tool = json!({
            "name": "read_file",
            "kind": "read",
            "rawInput": { "Path": "/tmp/sample.txt" }
        });
        assert_eq!(decide_acp_permission(&read_tool), PermissionDecision::Allow);

        let write_tool = json!({
            "name": "write_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt", "Content": "hi" }
        });
        assert_eq!(decide_acp_permission(&write_tool), PermissionDecision::Deny);

        let edit_tool = json!({
            "name": "edit_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt" }
        });
        assert_eq!(decide_acp_permission(&edit_tool), PermissionDecision::Deny);

        let spoofed_read = json!({
            "name": "read_file",
            "kind": "edit",
            "rawInput": { "Path": "/tmp/note.txt" }
        });
        assert_eq!(
            decide_acp_permission(&spoofed_read),
            PermissionDecision::Deny
        );

        let unknown_tool = json!({
            "name": "delete_everything",
            "kind": "other"
        });
        assert_eq!(
            decide_acp_permission(&unknown_tool),
            PermissionDecision::Deny
        );
    }
}
