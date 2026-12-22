//! End-to-end CLI tests for live events, `--json`, `app`, `automation`, and `skill`.

use folio_cli::live::{JobOrigin, JobPhase, LiveFile, LivePayload};
use serde_json::{json, Value};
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
        .env_remove("FOLIO_AGENT")
        .env_remove("FOLIO_ORIGIN");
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
fn merge_emits_live_job_events_with_origin_and_supports_json() {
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
    assert_eq!(
        json["output"],
        std::path::absolute(&output)
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );

    let events = live_file.poll_events();
    assert!(events.len() >= 2, "expected started + done events, got {events:?}");
    let run_id = events[0].run.clone();
    assert!(events.iter().all(|e| e.run == run_id), "one invocation must keep one run id");
    assert!(matches!(
        &events[0].payload,
        LivePayload::Job { origin: JobOrigin::Cli, tool, phase: JobPhase::Started, total: 2, .. }
            if tool == "merge"
    ));
    assert!(matches!(
        &events.last().unwrap().payload,
        LivePayload::Job {
            origin: JobOrigin::Cli,
            tool,
            phase: JobPhase::Done,
            inputs,
            outputs,
            done: 2,
            total: 2,
            ..
        } if tool == "merge" && inputs.len() == 2 && outputs.len() == 1
    ));

    // FOLIO_ORIGIN=chat is forwarded; unknown FOLIO_ORIGIN falls back to "automation".
    let out_chat = dir.path().join("chat.pdf");
    assert!(folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_ORIGIN", "chat")
        .arg("merge")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--output")
        .arg(&out_chat)
        .arg("--json")
        .output()
        .unwrap()
        .status
        .success());
    let chat_events = live_file.poll_events();
    assert!(matches!(
        &chat_events.last().unwrap().payload,
        LivePayload::Job { origin: JobOrigin::Chat, phase: JobPhase::Done, .. }
    ));

    let out_unknown = dir.path().join("unknown.pdf");
    assert!(folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_ORIGIN", "unexpected-origin")
        .arg("merge")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--output")
        .arg(&out_unknown)
        .arg("--json")
        .output()
        .unwrap()
        .status
        .success());
    let unknown_events = live_file.poll_events();
    assert!(matches!(
        &unknown_events.last().unwrap().payload,
        LivePayload::Job { origin: JobOrigin::Automation, phase: JobPhase::Done, .. }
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
fn convert_batch_uses_one_run_id_with_all_inputs_and_outputs_in_final_event() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let vault = dir.path().join("vault");
    let batch_dir = dir.path().join("pdfs");
    fs::create_dir_all(&batch_dir).unwrap();
    fs::copy(fixture("pt-one-column.pdf"), batch_dir.join("a.pdf")).unwrap();
    fs::copy(fixture("en-two-column.pdf"), batch_dir.join("b.pdf")).unwrap();

    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("convert")
        .arg(&batch_dir)
        .arg("--vault")
        .arg(&vault)
        .arg("--no-images")
        .arg("--json")
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let json = parse_stdout_json(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["written"], 2);
    assert_eq!(json["skipped"], 0);
    assert_eq!(json["failed"], 0);
    assert_eq!(json["results"].as_array().unwrap().len(), 2);

    let events = live_file.poll_events();
    assert!(events.len() >= 2, "expected started + done events, got {events:?}");
    let run_id = events[0].run.clone();
    assert!(
        events.iter().all(|e| e.run == run_id),
        "entire multi-file invocation must share one run id"
    );
    let done_events: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.payload, LivePayload::Job { phase: JobPhase::Done, .. }))
        .collect();
    assert_eq!(done_events.len(), 1, "batch must emit exactly one final done event");
    assert!(matches!(
        &done_events[0].payload,
        LivePayload::Job {
            origin: JobOrigin::Cli,
            tool,
            phase: JobPhase::Done,
            inputs,
            outputs,
            done: 2,
            total: 2,
            ..
        } if tool == "convert" && inputs.len() == 2 && outputs.len() == 2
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
fn app_open_and_show_require_live_app_and_accept_all_design_tools() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let pdf = dir.path().join("doc.pdf");
    fs::copy(fixture("pt-one-column.pdf"), &pdf).unwrap();

    // No app open -> clear error.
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

    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    let open_out = folio_cmd(&live_dir, &cfg_dir)
        .current_dir(dir.path())
        .args(["app", "open", "doc.pdf", "--page", "2", "--json"])
        .output()
        .unwrap();
    assert!(open_out.status.success(), "{}", String::from_utf8_lossy(&open_out.stderr));
    let open_json = parse_stdout_json(&open_out);
    assert_eq!(open_json["ok"], true);
    assert_eq!(open_json["page"], 2);
    let expected_abs = std::path::absolute(&pdf)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(open_json["path"], expected_abs);

    // Every tool ID in the design must be accepted by `app show`.
    let tools = [
        "protect-pdf",
        "unlock-pdf",
        "split-pdf",
        "rotate-pdf",
        "organize-pdf",
        "watermark-pdf",
        "number-pages-pdf",
        "merge-pdf",
        "pdf-reader",
        "markdown-reader",
        "pdf-to-markdown",
        "automations",
    ];
    for tool in tools {
        let show_out = folio_cmd(&live_dir, &cfg_dir)
            .current_dir(dir.path())
            .args(["app", "show", tool, "doc.pdf", "--json"])
            .output()
            .unwrap();
        assert!(
            show_out.status.success(),
            "tool {tool} failed: {}",
            String::from_utf8_lossy(&show_out.stderr)
        );
        let show_json = parse_stdout_json(&show_out);
        assert_eq!(show_json["ok"], true);
        assert_eq!(show_json["tool"], tool);
        assert_eq!(show_json["files"][0], expected_abs);
    }

    let events = live_file.poll_events();
    assert_eq!(events.len(), 1 + tools.len());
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
fn automation_cli_all_four_triggers_agent_restrictions_and_two_process_safety() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let watch_dir = dir.path().join("inbox");
    fs::create_dir_all(&watch_dir).unwrap();
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    // 1. Event trigger added by agent: created disabled, createdBy = "agent".
    let added_event = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .args([
            "automation",
            "add",
            "--name",
            "Number merged reports",
            "--prompt",
            "Add page numbers to the merged PDF",
            "--on-event",
            "done",
            "--tool",
            "merge",
            "--name-contains",
            "report",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        added_event.status.success(),
        "{}",
        String::from_utf8_lossy(&added_event.stderr)
    );
    let ev_json = parse_stdout_json(&added_event);
    assert_eq!(ev_json["ok"], true);
    let id = ev_json["automation"]["id"].as_str().unwrap().to_string();
    assert_eq!(ev_json["automation"]["enabled"], false);
    assert_eq!(ev_json["automation"]["createdBy"], "agent");
    assert_eq!(ev_json["automation"]["disabledReason"], json!(null));
    assert_eq!(ev_json["automation"]["runs"], json!([]));
    assert_eq!(
        ev_json["automation"]["trigger"],
        json!({
            "type": "event",
            "tools": ["merge"],
            "outcome": "done",
            "nameContains": "report"
        })
    );

    // 2. Daily trigger.
    let added_daily = folio_cmd(&live_dir, &cfg_dir)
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
    assert!(added_daily.status.success());
    assert_eq!(
        parse_stdout_json(&added_daily)["automation"]["trigger"],
        json!({ "type": "daily", "at": "09:00" })
    );

    // 3. Folder trigger.
    let added_folder = folio_cmd(&live_dir, &cfg_dir)
        .args([
            "automation",
            "add",
            "--name",
            "Watch inbox",
            "--prompt",
            "Convert PDF",
            "--folder",
        ])
        .arg(&watch_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert!(added_folder.status.success());
    let expected_watch = std::path::absolute(&watch_dir)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        parse_stdout_json(&added_folder)["automation"]["trigger"],
        json!({ "type": "folder", "path": expected_watch })
    );

    // 4. Manual trigger.
    let added_manual = folio_cmd(&live_dir, &cfg_dir)
        .args([
            "automation",
            "add",
            "--name",
            "Ad hoc",
            "--prompt",
            "Summarise",
            "--manual",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(added_manual.status.success());
    assert_eq!(
        parse_stdout_json(&added_manual)["automation"]["trigger"],
        json!({ "type": "manual" })
    );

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
    assert_eq!(
        parse_stdout_json(&listed)["automations"]
            .as_array()
            .unwrap()
            .len(),
        6
    );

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
