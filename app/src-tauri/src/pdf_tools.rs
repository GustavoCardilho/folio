//! Single-PDF tools for the UI: inspect, split preview, split, protect and
//! unlock. Follows `merger.rs` (one cancellable job at a time, throttled
//! progress, structured errors, and no passwords in logs, errors or events).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use folio_cli::live::{JobOrigin, LiveWriter};
use folio_pdf::{
    PageRange, PdfProblem, PlannedPart, RangeError, SplitPhase, SplitPlan, SplitProgress,
    ToolError,
};
use serde::{Deserialize, Serialize};

use crate::merger::PdfSummary;
use crate::notes;

pub const SPLIT_PROGRESS_EVENT: &str = "split-progress";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Extra structured metadata attached to range/limit/page errors so the UI can
/// render plain Portuguese messages without parsing English error text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfRangeErrorInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<usize>,
}

/// Structured error returned by all PDF viewer and PDF tool Tauri commands.
///
/// Passwords are never stored in any field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfToolError {
    pub code: &'static str,
    pub path: Option<String>,
    pub detail: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub range: Option<Box<PdfRangeErrorInfo>>,
}

impl PdfToolError {
    pub fn simple(code: &'static str) -> Self {
        Self { code, path: None, detail: None, range: None }
    }

    pub fn with_path(code: &'static str, path: impl Into<String>) -> Self {
        Self { path: Some(path.into()), ..Self::simple(code) }
    }

    pub fn with_range(code: &'static str, info: PdfRangeErrorInfo) -> Self {
        Self { range: Some(Box::new(info)), ..Self::simple(code) }
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self { detail: Some(detail.into()), ..Self::simple("internal") }
    }

    pub fn not_found() -> Self {
        Self::simple("not_found")
    }
}

impl From<ToolError> for PdfToolError {
    fn from(err: ToolError) -> Self {
        match err {
            ToolError::Missing(path) => Self::with_path("missing", display(&path)),
            ToolError::Encrypted(path) => Self::with_path("encrypted", display(&path)),
            ToolError::Restricted(path) => Self::with_path("restricted", display(&path)),
            ToolError::WrongPassword(path) => Self::with_path("wrong_password", display(&path)),
            ToolError::NotEncrypted(path) => Self::with_path("not_encrypted", display(&path)),
            ToolError::AlreadyProtected(path) => {
                Self::with_path("already_protected", display(&path))
            }
            ToolError::WeakPassword(detail) => {
                Self { detail: Some(detail), ..Self::simple("weak_password") }
            }
            ToolError::BadRanges(range_err) => Self::from(range_err),
            ToolError::TooManyParts { count, max } => Self::with_range(
                "too_many_parts",
                PdfRangeErrorInfo { count: Some(count), max: Some(max), ..Default::default() },
            ),
            ToolError::Unreadable { path, detail } => Self {
                path: Some(display(&path)),
                detail: Some(detail),
                ..Self::simple("unreadable")
            },
            ToolError::OutputIsInput(path) => Self::with_path("output_is_input", display(&path)),
            ToolError::OutputExists(path) => Self::with_path("output_exists", display(&path)),
            ToolError::WriteFailed { path, detail } => Self {
                path: Some(display(&path)),
                detail: Some(detail),
                ..Self::simple("write_failed")
            },
            ToolError::PageOutOfRange { page, pages } => Self::with_range(
                "page_out_of_range",
                PdfRangeErrorInfo { page: Some(page), pages: Some(pages), ..Default::default() },
            ),
            ToolError::UnsupportedText { chars } => {
                Self { detail: Some(chars), ..Self::simple("unsupported_text") }
            }
            ToolError::InvalidImage(detail) => {
                Self { detail: Some(detail), ..Self::simple("invalid_image") }
            }
            ToolError::InvalidOptions(detail) => {
                Self { detail: Some(detail), ..Self::simple("invalid_options") }
            }
            ToolError::Cancelled => Self::simple("cancelled"),
            ToolError::Internal(detail) => Self::internal(detail),
        }
    }
}

impl From<RangeError> for PdfToolError {
    fn from(err: RangeError) -> Self {
        match err {
            RangeError::Empty => Self::simple("range_empty"),
            RangeError::InvalidPart { part } => Self::with_range(
                "range_invalid_part",
                PdfRangeErrorInfo { part: Some(part), ..Default::default() },
            ),
            RangeError::OutOfBounds { part, page, pages } => Self::with_range(
                "range_out_of_bounds",
                PdfRangeErrorInfo {
                    part: Some(part),
                    page: Some(page),
                    pages: Some(pages),
                    ..Default::default()
                },
            ),
            RangeError::Reversed { part, start, end } => Self::with_range(
                "range_reversed",
                PdfRangeErrorInfo {
                    part: Some(part),
                    start: Some(start),
                    end: Some(end),
                    ..Default::default()
                },
            ),
        }
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn live_abs_path(raw: &str) -> String {
    let path = Path::new(raw);
    match std::path::absolute(path) {
        Ok(abs) => notes::display_path(&abs),
        Err(_) => raw.to_string(),
    }
}

fn map_problem(problem: PdfProblem) -> &'static str {
    match problem {
        PdfProblem::Encrypted => "encrypted",
        PdfProblem::WrongPassword => "wrong_password",
        PdfProblem::Unreadable(_) => "unreadable",
        PdfProblem::Missing => "missing",
    }
}

/// Inspects a single PDF, optionally using `password`. Passwords are never
/// logged or stored in the returned summary.
pub fn inspect_one(path: String, password: Option<String>) -> PdfSummary {
    let summary = folio_pdf::inspect_with(Path::new(&path), password.as_deref());
    PdfSummary {
        path,
        pages: summary.pages,
        bytes: summary.bytes,
        problem: summary.problem.map(map_problem),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRangeDto {
    pub start: u32,
    pub end: u32,
}

impl From<PageRange> for PageRangeDto {
    fn from(range: PageRange) -> Self {
        Self { start: range.start, end: range.end }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum SplitModeInput {
    Ranges { ranges: String },
    Every { count: u32 },
    EachPage,
    Extract { ranges: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPlanRequest {
    pub stem: String,
    pub pages: u32,
    #[serde(flatten)]
    pub plan: SplitModeInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPartDto {
    pub name: String,
    pub ranges: Vec<PageRangeDto>,
    pub page_count: u32,
}

impl From<PlannedPart> for PlannedPartDto {
    fn from(part: PlannedPart) -> Self {
        let page_count = part
            .ranges
            .iter()
            .fold(0u32, |acc, r| acc.saturating_add(r.len()));
        Self {
            name: part.name,
            ranges: part.ranges.into_iter().map(PageRangeDto::from).collect(),
            page_count,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPdfRequest {
    pub input: String,
    pub password: Option<String>,
    #[serde(flatten)]
    pub plan: SplitModeInput,
    pub out_dir: String,
    pub replace: bool,
}

impl fmt::Debug for SplitPdfRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SplitPdfRequest")
            .field("input", &self.input)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("plan", &self.plan)
            .field("out_dir", &self.out_dir)
            .field("replace", &self.replace)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitProgressDto {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPartReportDto {
    pub output: String,
    pub pages: usize,
    pub bytes: u64,
    pub ranges: Vec<PageRangeDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitReportDto {
    pub parts: Vec<SplitPartReportDto>,
    pub total_pages: usize,
    pub total_bytes: u64,
    pub signed_input: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectPdfRequest {
    pub input: String,
    pub current_password: Option<String>,
    pub new_password: String,
    pub output: String,
    pub replace: bool,
}

impl fmt::Debug for ProtectPdfRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectPdfRequest")
            .field("input", &self.input)
            .field(
                "current_password",
                &self.current_password.as_ref().map(|_| "[REDACTED]"),
            )
            .field("new_password", &"[REDACTED]")
            .field("output", &self.output)
            .field("replace", &self.replace)
            .finish()
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnlockPdfRequest {
    pub input: String,
    pub password: Option<String>,
    pub output: String,
    pub replace: bool,
}

impl fmt::Debug for UnlockPdfRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnlockPdfRequest")
            .field("input", &self.input)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("output", &self.output)
            .field("replace", &self.replace)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityReportDto {
    pub output: String,
    pub pages: usize,
    pub bytes: u64,
    /// Whether a digital signature in the input was invalidated.
    pub signed_input: bool,
}

fn build_split_plan(plan: &SplitModeInput, pages: u32) -> Result<SplitPlan, PdfToolError> {
    match plan {
        SplitModeInput::Ranges { ranges } => {
            let parsed = folio_pdf::parse_ranges(ranges, pages)?;
            Ok(SplitPlan::Ranges(parsed))
        }
        SplitModeInput::Every { count } => Ok(SplitPlan::Every(*count)),
        SplitModeInput::EachPage => Ok(SplitPlan::EachPage),
        SplitModeInput::Extract { ranges } => {
            let parsed = folio_pdf::parse_ranges(ranges, pages)?;
            Ok(SplitPlan::Extract(parsed))
        }
    }
}

/// Computes the exact list of files a split will create, without touching disk.
pub fn plan_split(request: SplitPlanRequest) -> Result<Vec<PlannedPartDto>, PdfToolError> {
    let split_plan = build_split_plan(&request.plan, request.pages)?;
    let planned = folio_pdf::plan_split(&request.stem, request.pages, &split_plan)?;
    Ok(planned.into_iter().map(PlannedPartDto::from).collect())
}

/// The cancel flag of the running PDF tool job, if there is one.
type Running = Arc<Mutex<Option<Arc<AtomicBool>>>>;

fn lock(running: &Running) -> MutexGuard<'_, Option<Arc<AtomicBool>>> {
    running.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct PdfTools {
    running: Running,
}

impl PdfTools {
    /// Reserves the single job slot until the returned guard is dropped.
    pub fn start(&self) -> Result<PdfToolJob, PdfToolError> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return Err(PdfToolError::simple("busy"));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *running = Some(Arc::clone(&cancel));
        Ok(PdfToolJob { running: Arc::clone(&self.running), cancel })
    }

    pub fn cancel(&self) {
        if let Some(cancel) = lock(&self.running).as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub struct PdfToolJob {
    running: Running,
    cancel: Arc<AtomicBool>,
}

impl PdfToolJob {
    /// Runs `folio_pdf::split` to completion, emitting throttled UI progress
    /// and live `job` events (never containing passwords).
    pub fn run_split(
        self,
        request: SplitPdfRequest,
        live: &LiveWriter,
        emit: impl Fn(SplitProgressDto),
    ) -> Result<SplitReportDto, PdfToolError> {
        let input_path = PathBuf::from(&request.input);
        let live_inputs = vec![live_abs_path(&request.input)];

        // Inspect first to validate input/password and obtain page count for range parsing.
        let summary = folio_pdf::inspect_with(&input_path, request.password.as_deref());
        let pages = match (summary.pages, summary.problem) {
            (Some(pages), None) => pages,
            (_, Some(PdfProblem::Missing)) => {
                return Err(PdfToolError::with_path("missing", request.input));
            }
            (_, Some(PdfProblem::Encrypted)) => {
                return Err(PdfToolError::with_path("encrypted", request.input));
            }
            (_, Some(PdfProblem::WrongPassword)) => {
                return Err(PdfToolError::with_path("wrong_password", request.input));
            }
            (_, Some(PdfProblem::Unreadable(detail))) => {
                return Err(PdfToolError {
                    path: Some(request.input),
                    detail: Some(detail),
                    ..PdfToolError::simple("unreadable")
                });
            }
            (None, None) => {
                return Err(PdfToolError::internal("failed to determine PDF page count"));
            }
        };

        let split_plan = build_split_plan(&request.plan, pages)?;
        let stem = input_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let planned_count = folio_pdf::plan_split(&stem, pages, &split_plan)?.len();

        live.job_started("split", live_inputs.clone(), planned_count);

        let mut throttle = SplitThrottle::default();
        let on_progress = |progress: SplitProgress| {
            live.job_progress("split", Vec::new(), Vec::new(), progress.done, progress.total);
            if throttle.lets_through(progress.phase, Instant::now()) {
                emit(SplitProgressDto {
                    phase: match progress.phase {
                        SplitPhase::Writing => "writing",
                        SplitPhase::Finalizing => "finalizing",
                    },
                    done: progress.done,
                    total: progress.total,
                });
            }
        };

        let result = folio_pdf::split(
            &input_path,
            request.password.as_deref(),
            &split_plan,
            Path::new(&request.out_dir),
            request.replace,
            on_progress,
            &self.cancel,
        );

        match result {
            Ok(report) => {
                let live_outputs: Vec<String> = report
                    .parts
                    .iter()
                    .map(|p| live_abs_path(&display(&p.output)))
                    .collect();
                let count = report.parts.len();
                live.job_done("split", live_inputs, live_outputs, count, count, None);

                Ok(SplitReportDto {
                    parts: report
                        .parts
                        .into_iter()
                        .map(|part| SplitPartReportDto {
                            output: display(&part.output),
                            pages: part.pages,
                            bytes: part.bytes,
                            ranges: part.ranges.into_iter().map(PageRangeDto::from).collect(),
                        })
                        .collect(),
                    total_pages: report.total_pages,
                    total_bytes: report.total_bytes,
                    signed_input: report.signed_input,
                })
            }
            Err(err) => {
                let mapped = PdfToolError::from(err);
                live.job_failed("split", live_inputs, Vec::new(), 0, planned_count, mapped.code);
                Err(mapped)
            }
        }
    }

    /// Runs `folio_pdf::protect`, emitting live `job` events without passwords.
    pub fn run_protect(
        self,
        request: ProtectPdfRequest,
        live: &LiveWriter,
    ) -> Result<SecurityReportDto, PdfToolError> {
        let live_inputs = vec![live_abs_path(&request.input)];
        live.job_started("protect", live_inputs.clone(), 1);

        let result = folio_pdf::protect(
            Path::new(&request.input),
            request.current_password.as_deref(),
            &request.new_password,
            Path::new(&request.output),
            request.replace,
            &self.cancel,
        );

        match result {
            Ok(report) => {
                let out = display(&report.output);
                live.job_done(
                    "protect",
                    live_inputs,
                    vec![live_abs_path(&out)],
                    1,
                    1,
                    None,
                );
                Ok(SecurityReportDto {
                    output: out,
                    pages: report.pages,
                    bytes: report.bytes,
                    signed_input: report.signed_input,
                })
            }
            Err(err) => {
                let mapped = PdfToolError::from(err);
                live.job_failed("protect", live_inputs, Vec::new(), 0, 1, mapped.code);
                Err(mapped)
            }
        }
    }

    /// Runs `folio_pdf::unlock`, emitting live `job` events without passwords.
    pub fn run_unlock(
        self,
        request: UnlockPdfRequest,
        live: &LiveWriter,
    ) -> Result<SecurityReportDto, PdfToolError> {
        let live_inputs = vec![live_abs_path(&request.input)];
        live.job_started("unlock", live_inputs.clone(), 1);

        let result = folio_pdf::unlock(
            Path::new(&request.input),
            request.password.as_deref(),
            Path::new(&request.output),
            request.replace,
            &self.cancel,
        );

        match result {
            Ok(report) => {
                let out = display(&report.output);
                live.job_done(
                    "unlock",
                    live_inputs,
                    vec![live_abs_path(&out)],
                    1,
                    1,
                    None,
                );
                Ok(SecurityReportDto {
                    output: out,
                    pages: report.pages,
                    bytes: report.bytes,
                    signed_input: report.signed_input,
                })
            }
            Err(err) => {
                let mapped = PdfToolError::from(err);
                live.job_failed("unlock", live_inputs, Vec::new(), 0, 1, mapped.code);
                Err(mapped)
            }
        }
    }
}

impl Drop for PdfToolJob {
    fn drop(&mut self) {
        *lock(&self.running) = None;
    }
}

/// Default `LiveWriter` for jobs started in the desktop app.
pub fn app_live_writer() -> LiveWriter {
    LiveWriter::new().with_origin(JobOrigin::App)
}

#[derive(Default)]
struct SplitThrottle {
    last: Option<(SplitPhase, Instant)>,
}

impl SplitThrottle {
    fn lets_through(&mut self, phase: SplitPhase, now: Instant) -> bool {
        let passes = self.last.is_none_or(|(last_phase, at)| {
            last_phase != phase || now.duration_since(at) >= PROGRESS_INTERVAL
        });
        if passes {
            self.last = Some((phase, now));
        }
        passes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_cli::live::{JobPhase, LiveFile, LivePayload};
    use serde_json::json;

    fn fixture() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pt-one-column.pdf");
        display(&path.canonicalize().unwrap())
    }

    #[test]
    fn plans_split_and_returns_structured_range_errors() {
        let planned = plan_split(SplitPlanRequest {
            stem: "Relatório".into(),
            pages: 6,
            plan: SplitModeInput::Ranges { ranges: "1-2, 5-".into() },
        })
        .unwrap();
        assert_eq!(planned.len(), 2);
        assert_eq!(planned[0].name, "Relatório - páginas 1-2.pdf");
        assert_eq!(planned[0].page_count, 2);
        assert_eq!(planned[1].name, "Relatório - páginas 5-6.pdf");
        assert_eq!(planned[1].page_count, 2);

        let err = plan_split(SplitPlanRequest {
            stem: "Doc".into(),
            pages: 5,
            plan: SplitModeInput::Ranges { ranges: "1-2, 9".into() },
        })
        .unwrap_err();
        assert_eq!(err.code, "range_out_of_bounds");
        let range = err.range.as_deref().unwrap();
        assert_eq!(range.part.as_deref(), Some("9"));
        assert_eq!(range.page, Some(9));
        assert_eq!(range.pages, Some(5));
        let err_json = serde_json::to_value(&err).unwrap();
        assert_eq!(err_json["part"], json!("9"));
        assert_eq!(err_json["page"], json!(9));
        assert_eq!(err_json["pages"], json!(5));

        let rev = plan_split(SplitPlanRequest {
            stem: "Doc".into(),
            pages: 5,
            plan: SplitModeInput::Extract { ranges: "4-2".into() },
        })
        .unwrap_err();
        assert_eq!(rev.code, "range_reversed");
        let rev_range = rev.range.as_deref().unwrap();
        assert_eq!(rev_range.start, Some(4));
        assert_eq!(rev_range.end, Some(2));
    }

    #[test]
    fn protect_unlock_split_and_emit_live_events_without_passwords() {
        let dir = tempfile::tempdir().unwrap();
        let live_dir = dir.path().join("live");
        let mut live_file = LiveFile::create_in(&live_dir).unwrap();
        let writer = || LiveWriter::in_dir(live_dir.clone()).with_origin(JobOrigin::App);

        let tools = PdfTools::default();
        let secret = "segredo-super-123";
        let protected = display(&dir.path().join("protected.pdf"));
        let unlocked = display(&dir.path().join("unlocked.pdf"));
        let split_dir = dir.path().join("parts");
        std::fs::create_dir(&split_dir).unwrap();

        // Protect
        let protect_report = tools
            .start()
            .unwrap()
            .run_protect(
                ProtectPdfRequest {
                    input: fixture(),
                    current_password: None,
                    new_password: secret.into(),
                    output: protected.clone(),
                    replace: false,
                },
                &writer(),
            )
            .unwrap();
        assert!(protect_report.pages >= 1);
        assert!(protect_report.bytes > 0);
        assert!(!protect_report.signed_input);

        // Inspect locked without and with password
        let locked_summary = inspect_one(protected.clone(), None);
        assert_eq!(locked_summary.problem, Some("encrypted"));
        let wrong_summary = inspect_one(protected.clone(), Some("errada".into()));
        assert_eq!(wrong_summary.problem, Some("wrong_password"));
        let ok_summary = inspect_one(protected.clone(), Some(secret.into()));
        assert_eq!(ok_summary.problem, None);
        assert_eq!(ok_summary.pages, Some(protect_report.pages as u32));

        // Split the protected PDF (stays protected)
        let events = Mutex::new(Vec::new());
        let split_report = tools
            .start()
            .unwrap()
            .run_split(
                SplitPdfRequest {
                    input: protected.clone(),
                    password: Some(secret.into()),
                    plan: SplitModeInput::EachPage,
                    out_dir: display(&split_dir),
                    replace: false,
                },
                &writer(),
                |p| events.lock().unwrap().push(p),
            )
            .unwrap();
        assert_eq!(split_report.parts.len(), protect_report.pages);
        assert!(!events.into_inner().unwrap().is_empty());

        // Unlock with wrong password fails without leaking the password
        let bad_unlock = tools
            .start()
            .unwrap()
            .run_unlock(
                UnlockPdfRequest {
                    input: protected.clone(),
                    password: Some("errada".into()),
                    output: unlocked.clone(),
                    replace: false,
                },
                &writer(),
            )
            .unwrap_err();
        assert_eq!(bad_unlock.code, "wrong_password");
        assert!(!serde_json::to_string(&bad_unlock).unwrap().contains("errada"));

        // Unlock with right password succeeds
        let unlock_report = tools
            .start()
            .unwrap()
            .run_unlock(
                UnlockPdfRequest {
                    input: protected,
                    password: Some(secret.into()),
                    output: unlocked.clone(),
                    replace: false,
                },
                &writer(),
            )
            .unwrap();
        assert_eq!(unlock_report.pages, protect_report.pages);
        assert_eq!(inspect_one(unlocked, None).problem, None);

        // Verify live events contain app origin, expected tools, and zero passwords.
        let raw_lines = std::fs::read_to_string(live_file.path()).unwrap();
        assert!(!raw_lines.contains(secret));
        assert!(!raw_lines.contains("errada"));
        let live_events = live_file.poll_events();
        let done_tools: Vec<String> = live_events
            .iter()
            .filter_map(|ev| match &ev.payload {
                LivePayload::Job { origin, tool, phase, .. }
                    if *origin == JobOrigin::App && *phase == JobPhase::Done =>
                {
                    Some(tool.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(done_tools, vec!["protect", "split", "unlock"]);
    }

    #[test]
    fn enforces_single_active_job_and_redacts_debug_passwords() {
        let tools = PdfTools::default();
        let _job = tools.start().unwrap();
        assert_eq!(tools.start().err().unwrap().code, "busy");
        drop(_job);
        assert!(tools.start().is_ok());

        let req = ProtectPdfRequest {
            input: "/a.pdf".into(),
            current_password: Some("old-secret".into()),
            new_password: "new-secret".into(),
            output: "/b.pdf".into(),
            replace: false,
        };
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("old-secret"));
        assert!(!dbg.contains("new-secret"));
        assert!(dbg.contains("[REDACTED]"));

        let restricted = PdfToolError::from(ToolError::Restricted(PathBuf::from("/doc.pdf")));
        assert_eq!(restricted.code, "restricted");
        assert_eq!(restricted.path.as_deref(), Some("/doc.pdf"));
        assert_eq!(
            PdfToolError::from(ToolError::UnsupportedText { chars: "漢".into() }).code,
            "unsupported_text"
        );
        assert_eq!(
            PdfToolError::from(ToolError::InvalidImage("bad png".into())).code,
            "invalid_image"
        );
        assert_eq!(
            PdfToolError::from(ToolError::InvalidOptions("empty".into())).code,
            "invalid_options"
        );
        let err_json = serde_json::to_value(restricted).unwrap();
        assert_eq!(err_json["code"], json!("restricted"));
    }
}
