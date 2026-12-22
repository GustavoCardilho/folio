use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use folio_flow::{
    builtin_template, check_hourly_limit, check_origin, cleanup_leftover_run_dirs,
    consecutive_failures, copy_without_overwrite, mark_interrupted_runs, prepare_chat_flow,
    push_run_history, run_flow, should_auto_disable, CancelToken, CreatedBy, Edge, ErrorPolicy,
    Flow, FlowEvent, FlowNode, GuardError, Item, ItemMeta, NoPauseHandler, PasswordKind,
    PauseAnswer, PauseChannel, PauseError, PauseHandler, PauseRequest, PauseWaitError, Position,
    RunConfig, RunOrigin, RunRecord, RunStatus, StepContext, StepError, StepOutput, StepRunner,
    StepStatus, MAX_ITEMS_PER_STEP, MAX_RUN_HISTORY, RUN_DIR_PREFIX,
};
use serde_json::{json, Value};

fn node(id: &str, kind: &str, params: Value) -> FlowNode {
    FlowNode {
        id: id.into(),
        kind: kind.into(),
        name: None,
        params: params.as_object().cloned().unwrap_or_default(),
        position: Position::default(),
        on_error: ErrorPolicy::Stop,
        retries: 0,
        keep: false,
    }
}

fn make_flow(id: &str, nodes: Vec<FlowNode>, edges: Vec<Edge>) -> Flow {
    Flow {
        v: 1,
        id: id.into(),
        name: format!("Flow {id}"),
        enabled: true,
        created_by: CreatedBy::User,
        output_folder: None,
        max_ai_calls: None,
        nodes,
        edges,
    }
}

/// Flexible fake runner used across integration tests.
struct FakeRunner {
    calls: Mutex<Vec<(String, Vec<String>)>>,
    seen_params: Mutex<Vec<(String, serde_json::Map<String, Value>)>>,
    seen_passwords: Mutex<Vec<String>>,
    meta: HashMap<String, ItemMeta>,
    decide_override: Mutex<Option<String>>,
    fail_plan: Mutex<HashMap<String, Vec<StepError>>>,
    cancel_on_node: Option<(String, CancelToken)>,
    emit_count: Option<(String, usize)>,
}

impl FakeRunner {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            seen_params: Mutex::new(Vec::new()),
            seen_passwords: Mutex::new(Vec::new()),
            meta: HashMap::new(),
            decide_override: Mutex::new(None),
            fail_plan: Mutex::new(HashMap::new()),
            cancel_on_node: None,
            emit_count: None,
        }
    }

    fn with_failures(self, node_id: &str, errors: Vec<StepError>) -> Self {
        self.fail_plan
            .lock()
            .unwrap()
            .insert(node_id.to_string(), errors);
        self
    }

    fn with_meta(mut self, name: &str, meta: ItemMeta) -> Self {
        self.meta.insert(name.to_string(), meta);
        self
    }
}

impl StepRunner for FakeRunner {
    fn execute(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
        let names: Vec<String> = items.iter().map(Item::display_name).collect();
        self.calls
            .lock()
            .unwrap()
            .push((ctx.node.id.clone(), names.clone()));
        self.seen_params
            .lock()
            .unwrap()
            .push((ctx.node.id.clone(), ctx.params.clone()));

        if let Some(pw) = ctx.password {
            self.seen_passwords.lock().unwrap().push(pw.to_string());
        }

        if let Some((ref target, ref token)) = self.cancel_on_node {
            if target == &ctx.node.id {
                token.cancel();
                return Err(StepError::Cancelled);
            }
        }

        // Scripted failures (pop from front).
        if let Some(err) = self
            .fail_plan
            .lock()
            .unwrap()
            .get_mut(&ctx.node.id)
            .and_then(|q| if q.is_empty() { None } else { Some(q.remove(0)) })
        {
            return Err(err);
        }

        if let Some((ref target, count)) = self.emit_count {
            if target == &ctx.node.id {
                let many = (0..count)
                    .map(|i| Item::text(format!("item {i}"), format!("src-{i}")))
                    .collect();
                return Ok(StepOutput::main(many));
            }
        }

        match ctx.node.kind.as_str() {
            "ai.decide" => {
                let item = &items[0];
                let port = if let Some(forced) = self.decide_override.lock().unwrap().clone() {
                    forced
                } else if item.display_name().to_lowercase().contains("fatura") {
                    "invoice".to_string()
                } else if item.display_name().to_lowercase().contains("artigo") {
                    "article".to_string()
                } else {
                    "unknown".to_string()
                };
                Ok(StepOutput::port(port.clone(), vec![item.clone()]).with_response(port))
            }
            "pdf.convert" => {
                let item = &items[0];
                let stem = item
                    .display_name()
                    .trim_end_matches(".pdf")
                    .to_string();
                let path = ctx.run_dir.join(format!("{stem}.md"));
                fs::write(&path, format!("# {stem}\n\nConverted content.")).unwrap();
                Ok(StepOutput::main(vec![Item::note(
                    path.to_string_lossy(),
                    Some(format!("# {stem}")),
                    item.source.clone(),
                )]))
            }
            "pdf.number_pages" | "pdf.rotate" | "pdf.watermark" | "pdf.protect" | "pdf.unlock" => {
                let item = &items[0];
                let out_name = format!("{}-{}", ctx.node.id, item.display_name());
                let path = ctx.run_dir.join(out_name);
                fs::write(&path, b"%PDF-1.7 fake").unwrap();
                Ok(StepOutput::main(vec![Item::pdf(
                    path.to_string_lossy(),
                    item.source.clone(),
                )]))
            }
            "pdf.merge" => {
                let filename = ctx
                    .params
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("mesclado.pdf");
                let path = ctx.run_dir.join(filename);
                fs::write(&path, format!("merged: {}", names.join(","))).unwrap();
                Ok(StepOutput::main(vec![Item::pdf(
                    path.to_string_lossy(),
                    "merge",
                )]))
            }
            "ai.ask" => {
                let instr = ctx
                    .params
                    .get("instruction")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let answer = format!("AI({instr})");
                Ok(
                    StepOutput::main(vec![Item::text(answer.clone(), items[0].source.clone())])
                        .with_response(answer),
                )
            }
            "output.save_note" => {
                let title = ctx
                    .params
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("nota");
                let dest = ctx.output_folder.join(format!("{title}.md"));
                fs::create_dir_all(ctx.output_folder).unwrap();
                let body = items[0].text.as_deref().unwrap_or("");
                fs::write(&dest, body).unwrap();
                Ok(StepOutput::main(vec![Item::note(
                    dest.to_string_lossy(),
                    Some(body.to_string()),
                    items[0].source.clone(),
                )]))
            }
            "output.save_copy" => {
                let sub = ctx
                    .params
                    .get("subfolder")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let dir = if sub.is_empty() {
                    ctx.output_folder.to_path_buf()
                } else {
                    ctx.output_folder.join(sub)
                };
                let src = items[0].file_path().unwrap();
                let copied = copy_without_overwrite(src, &dir, None).unwrap();
                Ok(StepOutput::main(vec![Item::pdf(
                    copied.to_string_lossy(),
                    items[0].source.clone(),
                )]))
            }
            "output.notify" | "output.open_panel" => Ok(StepOutput::main(items.to_vec())),
            other => Err(StepError::Failed(format!("unsupported {other}"))),
        }
    }

    fn inspect_item(&self, item: &Item) -> Result<ItemMeta, StepError> {
        if let Some(m) = self.meta.get(&item.display_name()) {
            return Ok(m.clone());
        }
        Ok(ItemMeta {
            text: item.text.clone(),
            ..ItemMeta::default()
        })
    }
}

#[test]
fn runs_downloads_triage_template_end_to_end() {
    let flow = builtin_template("downloads-triage").unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let temp_parent = tempfile::tempdir().unwrap();

    let mut cfg = RunConfig::new("run-triage", out_dir.path(), &NoPauseHandler);
    cfg.temp_parent_dir = Some(temp_parent.path().to_path_buf());

    let fake = FakeRunner::new();
    let mut events = Vec::new();
    let rec = run_flow(
        &flow,
        vec![
            Item::pdf("/downloads/artigo-ia.pdf", "artigo-ia.pdf"),
            Item::pdf("/downloads/fatura-luz.pdf", "fatura-luz.pdf"),
        ],
        &cfg,
        &fake,
        |ev| events.push(ev),
    )
    .unwrap();

    assert_eq!(rec.status, RunStatus::Succeeded);
    // 2 items classified + 1 article summarized = 3 AI calls
    assert_eq!(rec.ai_calls, 3);
    assert_eq!(rec.steps["convert_article"].status, StepStatus::Done);
    assert_eq!(rec.steps["number_invoice"].status, StepStatus::Done);
    assert_eq!(rec.steps["save_invoice"].status, StepStatus::Done);
    assert_eq!(rec.steps["notify_done"].status, StepStatus::Done);

    // `convert_article` has `keep: true`, so its temp note was copied to output_folder.
    assert!(out_dir.path().join("artigo-ia.md").is_file());
    assert_eq!(rec.saved_files.len(), 1);
    // `save_invoice` copied into subfolder Faturas
    assert!(out_dir
        .path()
        .join("Faturas")
        .join("number_invoice-fatura-luz.pdf")
        .is_file());

    // Per-run temp folder must have been cleaned up automatically.
    assert_eq!(fs::read_dir(temp_parent.path()).unwrap().count(), 0);

    // Events start with RunStarted and end with RunFinished.
    assert!(matches!(events.first(), Some(FlowEvent::RunStarted { .. })));
    assert!(matches!(
        events.last(),
        Some(FlowEvent::RunFinished {
            status: RunStatus::Succeeded,
            ..
        })
    ));
}

#[test]
fn branches_skip_unfed_steps_and_joins_preserve_edge_order() {
    // Diamond: trigger -> if (pages > 10) -> yes: r1, no: r2 -> merge_all -> pdf.merge
    // Edges into merge_all put r2 BEFORE r1 so we verify edge order is preserved!
    let flow = make_flow(
        "diamond",
        vec![
            node("t", "trigger.manual", json!({})),
            node(
                "cond",
                "logic.if",
                json!({ "field": "pages", "op": "gt", "value": "10" }),
            ),
            node("big", "pdf.rotate", json!({ "turn": "right" })),
            node("small", "pdf.rotate", json!({ "turn": "left" })),
            node("join", "logic.merge_all", json!({})),
            node("merge", "pdf.merge", json!({ "filename": "out.pdf" })),
        ],
        vec![
            Edge { from: "t".into(), output: "main".into(), to: "cond".into() },
            Edge { from: "cond".into(), output: "yes".into(), to: "big".into() },
            Edge { from: "cond".into(), output: "no".into(), to: "small".into() },
            Edge { from: "small".into(), output: "main".into(), to: "join".into() },
            Edge { from: "big".into(), output: "main".into(), to: "join".into() },
            Edge { from: "join".into(), output: "main".into(), to: "merge".into() },
        ],
    );

    let out_dir = tempfile::tempdir().unwrap();
    let cfg = RunConfig::new("run-diamond", out_dir.path(), &NoPauseHandler);
    let fake = FakeRunner::new()
        .with_meta(
            "long.pdf",
            ItemMeta {
                pages: Some(30),
                size_bytes: Some(5000),
                text: None,
            },
        )
        .with_meta(
            "short.pdf",
            ItemMeta {
                pages: Some(2),
                size_bytes: Some(500),
                text: None,
            },
        );

    let rec = run_flow(
        &flow,
        vec![
            Item::pdf("/tmp/long.pdf", "long.pdf"),
            Item::pdf("/tmp/short.pdf", "short.pdf"),
        ],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();

    assert_eq!(rec.status, RunStatus::Succeeded);
    let merged_content = fs::read_to_string(out_dir.path().join("out.pdf")).unwrap();
    // `small` edge comes before `big` edge in flow.edges, so short arrives before long!
    assert_eq!(merged_content, "merged: small-short.pdf,big-long.pdf");

    // Now run with only a short PDF: `big` must be skipped!
    let rec2 = run_flow(
        &flow,
        vec![Item::pdf("/tmp/short.pdf", "short.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();
    assert_eq!(rec2.status, RunStatus::Succeeded);
    assert_eq!(rec2.steps["big"].status, StepStatus::Skipped);
    assert_eq!(rec2.steps["small"].status, StepStatus::Done);
    assert_eq!(rec2.steps["join"].status, StepStatus::Done);
}

#[test]
fn ai_decide_invented_port_is_forced_to_unknown() {
    let flow = make_flow(
        "decide_safe",
        vec![
            node("t", "trigger.manual", json!({})),
            node(
                "d",
                "ai.decide",
                json!({
                    "question": "Qual?",
                    "choices": [
                        { "id": "a", "label": "A" },
                        { "id": "b", "label": "B" }
                    ]
                }),
            ),
            node("on_a", "output.notify", json!({ "message": "A" })),
            node("on_unknown", "output.notify", json!({ "message": "Unknown" })),
        ],
        vec![
            Edge { from: "t".into(), output: "main".into(), to: "d".into() },
            Edge { from: "d".into(), output: "a".into(), to: "on_a".into() },
            Edge { from: "d".into(), output: "unknown".into(), to: "on_unknown".into() },
        ],
    );

    let out_dir = tempfile::tempdir().unwrap();
    let cfg = RunConfig::new("run-inject", out_dir.path(), &NoPauseHandler);
    let fake = FakeRunner::new();
    *fake.decide_override.lock().unwrap() = Some("../../invented_port".to_string());

    let rec = run_flow(
        &flow,
        vec![Item::pdf("/tmp/x.pdf", "x.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();

    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["on_a"].status, StepStatus::Skipped);
    assert_eq!(rec.steps["on_unknown"].status, StepStatus::Done);
}

#[test]
fn error_policies_stop_continue_and_branch() {
    let make_err_flow = |policy: ErrorPolicy| {
        let mut step = node("rot", "pdf.rotate", json!({ "turn": "right" }));
        step.on_error = policy;
        let mut nodes = vec![
            node("t", "trigger.manual", json!({})),
            step,
            node("ok_out", "output.notify", json!({ "message": "ok" })),
        ];
        let mut edges = vec![
            Edge { from: "t".into(), output: "main".into(), to: "rot".into() },
            Edge { from: "rot".into(), output: "main".into(), to: "ok_out".into() },
        ];
        if policy == ErrorPolicy::Branch {
            nodes.push(node("err_out", "output.notify", json!({ "message": "err" })));
            edges.push(Edge {
                from: "rot".into(),
                output: "error".into(),
                to: "err_out".into(),
            });
        }
        make_flow("err", nodes, edges)
    };

    let items = vec![
        Item::pdf("/tmp/bad.pdf", "bad.pdf"),
        Item::pdf("/tmp/good.pdf", "good.pdf"),
    ];

    // 1. Stop: fails on first item, ok_out never runs.
    let out = tempfile::tempdir().unwrap();
    let cfg = RunConfig::new("r-stop", out.path(), &NoPauseHandler);
    let fake = FakeRunner::new().with_failures("rot", vec![StepError::Failed("corrupt".into())]);
    let rec = run_flow(&make_err_flow(ErrorPolicy::Stop), items.clone(), &cfg, &fake, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::Failed);
    assert_eq!(rec.steps["rot"].status, StepStatus::Failed);
    assert_eq!(rec.steps["ok_out"].status, StepStatus::Waiting);

    // 2. Continue: drops bad.pdf, processes good.pdf.
    let fake = FakeRunner::new().with_failures("rot", vec![StepError::Failed("corrupt".into())]);
    let rec = run_flow(&make_err_flow(ErrorPolicy::Continue), items.clone(), &cfg, &fake, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["rot"].error_count, 1);
    assert_eq!(rec.steps["ok_out"].inputs.len(), 1);
    assert_eq!(rec.steps["ok_out"].inputs[0].name, "rot-good.pdf");

    // 3. Branch: sends bad.pdf to err_out, good.pdf to ok_out.
    let fake = FakeRunner::new().with_failures("rot", vec![StepError::Failed("corrupt".into())]);
    let rec = run_flow(&make_err_flow(ErrorPolicy::Branch), items, &cfg, &fake, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["ok_out"].inputs.len(), 1);
    assert_eq!(rec.steps["err_out"].inputs.len(), 1);
    assert_eq!(rec.steps["err_out"].inputs[0].name, "bad.pdf");
}

#[test]
fn retries_apply_only_to_ai_and_file_access_errors() {
    let out = tempfile::tempdir().unwrap();
    let cfg = RunConfig::new("r-retry", out.path(), &NoPauseHandler);

    // AI step retries StepError::Ai twice and succeeds on 3rd attempt.
    let mut ask = node("ask", "ai.ask", json!({ "instruction": "Hi" }));
    ask.retries = 2;
    let ai_flow = make_flow(
        "ai_retry",
        vec![node("t", "trigger.manual", json!({})), ask],
        vec![Edge { from: "t".into(), output: "main".into(), to: "ask".into() }],
    );
    let fake = FakeRunner::new().with_failures(
        "ask",
        vec![StepError::Ai("rate".into()), StepError::Ai("timeout".into())],
    );
    let rec = run_flow(&ai_flow, vec![Item::text("hello", "s")], &cfg, &fake, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["ask"].retries_used, 2);
    assert_eq!(rec.ai_calls, 3);

    // Non-AI step retries FileAccess and succeeds.
    let mut rot = node("rot", "pdf.rotate", json!({ "turn": "right" }));
    rot.retries = 2;
    let pdf_flow = make_flow(
        "pdf_retry",
        vec![node("t", "trigger.manual", json!({})), rot.clone()],
        vec![Edge { from: "t".into(), output: "main".into(), to: "rot".into() }],
    );
    let fake = FakeRunner::new().with_failures("rot", vec![StepError::FileAccess("busy".into())]);
    let rec = run_flow(
        &pdf_flow,
        vec![Item::pdf("/tmp/a.pdf", "a.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["rot"].retries_used, 1);

    // Non-AI step does NOT retry StepError::Failed even when retries == 2!
    let fake = FakeRunner::new().with_failures("rot", vec![StepError::Failed("corrupt pdf".into())]);
    let rec = run_flow(
        &pdf_flow,
        vec![Item::pdf("/tmp/a.pdf", "a.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();
    assert_eq!(rec.status, RunStatus::Failed);
    assert_eq!(rec.steps["rot"].retries_used, 0);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
}

#[test]
fn an_answered_pause_is_no_longer_pending() {
    let (waiter, responder) = PauseChannel::pair();
    let request = PauseRequest::Approval {
        pause_id: "p1".into(),
        run_id: "r1".into(),
        node_id: "ok".into(),
        message: String::new(),
        items: vec![],
    };
    // Not waiting on a runner: what matters is the state right after answering.
    let cancel = CancelToken::new();
    let runner = {
        let (cancel, request) = (cancel.clone(), request.clone());
        thread::spawn(move || waiter.wait_for_answer(&request, &cancel))
    };
    assert_eq!(responder.wait_for_pending(), request);
    responder.answer("p1", PauseAnswer::Approval(true)).unwrap();
    // A second click must not replace the first answer, however late the runner wakes.
    assert_eq!(responder.answer("p1", PauseAnswer::Approval(false)), Err(PauseError::NoPendingPause));
    assert!(responder.pending().is_none());
    assert_eq!(runner.join().unwrap(), Ok(PauseAnswer::Approval(true)));
}

#[test]
fn pauses_answered_from_outside_approval_and_password_once_per_run() {
    let flow = builtin_template("prepare-for-sharing").unwrap();
    let out = tempfile::tempdir().unwrap();
    let (waiter, responder) = PauseChannel::pair();

    let responder_thread = thread::spawn(move || {
        // 1. Approval pause
        let req1 = responder.wait_for_pending();
        match &req1 {
            PauseRequest::Approval { pause_id, items, .. } => {
                assert_eq!(items.len(), 2);
                // Wrong pause id rejected
                assert!(matches!(
                    responder.answer("wrong-id", PauseAnswer::Approval(true)),
                    Err(PauseError::WrongPauseId { .. })
                ));
                responder
                    .answer(pause_id, PauseAnswer::Approval(true))
                    .unwrap();
            }
            other => panic!("expected approval pause, got {other:?}"),
        }

        // 2. Password pause (asked ONCE for both PDFs!)
        let req2 = responder.wait_for_pending();
        match &req2 {
            PauseRequest::Password {
                pause_id,
                password_kind: PasswordKind::Protect,
                ..
            } => {
                // Short password rejected (< 4 chars)
                assert_eq!(
                    responder.answer(pause_id, PauseAnswer::Password(Some("123".into()))),
                    Err(PauseError::PasswordTooShort)
                );
                // Debug representation must redact the password!
                let ans = PauseAnswer::Password(Some("s3cr3t!".into()));
                assert!(!format!("{ans:?}").contains("s3cr3t!"));
                responder.answer(pause_id, ans).unwrap();
            }
            other => panic!("expected protect password pause, got {other:?}"),
        }
    });

    let cfg = RunConfig::new("run-pause", out.path(), &waiter);
    let fake = FakeRunner::new();
    let mut events = Vec::new();
    let rec = run_flow(
        &flow,
        vec![
            Item::pdf("/tmp/a.pdf", "a.pdf"),
            Item::pdf("/tmp/b.pdf", "b.pdf"),
        ],
        &cfg,
        &fake,
        |ev| events.push(ev),
    )
    .unwrap();

    responder_thread.join().unwrap();

    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(rec.steps["protect"].status, StepStatus::Done);
    assert_eq!(rec.steps["notify_ok"].status, StepStatus::Done);
    assert_eq!(rec.steps["notify_rejected"].status, StepStatus::Skipped);

    // Password pause emitted once for 2 items, and both protect calls received it.
    let pw_events = events
        .iter()
        .filter(|e| matches!(e, FlowEvent::StepNeedsPassword { .. }))
        .count();
    assert_eq!(pw_events, 1);
    assert_eq!(fake.seen_passwords.lock().unwrap().len(), 2);

    // Password must NEVER appear in serialized events or run record.
    let ev_json = serde_json::to_string(&events).unwrap();
    let rec_json = serde_json::to_string(&rec).unwrap();
    assert!(!ev_json.contains("s3cr3t!"));
    assert!(!rec_json.contains("s3cr3t!"));
}

#[test]
fn wrong_password_reprompts_and_succeeds() {
    struct ScriptedPasswords(AtomicUsize);
    impl PauseHandler for ScriptedPasswords {
        fn wait_for_answer(
            &self,
            _request: &PauseRequest,
            _cancel: &CancelToken,
        ) -> Result<PauseAnswer, PauseWaitError> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let pw = if n == 0 { "wrong" } else { "rightpass" };
            Ok(PauseAnswer::Password(Some(pw.into())))
        }
    }

    let flow = make_flow(
        "unlock",
        vec![
            node("t", "trigger.manual", json!({})),
            node("u", "pdf.unlock", json!({})),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "u".into() }],
    );

    let out = tempfile::tempdir().unwrap();
    let handler = ScriptedPasswords(AtomicUsize::new(0));
    let cfg = RunConfig::new("run-unlock", out.path(), &handler);
    let fake = FakeRunner::new().with_failures("u", vec![StepError::WrongPassword]);

    let rec = run_flow(
        &flow,
        vec![Item::pdf("/tmp/locked.pdf", "locked.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(handler.0.load(Ordering::SeqCst), 2);
    assert_eq!(
        *fake.seen_passwords.lock().unwrap(),
        vec!["wrong".to_string(), "rightpass".to_string()]
    );
}

#[test]
fn cancellation_mid_run_and_while_paused() {
    // 1. Mid-run cancellation
    let flow = make_flow(
        "cancel_mid",
        vec![
            node("t", "trigger.manual", json!({})),
            node("a", "pdf.rotate", json!({ "turn": "right" })),
            node("b", "pdf.rotate", json!({ "turn": "left" })),
        ],
        vec![
            Edge { from: "t".into(), output: "main".into(), to: "a".into() },
            Edge { from: "a".into(), output: "main".into(), to: "b".into() },
        ],
    );
    let out = tempfile::tempdir().unwrap();
    let temp_parent = tempfile::tempdir().unwrap();
    let token = CancelToken::new();
    let mut cfg = RunConfig::new("r-cancel", out.path(), &NoPauseHandler);
    cfg.cancel = token.clone();
    cfg.temp_parent_dir = Some(temp_parent.path().to_path_buf());

    let mut fake = FakeRunner::new();
    fake.cancel_on_node = Some(("a".into(), token));

    let rec = run_flow(
        &flow,
        vec![Item::pdf("/tmp/x.pdf", "x.pdf")],
        &cfg,
        &fake,
        |_| {},
    )
    .unwrap();
    assert_eq!(rec.status, RunStatus::Cancelled);
    assert_eq!(rec.steps["a"].status, StepStatus::Cancelled);
    assert_eq!(rec.steps["b"].status, StepStatus::Cancelled);
    assert_eq!(fs::read_dir(temp_parent.path()).unwrap().count(), 0);

    // 2. Cancellation while blocked waiting for external approval pause
    let pause_flow = make_flow(
        "cancel_pause",
        vec![
            node("t", "trigger.manual", json!({})),
            node("ap", "logic.approval", json!({ "message": "Confirm?" })),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "ap".into() }],
    );
    let (waiter, responder) = PauseChannel::pair();
    let cancel_token = CancelToken::new();
    let cancel_from_outside = cancel_token.clone();

    let killer = thread::spawn(move || {
        let _req = responder.wait_for_pending();
        cancel_from_outside.cancel();
    });

    let mut cfg2 = RunConfig::new("r-cancel-pause", out.path(), &waiter);
    cfg2.cancel = cancel_token;
    let rec2 = run_flow(
        &pause_flow,
        vec![Item::text("hi", "s")],
        &cfg2,
        &FakeRunner::new(),
        |_| {},
    )
    .unwrap();
    killer.join().unwrap();
    assert_eq!(rec2.status, RunStatus::Cancelled);
    assert_eq!(rec2.steps["ap"].status, StepStatus::Cancelled);
}

#[test]
fn enforces_ai_call_and_item_limits() {
    let out = tempfile::tempdir().unwrap();
    let cfg = RunConfig::new("r-limits", out.path(), &NoPauseHandler);

    // Custom per-flow maxAiCalls = 2, run with 3 items -> stops on 3rd item with LimitReached.
    let mut ai_flow = make_flow(
        "ai_cap",
        vec![
            node("t", "trigger.manual", json!({})),
            node("ask", "ai.ask", json!({ "instruction": "Hi {{file.name}}" })),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "ask".into() }],
    );
    ai_flow.max_ai_calls = Some(2);

    let rec = run_flow(
        &ai_flow,
        vec![
            Item::text("1", "1"),
            Item::text("2", "2"),
            Item::text("3", "3"),
        ],
        &cfg,
        &FakeRunner::new(),
        |_| {},
    )
    .unwrap();
    assert_eq!(rec.status, RunStatus::LimitReached);
    assert_eq!(rec.ai_calls, 2);

    // Exceeding MAX_ITEMS_PER_STEP on input
    let simple = make_flow(
        "item_cap",
        vec![
            node("t", "trigger.manual", json!({})),
            node("m", "logic.merge_all", json!({})),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "m".into() }],
    );
    let too_many: Vec<Item> = (0..=MAX_ITEMS_PER_STEP)
        .map(|i| Item::text("x", format!("s{i}")))
        .collect();
    let rec = run_flow(&simple, too_many, &cfg, &FakeRunner::new(), |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::LimitReached);

    // Exceeding MAX_ITEMS_PER_STEP on step output
    let emit_flow = make_flow(
        "emit_cap",
        vec![
            node("t", "trigger.manual", json!({})),
            node("ask", "ai.ask", json!({ "instruction": "explode" })),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "ask".into() }],
    );
    let mut fake = FakeRunner::new();
    fake.emit_count = Some(("ask".into(), MAX_ITEMS_PER_STEP + 1));
    let rec = run_flow(&emit_flow, vec![Item::text("1", "1")], &cfg, &fake, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::LimitReached);
}

#[test]
fn non_overwriting_copies_temp_cleanup_and_hostile_template_sanitization() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("report.pdf");
    fs::write(&src, b"pdf-content").unwrap();

    let out = tempfile::tempdir().unwrap();
    let p1 = copy_without_overwrite(&src, out.path(), None).unwrap();
    let p2 = copy_without_overwrite(&src, out.path(), None).unwrap();
    let p3 = copy_without_overwrite(&src, out.path(), None).unwrap();
    assert_eq!(p1.file_name().unwrap(), "report.pdf");
    assert_eq!(p2.file_name().unwrap(), "report (2).pdf");
    assert_eq!(p3.file_name().unwrap(), "report (3).pdf");

    // Leftover cleanup removes only folio-flow-run-* directories
    let parent = tempfile::tempdir().unwrap();
    let stale1 = parent.path().join(format!("{RUN_DIR_PREFIX}abc"));
    let stale2 = parent.path().join(format!("{RUN_DIR_PREFIX}def"));
    let unrelated = parent.path().join("keep-me");
    fs::create_dir(&stale1).unwrap();
    fs::create_dir(&stale2).unwrap();
    fs::create_dir(&unrelated).unwrap();
    assert_eq!(cleanup_leftover_run_dirs(parent.path()).unwrap(), 2);
    assert!(!stale1.exists());
    assert!(!stale2.exists());
    assert!(unrelated.exists());

    // Hostile value in {{step.a}} used inside filename & subfolder is sanitized before StepRunner sees it.
    let flow = make_flow(
        "sanitize_runtime",
        vec![
            node("t", "trigger.manual", json!({})),
            node("a", "ai.ask", json!({ "instruction": "name it" })),
            node(
                "s",
                "output.save_note",
                json!({ "title": "{{step.a}}" }),
            ),
        ],
        vec![
            Edge { from: "t".into(), output: "main".into(), to: "a".into() },
            Edge { from: "a".into(), output: "main".into(), to: "s".into() },
        ],
    );
    struct HostileNameRunner(Arc<Mutex<Option<String>>>);
    impl StepRunner for HostileNameRunner {
        fn execute(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
            match ctx.node.kind.as_str() {
                "ai.ask" => Ok(
                    StepOutput::main(vec![Item::text("body", "s")])
                        .with_response("../../CON"),
                ),
                "output.save_note" => {
                    let title = ctx.params["title"].as_str().unwrap().to_string();
                    *self.0.lock().unwrap() = Some(title);
                    Ok(StepOutput::main(items.to_vec()))
                }
                _ => unreachable!(),
            }
        }
    }
    let captured = Arc::new(Mutex::new(None));
    let runner = HostileNameRunner(captured.clone());
    let cfg = RunConfig::new("r-san", out.path(), &NoPauseHandler);
    let rec = run_flow(&flow, vec![Item::text("hi", "s")], &cfg, &runner, |_| {}).unwrap();
    assert_eq!(rec.status, RunStatus::Succeeded);
    assert_eq!(captured.lock().unwrap().as_deref(), Some("_CON"));
}

#[test]
fn section7_guards_history_and_interrupted_runs() {
    assert_eq!(check_origin(RunOrigin::App), Ok(()));
    assert_eq!(check_origin(RunOrigin::Cli), Ok(()));
    assert_eq!(check_origin(RunOrigin::Chat), Ok(()));
    assert_eq!(
        check_origin(RunOrigin::Automation),
        Err(GuardError::AutomationLoop)
    );

    let mk = |id: usize, status: RunStatus, started_at_ms: u64| RunRecord {
        run_id: format!("r{id}"),
        flow_id: "f1".into(),
        origin: RunOrigin::App,
        status,
        started_at_ms,
        finished_at_ms: if status.is_active() {
            None
        } else {
            Some(started_at_ms + 10)
        },
        ai_calls: 0,
        steps: Default::default(),
        saved_files: Vec::new(),
        error: None,
    };

    // Hourly limit: 20 runs within the last hour blocks the 21st; old runs don't count.
    let now = 10_000_000u64;
    let mut hist: Vec<RunRecord> = (0..19)
        .map(|i| mk(i, RunStatus::Succeeded, now - 10_000 + i as u64))
        .collect();
    hist.push(mk(99, RunStatus::Succeeded, now - 4_000_000)); // > 1 hour ago
    assert_eq!(check_hourly_limit(&hist, now), Ok(()));
    hist.push(mk(20, RunStatus::Succeeded, now - 100));
    assert!(matches!(
        check_hourly_limit(&hist, now),
        Err(GuardError::RateLimitExceeded { limit: 20 })
    ));

    // Auto-disable after 3 consecutive failures
    let mut fails = vec![
        mk(1, RunStatus::Failed, 100),
        mk(2, RunStatus::Succeeded, 200),
        mk(3, RunStatus::Failed, 300),
        mk(4, RunStatus::Failed, 400),
    ];
    assert_eq!(consecutive_failures(&fails), 2);
    assert!(!should_auto_disable(&fails));
    fails.push(mk(5, RunStatus::LimitReached, 500));
    assert_eq!(consecutive_failures(&fails), 3);
    assert!(should_auto_disable(&fails));

    // History cap at MAX_RUN_HISTORY (20)
    let mut cap_hist = Vec::new();
    for i in 0..25 {
        push_run_history(&mut cap_hist, mk(i, RunStatus::Succeeded, i as u64));
    }
    assert_eq!(cap_hist.len(), MAX_RUN_HISTORY);
    assert_eq!(cap_hist.first().unwrap().run_id, "r5");
    assert_eq!(cap_hist.last().unwrap().run_id, "r24");

    // Interrupted runs on restart
    let mut restart_hist = vec![
        mk(1, RunStatus::Succeeded, 100),
        mk(2, RunStatus::Running, 200),
        mk(3, RunStatus::Paused, 300),
    ];
    assert_eq!(mark_interrupted_runs(&mut restart_hist, 999), 2);
    assert_eq!(restart_hist[0].status, RunStatus::Succeeded);
    assert_eq!(restart_hist[1].status, RunStatus::Interrupted);
    assert_eq!(restart_hist[2].status, RunStatus::Interrupted);

    // Chat-created flows always arrive disabled
    let mut chat_flow = make_flow("chat_f", vec![node("t", "trigger.manual", json!({}))], vec![]);
    chat_flow.enabled = true;
    prepare_chat_flow(&mut chat_flow);
    assert_eq!(chat_flow.created_by, CreatedBy::Chat);
    assert!(!chat_flow.enabled);
}

#[test]
fn pause_does_not_block_another_flow() {
    let flow_paused = make_flow(
        "slow",
        vec![
            node("t", "trigger.manual", json!({})),
            node("ap", "logic.approval", json!({ "message": "Wait" })),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "ap".into() }],
    );
    let flow_fast = make_flow(
        "fast",
        vec![
            node("t", "trigger.manual", json!({})),
            node("m", "logic.merge_all", json!({})),
        ],
        vec![Edge { from: "t".into(), output: "main".into(), to: "m".into() }],
    );

    let (waiter, responder) = PauseChannel::pair();
    let out1 = tempfile::tempdir().unwrap();
    let out1_path: PathBuf = out1.path().to_path_buf();

    let slow_handle = thread::spawn(move || {
        let cfg = RunConfig::new("r-slow", out1_path, &waiter);
        run_flow(
            &flow_paused,
            vec![Item::text("x", "s")],
            &cfg,
            &FakeRunner::new(),
            |_| {},
        )
        .unwrap()
    });

    // Wait until slow flow is paused
    let req = responder.wait_for_pending();

    // Run fast flow to completion while slow flow is still paused!
    let out2 = tempfile::tempdir().unwrap();
    let cfg_fast = RunConfig::new("r-fast", out2.path(), &NoPauseHandler);
    let fast_rec = run_flow(
        &flow_fast,
        vec![Item::text("y", "s")],
        &cfg_fast,
        &FakeRunner::new(),
        |_| {},
    )
    .unwrap();
    assert_eq!(fast_rec.status, RunStatus::Succeeded);

    // Now unblock the slow flow
    responder
        .answer(req.pause_id(), PauseAnswer::Approval(false))
        .unwrap();
    let slow_rec = slow_handle.join().unwrap();
    assert_eq!(slow_rec.status, RunStatus::Succeeded);
    assert!(slow_rec.steps["ap"].outputs.contains_key("rejected"));
}

#[test]
fn a_copy_that_cannot_be_read_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let gone = dir.path().join("fatura.pdf");
    assert!(copy_without_overwrite(&gone, &out, None).is_err());
    assert!(!out.exists());
}
