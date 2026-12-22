//! End-to-end CLI tests for live events, `--json`, `app`, `automation`, and `skill`.

use folio_cli::live::{JobPhase, LiveFile, LivePayload};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn folio_cmd(live_dir: &Path, config_root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_folio"));
    cmd.env("FOLIO_LIVE_DIR", live_dir)
        .env("XDG_CONFIG_HOME", config_root)
        .env("APPDATA", config_root)
        .env_remove("FOLIO_AGENT");
    cmd
}

fn parse_stdout_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    assert!(
        !trimmed.contains('\n'),
        "expected one final JSON object on stdout, got:\n{text}"
    );
    serde_json::from_str(trimmed).unwrap_or_else(|e| {
        panic!(
            "invalid JSON on stdout: {e}\nstdout: {text}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn merge_emits_live_job_events_and_supports_json() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    let output = dir.path().join("merged.pdf");
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("merge")
        .arg(fixture("pt-one-column.pdf"))
        .arg(fixture("en-two-column.pdf"))
        .arg("--output")
        .arg(&output)
        .arg("--json")
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let json = parse_stdout_json(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["files"], 2);
    assert_eq!(json["output"], std::path::absolute(&output).unwrap().to_string_lossy().as_ref());

    let events = live_file.poll_events();
    assert!(events.len() >= 2, "expected started + done events, got {events:?}");
    assert!(matches!(
        &events[0].payload,
        LivePayload::Job { tool, phase: JobPhase::Started, total: 2, .. } if tool == "merge"
    ));
    assert!(matches!(
        &events.last().unwrap().payload,
        LivePayload::Job { tool, phase: JobPhase::Done, outputs, done: 2, total: 2, .. }
            if tool == "merge" && outputs.len() == 1
    ));

    // Error with --json prints {"ok":false,"error":{"code","message"}} and exits non-zero.
    let err_out = folio_cmd(&live_dir, &cfg_dir)
        .arg("merge")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--output")
        .arg(&output)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!err_out.status.success());
    let err_json = parse_stdout_json(&err_out);
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["error"]["code"], "already_exists");
    assert!(err_json["error"]["message"].as_str().unwrap().contains("--force"));
}

#[test]
fn convert_emits_live_job_events_and_supports_json() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let vault = dir.path().join("vault");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("convert")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--vault")
        .arg(&vault)
        .arg("--no-images")
        .arg("--json")
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let json = parse_stdout_json(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["written"], 1);
    assert_eq!(json["skipped"], 0);
    assert_eq!(json["failed"], 0);
    assert_eq!(json["results"].as_array().unwrap().len(), 1);

    let events = live_file.poll_events();
    assert!(events.len() >= 2, "expected started + done events, got {events:?}");
    assert!(matches!(
        &events[0].payload,
        LivePayload::Job { tool, phase: JobPhase::Started, total: 1, .. } if tool == "convert"
    ));
    assert!(matches!(
        &events.last().unwrap().payload,
        LivePayload::Job { tool, phase: JobPhase::Done, outputs, done: 1, total: 1, .. }
            if tool == "convert" && outputs.len() == 1
    ));

    // Missing input with --json returns structured error.
    let err_out = folio_cmd(&live_dir, &cfg_dir)
        .arg("convert")
        .arg(dir.path().join("missing.pdf"))
        .arg("--vault")
        .arg(&vault)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!err_out.status.success());
    let err_json = parse_stdout_json(&err_out);
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["error"]["code"], "not_found");
}

#[test]
fn inspect_supports_json_mode() {
    let dir = tempfile::tempdir().unwrap();
    let out = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .arg("inspect")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let json = parse_stdout_json(&out);
    assert_eq!(json["ok"], true);
    assert!(json["document"].is_object());
}

#[test]
fn app_open_and_show_require_live_app_and_emit_absolute_paths() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let pdf = dir.path().join("doc.pdf");
    fs::copy(fixture("pt-one-column.pdf"), &pdf).unwrap();

    // No app open -> clear error (both human and --json).
    let no_app = folio_cmd(&live_dir, &cfg_dir)
        .args(["app", "open"])
        .arg(&pdf)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!no_app.status.success());
    let err_json = parse_stdout_json(&no_app);
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["error"]["code"], "no_app");

    // Start a live file to simulate an open Folio app.
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    // Use a relative path to verify conversion to an absolute path.
    let open_out = folio_cmd(&live_dir, &cfg_dir)
        .current_dir(dir.path())
        .args(["app", "open", "doc.pdf", "--page", "2", "--json"])
        .output()
        .unwrap();
    assert!(open_out.status.success(), "{}", String::from_utf8_lossy(&open_out.stderr));
    let open_json = parse_stdout_json(&open_out);
    assert_eq!(open_json["ok"], true);
    assert_eq!(open_json["page"], 2);
    let expected_abs = std::path::absolute(&pdf).unwrap().to_string_lossy().into_owned();
    assert_eq!(open_json["path"], expected_abs);

    let show_out = folio_cmd(&live_dir, &cfg_dir)
        .current_dir(dir.path())
        .args(["app", "show", "protect-pdf", "doc.pdf", "--json"])
        .output()
        .unwrap();
    assert!(show_out.status.success(), "{}", String::from_utf8_lossy(&show_out.stderr));
    let show_json = parse_stdout_json(&show_out);
    assert_eq!(show_json["ok"], true);
    assert_eq!(show_json["tool"], "protect-pdf");
    assert_eq!(show_json["files"][0], expected_abs);

    let events = live_file.poll_events();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0].payload,
        LivePayload::Open {
            path: expected_abs.clone(),
            page: Some(2),
        }
    );
    assert_eq!(
        events[1].payload,
        LivePayload::Show {
            tool: "protect-pdf".into(),
            files: vec![expected_abs],
        }
    );

    // Unknown tool fails cleanly.
    let bad_tool = folio_cmd(&live_dir, &cfg_dir)
        .args(["app", "show", "not-a-tool", "--json"])
        .output()
        .unwrap();
    assert!(!bad_tool.status.success());
    assert_eq!(parse_stdout_json(&bad_tool)["error"]["code"], "invalid_args");

    // Non-.pdf/.md file and page 0 are rejected.
    let script = dir.path().join("run.sh");
    fs::write(&script, "#!/bin/sh\n").unwrap();
    let bad_ext = folio_cmd(&live_dir, &cfg_dir)
        .args(["app", "open"])
        .arg(&script)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bad_ext.status.success());
    assert_eq!(parse_stdout_json(&bad_ext)["error"]["code"], "invalid_args");

    let bad_page = folio_cmd(&live_dir, &cfg_dir)
        .args(["app", "open"])
        .arg(&pdf)
        .args(["--page", "0", "--json"])
        .output()
        .unwrap();
    assert!(!bad_page.status.success());
    assert_eq!(parse_stdout_json(&bad_page)["error"]["code"], "invalid_args");

    // Clap argument errors with --json also emit structured JSON errors.
    let clap_err = folio_cmd(&live_dir, &cfg_dir)
        .args(["merge", "--json"])
        .output()
        .unwrap();
    assert!(!clap_err.status.success());
    let clap_json = parse_stdout_json(&clap_err);
    assert_eq!(clap_json["ok"], false);
    assert_eq!(clap_json["error"]["code"], "invalid_args");
}

#[test]
fn skill_prints_embedded_markdown_and_json() {
    let dir = tempfile::tempdir().unwrap();
    let raw = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .arg("skill")
        .output()
        .unwrap();
    assert!(raw.status.success());
    assert_eq!(String::from_utf8_lossy(&raw.stdout), folio_cli::SKILL_MD);

    let as_json = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .args(["skill", "--json"])
        .output()
        .unwrap();
    assert!(as_json.status.success());
    let json = parse_stdout_json(&as_json);
    assert_eq!(json["ok"], true);
    assert_eq!(json["name"], "folio");
    assert_eq!(json["content"], folio_cli::SKILL_MD);
}

#[test]
fn automation_cli_lifecycle_agent_restrictions_and_two_process_safety() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    // Add as agent: created disabled, createdBy = "agent".
    let added = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .args([
            "automation",
            "add",
            "--name",
            "Morning inbox",
            "--prompt",
            "Convert new PDFs",
            "--daily",
            "09:00",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let added_json = parse_stdout_json(&added);
    assert_eq!(added_json["ok"], true);
    let id = added_json["automation"]["id"].as_str().unwrap().to_string();
    assert_eq!(added_json["automation"]["enabled"], false);
    assert_eq!(added_json["automation"]["createdBy"], "agent");
    assert_eq!(added_json["automation"]["trigger"]["daily"], "09:00");

    // Agent cannot enable or remove.
    let agent_enable = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .args(["automation", "enable", &id, "--json"])
        .output()
        .unwrap();
    assert!(!agent_enable.status.success());
    assert_eq!(parse_stdout_json(&agent_enable)["error"]["code"], "forbidden");

    let agent_remove = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .args(["automation", "remove", &id, "--json"])
        .output()
        .unwrap();
    assert!(!agent_remove.status.success());
    assert_eq!(parse_stdout_json(&agent_remove)["error"]["code"], "forbidden");

    // User can enable, show, list, disable, and remove.
    let enabled = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "enable", &id, "--json"])
        .output()
        .unwrap();
    assert!(enabled.status.success());
    assert_eq!(parse_stdout_json(&enabled)["automation"]["enabled"], true);

    let shown = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "show", &id, "--json"])
        .output()
        .unwrap();
    assert!(shown.status.success());
    assert_eq!(parse_stdout_json(&shown)["automation"]["id"], id);

    // Agent IS allowed to disable.
    let disabled = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .args(["automation", "disable", &id, "--json"])
        .output()
        .unwrap();
    assert!(disabled.status.success());
    assert_eq!(parse_stdout_json(&disabled)["automation"]["enabled"], false);

    // Two concurrent CLI processes adding automations must not lose either write.
    let child1 = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "add", "--name", "P1", "--prompt", "Task 1", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let child2 = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "add", "--name", "P2", "--prompt", "Task 2", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let out1 = child1.wait_with_output().unwrap();
    let out2 = child2.wait_with_output().unwrap();
    assert!(out1.status.success());
    assert!(out2.status.success());
    assert_eq!(parse_stdout_json(&out1)["ok"], true);
    assert_eq!(parse_stdout_json(&out2)["ok"], true);

    let listed = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "list", "--json"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert_eq!(parse_stdout_json(&listed)["automations"].as_array().unwrap().len(), 3);

    // User removes the first automation.
    let removed = folio_cmd(&live_dir, &cfg_dir)
        .args(["automation", "remove", &id, "--json"])
        .output()
        .unwrap();
    assert!(removed.status.success());
    assert_eq!(parse_stdout_json(&removed)["removed"]["id"], id);

    // Live file received `automations` refresh events from mutations.
    let events = live_file.poll_events();
    assert!(
        events.iter().any(|e| e.payload == LivePayload::Automations),
        "expected automations live events, got {events:?}"
    );
}
