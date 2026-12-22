//! End-to-end CLI tests for live events, `--json`, `app`, `workflow`, and `skill`.

use folio_cli::live::{FlowChange, JobOrigin, JobPhase, LiveFile, LivePayload};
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
        "flows",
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

/// A flow as an agent writes it: no version, id, positions or `main` outputs.
fn flow(name: &str, trigger: Value) -> String {
    json!({
        "name": name,
        "nodes": [
            { "id": "t", "kind": trigger["kind"], "params": trigger["params"] },
            { "id": "n", "kind": "pdf.number_pages" },
            { "id": "s", "kind": "output.save_copy" }
        ],
        "edges": [{ "from": "t", "to": "n" }, { "from": "n", "to": "s" }]
    })
    .to_string()
}

#[test]
fn workflow_cli_all_four_triggers_agent_restrictions_and_two_process_safety() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();
    let call = |agent: bool, args: &[&str]| -> (bool, Value) {
        let mut cmd = folio_cmd(&live_dir, &cfg_dir);
        if agent {
            cmd.env("FOLIO_AGENT", "1").env("FOLIO_ORIGIN", "chat");
        }
        let out = cmd.arg("workflow").args(args).output().unwrap();
        (out.status.success(), parse_stdout_json(&out))
    };
    let refused = |agent: bool, args: &[&str], code: &str| {
        let (ok, json) = call(agent, args);
        assert!(!ok, "{args:?} was accepted");
        assert_eq!(json["error"]["code"], code, "{json}");
    };

    // 1. The four triggers. An agent's flow is off, from the chat, and laid out.
    let event = flow(
        "Numerar",
        json!({ "kind": "trigger.event", "params": { "tools": ["merge"], "outcome": "done", "nameContains": "report" } }),
    );
    let (ok, added) = call(true, &["add", "--json", &event.replace("{\"name\"", "{\"enabled\":true,\"name\"")]);
    assert!(ok, "{added}");
    assert_eq!(added["problems"], json!([]));
    assert_eq!(added["flow"]["enabled"], false);
    assert_eq!(added["flow"]["createdBy"], "chat");
    assert_eq!(added["flow"]["edges"][0]["output"], "main");
    assert!(added["flow"]["nodes"][1]["position"]["x"].as_f64() > Some(0.0));
    let id = added["flow"]["id"].as_str().unwrap().to_string();
    let triggers = [
        json!({ "kind": "trigger.daily", "params": { "at": "09:00" } }),
        json!({ "kind": "trigger.folder", "params": { "path": "~/Downloads" } }),
        json!({ "kind": "trigger.manual", "params": {} }),
    ];
    for trigger in &triggers {
        let (ok, json) = call(false, &["add", "--json", &flow("x", trigger.clone())]);
        assert!(ok, "{json}");
        assert_eq!(json["flow"]["createdBy"], "user");
        assert_eq!(json["flow"]["nodes"][0]["params"], trigger["params"]);
    }

    // 2. Problems are listed; a broken flow can be saved but not turned on.
    let broken = event.replace("pdf.number_pages", "pdf.nope");
    let (ok, checked) = call(true, &["validate", "--json", &broken]);
    assert!(ok);
    assert_eq!(checked["valid"], false);
    assert_eq!(checked["problems"][0]["code"], "unknown_step_kind");
    assert_eq!(call(false, &["validate", &id, "--json"]).1["valid"], true);
    let (_, saved) = call(false, &["add", "--json", &broken]);
    let broken_id = saved["flow"]["id"].as_str().unwrap().to_string();
    refused(false, &["enable", &broken_id, "--json"], "invalid_flow");
    refused(false, &["add", "--json"], "invalid_args");
    refused(false, &["add", "--json", "{nope"], "invalid_args");
    refused(false, &["show", "missing", "--json"], "not_found");

    // 3. An agent changes flows that are off, and nothing else.
    let renamed = event.replace("Numerar", "Numerar tudo");
    assert!(call(true, &["update", &id, "--json", &renamed]).0);
    refused(true, &["enable", &id, "--json"], "forbidden");
    refused(true, &["remove", &id, "--json"], "forbidden");
    refused(true, &["run", &id, "--json"], "needs_user");
    let (ok, enabled) = call(false, &["enable", &id, "--json"]);
    assert!(ok);
    assert_eq!(enabled["flow"]["enabled"], true);
    refused(true, &["update", &id, "--json", &event], "forbidden");
    let shown = call(false, &["show", &id, "--json"]).1;
    assert_eq!(shown["flow"]["name"], "Numerar tudo");
    assert_eq!(shown["runs"], json!([]));

    // 4. Asking the app to run it.
    live_file.poll_events();
    let pdf = fixture("pt-one-column.pdf").canonicalize().unwrap();
    let pdf = pdf.to_str().unwrap();
    assert!(call(true, &["run", &id, pdf, "--json"]).0);
    let events = live_file.poll_events();
    assert!(
        matches!(&events[0].payload, LivePayload::Run { origin: JobOrigin::Chat, flow, files }
            if *flow == id && files.len() == 1),
        "{events:?}"
    );
    refused(false, &["run", &id, "missing.pdf", "--json"], "invalid_args");
    let from_flow = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .env("FOLIO_ORIGIN", "automation")
        .args(["workflow", "run", &id, "--json"])
        .output()
        .unwrap();
    assert_eq!(parse_stdout_json(&from_flow)["error"]["code"], "forbidden");
    let no_app = folio_cmd(&dir.path().join("nobody"), &cfg_dir)
        .args(["workflow", "run", &id, "--json"])
        .output()
        .unwrap();
    assert_eq!(parse_stdout_json(&no_app)["error"]["code"], "no_app");

    // An agent may turn one off.
    assert_eq!(call(true, &["disable", &id, "--json"]).1["flow"]["enabled"], false);

    // 5. Processes writing at once must not lose a flow. Files work as input too.
    let file = dir.path().join("flow.json");
    fs::write(&file, &event).unwrap();
    let children: Vec<_> = (0..6)
        .map(|_| {
            folio_cmd(&live_dir, &cfg_dir)
                .args(["workflow", "add", "--json", "--file"])
                .arg(&file)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }
    assert_eq!(call(false, &["list", "--json"]).1["flows"].as_array().unwrap().len(), 5 + 6);

    let (ok, removed) = call(false, &["remove", &id, "--json"]);
    assert!(ok);
    assert_eq!(removed["removed"]["id"], id);
    let last = live_file.poll_events().pop().unwrap();
    assert_eq!(
        last.payload,
        LivePayload::Flows { id: Some(id), change: Some(FlowChange::Removed) }
    );
}

#[test]
fn workflow_steps_prints_the_whole_catalogue() {
    let dir = tempfile::tempdir().unwrap();
    let out = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .args(["workflow", "steps", "--json"])
        .output()
        .unwrap();
    let json = parse_stdout_json(&out);
    assert_eq!(json["steps"].as_array().unwrap().len(), folio_flow::catalogue().len());
    assert!(json["variables"].as_array().unwrap().contains(&json!("file.name")));
}

#[test]
fn the_flow_in_the_skill_is_valid() {
    let example = folio_cli::SKILL_MD.lines().find(|line| line.starts_with("{\"name\"")).unwrap();
    let flow = folio_cli::flows::parse_flow(example).unwrap();
    assert_eq!(folio_flow::validate(&flow), []);
}

#[test]
fn a_batch_too_big_for_one_event_is_still_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut live = LiveFile::create_in(dir.path()).unwrap();
    let paths = |what: &str| -> Vec<String> {
        (0..6_000).map(|n| format!("/home/ana/Documentos/artigos/{what}/{n:0100}.pdf")).collect()
    };
    folio_cli::live::LiveWriter::in_dir(dir.path().to_path_buf())
        .job_done("convert", paths("in"), paths("out"), 6_000, 6_000, None);
    let events: Vec<_> = (0..5).flat_map(|_| live.poll_events()).collect();
    let [event] = &events[..] else { panic!("{} events", events.len()) };
    let LivePayload::Job { inputs, outputs, total, .. } = &event.payload else { panic!() };
    // The open app takes no more than this from one event.
    assert_eq!((inputs.len(), outputs.len(), *total), (2_000, 2_000, 6_000));
}
