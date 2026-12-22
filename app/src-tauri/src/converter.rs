//! Fixed-worker FIFO conversion queue running off the UI thread.
//!
//! Runs a fixed pool of worker tasks (half the logical CPUs, clamped to `2..=6`)
//! over a FIFO queue of jobs. Opens one `folio_cli::Library` per destination
//! off the UI thread and shares it across all jobs and overlapping batches
//! targeting the same destination. Progress events are delivered in arrays,
//! flushed roughly every 100 ms and immediately when the queue drains.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use folio_cli::live::{generate_id, JobOrigin, LiveWriter};
use folio_cli::{ConvertOptions, ConvertReport, ConvertStatus, Library, SkipReason};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, OnceCell};

use crate::live::MAX_EVENT_PATHS;
use crate::pdf_tools::live_abs_path;

pub const PROGRESS_EVENT: &str = "conversion-progress";
pub const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_millis(100);

/// Default worker count: half the logical CPUs, clamped to `2..=6`.
pub fn default_worker_count() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    worker_count_for_cpus(cpus)
}

pub fn worker_count_for_cpus(logical_cpus: usize) -> usize {
    (logical_cpus / 2).clamp(2, 6)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertFileItem {
    pub id: String,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertBatchRequest {
    pub files: Vec<ConvertFileItem>,
    pub keep_alignment: bool,
    pub no_images: bool,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileProgressStatus {
    Queued,
    Converting,
    Written,
    Skipped,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionProgressEvent {
    pub id: String,
    pub source: String,
    pub status: FileProgressStatus,
    pub skip_reason: Option<SkipReason>,
    pub note: Option<String>,
    pub title: Option<String>,
    pub figures: Option<usize>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl ConversionProgressEvent {
    fn queued(id: String, source: String) -> Self {
        Self {
            id,
            source,
            status: FileProgressStatus::Queued,
            skip_reason: None,
            note: None,
            title: None,
            figures: None,
            warnings: Vec::new(),
            error: None,
        }
    }

    fn converting(id: String, source: String) -> Self {
        Self {
            id,
            source,
            status: FileProgressStatus::Converting,
            skip_reason: None,
            note: None,
            title: None,
            figures: None,
            warnings: Vec::new(),
            error: None,
        }
    }

    fn from_report(id: String, source: String, report: ConvertReport) -> Self {
        let status = match report.status {
            ConvertStatus::Written => FileProgressStatus::Written,
            ConvertStatus::Skipped => FileProgressStatus::Skipped,
        };
        Self {
            id,
            source,
            status,
            skip_reason: report.skip_reason,
            note: Some(report.note.to_string_lossy().into_owned()),
            title: report.title,
            figures: Some(report.figures),
            warnings: report.warnings,
            error: None,
        }
    }

    fn error(id: String, source: String, message: String) -> Self {
        Self {
            id,
            source,
            status: FileProgressStatus::Error,
            skip_reason: None,
            note: None,
            title: None,
            figures: None,
            warnings: Vec::new(),
            error: Some(message),
        }
    }

    fn cancelled(id: String, source: String) -> Self {
        Self {
            id,
            source,
            status: FileProgressStatus::Cancelled,
            skip_reason: None,
            note: None,
            title: None,
            figures: None,
            warnings: Vec::new(),
            error: None,
        }
    }
}

/// How a whole batch went. Told once, when its last file is over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchReport {
    pub batch: u64,
    pub inputs: Vec<String>,
    /// Notes written by this batch.
    pub written: Vec<String>,
    pub failed: Vec<String>,
    pub cancelled: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchEvent {
    Started { batch: u64, inputs: Vec<String> },
    Finished(BatchReport),
}

type BatchObserver = dyn Fn(BatchEvent) + Send + Sync;

struct OpenBatch {
    report: BatchReport,
    remaining: usize,
}

type OpenLibraryFn = dyn Fn(&Path) -> anyhow::Result<Library> + Send + Sync;
type ConvertFn = dyn Fn(&Path, &ConvertOptions, &Library) -> anyhow::Result<ConvertReport> + Send + Sync;
type EmitBatchFn = dyn Fn(Vec<ConversionProgressEvent>) + Send + Sync;

struct LibrarySlot {
    dir: PathBuf,
    cell: OnceCell<Arc<Library>>,
    /// One `Library::new_batch()` handle per submitted `batch_id` so overlapping
    /// batches share index, in-flight serialization, and name reservations while
    /// each batch has its own duplicate-in-batch settled set.
    batch_handles: Mutex<HashMap<u64, Arc<Library>>>,
    /// Remaining active/queued jobs per `batch_id` so finished batches release
    /// their settled set promptly.
    batch_remaining: Mutex<HashMap<u64, usize>>,
    /// Per-batch open errors so remaining jobs in a failed batch fail fast
    /// without poisoning retries or newly submitted batches.
    failed_batches: Mutex<HashMap<u64, String>>,
}

impl LibrarySlot {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            cell: OnceCell::new(),
            batch_handles: Mutex::new(HashMap::new()),
            batch_remaining: Mutex::new(HashMap::new()),
            failed_batches: Mutex::new(HashMap::new()),
        }
    }

    fn register_batch(&self, batch_id: u64, count: usize) {
        self.batch_remaining.lock().unwrap().insert(batch_id, count);
    }

    fn release_batch_job(&self, batch_id: u64) {
        let done = {
            let mut rem = self.batch_remaining.lock().unwrap();
            match rem.get_mut(&batch_id) {
                Some(n) => {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        rem.remove(&batch_id);
                        true
                    } else {
                        false
                    }
                }
                None => false,
            }
        };
        if done {
            self.batch_handles.lock().unwrap().remove(&batch_id);
            self.failed_batches.lock().unwrap().remove(&batch_id);
        }
    }

    async fn get(
        &self,
        batch_id: u64,
        open_library: &Arc<OpenLibraryFn>,
    ) -> Result<Arc<Library>, String> {
        if let Some(handle) = self.batch_handles.lock().unwrap().get(&batch_id).cloned() {
            return Ok(handle);
        }
        if let Some(err) = self.failed_batches.lock().unwrap().get(&batch_id).cloned() {
            return Err(err);
        }

        let res = self
            .cell
            .get_or_try_init(|| async {
                if let Some(err) = self.failed_batches.lock().unwrap().get(&batch_id).cloned() {
                    return Err(err);
                }
                let dir = self.dir.clone();
                let open = Arc::clone(open_library);
                match tokio::task::spawn_blocking(move || open(&dir)).await {
                    Ok(Ok(lib)) => Ok(Arc::new(lib)),
                    Ok(Err(err)) => Err(format!("{err:#}")),
                    Err(join_err) => Err(format!(
                        "library open failed: {}",
                        format_join_error(join_err)
                    )),
                }
            })
            .await;

        match res {
            Ok(root) => {
                let mut handles = self.batch_handles.lock().unwrap();
                let handle = handles
                    .entry(batch_id)
                    .or_insert_with(|| Arc::new(root.new_batch()));
                Ok(Arc::clone(handle))
            }
            Err(err) => {
                self.failed_batches
                    .lock()
                    .unwrap()
                    .insert(batch_id, err.clone());
                Err(err)
            }
        }
    }
}

struct ActiveLibrary {
    slot: Arc<LibrarySlot>,
    remaining: usize,
}

struct QueuedJob {
    id: String,
    path: String,
    batch_id: u64,
    dest_key: PathBuf,
    library_slot: Arc<LibrarySlot>,
    open_library: Arc<OpenLibraryFn>,
    options: Arc<ConvertOptions>,
    convert_fn: Arc<ConvertFn>,
}

struct QueueInner {
    pending: VecDeque<QueuedJob>,
    running: usize,
    started: bool,
    next_batch_id: u64,
    libraries: HashMap<PathBuf, ActiveLibrary>,
    batches: HashMap<u64, OpenBatch>,
}

impl QueueInner {
    /// Notes the end of one file, and hands over the report with the last one.
    fn settle(&mut self, batch: u64, event: &ConversionProgressEvent) -> Option<BatchReport> {
        let open = self.batches.get_mut(&batch)?;
        match event.status {
            FileProgressStatus::Written => open.report.written.extend(event.note.clone()),
            FileProgressStatus::Error => open.report.failed.push(event.source.clone()),
            FileProgressStatus::Cancelled => open.report.cancelled += 1,
            _ => {}
        }
        open.remaining -= 1;
        if open.remaining > 0 {
            return None;
        }
        self.batches.remove(&batch).map(|open| open.report)
    }
}

struct EventBatcher {
    interval: Duration,
    buffer: Mutex<Vec<ConversionProgressEvent>>,
    emit_lock: Mutex<()>,
    has_events: Notify,
    flush_now: Notify,
    emit_batch: Arc<EmitBatchFn>,
}

impl EventBatcher {
    fn new(interval: Duration, emit_batch: Arc<EmitBatchFn>) -> Self {
        Self {
            interval,
            buffer: Mutex::new(Vec::new()),
            emit_lock: Mutex::new(()),
            has_events: Notify::new(),
            flush_now: Notify::new(),
            emit_batch,
        }
    }

    fn push(&self, event: ConversionProgressEvent) {
        let was_empty = {
            let mut buf = self.buffer.lock().unwrap();
            let empty = buf.is_empty();
            buf.push(event);
            empty
        };
        if was_empty {
            self.has_events.notify_one();
        }
    }

    fn push_many(&self, events: impl IntoIterator<Item = ConversionProgressEvent>) {
        let notify = {
            let mut buf = self.buffer.lock().unwrap();
            let was_empty = buf.is_empty();
            buf.extend(events);
            was_empty && !buf.is_empty()
        };
        if notify {
            self.has_events.notify_one();
        }
    }

    fn flush_buffer(&self) {
        let _guard = self.emit_lock.lock().unwrap();
        let batch = {
            let mut buf = self.buffer.lock().unwrap();
            if buf.is_empty() {
                return;
            }
            std::mem::take(&mut *buf)
        };
        (self.emit_batch)(batch);
    }

    fn flush_immediately(&self) {
        self.flush_buffer();
        self.flush_now.notify_one();
    }
}

struct QueueShared {
    inner: Mutex<QueueInner>,
    work_available: Notify,
    idle_notify: Notify,
    batcher: Arc<EventBatcher>,
    observer: OnceLock<Box<BatchObserver>>,
}

impl QueueShared {
    fn observe(&self, event: BatchEvent) {
        if let Some(observer) = self.observer.get() {
            observer(event);
        }
    }
}

/// Tells the live files about each batch as one `convert` job, like the CLI:
/// 50 notes are one event, not 50.
pub fn live_batches(writer: impl Fn() -> LiveWriter + Send + Sync + 'static) -> impl Fn(BatchEvent) + Send + Sync {
    let app = generate_id();
    move |event| {
        let paths = |list: &[String]| -> Vec<String> {
            list.iter().take(MAX_EVENT_PATHS).map(|path| live_abs_path(path)).collect()
        };
        let live = |batch: u64| writer().with_origin(JobOrigin::App).with_run_id(format!("{app}-{batch}"));
        match event {
            BatchEvent::Started { batch, inputs } => {
                live(batch).job_started("convert", paths(&inputs), inputs.len());
            }
            BatchEvent::Finished(report) => {
                let live = live(report.batch);
                let (total, written) = (report.inputs.len(), paths(&report.written));
                let ended = total - report.failed.len() - report.cancelled;
                if !report.failed.is_empty() {
                    let message = format!("{} of {total} file(s) failed", report.failed.len());
                    live.job_failed("convert", paths(&report.failed), written, ended, total, message);
                } else if report.cancelled > 0 && written.is_empty() {
                    live.job_failed("convert", paths(&report.inputs), written, ended, total, "cancelled");
                } else {
                    live.job_done("convert", paths(&report.inputs), written, ended, total, None);
                }
            }
        }
    }
}

/// Shared FIFO conversion queue with a fixed worker pool and batched progress events.
pub struct ConversionQueue {
    worker_count: usize,
    shared: Arc<QueueShared>,
}

impl ConversionQueue {
    pub fn new<E>(worker_count: usize, flush_interval: Duration, emit_batch: Arc<E>) -> Self
    where
        E: Fn(Vec<ConversionProgressEvent>) + Send + Sync + 'static,
    {
        Self {
            worker_count: worker_count.max(1),
            shared: Arc::new(QueueShared {
                inner: Mutex::new(QueueInner {
                    pending: VecDeque::new(),
                    running: 0,
                    started: false,
                    next_batch_id: 1,
                    libraries: HashMap::new(),
                    batches: HashMap::new(),
                }),
                work_available: Notify::new(),
                idle_notify: Notify::new(),
                batcher: Arc::new(EventBatcher::new(flush_interval, emit_batch)),
                observer: OnceLock::new(),
            }),
        }
    }

    /// Tells `observer` when each batch starts and ends.
    pub fn with_batch_observer(self, observer: impl Fn(BatchEvent) + Send + Sync + 'static) -> Self {
        let _ = self.shared.observer.set(Box::new(observer));
        self
    }

    /// Enqueue a batch using `folio_cli::Library::open` and `folio_cli::convert_file_in`.
    pub fn enqueue(&self, items: Vec<ConvertFileItem>, options: ConvertOptions) {
        self.enqueue_with(
            items,
            options,
            Arc::new(Library::open),
            Arc::new(folio_cli::convert_file_in),
        );
    }

    /// Enqueue a batch with custom library-open and convert functions (useful for tests).
    pub fn enqueue_with<O, F>(
        &self,
        items: Vec<ConvertFileItem>,
        options: ConvertOptions,
        open_library: Arc<O>,
        convert_fn: Arc<F>,
    ) where
        O: Fn(&Path) -> anyhow::Result<Library> + Send + Sync + 'static,
        F: Fn(&Path, &ConvertOptions, &Library) -> anyhow::Result<ConvertReport>
            + Send
            + Sync
            + 'static,
    {
        if items.is_empty() {
            return;
        }

        self.ensure_started();

        let dest_dir = options.vault.join(&options.folder);
        let dest_key = destination_key(&dest_dir);
        let shared_opts = Arc::new(options);
        let open_dyn: Arc<OpenLibraryFn> = open_library;
        let convert_dyn: Arc<ConvertFn> = convert_fn;

        let mut queued_events = Vec::with_capacity(items.len());
        let inputs: Vec<String> = items.iter().map(|item| item.path.clone()).collect();

        let batch_id = {
            let mut inner = self.shared.inner.lock().unwrap();
            let batch_id = inner.next_batch_id;
            inner.next_batch_id += 1;
            batch_id
        };
        // Before any file can end, so that the start is always told first.
        self.shared.observe(BatchEvent::Started { batch: batch_id, inputs: inputs.clone() });

        // Lock order across the queue is strictly:
        //   inner -> batcher.buffer
        //   batcher.emit_lock -> batcher.buffer
        // Pushing transition events into `batcher.buffer` while holding `inner`
        // guarantees per-job Queued -> Converting -> terminal / Queued -> Cancelled order.
        {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.batches.insert(
                batch_id,
                OpenBatch {
                    remaining: inputs.len(),
                    report: BatchReport { batch: batch_id, inputs, ..BatchReport::default() },
                },
            );

            let slot = match inner.libraries.get_mut(&dest_key) {
                Some(active) => {
                    active.remaining += items.len();
                    Arc::clone(&active.slot)
                }
                None => {
                    let slot = Arc::new(LibrarySlot::new(dest_dir));
                    inner.libraries.insert(
                        dest_key.clone(),
                        ActiveLibrary {
                            slot: Arc::clone(&slot),
                            remaining: items.len(),
                        },
                    );
                    slot
                }
            };
            slot.register_batch(batch_id, items.len());

            for item in items {
                queued_events.push(ConversionProgressEvent::queued(
                    item.id.clone(),
                    item.path.clone(),
                ));
                inner.pending.push_back(QueuedJob {
                    id: item.id,
                    path: item.path,
                    batch_id,
                    dest_key: dest_key.clone(),
                    library_slot: Arc::clone(&slot),
                    open_library: Arc::clone(&open_dyn),
                    options: Arc::clone(&shared_opts),
                    convert_fn: Arc::clone(&convert_dyn),
                });
            }

            self.shared.batcher.push_many(queued_events);
        }

        self.shared.work_available.notify_waiters();
    }

    /// Cancel queued jobs. `None` cancels every queued job; `Some(ids)` cancels
    /// only those still waiting in the FIFO. Running jobs are never interrupted.
    /// Returns the number of jobs cancelled.
    pub fn cancel(&self, ids: Option<Vec<String>>) -> usize {
        let (count, drained, reports) = {
            let mut inner = self.shared.inner.lock().unwrap();
            let removed: Vec<QueuedJob> = match ids {
                None => inner.pending.drain(..).collect(),
                Some(target_ids) => {
                    let targets: HashSet<String> = target_ids.into_iter().collect();
                    let mut kept = VecDeque::with_capacity(inner.pending.len());
                    let mut removed = Vec::new();
                    while let Some(job) = inner.pending.pop_front() {
                        if targets.contains(&job.id) {
                            removed.push(job);
                        } else {
                            kept.push_back(job);
                        }
                    }
                    inner.pending = kept;
                    removed
                }
            };
            for job in &removed {
                job.library_slot.release_batch_job(job.batch_id);
                release_library(&mut inner.libraries, &job.dest_key);
            }
            let count = removed.len();
            let mut reports = Vec::new();
            if count > 0 {
                let mut events = Vec::with_capacity(count);
                for job in removed {
                    let event = ConversionProgressEvent::cancelled(job.id, job.path);
                    reports.extend(inner.settle(job.batch_id, &event));
                    events.push(event);
                }
                self.shared.batcher.push_many(events);
            }
            let drained = inner.pending.is_empty() && inner.running == 0;
            (count, drained, reports)
        };
        for report in reports {
            self.shared.observe(BatchEvent::Finished(report));
        }

        if count > 0 {
            self.shared.batcher.flush_immediately();
        }
        if drained {
            self.shared.idle_notify.notify_waiters();
        }
        count
    }

    /// Resolves once no jobs are queued or running and final events are flushed.
    pub async fn wait_idle(&self) {
        loop {
            let notified = self.shared.idle_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let inner = self.shared.inner.lock().unwrap();
                if inner.pending.is_empty() && inner.running == 0 {
                    return;
                }
            }
            notified.await;
        }
    }

    fn ensure_started(&self) {
        let should_start = {
            let mut inner = self.shared.inner.lock().unwrap();
            if inner.started {
                false
            } else {
                inner.started = true;
                true
            }
        };
        if should_start {
            let batcher = Arc::clone(&self.shared.batcher);
            tokio::spawn(run_flusher(batcher));
            for _ in 0..self.worker_count {
                let shared = Arc::clone(&self.shared);
                tokio::spawn(run_worker(shared));
            }
        }
    }
}

fn release_library(libraries: &mut HashMap<PathBuf, ActiveLibrary>, key: &Path) {
    let should_remove = match libraries.get_mut(key) {
        Some(active) => {
            active.remaining = active.remaining.saturating_sub(1);
            active.remaining == 0
        }
        None => false,
    };
    if should_remove {
        libraries.remove(key);
    }
}

/// Normalize a destination path consistently before and after the folder exists.
fn destination_key(dir: &Path) -> PathBuf {
    let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut existing = abs.as_path();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent;
    }
    let mut base = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    #[cfg(windows)]
    {
        PathBuf::from(base.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        base
    }
}

fn format_join_error(err: tokio::task::JoinError) -> String {
    if err.is_panic() {
        let payload = err.into_panic();
        if let Some(s) = payload.downcast_ref::<&str>() {
            return format!("panic: {s}");
        }
        if let Some(s) = payload.downcast_ref::<String>() {
            return format!("panic: {s}");
        }
        return "panic in conversion worker".to_string();
    }
    err.to_string()
}

async fn run_flusher(batcher: Arc<EventBatcher>) {
    loop {
        let notified = batcher.has_events.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if batcher.buffer.lock().unwrap().is_empty() {
            notified.await;
        }
        if batcher.buffer.lock().unwrap().is_empty() {
            continue;
        }
        tokio::select! {
            _ = tokio::time::sleep(batcher.interval) => {}
            _ = batcher.flush_now.notified() => {}
        }
        batcher.flush_buffer();
    }
}

async fn run_worker(shared: Arc<QueueShared>) {
    loop {
        let job = loop {
            let notified = shared.work_available.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(job) = {
                let mut inner = shared.inner.lock().unwrap();
                if let Some(job) = inner.pending.pop_front() {
                    inner.running += 1;
                    shared.batcher.push(ConversionProgressEvent::converting(
                        job.id.clone(),
                        job.path.clone(),
                    ));
                    Some(job)
                } else {
                    None
                }
            } {
                break job;
            }
            notified.await;
        };

        let event = match job.library_slot.get(job.batch_id, &job.open_library).await {
            Ok(library) => {
                let pdf_path = PathBuf::from(&job.path);
                let opts = Arc::clone(&job.options);
                let convert_fn = Arc::clone(&job.convert_fn);
                match tokio::task::spawn_blocking(move || convert_fn(&pdf_path, &opts, &library))
                    .await
                {
                    Ok(Ok(report)) => {
                        ConversionProgressEvent::from_report(job.id, job.path, report)
                    }
                    Ok(Err(err)) => {
                        ConversionProgressEvent::error(job.id, job.path, format!("{err:#}"))
                    }
                    Err(join_err) => ConversionProgressEvent::error(
                        job.id,
                        job.path,
                        format!("conversion worker failed: {}", format_join_error(join_err)),
                    ),
                }
            }
            Err(err) => ConversionProgressEvent::error(job.id, job.path, err),
        };

        let (drained, report) = {
            let mut inner = shared.inner.lock().unwrap();
            let report = inner.settle(job.batch_id, &event);
            shared.batcher.push(event);
            inner.running -= 1;
            job.library_slot.release_batch_job(job.batch_id);
            release_library(&mut inner.libraries, &job.dest_key);
            (inner.pending.is_empty() && inner.running == 0, report)
        };

        if let Some(report) = report {
            shared.observe(BatchEvent::Finished(report));
        }
        if drained {
            shared.batcher.flush_immediately();
            shared.idle_notify.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::tempdir;

    fn sample_options(vault: &Path) -> ConvertOptions {
        ConvertOptions {
            vault: vault.to_path_buf(),
            folder: "Articles".to_string(),
            keep_alignment: true,
            no_images: false,
            overwrite: true,
            crossref: false,
        }
    }

    fn make_items(range: std::ops::RangeInclusive<usize>) -> Vec<ConvertFileItem> {
        range
            .map(|i| ConvertFileItem {
                id: format!("job-{i}"),
                path: format!("/tmp/paper-{i}.pdf"),
            })
            .collect()
    }

    fn written_report(pdf: &Path, note: &str) -> ConvertReport {
        ConvertReport {
            source: pdf.to_path_buf(),
            note: PathBuf::from(note),
            status: ConvertStatus::Written,
            skip_reason: None,
            title: Some("Sample".to_string()),
            figures: 2,
            warnings: vec![],
        }
    }

    #[test]
    fn worker_count_clamps_half_cpus_to_two_through_six() {
        assert_eq!(worker_count_for_cpus(1), 2);
        assert_eq!(worker_count_for_cpus(2), 2);
        assert_eq!(worker_count_for_cpus(4), 2);
        assert_eq!(worker_count_for_cpus(6), 3);
        assert_eq!(worker_count_for_cpus(8), 4);
        assert_eq!(worker_count_for_cpus(12), 6);
        assert_eq!(worker_count_for_cpus(32), 6);
    }

    #[tokio::test]
    async fn enforces_fixed_worker_bound() {
        let dir = tempdir().unwrap();
        let batches = Arc::new(Mutex::new(Vec::<Vec<ConversionProgressEvent>>::new()));
        let batches_c = Arc::clone(&batches);
        let queue = ConversionQueue::new(
            3,
            Duration::from_millis(40),
            Arc::new(move |ev: Vec<ConversionProgressEvent>| {
                batches_c.lock().unwrap().push(ev);
            }),
        );

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let active_c = Arc::clone(&active);
        let peak_c = Arc::clone(&peak);

        let converter = Arc::new(move |pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            let now = active_c.fetch_add(1, Ordering::SeqCst) + 1;
            peak_c.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(35));
            active_c.fetch_sub(1, Ordering::SeqCst);
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        queue.enqueue_with(
            make_items(1..=9),
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );
        queue.wait_idle().await;

        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(peak.load(Ordering::SeqCst), 3);

        let all: Vec<_> = batches
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .cloned()
            .collect();
        assert_eq!(all.len(), 27);
        assert_eq!(
            all.iter()
                .filter(|e| e.status == FileProgressStatus::Written)
                .count(),
            9
        );
    }

    #[tokio::test]
    async fn executes_jobs_in_fifo_order() {
        let dir = tempdir().unwrap();
        let queue = ConversionQueue::new(1, Duration::from_millis(50), Arc::new(|_| {}));
        let order = Arc::new(Mutex::new(Vec::<String>::new()));
        let order_c = Arc::clone(&order);

        let converter = Arc::new(move |pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            let name = pdf.file_name().unwrap().to_string_lossy().into_owned();
            order_c.lock().unwrap().push(name);
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        queue.enqueue_with(
            make_items(1..=8),
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );
        queue.wait_idle().await;

        let expected: Vec<String> = (1..=8).map(|i| format!("paper-{i}.pdf")).collect();
        assert_eq!(*order.lock().unwrap(), expected);
    }

    #[tokio::test]
    async fn cancel_removes_queued_only_and_lets_running_finish() {
        let dir = tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = ConversionQueue::new(
            1,
            Duration::from_millis(50),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        );

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let started_tx = Arc::new(Mutex::new(Some(started_tx)));
        let release_rx = Arc::new(Mutex::new(release_rx));

        let converter = Arc::new(move |pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            if pdf.ends_with("paper-1.pdf") {
                if let Some(tx) = started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = release_rx.lock().unwrap().recv();
            }
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        queue.enqueue_with(
            make_items(1..=5),
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );

        // Wait until job-1 is actually running inside the worker.
        tokio::task::spawn_blocking(move || started_rx.recv().unwrap())
            .await
            .unwrap();

        // Try to cancel job-1 (running) and job-2 (queued): only job-2 is cancelled.
        let cancelled_one = queue.cancel(Some(vec!["job-1".into(), "job-2".into()]));
        assert_eq!(cancelled_one, 1);

        // Cancel remaining queued jobs (job-3, job-4, job-5).
        let cancelled_rest = queue.cancel(None);
        assert_eq!(cancelled_rest, 3);

        // Unblock job-1 so it finishes cleanly.
        release_tx.send(()).unwrap();
        queue.wait_idle().await;

        let all = events.lock().unwrap();
        let final_status = |id: &str| {
            all.iter()
                .rev()
                .find(|e| e.id == id)
                .map(|e| e.status)
                .unwrap()
        };
        assert_eq!(final_status("job-1"), FileProgressStatus::Written);
        assert_eq!(final_status("job-2"), FileProgressStatus::Cancelled);
        assert_eq!(final_status("job-3"), FileProgressStatus::Cancelled);
        assert_eq!(final_status("job-4"), FileProgressStatus::Cancelled);
        assert_eq!(final_status("job-5"), FileProgressStatus::Cancelled);
    }

    #[tokio::test]
    async fn panic_in_one_job_becomes_error_and_does_not_kill_queue() {
        let dir = tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = ConversionQueue::new(
            1,
            Duration::from_millis(50),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        );

        let converter = Arc::new(|pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            if pdf.ends_with("paper-1.pdf") {
                panic!("corrupt stream exploded");
            }
            Ok(written_report(pdf, "/vault/Articles/paper-2.md"))
        });

        queue.enqueue_with(
            make_items(1..=2),
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );
        queue.wait_idle().await;

        let all = events.lock().unwrap();
        let err_ev = all
            .iter()
            .find(|e| e.id == "job-1" && e.status == FileProgressStatus::Error)
            .expect("expected panic to become an error event");
        assert!(
            err_ev
                .error
                .as_deref()
                .unwrap_or("")
                .contains("corrupt stream exploded"),
            "unexpected error text: {:?}",
            err_ev.error
        );

        let ok_ev = all
            .iter()
            .find(|e| e.id == "job-2" && e.status == FileProgressStatus::Written)
            .expect("expected worker to keep running after panic");
        assert_eq!(ok_ev.note.as_deref(), Some("/vault/Articles/paper-2.md"));
    }

    #[tokio::test]
    async fn batches_progress_events_and_flushes_on_drain() {
        let dir = tempdir().unwrap();
        let batches = Arc::new(Mutex::new(Vec::<Vec<ConversionProgressEvent>>::new()));
        let batches_c = Arc::clone(&batches);
        let queue = ConversionQueue::new(
            2,
            Duration::from_millis(80),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                batches_c.lock().unwrap().push(batch);
            }),
        );

        let converter = Arc::new(|pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            std::thread::sleep(Duration::from_millis(25));
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        // 10 items on 2 workers @ 25ms ≈ 125ms total -> at least 1 timer flush + drain flush,
        // and far fewer emit calls than the 30 individual events.
        queue.enqueue_with(
            make_items(1..=10),
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );
        queue.wait_idle().await;

        let recorded = batches.lock().unwrap();
        let total_events: usize = recorded.iter().map(Vec::len).sum();
        assert_eq!(total_events, 30);
        assert!(
            recorded.len() < total_events,
            "expected batched emissions, got {} batches for {} events",
            recorded.len(),
            total_events
        );
        assert!(
            recorded.iter().any(|b| b.len() > 1),
            "expected multi-event batches"
        );
    }

    #[tokio::test]
    async fn shares_library_within_and_across_overlapping_batches_then_reopens() {
        let dir = tempdir().unwrap();
        let queue = ConversionQueue::new(2, Duration::from_millis(50), Arc::new(|_| {}));

        let open_count = Arc::new(AtomicUsize::new(0));
        let open_count_c = Arc::clone(&open_count);
        let open_lib = Arc::new(move |p: &Path| {
            open_count_c.fetch_add(1, Ordering::SeqCst);
            Library::open(p)
        });

        let seen_ptrs = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let started_tx = Arc::new(Mutex::new(Some(started_tx)));
        let release_rx = Arc::new(Mutex::new(release_rx));

        let seen_c = Arc::clone(&seen_ptrs);
        let converter = Arc::new(move |pdf: &Path, _opts: &ConvertOptions, lib: &Library| {
            let name = pdf.file_name().unwrap().to_string_lossy().into_owned();
            let ptr = (lib as *const Library) as usize;
            seen_c.lock().unwrap().insert(name, ptr);
            if pdf.ends_with("paper-1.pdf") {
                if let Some(tx) = started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = release_rx.lock().unwrap().recv();
            }
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        // Batch 1 starts and holds paper-1 in flight.
        queue.enqueue_with(
            make_items(1..=2),
            sample_options(dir.path()),
            Arc::clone(&open_lib),
            Arc::clone(&converter),
        );
        tokio::task::spawn_blocking(move || started_rx.recv().unwrap())
            .await
            .unwrap();

        // Batch 2 arrives for the SAME destination while Batch 1 is still running.
        queue.enqueue_with(
            make_items(3..=5),
            sample_options(dir.path()),
            Arc::clone(&open_lib),
            Arc::clone(&converter),
        );

        release_tx.send(()).unwrap();
        queue.wait_idle().await;

        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        let first_round = seen_ptrs.lock().unwrap().clone();
        assert_eq!(first_round.len(), 5);
        // Jobs within the same batch share a `Library::new_batch()` handle;
        // overlapping batches get distinct batch handles over the same open Library.
        assert_eq!(first_round["paper-1.pdf"], first_round["paper-2.pdf"]);
        assert_eq!(first_round["paper-3.pdf"], first_round["paper-4.pdf"]);
        assert_eq!(first_round["paper-4.pdf"], first_round["paper-5.pdf"]);
        assert_ne!(first_round["paper-1.pdf"], first_round["paper-3.pdf"]);

        // After draining, a fresh batch opens a new Library.
        queue.enqueue_with(
            make_items(6..=6),
            sample_options(dir.path()),
            Arc::clone(&open_lib),
            Arc::clone(&converter),
        );
        queue.wait_idle().await;

        assert_eq!(open_count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn emits_written_skipped_and_error_with_details() {
        let dir = tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = ConversionQueue::new(
            2,
            Duration::from_millis(50),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        );

        let converter = Arc::new(|pdf: &Path, opts: &ConvertOptions, _lib: &Library| {
            assert!(opts.keep_alignment);
            assert!(!opts.no_images);
            assert!(opts.overwrite);
            assert!(!opts.crossref);

            let name = pdf.file_name().unwrap().to_string_lossy();
            match name.as_ref() {
                "ok.pdf" => Ok(ConvertReport {
                    source: pdf.to_path_buf(),
                    note: PathBuf::from("/vault/Articles/Paper.md"),
                    status: ConvertStatus::Written,
                    skip_reason: None,
                    title: Some("A Great Paper".to_string()),
                    figures: 3,
                    warnings: vec!["python engine slow".to_string()],
                }),
                "exists.pdf" => Ok(ConvertReport {
                    source: pdf.to_path_buf(),
                    note: PathBuf::from("/vault/Articles/Existing.md"),
                    status: ConvertStatus::Skipped,
                    skip_reason: Some(SkipReason::AlreadyExists),
                    title: Some("Existing".to_string()),
                    figures: 0,
                    warnings: vec!["already exists".to_string()],
                }),
                _ => anyhow::bail!("corrupt pdf header"),
            }
        });

        let items = vec![
            ConvertFileItem {
                id: "1".to_string(),
                path: "/tmp/ok.pdf".to_string(),
            },
            ConvertFileItem {
                id: "2".to_string(),
                path: "/tmp/exists.pdf".to_string(),
            },
            ConvertFileItem {
                id: "3".to_string(),
                path: "/tmp/bad.pdf".to_string(),
            },
        ];

        queue.enqueue_with(
            items,
            sample_options(dir.path()),
            Arc::new(Library::open),
            converter,
        );
        queue.wait_idle().await;

        let all = events.lock().unwrap();
        let ok_final = all
            .iter()
            .find(|e| e.id == "1" && e.status == FileProgressStatus::Written)
            .expect("missing written event");
        assert_eq!(ok_final.title.as_deref(), Some("A Great Paper"));
        assert_eq!(ok_final.figures, Some(3));
        assert_eq!(ok_final.warnings, vec!["python engine slow"]);
        assert_eq!(ok_final.note.as_deref(), Some("/vault/Articles/Paper.md"));

        let skip_final = all
            .iter()
            .find(|e| e.id == "2" && e.status == FileProgressStatus::Skipped)
            .expect("missing skipped event");
        assert_eq!(
            skip_final.note.as_deref(),
            Some("/vault/Articles/Existing.md")
        );
        assert_eq!(skip_final.skip_reason, Some(SkipReason::AlreadyExists));
        let json = serde_json::to_value(skip_final).unwrap();
        assert_eq!(json["skipReason"], "already_exists");
        assert_eq!(skip_final.warnings, vec!["already exists"]);

        let err_final = all
            .iter()
            .find(|e| e.id == "3" && e.status == FileProgressStatus::Error)
            .expect("missing error event");
        assert_eq!(err_final.error.as_deref(), Some("corrupt pdf header"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn preserves_per_job_event_order_across_busy_batches_and_concurrent_cancel() {
        let dir = tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = Arc::new(ConversionQueue::new(
            6,
            Duration::from_millis(5),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        ));

        let converter = Arc::new(|pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            std::thread::yield_now();
            Ok(written_report(pdf, "/vault/Articles/out.md"))
        });

        let opts = sample_options(dir.path());
        let all_ids = Arc::new(Mutex::new(Vec::<String>::new()));
        let mut submitters = Vec::new();
        for producer in 0..4usize {
            let queue = Arc::clone(&queue);
            let opts = opts.clone();
            let converter = Arc::clone(&converter);
            let all_ids = Arc::clone(&all_ids);
            submitters.push(tokio::spawn(async move {
                for batch_idx in 0..30usize {
                    let mut items = Vec::with_capacity(4);
                    for j in 0..4usize {
                        let id = format!("p{producer}-b{batch_idx}-j{j}");
                        all_ids.lock().unwrap().push(id.clone());
                        items.push(ConvertFileItem {
                            id,
                            path: format!("/tmp/p{producer}-{batch_idx}-{j}.pdf"),
                        });
                    }
                    let maybe_cancel_id = items[3].id.clone();
                    queue.enqueue_with(
                        items,
                        opts.clone(),
                        Arc::new(Library::open),
                        Arc::clone(&converter),
                    );
                    if batch_idx % 2 == 0 {
                        queue.cancel(Some(vec![maybe_cancel_id]));
                    }
                    tokio::task::yield_now().await;
                }
            }));
        }

        for h in submitters {
            h.await.unwrap();
        }
        queue.wait_idle().await;

        let recorded = events.lock().unwrap();
        let mut by_id: HashMap<&str, Vec<FileProgressStatus>> = HashMap::new();
        for ev in recorded.iter() {
            by_id.entry(ev.id.as_str()).or_default().push(ev.status);
        }

        let expected_ids = all_ids.lock().unwrap();
        assert_eq!(by_id.len(), expected_ids.len());
        for id in expected_ids.iter() {
            let seq = by_id
                .get(id.as_str())
                .unwrap_or_else(|| panic!("missing events for {id}"));
            let valid = seq.as_slice()
                == [
                    FileProgressStatus::Queued,
                    FileProgressStatus::Converting,
                    FileProgressStatus::Written,
                ]
                || seq.as_slice() == [FileProgressStatus::Queued, FileProgressStatus::Cancelled];
            assert!(valid, "invalid event sequence for {id}: {seq:?}");
        }
    }

    #[tokio::test]
    async fn failed_library_open_does_not_poison_new_batch_submitted_meanwhile() {
        let dir = tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = ConversionQueue::new(
            1,
            Duration::from_millis(20),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        );

        let attempts = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let started_tx = Arc::new(Mutex::new(Some(started_tx)));
        let release_rx = Arc::new(Mutex::new(release_rx));

        let attempts_c = Arc::clone(&attempts);
        let open_lib = Arc::new(move |p: &Path| {
            let n = attempts_c.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                if let Some(tx) = started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = release_rx.lock().unwrap().recv();
                anyhow::bail!("transient mount error");
            }
            Library::open(p)
        });

        let converter = Arc::new(|pdf: &Path, _opts: &ConvertOptions, _lib: &Library| {
            Ok(written_report(pdf, "/vault/Articles/recovered.md"))
        });

        // Batch 1 starts and blocks inside its failing Library::open while b1-2 stays queued.
        queue.enqueue_with(
            vec![
                ConvertFileItem {
                    id: "b1-1".into(),
                    path: "/tmp/b1-1.pdf".into(),
                },
                ConvertFileItem {
                    id: "b1-2".into(),
                    path: "/tmp/b1-2.pdf".into(),
                },
            ],
            sample_options(dir.path()),
            Arc::clone(&open_lib),
            Arc::clone(&converter),
        );

        tokio::task::spawn_blocking(move || started_rx.recv().unwrap())
            .await
            .unwrap();

        // Batch 2 (retry / new batch) arrives for the SAME destination while Batch 1 is still active.
        queue.enqueue_with(
            vec![ConvertFileItem {
                id: "b2-1".into(),
                path: "/tmp/b2-1.pdf".into(),
            }],
            sample_options(dir.path()),
            Arc::clone(&open_lib),
            Arc::clone(&converter),
        );

        // Let Batch 1's Library::open fail.
        release_tx.send(()).unwrap();
        queue.wait_idle().await;

        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        let all = events.lock().unwrap();
        let final_status = |id: &str| {
            all.iter()
                .rev()
                .find(|e| e.id == id)
                .map(|e| e.status)
                .unwrap()
        };
        assert_eq!(final_status("b1-1"), FileProgressStatus::Error);
        assert_eq!(final_status("b1-2"), FileProgressStatus::Error);
        assert_eq!(final_status("b2-1"), FileProgressStatus::Written);
    }

    fn write_test_pdf(path: &Path, title: &str, body: &str) {
        let stream = format!("BT\n/F1 20 Tf\n72 720 Td\n({title}) Tj\n/F1 11 Tf\n0 -36 Td\n({body}) Tj\nET\n");
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            format!("5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n", stream.len(), stream),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for obj in &objects {
            offsets.push(pdf.len());
            pdf.push_str(obj);
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
        for off in offsets {
            pdf.push_str(&format!("{off:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
        std::fs::write(path, pdf.as_bytes()).unwrap();
    }

    #[tokio::test]
    async fn overlapping_batches_allow_overwrite_and_recreate_deleted_notes_with_real_library() {
        let dir = tempdir().unwrap();
        let vault = dir.path().join("vault");
        let slow_pdf = dir.path().join("slow.pdf");
        let target_pdf = dir.path().join("target.pdf");
        write_test_pdf(&slow_pdf, "Slow Unrelated", "Keeps library slot open.");
        write_test_pdf(&target_pdf, "Target Paper", "Real PDF body.");

        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));
        let events_c = Arc::clone(&events);
        let queue = ConversionQueue::new(
            2,
            Duration::from_millis(20),
            Arc::new(move |batch: Vec<ConversionProgressEvent>| {
                events_c.lock().unwrap().extend(batch);
            }),
        );

        let (slow_started_tx, slow_started_rx) = std::sync::mpsc::channel();
        let (slow_release_tx, slow_release_rx) = std::sync::mpsc::channel();
        let slow_started_tx = Arc::new(Mutex::new(Some(slow_started_tx)));
        let slow_release_rx = Arc::new(Mutex::new(slow_release_rx));

        let (b1_done_tx, b1_done_rx) = std::sync::mpsc::channel();
        let b1_done_tx = Arc::new(Mutex::new(Some(b1_done_tx)));

        let converter = Arc::new(move |pdf: &Path, opts: &ConvertOptions, lib: &Library| {
            if pdf.ends_with("slow.pdf") {
                if let Some(tx) = slow_started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = slow_release_rx.lock().unwrap().recv();
                return folio_cli::convert_file_in(pdf, opts, lib);
            }
            let res = folio_cli::convert_file_in(pdf, opts, lib);
            if let Some(tx) = b1_done_tx.lock().unwrap().take() {
                let _ = tx.send(res.as_ref().ok().map(|r| r.note.clone()));
            }
            res
        });

        let opts_no_ow = ConvertOptions {
            vault: vault.clone(),
            folder: "Articles".into(),
            keep_alignment: false,
            no_images: true,
            overwrite: false,
            crossref: false,
        };
        let opts_ow = ConvertOptions {
            overwrite: true,
            ..opts_no_ow.clone()
        };

        // Batch 1: slow job keeps the destination LibrarySlot alive while target.pdf finishes.
        queue.enqueue_with(
            vec![
                ConvertFileItem {
                    id: "slow".into(),
                    path: slow_pdf.to_string_lossy().into_owned(),
                },
                ConvertFileItem {
                    id: "b1-target".into(),
                    path: target_pdf.to_string_lossy().into_owned(),
                },
            ],
            opts_no_ow.clone(),
            Arc::new(Library::open),
            Arc::clone(&converter),
        );

        tokio::task::spawn_blocking(move || slow_started_rx.recv().unwrap())
            .await
            .unwrap();
        let first_note = tokio::task::spawn_blocking(move || b1_done_rx.recv().unwrap())
            .await
            .unwrap()
            .expect("b1-target must write a note");
        assert!(first_note.is_file());

        // Finding 3(a): While slow job is STILL running, user enables overwrite and re-submits target.pdf.
        queue.enqueue_with(
            vec![ConvertFileItem {
                id: "b2-overwrite".into(),
                path: target_pdf.to_string_lossy().into_owned(),
            }],
            opts_ow,
            Arc::new(Library::open),
            Arc::clone(&converter),
        );
        // Wait for b2-overwrite to finish before deleting the note for 3(b).
        loop {
            let done = events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.id == "b2-overwrite" && e.status == FileProgressStatus::Written);
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        // Finding 3(b): User deletes the note on disk while slow job is STILL running,
        // then submits Batch 3 with overwrite OFF -> must recreate the note!
        std::fs::remove_file(&first_note).unwrap();
        queue.enqueue_with(
            vec![ConvertFileItem {
                id: "b3-recreate".into(),
                path: target_pdf.to_string_lossy().into_owned(),
            }],
            opts_no_ow,
            Arc::new(Library::open),
            Arc::clone(&converter),
        );

        slow_release_tx.send(()).unwrap();
        queue.wait_idle().await;

        let all = events.lock().unwrap();
        let final_status = |id: &str| {
            all.iter()
                .rev()
                .find(|e| e.id == id)
                .map(|e| e.status)
                .unwrap()
        };
        assert_eq!(final_status("b1-target"), FileProgressStatus::Written);
        assert_eq!(final_status("b2-overwrite"), FileProgressStatus::Written);
        assert_eq!(final_status("b3-recreate"), FileProgressStatus::Written);
        assert!(first_note.is_file(), "deleted note must have been recreated");
    }

    #[tokio::test]
    async fn each_batch_is_one_live_job_whatever_happens_to_its_files() {
        use folio_cli::live::{JobPhase, LiveFile, LivePayload};

        let dir = tempdir().unwrap();
        let live_dir = dir.path().join("live");
        let mut live = LiveFile::create_in(&live_dir).unwrap();
        let queue = ConversionQueue::new(2, Duration::from_millis(20), Arc::new(|_| {}))
            .with_batch_observer(live_batches(move || LiveWriter::in_dir(live_dir.clone())));
        let convert = Arc::new(|pdf: &Path, _: &ConvertOptions, _: &Library| {
            if pdf.ends_with("paper-3.pdf") {
                anyhow::bail!("broken");
            }
            Ok(written_report(pdf, &format!("{}.md", pdf.display())))
        });
        queue.enqueue_with(make_items(4..=53), sample_options(dir.path()), Arc::new(Library::open), Arc::clone(&convert));
        queue.enqueue_with(make_items(1..=3), sample_options(dir.path()), Arc::new(Library::open), Arc::clone(&convert));
        queue.wait_idle().await;

        let ends = |live: &mut LiveFile| -> Vec<(String, JobPhase, usize, usize)> {
            live.poll_events()
                .into_iter()
                .filter_map(|event| match event.payload {
                    LivePayload::Job { origin: JobOrigin::App, phase, inputs, outputs, .. } => {
                        Some((event.run, phase, inputs.len(), outputs.len()))
                    }
                    _ => None,
                })
                .collect()
        };
        // The last report is told right after the queue becomes idle.
        let settle = Duration::from_millis(60);
        tokio::time::sleep(settle).await;
        let mut jobs = ends(&mut live);
        assert_eq!(jobs.len(), 4, "{jobs:?}");
        jobs.sort_by_key(|(_, phase, inputs, _)| (*phase != JobPhase::Started, *inputs));
        assert_eq!((jobs[0].2, jobs[1].2), (3, 50));
        // The failed batch names the file that failed and the notes it did write.
        assert_eq!((jobs[2].1, jobs[2].2, jobs[2].3), (JobPhase::Failed, 1, 2));
        assert_eq!((jobs[3].1, jobs[3].2, jobs[3].3), (JobPhase::Done, 50, 50));
        assert_eq!((&jobs[0].0, &jobs[1].0), (&jobs[2].0, &jobs[3].0));

        // All cancelled before starting: still told once.
        let slow = Arc::new(|pdf: &Path, _: &ConvertOptions, _: &Library| {
            std::thread::sleep(Duration::from_millis(150));
            Ok(written_report(pdf, "/n.md"))
        });
        queue.enqueue_with(make_items(1..=2), sample_options(dir.path()), Arc::new(Library::open), Arc::clone(&slow));
        tokio::time::sleep(Duration::from_millis(50)).await;
        queue.enqueue_with(make_items(7..=9), sample_options(dir.path()), Arc::new(Library::open), slow);
        queue.cancel(Some(vec!["job-7".into(), "job-8".into(), "job-9".into()]));
        queue.wait_idle().await;
        tokio::time::sleep(settle).await;
        let jobs = ends(&mut live);
        assert_eq!(jobs.iter().filter(|j| j.1 == JobPhase::Failed).count(), 1);
        assert_eq!(jobs.iter().filter(|j| j.1 == JobPhase::Done).count(), 1);
    }
}
