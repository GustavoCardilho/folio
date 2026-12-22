//! The engine with the real tools and a fake agent. Plain threads on purpose:
//! in the app, nothing here is called from inside an async runtime.

use super::*;
use crate::flows::clock::{LocalTime, SystemClock};
use crate::flows::files::Disk;
use crate::flows::triggers::FOLDER_POLL_MS;
use folio_cli::flows::parse_flow;
use folio_cli::live::now_epoch_ms;
use serde_json::{json, Value};
use std::fs;
use std::sync::atomic::AtomicU64;

/// The real time, moved forward by the test.
#[derive(Default)]
struct Ahead(AtomicU64);

impl Clock for Ahead {
    fn now_ms(&self) -> u64 {
        now_epoch_ms() + self.0.load(Ordering::SeqCst)
    }
    fn local(&self, at_ms: u64) -> LocalTime {
        SystemClock.local(at_ms)
    }
}

struct Bench {
    dir: PathBuf,
    engine: FlowEngine,
    clock: Arc<Ahead>,
    notices: Arc<Mutex<Vec<FlowNotice>>>,
    _rt: tokio::runtime::Runtime,
    _tmp: Option<tempfile::TempDir>,
}

impl Bench {
    /// `agent` is the body of a shell script standing for Codex.
    fn new(agent: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mut bench = Self::again(&tmp.path().canonicalize().unwrap(), agent);
        bench._tmp = Some(tmp);
        bench
    }

    /// Another Folio over the same folders.
    fn again(dir: &Path, agent: &str) -> Self {
        let script = dir.join("fake-codex");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprompt=$(cat)\nreply() {{ printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"s1\"}}' \
                 \"{{\\\"type\\\":\\\"item.completed\\\",\\\"item\\\":{{\\\"id\\\":\\\"m\\\",\\\"type\\\":\\\"agent_message\\\",\\\"text\\\":\\\"$1\\\",\\\"phase\\\":\\\"final_answer\\\"}}}}\" \
                 '{{\"type\":\"turn.completed\"}}'; }}\n{agent}\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        for sub in ["tmp", "inbox"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let live = dir.join("live");
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let clock = Arc::new(Ahead::default());
        let notices = Arc::new(Mutex::new(Vec::new()));
        let (told, out) = (Arc::clone(&notices), dir.join("out"));
        let store = FlowStore::new(dir.join("cfg/flows.json"));
        let engine = FlowEngine::new(Setup {
            folders: RunFolders::new(&dir.join("tmp"), store.path()),
            store,
            live_dir: Some(live.clone()),
            destination: Box::new(move || Some(out.clone())),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            disk: Arc::new(Disk),
            agent: Arc::new(AgentManager::with_overrides(
                dir.join("ws"),
                Some(live),
                None,
                HashMap::from([(AgentId::Codex, script)]),
            )),
            rt: rt.handle().clone(),
            emit: Box::new(move |notice| lock(&told).push(notice)),
        });
        Self { dir: dir.to_path_buf(), engine, clock, notices, _rt: rt, _tmp: None }
    }

    fn store(&self) -> &FlowStore {
        &self.engine.0.setup.store
    }

    /// Saves a flow made of `(id, kind, params)` steps and `from[.output]>to` edges.
    fn flow(&self, steps: &[(&str, &str, Value)], edges: &str) -> String {
        let nodes: Vec<Value> = steps
            .iter()
            .map(|(id, kind, params)| {
                let mut params = params.clone();
                let extra = |params: &mut Value, key: &str| params.as_object_mut().unwrap().remove(key);
                let (keep, policy) = (extra(&mut params, "KEEP"), extra(&mut params, "ON_ERROR"));
                json!({ "id": id, "kind": kind, "params": params, "keep": keep.is_some(),
                    "onError": policy.unwrap_or(json!("stop")) })
            })
            .collect();
        let edges: Vec<Value> = edges
            .split_whitespace()
            .map(|edge| {
                let (from, to) = edge.split_once('>').unwrap();
                let (from, output) = from.split_once('.').unwrap_or((from, "main"));
                json!({ "from": from, "output": output, "to": to })
            })
            .collect();
        let text = json!({ "name": "teste", "nodes": nodes, "edges": edges }).to_string();
        let mut flow = parse_flow(&text).unwrap();
        flow.id.clear();
        let saved = self.engine.save(flow).unwrap();
        assert_eq!(saved.problems, []);
        saved.flow.id
    }

    fn fixture(&self, name: &str, to: &str) -> String {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(name);
        let to = self.dir.join(to);
        fs::copy(from, &to).unwrap();
        to.to_string_lossy().into_owned()
    }

    fn until<T>(&self, what: &str, mut found: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(found) = found() {
                return found;
            }
            assert!(Instant::now() < deadline, "no {what}: {:?}", lock(&self.notices));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn ended(&self, run_id: &str) -> FlowEvent {
        self.until("end of the run", || {
            lock(&self.notices).iter().find_map(|notice| match notice {
                FlowNotice::Run(end @ FlowEvent::RunFinished { run_id: id, .. }) if id == run_id => Some(end.clone()),
                _ => None,
            })
        })
    }

    fn end(&self, flow: &str, run_id: &str) -> StoredRun {
        self.ended(run_id);
        self.store().runs(flow).unwrap().into_iter().find(|r| r.record.run_id == run_id).unwrap()
    }

    fn waits(&self) -> (String, PauseRequest) {
        self.until("question", || {
            let request = self.engine.waiting().pop()?.request;
            let (PauseRequest::Approval { run_id, .. } | PauseRequest::Password { run_id, .. }) = &request;
            Some((run_id.clone(), request))
        })
    }

    fn password(&self, answer: &str) -> Option<String> {
        let (run_id, request) = self.waits();
        let PauseRequest::Password { password_kind, .. } = &request else { panic!("{request:?}") };
        let kind = serde_json::to_value(password_kind).unwrap();
        self.engine.answer(&run_id, request.pause_id(), PauseAnswer::Password(Some(answer.into()))).unwrap();
        kind.as_str().map(Into::into)
    }

    fn idle(&self) {
        self.until("rest", || {
            let runs = lock(&self.engine.0.runs);
            (runs.active.is_empty() && runs.queue.is_empty()).then_some(())
        });
    }

    /// Looks at the triggers as if `times` folder polls had passed.
    fn polls(&self, times: usize) {
        for _ in 0..times {
            self.clock.0.fetch_add(FOLDER_POLL_MS, Ordering::SeqCst);
            self.engine.tick();
        }
    }

    fn files(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.dir.join(folder))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn job(&self, run: &str, origin: JobOrigin, outputs: &[String]) {
        self.engine.on_live(&[LiveEvent::new(
            run,
            LivePayload::Job {
                origin,
                tool: "merge".into(),
                phase: folio_cli::live::JobPhase::Done,
                inputs: vec![],
                outputs: outputs.to_vec(),
                done: 1,
                total: 1,
                message: None,
            },
        )]);
    }
}

fn pages(path: &Path) -> Option<u32> {
    folio_pdf::inspect(path).pages
}

const MANUAL: &str = "trigger.manual";

#[cfg(unix)]
#[test]
fn a_real_flow_converts_decides_branches_numbers_and_saves_a_copy() {
    // The answer comes in a sentence for one file: that is not an answer.
    let bench = Bench::new(
        "case \"$prompt\" in *conta.pdf*) reply invoice;; *artigo.pdf*) reply '**Artigo**';; *) reply 'I think it is an invoice';; esac",
    );
    let flow = bench.flow(
        &[
            ("t", MANUAL, json!({})),
            ("note", "pdf.convert", json!({ "includeFigures": false })),
            ("what", "ai.decide", json!({ "question": "O que é?", "agent": "codex",
                "choices": [{ "id": "article", "label": "Artigo" }, { "id": "invoice", "label": "Fatura" }] })),
            ("number", "pdf.number_pages", json!({})),
            ("save", "output.save_copy", json!({ "subfolder": "Faturas", "filename": "{{file.stem}} numerada" })),
            ("say", "output.notify", json!({ "message": "{{file.name}} é {{step.what}}" })),
        ],
        "t>note t>what what.invoice>number number>save what.article>say",
    );
    let files = ["conta.pdf", "outro.pdf", "artigo.pdf"].map(|name| bench.fixture("pt-one-column.pdf", name));
    let before = fs::read(&files[0]).unwrap();
    fs::create_dir_all(bench.dir.join("out/Faturas")).unwrap();
    fs::write(bench.dir.join("out/Faturas/conta numerada.pdf"), "mine").unwrap();

    let id = bench.engine.run(&flow, files.to_vec()).unwrap();
    let run = bench.end(&flow, &id);
    assert_eq!(run.record.status, RunStatus::Succeeded, "{:?}", run.record);
    let count = |port: &str| run.record.steps["what"].outputs.get(port).map_or(0, Vec::len);
    assert_eq!((count("invoice"), count("article"), count("unknown")), (1, 1, 1));

    // Nothing was replaced, and the original is as it was.
    assert_eq!(bench.files("out/Faturas"), ["conta numerada (2).pdf", "conta numerada.pdf"]);
    assert_eq!(fs::read(bench.dir.join("out/Faturas/conta numerada.pdf")).unwrap(), b"mine");
    let copy = bench.dir.join("out/Faturas/conta numerada (2).pdf");
    assert_eq!(pages(&copy), pages(Path::new(&files[0])));
    assert_eq!(fs::read(&files[0]).unwrap(), before);
    assert!(bench.files("out").iter().any(|name| name.ends_with(".md")));
    assert!(run.record.saved_files.contains(&copy.to_string_lossy().into_owned()));
    // The run's folder is gone, and the history points at what was saved.
    assert_eq!(fs::read_dir(bench.engine.0.setup.folders.parent()).unwrap().count(), 0);
    let numbered = &run.record.steps["number"].outputs["main"][0];
    assert_eq!(numbered.file.as_deref(), copy.to_str());
    assert_eq!(run.answers["what"].session_id.as_deref(), Some("s1"));
    assert!(lock(&bench.notices).iter().any(|n| matches!(n,
        FlowNotice::Host(HostEvent::Notify { message, .. }) if message == "artigo.pdf é Artigo")));
}

#[cfg(unix)]
#[test]
fn an_agent_gives_its_text_and_the_files_its_jobs_made() {
    let bench = Bench::new(
        r#"dest=$(printf '%s\n' "$prompt" | sed -n 's/^Destination folder: //p')
in=$(printf '%s\n' "$prompt" | sed -n 's/^- //p' | head -1)
cp "$in" "$dest/feito.pdf"
for f in "$FOLIO_LIVE_DIR"/*.jsonl; do
printf '{"v":1,"run":"x","at":1,"type":"job","origin":"%s","tool":"number","phase":"done","inputs":[],"outputs":["%s"]}\n' "$FOLIO_ORIGIN" "$dest/feito.pdf" >> "$f"
done
reply 'Um resumo.'"#,
    );
    let flow = bench.flow(
        &[
            ("t", MANUAL, json!({})),
            ("ask", "ai.ask", json!({ "instruction": "Resuma", "agent": "codex" })),
        ],
        "t>ask",
    );
    let file = bench.fixture("pt-one-column.pdf", "a.pdf");
    let id = bench.engine.run(&flow, vec![file.clone()]).unwrap();
    let run = bench.end(&flow, &id);
    assert_eq!(run.record.status, RunStatus::Succeeded, "{:?}", run.record.error);
    // The PDF the text is about is not a result.
    assert_eq!(bench.files("out"), ["feito.pdf"]);
    assert_eq!(run.answers["ask"].text, "Um resumo.");

    let flow = bench.flow(
        &[
            ("t", MANUAL, json!({})),
            ("text", "pdf.extract_text", json!({ "pages": "1" })),
            ("note", "output.save_note", json!({ "title": "CLAUDE" })),
        ],
        "t>text text>note",
    );
    let id = bench.engine.run(&flow, vec![file]).unwrap();
    assert_eq!(bench.end(&flow, &id).record.status, RunStatus::Succeeded);
    assert_eq!(bench.files("out"), ["Nota - CLAUDE.md", "feito.pdf"]);
}

#[test]
fn passwords_pause_only_their_run_and_are_written_nowhere() {
    let bench = Bench::new("");
    let protect = bench.flow(&[("t", MANUAL, json!({})), ("p", "pdf.protect", json!({}))], "t>p");
    let turn = bench.flow(&[("t", MANUAL, json!({})), ("r", "pdf.rotate", json!({ "turn": "right" }))], "t>r");
    let plain = bench.fixture("pt-one-column.pdf", "aberto.pdf");
    // Two locked files with the same password, which is asked for once.
    let locked = ["um.pdf", "dois.pdf"].map(|name| {
        let to = bench.dir.join(name);
        folio_pdf::protect(Path::new(&plain), None, "velha-123", &to, false, &AtomicBool::new(false)).unwrap();
        to.to_string_lossy().into_owned()
    });
    let files = vec![locked[0].clone(), plain.clone(), locked[1].clone()];
    let id = bench.engine.run(&protect, files).unwrap();
    let (run_id, request) = bench.waits();
    assert_eq!(run_id, id);
    assert_eq!(bench.engine.runs(&protect).unwrap()[0].record.status, RunStatus::Paused);

    // Another flow works meanwhile.
    let other = bench.engine.run(&turn, vec![plain]).unwrap();
    assert_eq!(bench.end(&turn, &other).record.status, RunStatus::Succeeded);

    let short = bench.engine.answer(&id, request.pause_id(), PauseAnswer::Password(Some("abc".into())));
    assert_eq!(short.unwrap_err().code, "password_too_short");
    assert_eq!(bench.password("nova-secreta").as_deref(), Some("protect"));
    assert_eq!(bench.password("errada-999").as_deref(), Some("unlock"));
    assert_eq!(bench.password("velha-123").as_deref(), Some("unlock"));
    let run = bench.end(&protect, &id);
    assert_eq!(run.record.status, RunStatus::Succeeded, "{:?}", run.record.error);
    assert_eq!(run.record.saved_files.len(), 3);
    for file in &run.record.saved_files {
        assert!(folio_pdf::inspect_with(Path::new(file), Some("nova-secreta")).problem.is_none(), "{file}");
        assert!(folio_pdf::inspect(Path::new(file)).problem.is_some());
    }

    let told = serde_json::to_string(&*lock(&bench.notices)).unwrap();
    let mut written = told;
    for name in ["flows.json", "flow-state.json", &format!("flow-runs/{protect}.json")] {
        written.push_str(&fs::read_to_string(bench.dir.join("cfg").join(name)).unwrap_or_default());
    }
    for secret in ["nova-secreta", "errada-999", "velha-123"] {
        assert!(!written.contains(secret), "a password was written");
    }
}

#[test]
fn a_storm_of_live_events_runs_a_flow_once() {
    let bench = Bench::new("");
    let trigger = json!({ "tools": ["merge"], "outcome": "done" });
    let flow = bench.flow(&[("t", "trigger.event", trigger), ("r", "pdf.rotate", json!({ "turn": "right" }))], "t>r");
    bench.engine.set_enabled(&flow, true).unwrap();
    bench.engine.tick();
    for i in 0..30 {
        let file = bench.fixture("pt-one-column.pdf", &format!("m{i}.pdf"));
        bench.job(&format!("r{i}"), JobOrigin::Cli, std::slice::from_ref(&file));
        bench.job(&format!("r{i}"), JobOrigin::Cli, &[file]);
        bench.engine.tick();
    }
    bench.polls(3);
    bench.idle();
    let runs = bench.store().runs(&flow).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger.files.len(), 30);
    assert_eq!(runs[0].record.origin, RunOrigin::Automation);

    // The results, told as jobs of whoever, start nothing.
    let saved = runs[0].record.saved_files.clone();
    bench.job("later", JobOrigin::Cli, &saved);
    bench.job("other", JobOrigin::Automation, &[bench.fixture("pt-one-column.pdf", "x.pdf")]);
    bench.polls(3);
    bench.idle();
    assert_eq!(bench.store().runs(&flow).unwrap().len(), 1);
}

#[test]
fn results_in_the_watched_folder_do_not_start_it_again() {
    let bench = Bench::new("");
    let inbox = bench.dir.join("inbox").to_string_lossy().into_owned();
    // One saves there by a step; the other keeps a result there and then waits.
    let copies = bench.flow(
        &[
            ("t", "trigger.folder", json!({ "path": inbox })),
            ("n", "pdf.number_pages", json!({})),
            ("s", "output.save_copy", json!({ "folder": inbox })),
        ],
        "t>n n>s",
    );
    let mut waits = bench.store().get(&copies).unwrap();
    waits.id.clear();
    waits.output_folder = Some(inbox.clone());
    waits.nodes[1].keep = true;
    waits.nodes[2] = parse_flow(r#"{"name":"x","nodes":[{"id":"s","kind":"logic.approval"}]}"#).unwrap().nodes[0].clone();
    let waits = bench.engine.save(waits).unwrap().flow.id;
    bench.fixture("pt-one-column.pdf", "inbox/antigo.pdf");
    for flow in [&copies, &waits] {
        bench.engine.set_enabled(flow, true).unwrap();
    }
    bench.polls(2);
    bench.fixture("pt-one-column.pdf", "inbox/novo.pdf");
    bench.polls(2);
    let (waiting, request) = bench.waits();
    bench.until("both runs", || (!bench.store().runs(&copies).unwrap().is_empty()).then_some(()));
    bench.until("both copies", || (bench.files("inbox").len() == 4).then_some(()));
    bench.polls(6);
    assert_eq!(bench.engine.waiting().len(), 1);
    bench.engine.answer(&waiting, request.pause_id(), PauseAnswer::Approval(true)).unwrap();
    bench.idle();
    bench.polls(6);
    bench.idle();
    for flow in [&copies, &waits] {
        let runs = bench.store().runs(flow).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].record.status, RunStatus::Succeeded, "{:?}", runs[0].record.error);
        assert!(runs[0].trigger.files[0].ends_with("novo.pdf"));
    }
    assert_eq!(bench.files("inbox"), ["antigo.pdf", "novo (2).pdf", "novo (3).pdf", "novo.pdf"]);
}

#[test]
fn closing_during_a_run_leaves_it_interrupted_and_the_next_start_too() {
    let bench = Bench::new("");
    let flow = bench.flow(
        &[
            ("t", MANUAL, json!({})),
            ("r", "pdf.rotate", json!({ "turn": "right" })),
            ("ok", "logic.approval", json!({})),
        ],
        "t>r r>ok",
    );
    let file = bench.fixture("pt-one-column.pdf", "a.pdf");
    bench.engine.run(&flow, vec![file.clone()]).unwrap();
    bench.waits();
    let paused = bench.store().runs(&flow).unwrap().remove(0);
    assert_eq!(paused.record.status, RunStatus::Paused);

    // Another window neither runs flows nor touches this run.
    let other = Bench::again(&bench.dir, "");
    other.engine.tick();
    assert_eq!(other.engine.run(&flow, vec![file.clone()]).unwrap_err().code, "other_window");
    assert_eq!(bench.store().runs(&flow).unwrap()[0].record.status, RunStatus::Paused);

    bench.engine.shutdown();
    let run = bench.store().runs(&flow).unwrap().remove(0);
    assert_eq!(run.record.status, RunStatus::Interrupted);
    assert_eq!(run.record.steps["r"].status, StepStatus::Done);
    assert_eq!(run.record.steps["ok"].status, StepStatus::Cancelled);

    // Killed without a goodbye: the next one to run flows says so.
    bench.store().put_run(paused).unwrap();
    let store = bench.store().clone();
    let leftover = bench.engine.0.setup.folders.parent().join("folio-flow-run-left");
    fs::create_dir_all(&leftover).unwrap();
    drop(bench.engine.0.lock.lock().unwrap().take());
    other.engine.tick();
    assert_eq!(store.runs(&flow).unwrap()[0].record.status, RunStatus::Interrupted);
    assert!(!leftover.exists());
}

#[cfg(unix)]
#[test]
fn cancelling_kills_the_agent() {
    let bench = Bench::new("echo $$ > \"$(dirname \"$0\")/pid\"\nsleep 60");
    let flow = bench.flow(
        &[("t", MANUAL, json!({})), ("a", "ai.ask", json!({ "instruction": "oi", "agent": "codex" }))],
        "t>a",
    );
    let id = bench.engine.run(&flow, vec![]).unwrap();
    let queued = bench.engine.run(&flow, vec![]).unwrap();
    let pid = bench.until("agent", || {
        fs::read_to_string(bench.dir.join("pid")).ok()?.trim().parse::<i32>().ok()
    });
    assert!(bench.engine.cancel(&queued));
    assert!(bench.engine.cancel(&id));
    assert_eq!(bench.end(&flow, &id).record.status, RunStatus::Cancelled);
    // SAFETY: signal 0 only asks whether the process exists.
    bench.until("dead agent", || (unsafe { libc::kill(pid, 0) } != 0).then_some(()));
    assert!(!bench.engine.cancel(&id));
    assert_eq!(bench.store().runs(&flow).unwrap().len(), 1);
}

#[test]
fn a_flow_turns_itself_off_after_failures_and_after_too_many_runs() {
    let bench = Bench::new("");
    let trigger = || json!({ "tools": [], "outcome": "done" });
    let fails = bench.flow(&[("t", "trigger.event", trigger()), ("c", "pdf.extract_pages", json!({ "ranges": "900" }))], "t>c");
    let works = bench.flow(&[("t", "trigger.event", trigger()), ("n", "output.notify", json!({ "message": "oi" }))], "t>n");
    for flow in [&fails, &works] {
        bench.engine.set_enabled(flow, true).unwrap();
    }
    bench.engine.tick();
    let file = bench.fixture("pt-one-column.pdf", "a.pdf");
    let mut left_on = (0, 0);
    for i in 0..22 {
        bench.job(&format!("j{i}"), JobOrigin::App, std::slice::from_ref(&file));
        bench.polls(1);
        bench.idle();
        let on = |id: &str| usize::from(bench.store().get(id).unwrap().enabled);
        left_on = (left_on.0 + on(&fails), left_on.1 + on(&works));
    }
    assert_eq!(left_on, (2, 20));
    let reason = |id: &str| bench.engine.get(id).unwrap().disabled_reason;
    assert_eq!(reason(&fails), Some(DisabledReason::Failures));
    assert_eq!(reason(&works), Some(DisabledReason::TooManyRuns));
    let error = bench.store().runs(&fails).unwrap()[0].record.error.clone().unwrap();
    assert!(error.starts_with("range_out_of_bounds: "), "{error}");

    // Turned on again, it starts from zero.
    bench.engine.set_enabled(&fails, true).unwrap();
    // The store reads the real clock, which this test left behind.
    let now = bench.clock.now_ms();
    bench.store().update_state(&fails, |state| state.enabled_at_ms = now).unwrap();
    bench.engine.tick();
    bench.job("again", JobOrigin::App, &[file]);
    bench.polls(1);
    bench.idle();
    assert!(bench.store().get(&fails).unwrap().enabled);
}

#[test]
fn runs_asked_for_are_checked_and_tests_stay_in_their_folder() {
    let bench = Bench::new("");
    let folder = bench.dir.join("longe").to_string_lossy().into_owned();
    let flow = bench.flow(
        &[
            ("t", MANUAL, json!({})),
            ("r", "pdf.rotate", json!({ "turn": "right", "KEEP": true })),
            ("s", "output.save_copy", json!({ "folder": folder })),
        ],
        "t>r r>s",
    );
    let file = bench.fixture("pt-one-column.pdf", "a.pdf");
    let code = |files: &[&str]| bench.engine.run(&flow, files.iter().map(|f| f.to_string()).collect()).unwrap_err().code;
    assert_eq!(code(&[]), "needs_files");
    assert_eq!(code(&["/etc/passwd"]), "invalid_file");

    // An agent cannot run what nobody reviewed, nor can a flow run another.
    for origin in [JobOrigin::Chat, JobOrigin::Automation] {
        let run = LivePayload::Run { origin, flow: flow.clone(), files: vec![file.clone()] };
        bench.engine.on_live(&[LiveEvent::new("r", run)]);
    }
    let refused: Vec<&str> = lock(&bench.notices)
        .iter()
        .filter_map(|n| match n {
            FlowNotice::Host(HostEvent::RunRefused { code, .. }) => Some(*code),
            _ => None,
        })
        .collect();
    assert_eq!(refused, ["not_enabled", "forbidden"]);

    let test = bench.engine.test(&flow, vec![file]).unwrap();
    assert!(matches!(bench.ended(&test.run_id), FlowEvent::RunFinished { status: RunStatus::Succeeded, .. }));
    assert_eq!(fs::read_dir(&test.folder).unwrap().count(), 2);
    assert!(bench.engine.is_test_folder(Path::new(&test.folder)));
    assert!(!bench.dir.join("longe").exists() && !bench.dir.join("out").exists());
    assert!(bench.store().runs(&flow).unwrap().is_empty());
}

#[test]
fn the_background_watch_starts_and_stops_from_a_plain_thread() {
    let bench = Bench::new("");
    let trigger = json!({ "tools": [], "outcome": "done" });
    let flow = bench.flow(&[("t", "trigger.event", trigger), ("n", "output.notify", json!({ "message": "oi" }))], "t>n");
    bench.engine.set_enabled(&flow, true).unwrap();
    bench.engine.start();
    bench.until("watch", || (!lock(&bench.engine.0.triggers).is_idle()).then_some(()));
    bench.job("j", JobOrigin::App, &[bench.fixture("pt-one-column.pdf", "a.pdf")]);
    bench.until("run", || bench.store().runs(&flow).unwrap().pop());
    bench.engine.shutdown();
}

/// The shapes `app/src/flows/api.ts` declares.
#[test]
fn events_and_errors_have_the_shape_the_pages_read() {
    let of = |event| serde_json::to_value(FlowNotice::Host(event)).unwrap();
    assert_eq!(
        of(HostEvent::FlowsChanged {
            flow_id: Some("f".into()),
            change: Some(FlowChange::Added),
            created_by: Some(CreatedBy::Chat),
            own: false,
        }),
        json!({ "type": "flows_changed", "flow_id": "f", "change": "added", "created_by": "chat", "own": false })
    );
    let queued = HostEvent::RunQueued {
        run_id: "r".into(),
        flow_id: "f".into(),
        name: "n".into(),
        trigger: RunTrigger { kind: "daily".into(), ..RunTrigger::default() },
        test: false,
    };
    assert_eq!(of(queued)["trigger"], json!({ "kind": "daily", "files": [] }));
    let run = FlowNotice::Run(FlowEvent::StepSkipped { run_id: "r".into(), node_id: "n".into() });
    assert_eq!(serde_json::to_value(run).unwrap(), json!({ "type": "step_skipped", "run_id": "r", "node_id": "n" }));
    assert_eq!(
        serde_json::to_value(FlowCommandError::from("needs_files")).unwrap(),
        json!({ "code": "needs_files", "detail": null })
    );
    let catalogue = serde_json::to_value(commands::flow_catalogue()).unwrap();
    let decide = catalogue["steps"].as_array().unwrap().iter().find(|s| s["kind"] == "ai.decide").unwrap();
    assert_eq!(decide["outputs"]["mode"], "dynamic_choices");
    assert_eq!(decide["outputs"]["fallback_id"], "unknown");
    assert!(commands::flow_templates().iter().all(|t| t.flow.id.is_empty()));
}

#[test]
fn a_damaged_history_does_not_hide_the_flows() {
    let bench = Bench::new("");
    let step = |id: &'static str| [("t", "trigger.manual", json!({})), (id, "output.notify", json!({ "message": "oi" }))];
    let broken = bench.flow(&step("n"), "t>n");
    let fine = bench.flow(&step("m"), "t>m");
    let runs = bench.dir.join("cfg/flow-runs");
    fs::create_dir_all(&runs).unwrap();
    fs::write(runs.join(format!("{broken}.json")), "{ not json").unwrap();
    let listed: Vec<String> = bench.engine.list().unwrap().into_iter().map(|f| f.flow.id).collect();
    assert_eq!(listed, [broken, fine]);
}

#[test]
fn a_condition_on_a_locked_pdf_fails_instead_of_choosing() {
    let bench = Bench::new("");
    let plain = bench.fixture("pt-one-column.pdf", "plain.pdf");
    let locked = bench.dir.join("locked.pdf");
    folio_pdf::protect(Path::new(&plain), None, "segredo", &locked, false, &AtomicBool::new(false)).unwrap();
    let locked = locked.to_string_lossy().into_owned();
    for (field, op) in [("pages", "gt"), ("size", "gt"), ("text", "contains")] {
        for policy in ["stop", "branch"] {
            let steps = [
                ("t", "trigger.manual", json!({})),
                ("if", "logic.if", json!({ "field": field, "op": op, "value": "1", "ON_ERROR": policy })),
                ("no", "output.notify", json!({ "message": "não" })),
                ("oops", "output.notify", json!({ "message": "erro" })),
            ];
            let flow = match policy {
                "branch" => bench.flow(&steps, "t>if if.no>no if.error>oops"),
                _ => bench.flow(&steps[..3], "t>if if.no>no"),
            };
            let run = bench.engine.run(&flow, vec![locked.clone()]).unwrap();
            let record = bench.end(&flow, &run).record;
            assert_ne!(record.steps["no"].status, StepStatus::Done, "{field} {policy}");
            if policy == "branch" {
                assert_eq!(record.steps["oops"].status, StepStatus::Done, "{field}");
            } else {
                assert_eq!(record.status, RunStatus::Failed, "{field}");
                assert!(record.error.as_deref().unwrap().starts_with("encrypted: "), "{:?}", record.error);
            }
        }
    }
}

#[test]
fn a_flow_with_a_damaged_history_keeps_its_runs_and_still_turns_itself_off() {
    let bench = Bench::new("");
    let flow = bench.flow(
        &[("t", "trigger.manual", json!({})), ("cut", "pdf.extract_pages", json!({ "ranges": "99" }))],
        "t>cut",
    );
    bench.engine.set_enabled(&flow, true).unwrap();
    let runs = bench.dir.join("cfg/flow-runs");
    fs::create_dir_all(&runs).unwrap();
    // Not even text.
    fs::write(runs.join(format!("{flow}.json")), b"\xff\xfe{").unwrap();
    let pdf = bench.fixture("pt-one-column.pdf", "a.pdf");
    for _ in 0..3 {
        let run = bench.engine.run(&flow, vec![pdf.clone()]).unwrap();
        assert_eq!(bench.end(&flow, &run).record.status, RunStatus::Failed);
        bench.idle();
    }
    assert_eq!(bench.store().runs(&flow).unwrap().len(), 3);
    assert_eq!(bench.engine.get(&flow).unwrap().disabled_reason, Some(DisabledReason::Failures));
    let aside: Vec<Vec<u8>> = fs::read_dir(&runs)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("damaged"))
        .map(|path| fs::read(path).unwrap())
        .collect();
    assert_eq!(aside, [b"\xff\xfe{"]);
}
