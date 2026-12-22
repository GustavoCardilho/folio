//! Merging PDFs for the UI: one merge at a time, cancellable, with progress.

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use folio_cli::live::LiveWriter;
use folio_pdf::{MergePhase, PdfProblem};
use serde::Serialize;

use crate::pdf_tools::live_abs_path;

pub const MERGE_PROGRESS_EVENT: &str = "merge-progress";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSummary {
    pub path: String,
    pub pages: Option<u32>,
    pub bytes: u64,
    /// `encrypted`, `unreadable` or `missing`.
    pub problem: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeReport {
    pub output: String,
    pub files: usize,
    pub pages: usize,
    pub bytes: u64,
    pub signed_inputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeError {
    pub code: &'static str,
    /// The file at fault, when there is one.
    pub path: Option<String>,
    /// Technical detail, in English.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeProgress {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

impl MergeError {
    pub fn internal(detail: String) -> Self {
        Self { code: "internal", path: None, detail: Some(detail) }
    }
}

impl From<folio_pdf::MergeError> for MergeError {
    fn from(err: folio_pdf::MergeError) -> Self {
        use folio_pdf::MergeError as E;
        let (code, path, detail) = match err {
            E::NoInputs => ("no_inputs", None, None),
            E::Missing(path) => ("missing", Some(path), None),
            E::Encrypted(path) => ("encrypted", Some(path), None),
            E::Unreadable { path, detail } => ("unreadable", Some(path), Some(detail)),
            E::OutputIsInput(path) => ("output_is_input", Some(path), None),
            E::WriteFailed { path, detail } => ("write_failed", Some(path), Some(detail)),
            E::Cancelled => ("cancelled", None, None),
            E::Internal(detail) => ("internal", None, Some(detail)),
        };
        Self { code, path: path.map(|path| display(&path)), detail }
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Same order and length as `paths`. Blocks; the work runs on a few threads.
pub fn inspect(paths: Vec<String>) -> Vec<PdfSummary> {
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    folio_pdf::inspect_all(&files)
        .into_iter()
        .zip(paths)
        .map(|(summary, path)| PdfSummary {
            path,
            pages: summary.pages,
            bytes: summary.bytes,
            problem: summary.problem.map(|problem| match problem {
                PdfProblem::Encrypted => "encrypted",
                PdfProblem::WrongPassword => "wrong_password",
                PdfProblem::Unreadable(_) => "unreadable",
                PdfProblem::Missing => "missing",
            }),
        })
        .collect()
}

/// The PDF at `path`, for commands that hand a file to the system. A link must
/// lead to a PDF too: the system may go by what is behind it.
///
/// Network paths are fine: this is where the user chose to save.
pub fn existing_pdf(path: &str) -> Result<String, String> {
    let is_pdf = folio_cli::inputs::is_pdf;
    let file = Path::new(path);
    let accepted = file.is_absolute()
        && is_pdf(file)
        && file.canonicalize().is_ok_and(|target| is_pdf(&target) && target.is_file());
    if accepted {
        // As given: Windows programs do not all take the resolved form.
        Ok(path.to_string())
    } else {
        Err("only existing PDF files can be opened".to_string())
    }
}

/// Shows `path` in the file manager with `reveal` or, on desktops without a
/// file manager that can point at a file, opens its folder with `open`.
pub fn reveal_or_open_folder<E: Display>(
    path: &str,
    reveal: impl FnOnce(&str) -> Result<(), E>,
    open: impl FnOnce(String) -> Result<(), E>,
) -> Result<(), String> {
    let Err(reveal_error) = reveal(path) else { return Ok(()) };
    let failed = |detail: String| format!("failed to show the file: {reveal_error}; {detail}");
    let folder = Path::new(path).parent().ok_or_else(|| failed("it has no folder".to_string()))?;
    open(display(folder)).map_err(|err| failed(format!("failed to open its folder: {err}")))
}

/// The cancel flag of the running merge, if there is one.
type Running = Arc<Mutex<Option<Arc<AtomicBool>>>>;

fn lock(running: &Running) -> MutexGuard<'_, Option<Arc<AtomicBool>>> {
    running.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct Merger {
    running: Running,
}

impl Merger {
    pub fn shutdown(&self) {
        crate::pdf_tools::stop_for_exit(&self.running);
    }

    /// Takes the only place there is, until the job is dropped.
    pub fn start(&self) -> Result<MergeJob, MergeError> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return Err(MergeError { code: "busy", path: None, detail: None });
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *running = Some(Arc::clone(&cancel));
        Ok(MergeJob { running: Arc::clone(&self.running), cancel })
    }

    pub fn cancel(&self) {
        if let Some(cancel) = lock(&self.running).as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub struct MergeJob {
    running: Running,
    cancel: Arc<AtomicBool>,
}

impl MergeJob {
    /// Blocks until the merge ends.
    pub fn run(
        self,
        inputs: Vec<String>,
        output: String,
        emit: impl Fn(MergeProgress),
    ) -> Result<MergeReport, MergeError> {
        let inputs: Vec<PathBuf> = inputs.into_iter().map(PathBuf::from).collect();
        let mut throttle = Throttle::default();
        let on_progress = |progress: folio_pdf::MergeProgress| {
            if throttle.lets_through(progress.phase, Instant::now()) {
                emit(MergeProgress {
                    phase: match progress.phase {
                        MergePhase::Reading => "reading",
                        MergePhase::Saving => "saving",
                    },
                    done: progress.done,
                    total: progress.total,
                });
            }
        };
        // The save dialog has asked before replacing a file.
        let report = folio_pdf::merge(&inputs, Path::new(&output), true, on_progress, &self.cancel)?;
        Ok(MergeReport {
            output,
            files: report.files,
            pages: report.pages,
            bytes: report.bytes,
            signed_inputs: report.signed_inputs.iter().map(|path| display(path)).collect(),
        })
    }
}

impl MergeJob {
    /// Like [`Self::run`], telling the live files, as every other tool does.
    pub fn run_live(
        self,
        inputs: Vec<String>,
        output: String,
        live: &LiveWriter,
        emit: impl Fn(MergeProgress),
    ) -> Result<MergeReport, MergeError> {
        let files: Vec<String> = inputs.iter().map(|path| live_abs_path(path)).collect();
        let total = files.len();
        live.job_started("merge", files.clone(), total);
        let result = self.run(inputs, output, emit);
        match &result {
            Ok(report) => {
                live.job_done("merge", files, vec![live_abs_path(&report.output)], total, total, None)
            }
            Err(err) => live.job_failed("merge", files, Vec::new(), 0, total, err.code),
        };
        result
    }
}

impl Drop for MergeJob {
    fn drop(&mut self) {
        *lock(&self.running) = None;
    }
}

/// Lets an event through every [`PROGRESS_INTERVAL`], and every new phase.
#[derive(Default)]
struct Throttle {
    last: Option<(MergePhase, Instant)>,
}

impl Throttle {
    fn lets_through(&mut self, phase: MergePhase, now: Instant) -> bool {
        let passes = self
            .last
            .is_none_or(|(last_phase, at)| last_phase != phase || now.duration_since(at) >= PROGRESS_INTERVAL);
        if passes {
            self.last = Some((phase, now));
        }
        passes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pt-one-column.pdf");
        display(&path.canonicalize().unwrap())
    }

    #[test]
    fn answers_in_the_shape_the_ui_expects() {
        let dir = tempfile::tempdir().unwrap();
        let missing = display(&dir.path().join("missing.pdf"));
        let output = display(&dir.path().join("out.pdf"));

        let summaries = serde_json::to_value(inspect(vec![missing.clone(), fixture()])).unwrap();
        assert_eq!(summaries[0], json!({ "path": missing, "pages": null, "bytes": 0, "problem": "missing" }));
        assert_eq!(summaries[1]["problem"], json!(null));
        let pages = summaries[1]["pages"].as_u64().unwrap();

        let merger = Merger::default();
        let events = Mutex::new(Vec::new());
        let report = merger
            .start()
            .unwrap()
            .run(vec![fixture(), fixture()], output.clone(), |event| events.lock().unwrap().push(event))
            .unwrap();
        let bytes = std::fs::metadata(&output).unwrap().len();
        assert_eq!(
            serde_json::to_value(report).unwrap(),
            json!({ "output": output, "files": 2, "pages": 2 * pages, "bytes": bytes, "signedInputs": [] })
        );
        let events = serde_json::to_value(events.into_inner().unwrap()).unwrap();
        assert_eq!(events[0], json!({ "phase": "reading", "done": 0, "total": 2 }));

        let error = merger.start().unwrap().run(vec![missing.clone()], output, |_| {}).unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap(), json!({ "code": "missing", "path": missing, "detail": null }));
    }

    #[test]
    fn runs_one_merge_at_a_time_and_cancels_it() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out.pdf");
        let merger = Merger::default();
        merger.cancel(); // nothing running: must not affect the next one

        let job = merger.start().unwrap();
        assert_eq!(merger.start().err().unwrap().code, "busy");
        merger.cancel();
        assert_eq!(job.run(vec![fixture()], display(&output), |_| {}).unwrap_err().code, "cancelled");
        assert!(!output.exists());

        assert!(merger.start().unwrap().run(vec![fixture()], display(&output), |_| {}).is_ok());
    }

    #[test]
    fn progress_is_throttled_within_a_phase() {
        let start = Instant::now();
        let mut throttle = Throttle::default();
        assert!(throttle.lets_through(MergePhase::Reading, start));
        assert!(!throttle.lets_through(MergePhase::Reading, start + Duration::from_millis(99)));
        assert!(throttle.lets_through(MergePhase::Reading, start + Duration::from_millis(100)));
        assert!(throttle.lets_through(MergePhase::Saving, start + Duration::from_millis(101)));
    }

    #[test]
    fn hands_only_existing_pdfs_to_the_system() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        std::fs::write(&script, "").unwrap();
        let folder = dir.path().join("folder.pdf");
        std::fs::create_dir(&folder).unwrap();
        assert!(existing_pdf(&fixture()).is_ok());
        for refused in [script, folder, dir.path().join("missing.pdf"), PathBuf::from("relative.pdf")] {
            assert!(existing_pdf(&display(&refused)).is_err(), "{}", refused.display());
        }
    }

    #[cfg(unix)]
    #[test]
    fn follows_links_before_handing_a_file_over() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        std::fs::write(&script, "").unwrap();
        let link = |name: &str, target: &Path| {
            let link = dir.path().join(name);
            symlink(target, &link).unwrap();
            display(&link)
        };
        assert!(existing_pdf(&link("script.pdf", &script)).is_err());
        assert!(existing_pdf(&link("dangling.pdf", &dir.path().join("gone.pdf"))).is_err());
        let good = link("good.pdf", Path::new(&fixture()));
        assert_eq!(existing_pdf(&good), Ok(good));
    }

    #[test]
    fn opens_the_folder_when_the_file_cannot_be_revealed() {
        let folder = std::env::temp_dir();
        let file = display(&folder.join("a.pdf"));
        let never = |_: String| -> Result<(), &str> { panic!("the file was revealed") };
        assert_eq!(reveal_or_open_folder(&file, |_| Ok(()), never), Ok(()));

        let mut opened = None;
        let open = |path| {
            opened = Some(path);
            Ok(())
        };
        assert_eq!(reveal_or_open_folder(&file, |_| Err("no file manager"), open), Ok(()));
        assert_eq!(opened.map(PathBuf::from), file.parse::<PathBuf>().unwrap().parent().map(Path::to_path_buf));

        let error = reveal_or_open_folder(&file, |_| Err("no file manager"), |_| Err("no opener")).unwrap_err();
        assert!(error.contains("no file manager") && error.contains("no opener"), "{error}");
    }
}
