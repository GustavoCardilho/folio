//! The work of each step, on Folio's own tools and the user's agents.
//!
//! Errors are `code` or `code: detail`, so that the UI can word them. PDF
//! steps write into the run's folder; what the user keeps goes to its place
//! through [`deliver`], which never replaces a file.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use folio_cli::flows::{RunTrigger, StepAnswer};
use folio_cli::live::{JobOrigin, LiveFile, LivePayload};
use folio_cli::note_safety::clean_note_title;
use folio_cli::note_writer::{create_unique_note, render_note, safe_note_stem};
use folio_cli::{convert_file, ConvertOptions, ConvertStatus};
use folio_flow::{
    parse_node_choices, sanitize_relative_subfolder, Flow, Item, ItemKind, ItemMeta, PasswordKind,
    StepContext, StepError, StepOutput, StepRunner, MAIN_OUTPUT, UNKNOWN_OUTPUT,
};
use folio_pdf::{
    Color, Layer, NumberPosition, Numbering, PageRange, PdfProblem, PdfView, SplitPlan, ToolError,
    Turn, Watermark, WatermarkContent, WatermarkPosition,
};
use serde_json::Value;

use crate::agent::{
    AgentId, AgentManager, AgentState, AutomationRunRequest, TriggerContext, TurnCancel,
};
use crate::flows::ai::{ask_prompt, decide_prompt, read_choice};
use crate::flows::files::{deliver, expand_home, MadeFiles};
use crate::flows::HostEvent;
use crate::live::is_existing_document;
use crate::merger::MergeError;
use crate::pdf_tools::PdfToolError;

const CANCEL_POLL: Duration = Duration::from_millis(50);

/// What steps need from the app; the same for every run.
pub struct Tools {
    pub agent: Arc<AgentManager>,
    pub rt: tokio::runtime::Handle,
    /// Where agents' jobs are told; the app's live folder.
    pub live_dir: Option<PathBuf>,
    pub made: Arc<MadeFiles>,
    pub default_agent: Mutex<Option<AgentId>>,
}

/// Runs the steps of one run.
pub struct RunSteps {
    tools: Arc<Tools>,
    trigger: RunTrigger,
    test: bool,
    reads_text: bool,
    emit: Box<dyn Fn(HostEvent) + Send + Sync>,
    seq: AtomicUsize,
    state: Mutex<RunState>,
}

#[derive(Default)]
struct RunState {
    /// Files put in place by the steps themselves.
    saved: Vec<String>,
    /// Where each file of the run folder was saved.
    places: HashMap<String, String>,
    answers: BTreeMap<String, StepAnswer>,
    protect: Protect,
}

/// `pdf.protect` on a PDF that already has a password needs two, and the
/// engine hands over one at a time.
#[derive(Default)]
struct Protect {
    new: Option<String>,
    current: Option<String>,
    /// The file whose current password was asked for.
    asked_for: Option<String>,
}

fn failed(code: &str, detail: impl std::fmt::Display) -> StepError {
    StepError::Failed(format!("{code}: {detail}"))
}

fn ai_failed(code: &str, detail: impl std::fmt::Display) -> StepError {
    StepError::Ai(format!("{code}: {detail}"))
}

fn write_failed(err: impl std::fmt::Display) -> StepError {
    StepError::FileAccess(format!("write_failed: {err}"))
}

fn tool_failed(err: ToolError) -> StepError {
    match err {
        ToolError::Encrypted(path) | ToolError::Restricted(path) | ToolError::AlreadyProtected(path) => {
            StepError::NeedsPassword {
                kind: PasswordKind::Unlock,
                file: Some(path.to_string_lossy().into_owned()),
            }
        }
        ToolError::WrongPassword(_) => StepError::WrongPassword,
        ToolError::Cancelled => StepError::Cancelled,
        ToolError::Missing(path) => StepError::FileAccess(format!("missing: {}", path.display())),
        ToolError::WriteFailed { .. } => write_failed(err),
        err => {
            let detail = err.to_string();
            failed(PdfToolError::from(err).code, detail)
        }
    }
}

/// Runs `work` with a flag that follows the cancelling of the run.
fn cancellable<T>(ctx: &StepContext<'_>, work: impl FnOnce(&AtomicBool) -> T) -> T {
    let flag = AtomicBool::new(ctx.cancel.is_cancelled());
    let (done, ended) = mpsc::channel::<()>();
    let (flag, token) = (&flag, ctx.cancel);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while ended.recv_timeout(CANCEL_POLL) == Err(mpsc::RecvTimeoutError::Timeout) {
                flag.store(token.is_cancelled(), Ordering::Relaxed);
            }
        });
        // Dropped also if `work` panics, or the scope would wait for ever.
        let _done = done;
        work(flag)
    })
}

fn text<'a>(ctx: &'a StepContext<'_>, name: &str) -> &'a str {
    ctx.params.get(name).and_then(Value::as_str).unwrap_or("").trim()
}

fn number(ctx: &StepContext<'_>, name: &str) -> f32 {
    ctx.params.get(name).and_then(Value::as_f64).unwrap_or(0.0) as f32
}

fn whole(ctx: &StepContext<'_>, name: &str) -> Option<u32> {
    let value = ctx.params.get(name)?;
    let number = value.as_u64().or_else(|| value.as_f64().map(|n| n as u64))?;
    u32::try_from(number).ok()
}

fn yes(ctx: &StepContext<'_>, name: &str) -> bool {
    ctx.params.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn color(ctx: &StepContext<'_>) -> Result<Color, StepError> {
    let raw = text(ctx, "color");
    Color::from_hex(raw).ok_or_else(|| failed("invalid_options", raw))
}

/// The PDF of an item, or why there is none.
fn pdf_of(item: &Item) -> Result<&Path, StepError> {
    item.file_path()
        .filter(|path| item.kind == ItemKind::Pdf && folio_cli::inputs::is_pdf(path))
        .ok_or_else(|| failed("not_a_pdf", item.display_name()))
}

fn pages_of(path: &Path, password: Option<&str>) -> Result<u32, StepError> {
    let summary = folio_pdf::inspect_with(path, password);
    match (summary.pages, summary.problem) {
        (Some(pages), None) => Ok(pages),
        (_, Some(PdfProblem::Encrypted)) => Err(tool_failed(ToolError::Encrypted(path.into()))),
        (_, Some(PdfProblem::WrongPassword)) => Err(StepError::WrongPassword),
        (_, Some(PdfProblem::Missing)) => Err(tool_failed(ToolError::Missing(path.into()))),
        (_, Some(PdfProblem::Unreadable(detail))) => Err(failed("unreadable", detail)),
        (None, None) => Err(failed("unreadable", path.display())),
    }
}

fn ranges(raw: &str, pages: u32) -> Result<Option<Vec<PageRange>>, StepError> {
    if raw.is_empty() {
        return Ok(None);
    }
    folio_pdf::parse_ranges(raw, pages).map(Some).map_err(|err| tool_failed(err.into()))
}

fn pdf_text(path: &Path, password: Option<&str>, pages: &str) -> Result<String, StepError> {
    let view = PdfView::open(path, password).map_err(tool_failed)?;
    let wanted: Vec<u32> = match ranges(pages, view.page_count())? {
        Some(ranges) => ranges.iter().flat_map(|r| r.start..=r.end).collect(),
        None => (1..=view.page_count()).collect(),
    };
    let mut out = Vec::with_capacity(wanted.len());
    for page in wanted {
        let lines = view.text(page).map_err(tool_failed)?;
        out.push(lines.into_iter().map(|line| line.text).collect::<Vec<_>>().join("\n"));
    }
    Ok(out.join("\n\n"))
}

fn one_file(path: PathBuf, item: &Item) -> StepOutput {
    let file = path.to_string_lossy().into_owned();
    let kind = if folio_cli::inputs::is_pdf(&path) { ItemKind::Pdf } else { ItemKind::Note };
    StepOutput::main(vec![Item { file: Some(file), kind, text: None, source: item.source.clone() }])
}

/// A text about `item`: it keeps the item's file name for `{{file.name}}`.
fn one_text(text: String, item: &Item) -> Item {
    Item { file: item.file.clone(), kind: ItemKind::Text, text: Some(text), source: item.source.clone() }
}

impl RunSteps {
    pub fn new(
        tools: Arc<Tools>,
        flow: &Flow,
        trigger: RunTrigger,
        test: bool,
        emit: impl Fn(HostEvent) + Send + Sync + 'static,
    ) -> Self {
        let reads_text = flow
            .nodes
            .iter()
            .any(|n| n.kind == "logic.if" && n.params.get("field").and_then(Value::as_str) == Some("text"));
        Self {
            tools,
            trigger,
            test,
            reads_text,
            emit: Box::new(emit),
            seq: AtomicUsize::new(0),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, RunState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the engine saved by itself, so that later steps can point at it.
    pub fn note_saved(&self, saved: &BTreeMap<String, String>) {
        for place in saved.values() {
            self.tools.made.record(Path::new(place), true);
        }
        self.state().places.extend(saved.clone());
    }

    /// Files the steps saved, where files of the run folder went, and the AI answers.
    pub fn results(&self) -> (Vec<String>, HashMap<String, String>, BTreeMap<String, StepAnswer>) {
        let state = self.state();
        (state.saved.clone(), state.places.clone(), state.answers.clone())
    }

    /// A new folder in the run's folder, so that files keep their names.
    fn folder(&self, ctx: &StepContext<'_>) -> Result<PathBuf, StepError> {
        let number = self.seq.fetch_add(1, Ordering::Relaxed);
        let dir = ctx.run_dir.join(format!("{}-{number}", ctx.node.id));
        fs::create_dir_all(&dir).map_err(write_failed)?;
        Ok(dir)
    }

    /// Notes a file put in its final place.
    fn keep(&self, path: &Path) {
        self.tools.made.record(path, true);
        self.state().saved.push(path.to_string_lossy().into_owned());
    }

    fn place(&self, ctx: &StepContext<'_>, src: &Path, folder: &Path, name: Option<&str>) -> Result<PathBuf, StepError> {
        let place = deliver(src, folder, name, ctx.run_dir).map_err(write_failed)?;
        self.keep(&place);
        self.state()
            .places
            .insert(src.to_string_lossy().into_owned(), place.to_string_lossy().into_owned());
        Ok(place)
    }

    /// The folder a saving step points at. A test never leaves its own folder.
    fn target(&self, ctx: &StepContext<'_>) -> PathBuf {
        let chosen = expand_home(text(ctx, "folder"));
        let base = if self.test || chosen.as_os_str().is_empty() {
            ctx.output_folder.to_path_buf()
        } else if chosen.is_absolute() {
            chosen
        } else {
            match sanitize_relative_subfolder(&chosen.to_string_lossy()) {
                Some(inside) => ctx.output_folder.join(inside),
                None => ctx.output_folder.to_path_buf(),
            }
        };
        match sanitize_relative_subfolder(text(ctx, "subfolder")) {
            Some(subfolder) => base.join(subfolder),
            None => base,
        }
    }

    fn pdf_step(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let input = pdf_of(item)?;
        let password = ctx.password;
        let dir = self.folder(ctx)?;
        let output = dir.join(input.file_name().unwrap_or_default());
        let kind = ctx.node.kind.as_str();
        match kind {
            "pdf.split" | "pdf.extract_pages" => {
                let pages = pages_of(input, password)?;
                let wanted = || ranges(text(ctx, "ranges"), pages)?.ok_or_else(|| failed("range_empty", ""));
                let plan = match (kind, text(ctx, "mode")) {
                    ("pdf.extract_pages", _) => SplitPlan::Extract(wanted()?),
                    (_, "ranges") => SplitPlan::Ranges(wanted()?),
                    (_, "each_page") => SplitPlan::EachPage,
                    _ => SplitPlan::Every(whole(ctx, "every").unwrap_or(10).max(1)),
                };
                let report = cancellable(ctx, |cancel| {
                    folio_pdf::split(input, password, &plan, &dir, false, |_| {}, cancel)
                })
                .map_err(tool_failed)?;
                let parts = report.parts.into_iter().map(|part| {
                    Item::pdf(part.output.to_string_lossy(), item.source.clone())
                });
                return Ok(StepOutput::main(parts.collect()));
            }
            "pdf.rotate" => {
                let pages = ranges(text(ctx, "pages"), pages_of(input, password)?)?;
                let turn = match text(ctx, "turn") {
                    "half" => Turn::Half,
                    "left" => Turn::Left,
                    _ => Turn::Right,
                };
                cancellable(ctx, |cancel| {
                    folio_pdf::rotate(input, password, pages.as_deref(), turn, &output, false, |_| {}, cancel)
                })
                .map_err(tool_failed)?;
            }
            "pdf.watermark" => {
                let options = watermark(ctx, pages_of(input, password)?)?;
                cancellable(ctx, |cancel| {
                    folio_pdf::watermark(input, password, &options, &output, false, |_| {}, cancel)
                })
                .map_err(tool_failed)?;
            }
            "pdf.number_pages" => {
                let options = numbering(ctx, pages_of(input, password)?)?;
                cancellable(ctx, |cancel| {
                    folio_pdf::number_pages(input, password, &options, &output, false, |_| {}, cancel)
                })
                .map_err(tool_failed)?;
            }
            "pdf.protect" => self.protect(ctx, input, &output)?,
            _ => {
                let unlocked = cancellable(ctx, |cancel| folio_pdf::unlock(input, password, &output, false, cancel));
                match unlocked {
                    // Nothing to remove: it goes on as it is.
                    Err(ToolError::NotEncrypted(_)) => {
                        fs::copy(input, &output).map_err(write_failed)?;
                    }
                    done => {
                        done.map_err(tool_failed)?;
                    }
                }
            }
        }
        Ok(one_file(output, item))
    }

    fn protect(&self, ctx: &StepContext<'_>, input: &Path, output: &Path) -> Result<(), StepError> {
        let file = input.to_string_lossy().into_owned();
        let (new, current) = {
            let mut state = self.state();
            let protect = &mut state.protect;
            let given = ctx.password.map(ToOwned::to_owned);
            if protect.asked_for.take().as_deref() == Some(file.as_str()) {
                protect.current = given;
            } else {
                protect.new = given;
            }
            (protect.new.clone(), protect.current.clone())
        };
        let new = new.ok_or(StepError::NeedsPassword { kind: PasswordKind::Protect, file: Some(file.clone()) })?;
        let result = cancellable(ctx, |cancel| {
            folio_pdf::protect(input, current.as_deref(), &new, output, false, cancel)
        });
        result.map(drop).map_err(|err| {
            let err = match err {
                // A current password from another file, or a wrong one: ask for this file's.
                ToolError::WrongPassword(path) => ToolError::AlreadyProtected(path),
                err => err,
            };
            let err = tool_failed(err);
            if matches!(err, StepError::NeedsPassword { .. }) {
                self.state().protect.asked_for = Some(file);
            }
            err
        })
    }

    fn merge(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
        let inputs = items
            .iter()
            .map(|item| pdf_of(item).map(Path::to_path_buf))
            .collect::<Result<Vec<_>, _>>()?;
        let name = folio_flow::sanitize_filename(text(ctx, "filename"));
        let name = if folio_cli::inputs::is_pdf(Path::new(&name)) { name } else { format!("{name}.pdf") };
        let output = self.folder(ctx)?.join(name);
        cancellable(ctx, |cancel| folio_pdf::merge(&inputs, &output, false, |_| {}, cancel)).map_err(|err| {
            let detail = err.to_string();
            match err {
                folio_pdf::MergeError::Cancelled => StepError::Cancelled,
                folio_pdf::MergeError::Missing(_) => StepError::FileAccess(format!("missing: {detail}")),
                folio_pdf::MergeError::WriteFailed { .. } => write_failed(detail),
                err => failed(MergeError::from(err).code, detail),
            }
        })?;
        Ok(one_file(output, &items[0]))
    }

    /// Converts into `folder`; the note, and whether it is a new one.
    fn note_from(&self, input: &Path, folder: &Path, figures: bool, alignment: bool) -> Result<(PathBuf, bool), StepError> {
        if folio_pdf::inspect(input).problem == Some(PdfProblem::Encrypted) {
            // As in the converter: the user unlocks it first.
            return Err(failed("encrypted", input.display()));
        }
        let options = ConvertOptions {
            vault: folder.to_path_buf(),
            folder: String::new(),
            keep_alignment: alignment,
            no_images: !figures,
            overwrite: false,
            crossref: false,
        };
        let report = convert_file(input, &options).map_err(|err| failed("convert_failed", format!("{err:#}")))?;
        Ok((report.note, report.status == ConvertStatus::Written))
    }

    fn convert(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let input = pdf_of(item)?;
        let last = !ctx.flow.edges.iter().any(|e| e.from == ctx.node.id && e.output == MAIN_OUTPUT);
        // A note the user keeps is converted in place: its figures live beside it.
        let kept = last || ctx.node.keep;
        let folder = if kept { ctx.output_folder.to_path_buf() } else { self.folder(ctx)? };
        let (note, new) = self.note_from(input, &folder, yes(ctx, "includeFigures"), yes(ctx, "keepAlignment"))?;
        if kept && new {
            self.keep(&note);
        }
        Ok(one_file(note, item))
    }

    fn save_copy(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let src = item.file_path().ok_or_else(|| failed("no_file", item.display_name()))?;
        let name = Some(text(ctx, "filename")).filter(|name| !name.is_empty());
        let place = self.place(ctx, src, &self.target(ctx), name)?;
        Ok(one_file(place, item))
    }

    fn save_note(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let title = clean_note_title(text(ctx, "title"));
        let stem = safe_note_stem(&title);
        let folder = self.target(ctx);
        let note = match (item.kind, item.file_path()) {
            (ItemKind::Pdf, Some(_)) => {
                Some(self.note_from(pdf_of(item)?, &self.folder(ctx)?, true, false)?.0)
            }
            (ItemKind::Note, Some(path)) => Some(path.to_path_buf()),
            _ => None,
        };
        let place = match note {
            Some(note) => self.place(ctx, &note, &folder, Some(&format!("{stem}.md")))?,
            None => {
                let body = item.text.as_deref().unwrap_or("");
                if body.trim().is_empty() {
                    return Err(failed("empty_text", &title));
                }
                fs::create_dir_all(&folder).map_err(write_failed)?;
                let (path, _) = create_unique_note(&folder, &stem, &render_note(&title, body, "flow"))
                    .map_err(write_failed)?;
                self.keep(&path);
                path
            }
        };
        Ok(one_file(place, item))
    }

    fn open_panel(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let src = item.file_path().ok_or_else(|| failed("no_file", item.display_name()))?;
        let mut place = src.to_path_buf();
        // The run's folder goes away when it ends: only a saved file can stay open.
        if src.starts_with(ctx.run_dir) {
            let saved = self.state().places.get(&*src.to_string_lossy()).map(PathBuf::from);
            place = match saved {
                Some(saved) => saved,
                None => self.place(ctx, src, ctx.output_folder, None)?,
            };
        }
        (self.emit)(HostEvent::OpenPanel {
            run_id: ctx.run_id.to_string(),
            node_id: ctx.node.id.clone(),
            path: place.to_string_lossy().into_owned(),
            page: whole(ctx, "page"),
        });
        Ok(one_file(place, item))
    }

    fn notify(&self, ctx: &StepContext<'_>, items: &[Item]) -> StepOutput {
        (self.emit)(HostEvent::Notify {
            run_id: ctx.run_id.to_string(),
            flow_id: ctx.flow.id.clone(),
            node_id: ctx.node.id.clone(),
            message: text(ctx, "message").to_string(),
            tone: text(ctx, "tone").to_string(),
        });
        StepOutput::main(items.to_vec())
    }

    fn decide(&self, ctx: &StepContext<'_>, item: &Item) -> Result<StepOutput, StepError> {
        let choices = parse_node_choices(ctx.node).unwrap_or_default();
        let items = std::slice::from_ref(item);
        let prompt = decide_prompt(text(ctx, "question"), &choices, items);
        let (reply, _) = self.ask_agent(ctx, prompt, items)?;
        let (port, label) = match read_choice(&reply, &choices) {
            Some(choice) => (choice.id.as_str(), choice.label.as_str()),
            None => (UNKNOWN_OUTPUT, UNKNOWN_OUTPUT),
        };
        Ok(StepOutput::port(port, items.to_vec()).with_response(label))
    }

    fn ask(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
        let prompt = ask_prompt(text(ctx, "instruction"), items);
        let (reply, files) = self.ask_agent(ctx, prompt, items)?;
        let reply = reply.trim().to_string();
        if reply.is_empty() && files.is_empty() {
            return Err(ai_failed("empty_answer", ctx.node.id.as_str()));
        }
        let mut out = Vec::new();
        if !reply.is_empty() {
            out.push(one_text(reply.clone(), &items[0]));
        }
        for file in files {
            out.extend(one_file(file, &items[0]).ports.into_values().flatten());
        }
        Ok(StepOutput::main(out).with_response(reply))
    }

    /// One turn of an agent with the chat's limits. Returns its answer and the
    /// files its Folio jobs made.
    fn ask_agent(&self, ctx: &StepContext<'_>, prompt: String, items: &[Item]) -> Result<(String, Vec<PathBuf>), StepError> {
        let mut files: Vec<String> = Vec::new();
        for file in items.iter().filter_map(|item| item.file.clone()) {
            if !files.contains(&file) && Path::new(&file).is_file() {
                files.push(file);
            }
        }
        // Folio's command tells every open live file what it does: this one
        // sees the jobs of this turn, whose origin no one else has now.
        let mut live = self.tools.live_dir.as_deref().and_then(|dir| LiveFile::create_in(dir).ok());
        let cancel = TurnCancel::new();
        let number = self.seq.fetch_add(1, Ordering::Relaxed);
        let result = self.tools.rt.block_on(async {
            let agent = self.agent(text(ctx, "agent")).await?;
            let request = AutomationRunRequest {
                run_id: format!("{}-{number}", ctx.run_id),
                agent,
                instruction: prompt,
                context: TriggerContext {
                    tool: self.trigger.tool.clone(),
                    outcome: self.trigger.outcome.clone(),
                    files,
                    destination: Some(ctx.run_dir.to_string_lossy().into_owned()),
                },
                model: None,
                timeout: None,
            };
            let turn = self.tools.agent.run_automation(request, Some(Arc::clone(&cancel)));
            tokio::pin!(turn);
            loop {
                tokio::select! {
                    result = &mut turn => break result.map(|r| (agent, r)).map_err(|err| {
                        if err.cancelled && ctx.cancel.is_cancelled() {
                            return StepError::Cancelled;
                        }
                        let code = serde_json::to_value(err.code).ok();
                        let code = code.as_ref().and_then(Value::as_str).unwrap_or("failed");
                        ai_failed(if err.timed_out { "timeout" } else { code }, err.detail)
                    }),
                    () = tokio::time::sleep(CANCEL_POLL) => {
                        // Kills the agent and everything it started.
                        if ctx.cancel.is_cancelled() && !cancel.is_cancelled() {
                            cancel.cancel();
                        }
                    }
                }
            }
        });
        let made = live.as_mut().map(made_by_agent).unwrap_or_default();
        for file in &made {
            self.tools.made.record(file, true);
            if !file.starts_with(ctx.run_dir) {
                self.keep(file);
            }
        }
        if ctx.cancel.is_cancelled() {
            return Err(StepError::Cancelled);
        }
        let (agent, answer) = result?;
        if answer.denied {
            return Err(ai_failed("denied", agent.display_name()));
        }
        self.state().answers.insert(
            ctx.node.id.clone(),
            StepAnswer {
                agent: agent.binary_name().to_string(),
                session_id: answer.session_id,
                text: answer.text.clone(),
            },
        );
        Ok((answer.text, made))
    }

    /// The agent a step names, or the user's default, or the first ready one.
    async fn agent(&self, name: &str) -> Result<AgentId, StepError> {
        if let Some(agent) = AgentId::ALL.into_iter().find(|agent| agent.binary_name() == name) {
            return Ok(agent);
        }
        if let Some(agent) = *self.tools.default_agent.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(agent);
        }
        let agents = self.tools.agent.list(false).await;
        agents
            .iter()
            .find(|agent| agent.state == AgentState::Ready)
            .map(|agent| agent.id)
            .ok_or_else(|| ai_failed("no_agent", "no AI agent is ready"))
    }
}

/// Existing documents made by the jobs told in `live` by an agent of a flow.
fn made_by_agent(live: &mut LiveFile) -> Vec<PathBuf> {
    let mut made = Vec::new();
    for event in live.poll_events() {
        let LivePayload::Job { origin: JobOrigin::Automation, inputs, outputs, .. } = event.payload else {
            continue;
        };
        for output in outputs {
            let path = PathBuf::from(&output);
            if !inputs.contains(&output) && !made.contains(&path) && is_existing_document(&output) {
                made.push(path);
            }
        }
    }
    made
}

fn watermark(ctx: &StepContext<'_>, pages: u32) -> Result<Watermark, StepError> {
    let content = if text(ctx, "mode") == "image" {
        WatermarkContent::ImagePath(expand_home(text(ctx, "image")))
    } else {
        WatermarkContent::Text(text(ctx, "text").to_string())
    };
    Ok(Watermark {
        content,
        opacity: number(ctx, "opacity"),
        angle: number(ctx, "angle"),
        size: number(ctx, "size"),
        color: color(ctx)?,
        position: match text(ctx, "position") {
            "top-left" => WatermarkPosition::TopLeft,
            "top-center" => WatermarkPosition::TopCenter,
            "top-right" => WatermarkPosition::TopRight,
            "middle-left" => WatermarkPosition::MiddleLeft,
            "middle-right" => WatermarkPosition::MiddleRight,
            "bottom-left" => WatermarkPosition::BottomLeft,
            "bottom-center" => WatermarkPosition::BottomCenter,
            "bottom-right" => WatermarkPosition::BottomRight,
            "tiled" => WatermarkPosition::Tiled,
            _ => WatermarkPosition::Center,
        },
        layer: if text(ctx, "layer") == "under" { Layer::Under } else { Layer::Over },
        pages: ranges(text(ctx, "pages"), pages)?,
    })
}

fn numbering(ctx: &StepContext<'_>, pages: u32) -> Result<Numbering, StepError> {
    Ok(Numbering {
        position: match text(ctx, "position") {
            "top-left" => NumberPosition::TopLeft,
            "top-center" => NumberPosition::TopCenter,
            "top-right" => NumberPosition::TopRight,
            "bottom-left" => NumberPosition::BottomLeft,
            "bottom-center" => NumberPosition::BottomCenter,
            _ => NumberPosition::BottomRight,
        },
        template: text(ctx, "format").to_string(),
        start_number: whole(ctx, "startAt").unwrap_or(1),
        pages: ranges(text(ctx, "pages"), pages)?,
        size: number(ctx, "size"),
        margin: number(ctx, "margin"),
        color: color(ctx)?,
    })
}

impl StepRunner for RunSteps {
    fn execute(&self, ctx: &StepContext<'_>, items: &[Item]) -> Result<StepOutput, StepError> {
        let Some(item) = items.first() else {
            return Ok(StepOutput::default());
        };
        match ctx.node.kind.as_str() {
            "pdf.convert" => self.convert(ctx, item),
            "pdf.merge" => self.merge(ctx, items),
            "pdf.extract_text" => {
                let text = pdf_text(pdf_of(item)?, ctx.password, text(ctx, "pages"))?;
                Ok(StepOutput::main(vec![one_text(text, item)]))
            }
            kind if kind.starts_with("pdf.") => self.pdf_step(ctx, item),
            "ai.ask" => self.ask(ctx, items),
            "ai.decide" => self.decide(ctx, item),
            "output.save_copy" => self.save_copy(ctx, item),
            "output.save_note" => self.save_note(ctx, item),
            "output.notify" => Ok(self.notify(ctx, items)),
            "output.open_panel" => self.open_panel(ctx, item),
            kind => Err(failed("unknown_step", kind)),
        }
    }

    fn inspect_item(&self, item: &Item) -> Result<ItemMeta, StepError> {
        let mut meta = ItemMeta { text: item.text.clone(), ..ItemMeta::default() };
        let Some(path) = item.file_path() else { return Ok(meta) };
        meta.size_bytes = fs::metadata(path).ok().map(|m| m.len());
        match item.kind {
            ItemKind::Pdf => {
                // A condition cannot stop to ask for a password, and guessing
                // would send the file the wrong way.
                meta.pages = Some(pages_of(path, None).map_err(|err| match err {
                    StepError::NeedsPassword { .. } => failed("encrypted", path.display()),
                    err => err,
                })?);
                if self.reads_text {
                    meta.text = Some(pdf_text(path, None, "")?);
                }
            }
            ItemKind::Note if meta.text.is_none() => meta.text = fs::read_to_string(path).ok(),
            _ => {}
        }
        Ok(meta)
    }
}
