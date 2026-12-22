//! Execpolicy rules for Codex: only Folio's own CLI may leave the sandbox.
//!
//! Codex merges the rule files of every config layer and applies the most
//! restrictive match. It has no switch that drops the user's rules and keeps
//! Folio's (`--ignore-user-config` still loads them, `--ignore-rules` drops
//! both), and a user's `allow` runs a command outside the sandbox. So each
//! `allow` found there is repeated as `forbidden`. A file that cannot be
//! understood is an error: Codex is then not run at all.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

/// Folders whose `*.rules` Codex loads besides Folio's own.
pub fn user_rule_dirs() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut dirs = Vec::new();
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if let Some(codex) = var("CODEX_HOME").or_else(|| home.map(|h| h.join(".codex"))) {
        dirs.push(codex.join("rules"));
    }
    if cfg!(windows) {
        dirs.extend(var("ProgramData").map(|d| d.join("OpenAI").join("Codex").join("rules")));
    } else {
        dirs.push(PathBuf::from("/etc/codex/rules"));
    }
    dirs
}

/// Why Codex cannot be limited with the user's current rules, if so.
pub fn problem() -> Option<String> {
    let checked = read_rule_files(&user_rule_dirs()).and_then(|files| build_rules(None, &files));
    checked.err().map(|err| format!("{err:#}"))
}

/// The text of every `*.rules` file in `dirs`.
pub fn read_rule_files(dirs: &[PathBuf]) -> Result<Vec<String>> {
    let mut texts = Vec::new();
    for dir in dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err).with_context(|| unreadable(dir)),
        };
        for entry in entries {
            let path = entry.with_context(|| unreadable(dir))?.path();
            if path.extension().is_some_and(|e| e == "rules") {
                texts.push(std::fs::read_to_string(&path).with_context(|| unreadable(&path))?);
            }
        }
    }
    Ok(texts)
}

fn unreadable(path: &Path) -> String {
    format!("could not read the Codex rules in {}", path.display())
}

/// Build Folio's rule file from the CLI path and the text of the user's files.
pub fn build_rules(cli: Option<&str>, user_files: &[String]) -> Result<String> {
    let mut out = String::from("# Written by Folio before every Codex turn. Do not edit.\n");
    if let Some(cli) = cli {
        push_rule(&mut out, &[Value::Str(cli.to_string())], "allow");
    }
    for text in user_files {
        for mut pattern in allowed_patterns(text)? {
            // Forbidding our own CLI would leave Codex without any tool.
            match &mut pattern[0] {
                Value::Str(first) if Some(first.as_str()) == cli => continue,
                Value::List(options) => {
                    options.retain(|v| !matches!(v, Value::Str(s) if Some(s.as_str()) == cli));
                    if options.is_empty() {
                        continue;
                    }
                }
                _ => {}
            }
            push_rule(&mut out, &pattern, "forbidden");
        }
    }
    Ok(out)
}

fn push_rule(out: &mut String, pattern: &[Value], decision: &str) {
    let list = Value::List(pattern.to_vec()).to_starlark();
    out.push_str(&format!("prefix_rule(pattern={list}, decision=\"{decision}\")\n"));
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(String),
    List(Vec<Value>),
}

impl Value {
    fn to_starlark(&self) -> String {
        match self {
            Value::Str(s) => serde_json::Value::from(s.as_str()).to_string(),
            Value::List(items) => {
                let items: Vec<String> = items.iter().map(Value::to_starlark).collect();
                format!("[{}]", items.join(","))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    Str(String),
    Mark(char),
}

/// Patterns of the `prefix_rule` calls that allow a command. Only plain calls
/// with literal, named arguments are understood; anything else is an error.
fn allowed_patterns(text: &str) -> Result<Vec<Vec<Value>>> {
    let tokens = tokenize(text)?;
    let mut parser = Parser { tokens: &tokens, at: 0 };
    let mut patterns = Vec::new();
    while let Some(token) = parser.next() {
        let Token::Name(function) = token else {
            bail!("the Codex rules are too complex to check");
        };
        if !matches!(function.as_str(), "prefix_rule" | "network_rule" | "host_executable") {
            bail!("the Codex rules use `{function}`, which Folio cannot check");
        }
        let args = parser.arguments()?;
        if function != "prefix_rule" {
            continue;
        }
        let arg = |name: &str| args.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let allows = match arg("decision") {
            None => true,
            Some(Value::Str(d)) if d == "allow" => true,
            Some(Value::Str(d)) if d == "prompt" || d == "forbidden" => false,
            Some(_) => bail!("a Codex rule has an unknown decision"),
        };
        match arg("pattern") {
            Some(Value::List(items)) if !items.is_empty() => {
                if allows {
                    patterns.push(items.clone());
                }
            }
            _ => bail!("a Codex rule has no readable pattern"),
        }
    }
    Ok(patterns)
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl Parser<'_> {
    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn take(&mut self, mark: char) -> bool {
        let found = self.tokens.get(self.at) == Some(&Token::Mark(mark));
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, mark: char) -> Result<()> {
        if self.take(mark) {
            return Ok(());
        }
        Err(anyhow!("the Codex rules are too complex to check (expected `{mark}`)"))
    }

    /// `(name = value, ...)`
    fn arguments(&mut self) -> Result<Vec<(String, Value)>> {
        self.expect('(')?;
        let mut args = Vec::new();
        while !self.take(')') {
            let Some(Token::Name(name)) = self.next() else {
                bail!("a Codex rule has an argument without a name");
            };
            self.expect('=')?;
            args.push((name, self.value()?));
            if !self.take(',') {
                self.expect(')')?;
                break;
            }
        }
        Ok(args)
    }

    fn value(&mut self) -> Result<Value> {
        match self.next() {
            Some(Token::Str(s)) => Ok(Value::Str(s)),
            Some(Token::Mark('[')) => {
                let mut items = Vec::new();
                while !self.take(']') {
                    items.push(self.value()?);
                    if !self.take(',') {
                        self.expect(']')?;
                        break;
                    }
                }
                Ok(Value::List(items))
            }
            _ => bail!("a Codex rule has a value that is not literal text"),
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            c if c.is_whitespace() => {}
            '#' => while chars.next().is_some_and(|c| c != '\n') {},
            '(' | ')' | '[' | ']' | ',' | '=' => tokens.push(Token::Mark(ch)),
            '"' | '\'' => {
                let mut value = String::new();
                loop {
                    match chars.next() {
                        Some(c) if c == ch => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('\\' | '"' | '\'')) => value.push(c),
                            Some('n') => value.push('\n'),
                            Some('t') => value.push('\t'),
                            _ => bail!("a Codex rule has an escape Folio cannot check"),
                        },
                        Some('\n') | None => bail!("a Codex rule has unfinished text"),
                        Some(c) => value.push(c),
                    }
                }
                tokens.push(Token::Str(value));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let mut name = String::from(c);
                while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    name.push(c);
                }
                tokens.push(Token::Name(name));
            }
            _ => bail!("the Codex rules are too complex to check (found `{ch}`)"),
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_the_given_cli() {
        let rules = build_rules(Some("/data/bin/folio-pdf"), &[]).unwrap();
        assert!(rules.contains(r#"prefix_rule(pattern=["/data/bin/folio-pdf"], decision="allow")"#));
        assert_eq!(rules.matches("allow").count(), 1);
        assert!(!build_rules(None, &[]).unwrap().contains("\"allow\""));
    }

    #[test]
    fn repeats_every_user_allow_as_forbidden() {
        let user = r#"
# written by codex
prefix_rule(pattern=["npm", "install"], decision="allow")
prefix_rule(
    pattern = ['git', ["pull", "push"]],  # alternatives
    justification = "a \"quoted\" reason, with ) and #",
)
prefix_rule(pattern=["rm"], decision="forbidden", match=[["rm", "x"], "rm y"])
prefix_rule(pattern=["curl"], decision="prompt")
network_rule(host="example.com", protocol="https", decision="allow")
host_executable(name="git", paths=["/usr/bin/git"])
"#;
        let rules = build_rules(Some("/b/folio-pdf"), &[user.to_string()]).unwrap();
        assert!(rules.contains(r#"prefix_rule(pattern=["npm","install"], decision="forbidden")"#));
        assert!(rules.contains(r#"prefix_rule(pattern=["git",["pull","push"]], decision="forbidden")"#));
        assert!(!rules.contains("curl"));
        assert!(!rules.contains("example.com"));
    }

    #[test]
    fn never_forbids_folio_itself() {
        let user = r#"prefix_rule(pattern=["/b/folio-pdf", "info"], decision="allow")
prefix_rule(pattern=[["/b/folio-pdf", "npm"]], decision="allow")"#;
        let rules = build_rules(Some("/b/folio-pdf"), &[user.to_string()]).unwrap();
        assert!(!rules.contains(r#"["/b/folio-pdf","info"]"#));
        assert!(rules.contains(r#"prefix_rule(pattern=[["npm"]], decision="forbidden")"#));
    }

    #[test]
    fn refuses_rules_it_cannot_read_literally() {
        for user in [
            "TOOLS = [\"npm\"]\nprefix_rule(pattern=TOOLS)",
            "[prefix_rule(pattern=[t]) for t in [\"a\"]]",
            "prefix_rule(pattern=[\"a\"] + [\"b\"])",
            "prefix_rule([\"npm\"], \"allow\")",
            "prefix_rule(pattern=[\"npm\"], decision=D)",
            "prefix_rule(pattern=[\"npm\"], decision=\"maybe\")",
            "prefix_rule(pattern=[\"npm\"",
            "prefix_rule(pattern=[\"np\\x6d\"])",
            "prefix_rule(decision=\"allow\")",
            "load(\"other.rules\", \"x\")",
        ] {
            assert!(build_rules(None, &[user.to_string()]).is_err(), "accepted: {user}");
        }
    }

    #[test]
    fn reads_only_rules_files_and_fails_on_unreadable_ones() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_rule_files(&[dir.path().join("missing")]).unwrap().is_empty());
        std::fs::write(dir.path().join("a.rules"), "x").unwrap();
        std::fs::write(dir.path().join("b.txt"), "y").unwrap();
        assert_eq!(read_rule_files(&[dir.path().to_path_buf()]).unwrap(), ["x"]);
        std::fs::write(dir.path().join("c.rules"), [0xff, 0xfe]).unwrap();
        assert!(read_rule_files(&[dir.path().to_path_buf()]).is_err());
    }
}
