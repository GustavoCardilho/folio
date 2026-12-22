//! When flows start: jobs that end, PDFs that arrive in a folder, a time of
//! the day. Decides only; the engine runs what comes out of here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use folio_cli::flows::{trigger_of, DailyMark, FlowState, RunTrigger};
use folio_cli::live::{JobOrigin, JobPhase, LivePayload};
use folio_flow::{Flow, MAX_ITEMS_PER_STEP};
use serde_json::Value;

use crate::flows::clock::{Clock, LocalTime};
use crate::flows::files::{expand_home, FileSystem, MadeFiles, Stamp};

/// How often folders are looked at.
pub const FOLDER_POLL_MS: u64 = 5_000;
/// Jobs that end this close to each other start a flow once, with all their
/// files: a terminal loop over 50 PDFs is one batch to the user.
const QUIET_MS: u64 = 2_000;
/// But no batch waits longer than this for more.
const LONGEST_BATCH_MS: u64 = 30_000;
/// Polls that ready files wait for others still arriving.
const LONGEST_WAIT_POLLS: u32 = 12;
const REMEMBERED_JOBS: usize = 1_000;

/// A flow to run now, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firing {
    pub flow_id: String,
    pub trigger: RunTrigger,
    /// For daily flows: what to write in their state.
    pub daily: Option<DailyMark>,
}

struct Watched {
    flow_id: String,
    enabled_at_ms: u64,
    when: When,
}

enum When {
    Event { tools: Vec<String>, outcome: String, name_contains: String },
    Folder { path: PathBuf, watch: FolderWatch },
    Daily { at: String, mark: Option<DailyMark> },
}

struct Batch {
    trigger: RunTrigger,
    first_ms: u64,
    last_ms: u64,
}

#[derive(Default)]
pub struct Triggers {
    flows: Vec<Watched>,
    jobs: VecDeque<String>,
    batches: HashMap<String, Batch>,
    last_poll_ms: Option<u64>,
}

impl Triggers {
    /// Takes the flows that are on. What is known about a folder is kept while
    /// its flow stays on with the same folder.
    pub fn set_flows(&mut self, flows: &[Flow], states: impl Fn(&str) -> FlowState) {
        let mut before: HashMap<String, Watched> =
            self.flows.drain(..).map(|w| (w.flow_id.clone(), w)).collect();
        for flow in flows.iter().filter(|flow| flow.enabled) {
            let Some(node) = trigger_of(flow) else { continue };
            let state = states(&flow.id);
            let param = |name: &str| {
                node.params.get(name).and_then(Value::as_str).unwrap_or("").trim().to_string()
            };
            let when = match node.kind.as_str() {
                "trigger.event" => When::Event {
                    tools: node
                        .params
                        .get("tools")
                        .and_then(Value::as_array)
                        .map(|tools| tools.iter().filter_map(Value::as_str).map(Into::into).collect())
                        .unwrap_or_default(),
                    outcome: param("outcome"),
                    name_contains: param("nameContains").to_lowercase(),
                },
                "trigger.folder" => {
                    let path = expand_home(&param("path"));
                    let watch = match before.remove(&flow.id) {
                        Some(Watched { enabled_at_ms, when: When::Folder { path: old, watch }, .. })
                            if old == path && enabled_at_ms == state.enabled_at_ms =>
                        {
                            watch
                        }
                        _ => FolderWatch::default(),
                    };
                    When::Folder { path, watch }
                }
                "trigger.daily" => When::Daily { at: param("at"), mark: state.daily },
                _ => continue,
            };
            self.flows.push(Watched { flow_id: flow.id.clone(), enabled_at_ms: state.enabled_at_ms, when });
        }
        let on: HashSet<&str> = self.flows.iter().map(|w| w.flow_id.as_str()).collect();
        self.batches.retain(|id, _| on.contains(id.as_str()));
    }

    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.flows.is_empty()
    }

    /// Notes one job event. Only the end of a job counts, and only once.
    pub fn on_job(&mut self, run: &str, job: &LivePayload, made: &MadeFiles, now_ms: u64) {
        let LivePayload::Job { origin, tool, phase, inputs, outputs, message, .. } = job else {
            return;
        };
        if !matches!(phase, JobPhase::Done | JobPhase::Failed) {
            return;
        }
        if self.jobs.iter().any(|job| job == run) {
            return;
        }
        self.jobs.push_back(run.to_string());
        if self.jobs.len() > REMEMBERED_JOBS {
            self.jobs.pop_front();
        }
        for output in outputs {
            made.record(Path::new(output), *origin == JobOrigin::Automation);
        }
        if *origin == JobOrigin::Automation {
            return;
        }
        let failed = *phase == JobPhase::Failed;
        if failed && message.as_deref() == Some("cancelled") {
            return;
        }
        for watched in &self.flows {
            let When::Event { tools, outcome, name_contains } = &watched.when else { continue };
            if !tools.is_empty() && !tools.iter().any(|t| is_tool(t, tool, outputs.len())) {
                continue;
            }
            // A batch with some failures still has results: "done" gets those,
            // "failed" what went in.
            let files = match (outcome.as_str(), failed) {
                ("failed", true) => named(inputs, inputs, name_contains),
                ("done", _) => {
                    let new: Vec<String> = outputs
                        .iter()
                        .filter(|file| !made.by_flow(Path::new(file)))
                        .cloned()
                        .collect();
                    named(&new, inputs, name_contains)
                }
                _ => continue,
            };
            if files.is_empty() {
                continue;
            }
            let outcome = match message.as_deref().filter(|_| failed && outcome == "failed") {
                Some(why) => format!("failed ({})", why.split_whitespace().take(60).collect::<Vec<_>>().join(" ")),
                None => outcome.clone(),
            };
            let batch = self.batches.entry(watched.flow_id.clone()).or_insert_with(|| Batch {
                trigger: RunTrigger {
                    kind: "event".into(),
                    tool: Some(tool.clone()),
                    outcome: Some(outcome),
                    files: Vec::new(),
                },
                first_ms: now_ms,
                last_ms: now_ms,
            });
            batch.last_ms = now_ms;
            for file in files {
                if batch.trigger.files.len() < MAX_ITEMS_PER_STEP && !batch.trigger.files.contains(&file) {
                    batch.trigger.files.push(file);
                }
            }
        }
    }

    /// What starts now. Called often; folders are looked at every
    /// [`FOLDER_POLL_MS`].
    pub fn tick(&mut self, clock: &dyn Clock, disk: &dyn FileSystem, made: &MadeFiles) -> Vec<Firing> {
        let now = clock.now_ms();
        let mut firings = Vec::new();
        let ready: Vec<String> = self
            .batches
            .iter()
            .filter(|(_, b)| {
                now.saturating_sub(b.last_ms) >= QUIET_MS || now.saturating_sub(b.first_ms) >= LONGEST_BATCH_MS
            })
            .map(|(id, _)| id.clone())
            .collect();
        for flow_id in ready {
            if let Some(batch) = self.batches.remove(&flow_id) {
                firings.push(Firing { flow_id, trigger: batch.trigger, daily: None });
            }
        }

        // A clock set back must not stop the polls.
        let poll = self.last_poll_ms.is_none_or(|last| now < last || now - last >= FOLDER_POLL_MS);
        if poll {
            self.last_poll_ms = Some(now);
        }
        for watched in &mut self.flows {
            match &mut watched.when {
                // A folder just turned on is seen at once: what comes next is new.
                When::Folder { path, watch } if poll || watch.known.is_none() => {
                    // A folder that cannot be read now, such as a disk that is
                    // not there, is as it was.
                    let Ok(found) = disk.pdfs(path) else { continue };
                    let files = watch.poll(found, made);
                    if !files.is_empty() {
                        let files = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
                        firings.push(Firing {
                            flow_id: watched.flow_id.clone(),
                            trigger: RunTrigger { kind: "folder".into(), files, ..RunTrigger::default() },
                            daily: None,
                        });
                    }
                }
                When::Daily { at, mark } => {
                    if let Some(new) = daily_due(at, mark.as_ref(), &clock.local(now), &clock.local(watched.enabled_at_ms)) {
                        let changed = mark.as_ref().is_some_and(|mark| mark.at != *at);
                        *mark = Some(new.clone());
                        firings.push(Firing {
                            flow_id: watched.flow_id.clone(),
                            // Without a kind: only the mark is to be written.
                            trigger: RunTrigger {
                                kind: if changed { String::new() } else { "daily".into() },
                                ..RunTrigger::default()
                            },
                            daily: Some(new),
                        });
                    }
                }
                _ => {}
            }
        }
        firings
    }
}

/// The last time of the day that passed, if it was not done yet. A time that
/// was missed counts once, however many days ago; one from before the flow was
/// turned on does not. A new time starts counting from now.
fn daily_due(at: &str, mark: Option<&DailyMark>, now: &LocalTime, enabled: &LocalTime) -> Option<DailyMark> {
    let date = if now.time.as_str() >= at { now.date.clone() } else { day_before(&now.date)? };
    let last = LocalTime { date, time: at.to_string() };
    let done = format!("{} {}", last.date, last.time);
    match mark {
        Some(mark) if mark.at == at && mark.done >= done => return None,
        None if last <= *enabled => return None,
        _ => {}
    }
    Some(DailyMark { at: at.to_string(), done })
}

/// The day before `YYYY-MM-DD`.
fn day_before(date: &str) -> Option<String> {
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let (year, month, day) = match (month, day) {
        (1, 1) => (year.checked_sub(1)?, 12, 31),
        (_, 1) => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            let last = match month - 1 {
                2 if leap => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            (year, month - 1, last)
        }
        _ => (year, month, day.checked_sub(1)?),
    };
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Whether a chosen tool is the one of a job. Extracting pages is told as a
/// split that makes a single file.
fn is_tool(chosen: &str, tool: &str, outputs: usize) -> bool {
    chosen == tool || (chosen == "extract_pages" && tool == "split" && outputs <= 1)
}

/// The `files` whose name has `needle`. A result also counts by the name of
/// what it was made from, which is known when each file made one; and a job
/// that made one thing out of many counts whole.
fn named(files: &[String], inputs: &[String], needle: &str) -> Vec<String> {
    let has = |path: &String| {
        Path::new(path).file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(needle))
    };
    let paired = files.len() == inputs.len();
    let found: Vec<String> = files
        .iter()
        .enumerate()
        .filter(|(i, file)| has(file) || (paired && has(&inputs[*i])))
        .map(|(_, file)| file.clone())
        .collect();
    if found.is_empty() && !paired && inputs.iter().any(has) {
        return files.to_vec();
    }
    found
}

/// One watched folder.
#[derive(Default)]
struct FolderWatch {
    /// `None` until the folder was seen once: what is there then is not new.
    known: Option<HashSet<PathBuf>>,
    arriving: HashMap<PathBuf, Stamp>,
    ready: Vec<PathBuf>,
    waited: u32,
}

impl FolderWatch {
    /// The new files to take now: each with the same size in two polls, and
    /// all together when nothing else is still arriving.
    fn poll(&mut self, found: Vec<(PathBuf, Stamp)>, made: &MadeFiles) -> Vec<PathBuf> {
        let present: HashSet<PathBuf> = found.iter().map(|(path, _)| path.clone()).collect();
        let Some(known) = &mut self.known else {
            self.known = Some(present);
            return Vec::new();
        };
        known.retain(|path| present.contains(path));
        self.arriving.retain(|path, _| present.contains(path));
        self.ready.retain(|path| present.contains(path));
        for (path, stamp) in found {
            if known.contains(&path) {
                continue;
            }
            if made.contains(&path, stamp) {
                self.arriving.remove(&path);
                known.insert(path);
                continue;
            }
            // Browsers keep an empty file in the place of a download.
            let stable = stamp.len > 0 && self.arriving.get(&path) == Some(&stamp);
            if stable {
                self.arriving.remove(&path);
                known.insert(path.clone());
                self.ready.push(path);
            } else {
                self.arriving.insert(path, stamp);
            }
        }
        if self.ready.is_empty() {
            self.waited = 0;
            return Vec::new();
        }
        self.waited += 1;
        let more = self.arriving.values().any(|stamp| stamp.len > 0);
        if more && self.waited < LONGEST_WAIT_POLLS {
            return Vec::new();
        }
        self.waited = 0;
        let take = self.ready.len().min(MAX_ITEMS_PER_STEP);
        self.ready.drain(..take).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_cli::flows::parse_flow;
    use std::io;
    use std::sync::Mutex;

    /// Minutes since 2026-12-22 00:00, in milliseconds, are its Unix time.
    struct FakeClock(Mutex<u64>);

    const DAY: u64 = 86_400_000;
    const MINUTE: u64 = 60_000;

    impl FakeClock {
        fn at(day: u64, time: &str) -> Self {
            let clock = Self(Mutex::new(0));
            clock.set(day, time);
            clock
        }
        fn set(&self, day: u64, time: &str) {
            *self.0.lock().unwrap() = ms(day, time);
        }
        fn advance(&self, ms: u64) {
            *self.0.lock().unwrap() += ms;
        }
    }

    fn ms(day: u64, time: &str) -> u64 {
        let (hour, minute) = time.split_once(':').unwrap();
        day * DAY + (hour.parse::<u64>().unwrap() * 60 + minute.parse::<u64>().unwrap()) * MINUTE
    }

    impl Clock for FakeClock {
        fn now_ms(&self) -> u64 {
            *self.0.lock().unwrap()
        }
        fn local(&self, at_ms: u64) -> LocalTime {
            let minutes = at_ms % DAY / MINUTE;
            LocalTime {
                date: format!("2026-12-{:02}", at_ms / DAY),
                time: format!("{:02}:{:02}", minutes / 60, minutes % 60),
            }
        }
    }

    /// A folder as a list of names and sizes; `None` when it cannot be read.
    #[derive(Default)]
    struct FakeDisk(Mutex<Option<Vec<(&'static str, u64)>>>);

    impl FakeDisk {
        fn set(&self, files: &[(&'static str, u64)]) {
            *self.0.lock().unwrap() = Some(files.to_vec());
        }
    }

    impl FileSystem for FakeDisk {
        fn pdfs(&self, dir: &Path) -> io::Result<Vec<(PathBuf, Stamp)>> {
            let files = self.0.lock().unwrap();
            let files = files.as_ref().ok_or(io::ErrorKind::NotFound)?;
            Ok(files.iter().map(|(name, len)| (dir.join(name), stamp(*len))).collect())
        }
    }

    fn stamp(len: u64) -> Stamp {
        Stamp { len, modified: None }
    }

    fn flow(id: &str, trigger: Value) -> Flow {
        let json = serde_json::json!({
            "name": id,
            "nodes": [
                { "id": "t", "kind": trigger["kind"], "params": trigger["params"] },
                { "id": "n", "kind": "output.notify", "params": { "message": "oi" } }
            ],
            "edges": [{ "from": "t", "to": "n" }]
        });
        let mut flow = parse_flow(&json.to_string()).unwrap();
        flow.id = id.into();
        flow.enabled = true;
        flow
    }

    fn on_event(id: &str, tools: &[&str], outcome: &str, name: &str) -> Flow {
        let params = serde_json::json!({ "tools": tools, "outcome": outcome, "nameContains": name });
        flow(id, serde_json::json!({ "kind": "trigger.event", "params": params }))
    }

    fn job(origin: JobOrigin, tool: &str, phase: JobPhase, inputs: &[&str], outputs: &[&str], message: Option<&str>) -> LivePayload {
        let paths = |list: &[&str]| list.iter().map(|name| format!("/docs/{name}")).collect();
        LivePayload::Job {
            origin,
            tool: tool.into(),
            phase,
            inputs: paths(inputs),
            outputs: paths(outputs),
            done: 0,
            total: 0,
            message: message.map(Into::into),
        }
    }

    fn done(tool: &str, outputs: &[&str]) -> LivePayload {
        job(JobOrigin::Cli, tool, JobPhase::Done, &[], outputs, None)
    }

    fn names(firing: &Firing) -> Vec<&str> {
        firing.trigger.files.iter().map(|f| f.rsplit(['/', '\\']).next().unwrap()).collect()
    }

    struct Bench {
        triggers: Triggers,
        made: MadeFiles,
        clock: FakeClock,
        disk: FakeDisk,
    }

    impl Bench {
        fn new(flows: &[Flow]) -> Self {
            let mut triggers = Triggers::default();
            triggers.set_flows(flows, |_| FlowState::default());
            Self { triggers, made: MadeFiles::default(), clock: FakeClock::at(22, "10:00"), disk: FakeDisk::default() }
        }
        fn job(&mut self, run: &str, job: LivePayload) {
            self.triggers.on_job(run, &job, &self.made, self.clock.now_ms());
        }
        fn after(&mut self, ms: u64) -> Vec<Firing> {
            self.clock.advance(ms);
            self.triggers.tick(&self.clock, &self.disk, &self.made)
        }
        /// One look at the folder with these files in it.
        fn look(&mut self, files: &[(&'static str, u64)]) -> Vec<String> {
            self.disk.set(files);
            self.after(FOLDER_POLL_MS).iter().flat_map(|f| names(f).into_iter().map(String::from).collect::<Vec<_>>()).collect()
        }
    }

    #[test]
    fn a_storm_of_events_fires_once_with_every_file() {
        let mut bench = Bench::new(&[on_event("f", &["convert"], "done", "")]);
        // One command with progress, told twice, and 50 more in a loop.
        for phase in [JobPhase::Started, JobPhase::Progress, JobPhase::Done, JobPhase::Done] {
            bench.job("batch", job(JobOrigin::Cli, "convert", phase, &["a.pdf"], &["a.md", "b.md"], None));
        }
        for i in 0..50 {
            bench.job(&format!("r{i}"), done("convert", &[&format!("n{i}.md")]));
            assert_eq!(bench.after(500), []);
        }
        let fired = bench.after(QUIET_MS);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].trigger.files.len(), 52);
        assert_eq!(fired[0].trigger.tool.as_deref(), Some("convert"));
        assert_eq!(bench.after(LONGEST_BATCH_MS), []);
        bench.job("batch", done("convert", &["a.md"]));
        assert_eq!(bench.after(QUIET_MS), [], "the same job fired again");
    }

    #[test]
    fn a_storm_that_does_not_end_still_fires() {
        let mut bench = Bench::new(&[on_event("f", &[], "done", "")]);
        let mut fired = 0;
        for i in 0..60 {
            bench.job(&format!("r{i}"), done("merge", &[&format!("{i}.pdf")]));
            fired += bench.after(1_000).len();
        }
        assert_eq!(fired, 2);
    }

    #[test]
    fn work_of_flows_fires_nothing() {
        let mut bench = Bench::new(&[on_event("f", &[], "done", "")]);
        bench.job("a", job(JobOrigin::Automation, "merge", JobPhase::Done, &[], &["made.pdf"], None));
        // The same file told again by a job that does not say where it came from.
        bench.job("b", done("number", &["made.pdf"]));
        bench.job("c", done("number", &["made.pdf", "mine.pdf"]));
        let fired = bench.after(QUIET_MS);
        assert_eq!(names(&fired[0]), ["mine.pdf"]);
    }

    #[test]
    fn events_match_by_tool_outcome_and_name() {
        let mut bench = Bench::new(&[
            on_event("extract", &["extract_pages"], "done", ""),
            on_event("failed", &[], "failed", ""),
            on_event("named", &["convert", "merge"], "done", "Fatura"),
        ]);
        let fired = |bench: &mut Bench| -> Vec<(String, Vec<String>)> {
            let mut fired: Vec<_> = bench
                .after(QUIET_MS)
                .iter()
                .map(|f| (f.flow_id.clone(), names(f).into_iter().map(String::from).collect()))
                .collect();
            fired.sort();
            fired
        };
        let one = |id: &str, files: &[&str]| (id.to_string(), files.iter().map(|f| f.to_string()).collect::<Vec<_>>());

        bench.job("1", done("split", &["p1.pdf"]));
        assert_eq!(fired(&mut bench), [one("extract", &["p1.pdf"])]);
        bench.job("2", done("split", &["p1.pdf", "p2.pdf"]));
        assert_eq!(fired(&mut bench), []);

        // Only the note made from the invoice; a merge counts whole.
        let inputs = ["fatura1.pdf", "artigo.pdf"];
        bench.job("3", job(JobOrigin::App, "convert", JobPhase::Done, &inputs, &["x.md", "y.md"], None));
        assert_eq!(fired(&mut bench), [one("named", &["x.md"])]);
        bench.job("4", job(JobOrigin::Chat, "merge", JobPhase::Done, &inputs, &["tudo.pdf"], None));
        assert_eq!(fired(&mut bench), [one("named", &["tudo.pdf"])]);

        // A batch with one failure starts both kinds; a cancelled job, none.
        bench.job("5", job(JobOrigin::App, "convert", JobPhase::Failed, &["ruim.pdf"], &["fatura.md"], Some("1 of 2")));
        assert_eq!(fired(&mut bench), [one("failed", &["ruim.pdf"]), one("named", &["fatura.md"])]);
        bench.job("6", job(JobOrigin::App, "merge", JobPhase::Failed, &["fatura.pdf"], &[], Some("cancelled")));
        assert_eq!(fired(&mut bench), []);
    }

    fn watching(id: &str) -> Flow {
        flow(id, serde_json::json!({ "kind": "trigger.folder", "params": { "path": "/inbox" } }))
    }

    #[test]
    fn a_folder_gives_new_whole_files_once_and_together() {
        let mut bench = Bench::new(&[watching("f")]);
        assert!(bench.look(&[("old.pdf", 5)]).is_empty());
        assert!(bench.look(&[("old.pdf", 5), ("a.pdf", 0)]).is_empty());
        assert!(bench.look(&[("old.pdf", 5), ("a.pdf", 0)]).is_empty(), "an empty file was taken");
        assert!(bench.look(&[("old.pdf", 5), ("a.pdf", 3)]).is_empty());
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 7)]).is_empty(), "it was still growing");
        // `a` is whole but `b` is arriving: they are one batch.
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 7), ("b.pdf", 1)]).is_empty());
        assert_eq!(bench.look(&[("old.pdf", 9), ("a.pdf", 7), ("b.pdf", 1)]), ["a.pdf", "b.pdf"]);
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 8), ("b.pdf", 1)]).is_empty());

        // Between polls nothing is looked at.
        assert!(bench.triggers.last_poll_ms.is_some());
        bench.disk.set(&[]);
        assert_eq!(bench.after(FOLDER_POLL_MS - 1), []);

        // A folder that cannot be read for a while brings nothing back as new.
        *bench.disk.0.lock().unwrap() = None;
        assert_eq!(bench.after(FOLDER_POLL_MS), []);
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 8)]).is_empty());
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 8)]).is_empty());

        // Deleted and downloaded again is new.
        assert!(bench.look(&[("old.pdf", 9)]).is_empty());
        assert!(bench.look(&[("old.pdf", 9), ("a.pdf", 8)]).is_empty());
        assert_eq!(bench.look(&[("old.pdf", 9), ("a.pdf", 8)]), ["a.pdf"]);
    }

    #[test]
    fn a_slow_download_does_not_hold_the_others_for_ever() {
        let mut bench = Bench::new(&[watching("f")]);
        bench.look(&[]);
        let mut polls = 0;
        loop {
            polls += 1;
            if bench.look(&[("a.pdf", 7), ("slow.pdf", polls)]) == ["a.pdf"] {
                break;
            }
            assert!(polls < 20);
        }
        assert_eq!(polls, 1 + u64::from(LONGEST_WAIT_POLLS));
    }

    #[test]
    fn a_folder_ignores_what_folio_made_there() {
        let mut bench = Bench::new(&[watching("f")]);
        bench.look(&[]);
        bench.made.record_as(Path::new("/inbox/out.pdf"), Some(stamp(4)), false);
        assert!(bench.look(&[("out.pdf", 4)]).is_empty());
        assert!(bench.look(&[("out.pdf", 4)]).is_empty());
        // The user put another file under that name.
        assert!(bench.look(&[]).is_empty());
        assert!(bench.look(&[("out.pdf", 6)]).is_empty());
        assert_eq!(bench.look(&[("out.pdf", 6)]), ["out.pdf"]);
    }

    #[test]
    fn turning_a_folder_off_and_on_forgets_what_arrived_meanwhile() {
        let flows = [watching("f")];
        let mut bench = Bench::new(&flows);
        bench.look(&[]);
        // Read again without a change: what is known stays.
        bench.triggers.set_flows(&flows, |_| FlowState::default());
        bench.look(&[("a.pdf", 1)]);
        assert_eq!(bench.look(&[("a.pdf", 1)]), ["a.pdf"]);
        bench.triggers.set_flows(&flows, |_| FlowState { enabled_at_ms: 7, ..FlowState::default() });
        assert!(bench.look(&[("a.pdf", 1), ("b.pdf", 1)]).is_empty());
        assert!(bench.look(&[("a.pdf", 1), ("b.pdf", 1)]).is_empty());
    }

    fn daily(at: &str) -> Flow {
        flow("d", serde_json::json!({ "kind": "trigger.daily", "params": { "at": at } }))
    }

    #[test]
    fn a_daily_flow_runs_once_a_day_and_once_for_all_it_missed() {
        let mut bench = Bench::new(&[]);
        let enabled = |mark: Option<DailyMark>| {
            move |_: &str| FlowState { enabled_at_ms: ms(22, "10:00"), daily: mark.clone(), ..FlowState::default() }
        };
        let fired = |bench: &mut Bench, day: u64, time: &str| -> Option<DailyMark> {
            bench.clock.set(day, time);
            let mut fired = bench.after(0);
            assert!(fired.len() < 2);
            fired.pop().map(|f| {
                assert_eq!(f.trigger.kind, "daily");
                f.daily.unwrap()
            })
        };
        bench.triggers.set_flows(&[daily("09:00")], enabled(None));
        // Turned on at ten: today's nine o'clock was not missed.
        assert_eq!(fired(&mut bench, 22, "10:00"), None);
        assert_eq!(fired(&mut bench, 23, "08:59"), None);
        let mark = fired(&mut bench, 23, "09:00").unwrap();
        assert_eq!(mark.done, "2026-12-23 09:00");
        assert_eq!(fired(&mut bench, 23, "09:01"), None);

        // Closed for days, open at eight: once now, and again at nine.
        let mut bench = Bench::new(&[]);
        bench.triggers.set_flows(&[daily("09:00")], enabled(Some(mark)));
        assert_eq!(fired(&mut bench, 27, "08:00").unwrap().done, "2026-12-26 09:00");
        assert_eq!(fired(&mut bench, 27, "08:01"), None);
        let mark = fired(&mut bench, 27, "09:30").unwrap();
        // The clock going back does not run it twice.
        assert_eq!(fired(&mut bench, 27, "08:50"), None);
        assert_eq!(fired(&mut bench, 27, "09:10"), None);

        // Another time counts from now on: only its mark is written.
        bench.triggers.set_flows(&[daily("07:00")], enabled(Some(mark)));
        bench.clock.set(27, "09:40");
        let changed = bench.after(0);
        assert_eq!((changed.len(), changed[0].trigger.kind.as_str()), (1, ""));
        assert_eq!(fired(&mut bench, 27, "09:41"), None);
        assert_eq!(fired(&mut bench, 28, "07:00").unwrap().done, "2026-12-28 07:00");
    }

    #[test]
    fn the_day_before_crosses_months_and_years() {
        for (day, before) in [
            ("2026-12-22", "2026-12-21"),
            ("2026-01-01", "2025-12-31"),
            ("2028-03-01", "2028-02-29"),
            ("2026-03-01", "2026-02-28"),
            ("2026-05-01", "2026-04-30"),
        ] {
            assert_eq!(day_before(day).as_deref(), Some(before));
        }
    }
}
