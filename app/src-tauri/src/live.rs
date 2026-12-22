//! App-side live event tailer.
//!
//! Creates `<state>/live/<pid>-<random>.jsonl` at startup (clearing stale files),
//! tails complete JSON lines off the UI thread roughly every 250 ms, validates
//! every event, emits batches as the Tauri event `live-events`, and deletes the
//! live file on exit.

use std::io;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub(crate) use folio_cli::live::MAX_EVENT_PATHS;
use folio_cli::live::{
    LiveEvent, LiveFile, LivePayload, LIVE_EVENT_VERSION, VALID_JOB_TOOLS, VALID_SHOW_TOOLS,
};
use folio_flow::is_valid_id;

pub const LIVE_EVENTS_EVENT: &str = "live-events";
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(250);

const MAX_RUN_ID_LEN: usize = 128;
const MAX_MESSAGE_CHARS: usize = 2000;

/// Validate one parsed live event before forwarding it to the UI.
///
/// Ignores unknown versions/tools, malformed paths, non-existent targets,
/// symlinks leading to non-document files, and invalid page numbers.
pub fn validate_event(mut event: LiveEvent) -> Option<LiveEvent> {
    if event.v != LIVE_EVENT_VERSION {
        return None;
    }
    if event.run.trim().is_empty() || event.run.len() > MAX_RUN_ID_LEN {
        return None;
    }

    match &mut event.payload {
        LivePayload::Open { path, page } => {
            if *page == Some(0) {
                return None;
            }
            if !is_existing_document(path) {
                return None;
            }
        }
        LivePayload::Show { tool, files } => {
            if !VALID_SHOW_TOOLS.contains(&tool.as_str()) {
                return None;
            }
            if files.len() > MAX_EVENT_PATHS {
                return None;
            }
            if !files.iter().all(|f| is_existing_document(f)) {
                return None;
            }
        }
        LivePayload::Job {
            tool,
            inputs,
            outputs,
            message,
            ..
        } => {
            if !VALID_JOB_TOOLS.contains(&tool.as_str()) {
                return None;
            }
            if inputs.len() > MAX_EVENT_PATHS || outputs.len() > MAX_EVENT_PATHS {
                return None;
            }
            if !inputs.iter().all(|p| is_safe_abs_path(p))
                || !outputs.iter().all(|p| is_safe_abs_path(p))
            {
                return None;
            }
            if let Some(msg) = message.as_mut() {
                if msg.chars().count() > MAX_MESSAGE_CHARS {
                    let truncated: String = msg.chars().take(MAX_MESSAGE_CHARS).collect();
                    *msg = truncated;
                }
            }
        }
        LivePayload::Flows { id, .. } => {
            if id.as_deref().is_some_and(|id| !is_valid_id(id)) {
                return None;
            }
        }
        LivePayload::Run { flow, files, .. } => {
            if !is_valid_id(flow)
                || files.len() > MAX_EVENT_PATHS
                || !files.iter().all(|f| is_existing_document(f))
            {
                return None;
            }
        }
    }

    Some(event)
}

fn is_safe_abs_path(raw: &str) -> bool {
    if raw.is_empty() || raw.contains('\0') {
        return false;
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return false;
    }
    // Reject network UNC paths on Windows to avoid touching remote shares from
    // untrusted live events.
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)) {
            return false;
        }
    }
    true
}

fn is_document_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("md"))
}

/// Only existing `.pdf` or `.md` regular files (checking the canonical target
/// too so a symlink cannot point at a script or arbitrary file).
pub(crate) fn is_existing_document(raw: &str) -> bool {
    if !is_safe_abs_path(raw) {
        return false;
    }
    let path = Path::new(raw);
    if !is_document_ext(path) {
        return false;
    }
    path.canonicalize()
        .is_ok_and(|target| target.is_file() && is_document_ext(&target))
}

/// Background watcher owning this app instance's live file.
pub struct LiveWatcher {
    path: PathBuf,
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl LiveWatcher {
    /// Create a live file in the default live directory and start tailing it
    /// off the UI thread.
    pub fn start<E>(poll_interval: Duration, emit: E) -> io::Result<Self>
    where
        E: Fn(Vec<LiveEvent>) + Send + 'static,
    {
        let file = LiveFile::create()?;
        Ok(Self::spawn(file, poll_interval, emit))
    }

    /// Create a live file in `dir` and start tailing it off the UI thread.
    pub fn start_in<E>(dir: &Path, poll_interval: Duration, emit: E) -> io::Result<Self>
    where
        E: Fn(Vec<LiveEvent>) + Send + 'static,
    {
        let file = LiveFile::create_in(dir)?;
        Ok(Self::spawn(file, poll_interval, emit))
    }

    fn spawn<E>(mut file: LiveFile, poll_interval: Duration, emit: E) -> Self
    where
        E: Fn(Vec<LiveEvent>) + Send + 'static,
    {
        let path = file.path().to_path_buf();
        let interval = poll_interval.max(Duration::from_millis(10));
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("folio-live-tailer".into())
            .spawn(move || {
                let (lock, cvar) = &*stop_bg;
                loop {
                    let batch: Vec<LiveEvent> = file
                        .poll_events()
                        .into_iter()
                        .filter_map(validate_event)
                        .collect();
                    if !batch.is_empty() {
                        emit(batch);
                    }

                    let stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if *stopped {
                        break;
                    }
                    let (stopped, _) = cvar
                        .wait_timeout(stopped, interval)
                        .unwrap_or_else(|e| e.into_inner());
                    if *stopped {
                        break;
                    }
                }
                // `file` drops here, closing its handle and deleting the live file.
                drop(file);
            })
            .expect("failed to spawn folio-live-tailer thread");

        Self {
            path,
            stop,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stop the tailer thread and delete the live file. Safe to call more than once.
    pub fn stop(&self) {
        let (lock, cvar) = &*self.stop;
        {
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
        }
        cvar.notify_all();
        if let Some(handle) = self
            .handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for LiveWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_cli::live::{JobOrigin, JobPhase, LiveWriter};
    use std::fs;
    use std::time::Instant;

    fn abs(path: &Path) -> String {
        std::path::absolute(path)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn validates_open_show_job_and_rejects_unsafe_events() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        let md = dir.path().join("note.md");
        let script = dir.path().join("evil.sh");
        let folder_pdf = dir.path().join("dir.pdf");
        fs::write(&pdf, b"%PDF-1.4").unwrap();
        fs::write(&md, b"# note").unwrap();
        fs::write(&script, b"#!/bin/sh").unwrap();
        fs::create_dir(&folder_pdf).unwrap();

        // Valid open for .pdf and .md.
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Open {
                path: abs(&pdf),
                page: Some(2),
            }
        ))
        .is_some());
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Open {
                path: abs(&md),
                page: None,
            }
        ))
        .is_some());

        // Rejected open cases: page 0, missing, relative, wrong ext, directory.
        for bad in [
            LivePayload::Open {
                path: abs(&pdf),
                page: Some(0),
            },
            LivePayload::Open {
                path: abs(&dir.path().join("missing.pdf")),
                page: None,
            },
            LivePayload::Open {
                path: "relative.pdf".into(),
                page: None,
            },
            LivePayload::Open {
                path: abs(&script),
                page: None,
            },
            LivePayload::Open {
                path: abs(&folder_pdf),
                page: None,
            },
        ] {
            assert!(
                validate_event(LiveEvent::new("r1", bad.clone())).is_none(),
                "expected rejection for {bad:?}"
            );
        }

        // Valid and invalid show events (including every 0.5 tool id).
        for tool in [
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
        ] {
            assert!(
                validate_event(LiveEvent::new(
                    "r1",
                    LivePayload::Show {
                        tool: tool.into(),
                        files: vec![abs(&pdf)],
                    }
                ))
                .is_some(),
                "expected {tool} to be accepted"
            );
        }
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Show {
                tool: "unknown-tool".into(),
                files: vec![],
            }
        ))
        .is_none());
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Show {
                tool: "protect-pdf".into(),
                files: vec![abs(&script)],
            }
        ))
        .is_none());

        // Flows: ids that could be paths and files that are not documents are refused.
        let run = |flow: &str, file: String| {
            validate_event(LiveEvent::new(
                "r1",
                LivePayload::Run { origin: JobOrigin::Cli, flow: flow.into(), files: vec![file] },
            ))
        };
        assert!(run("a1b2", abs(&pdf)).is_some());
        assert!(run("../a1b2", abs(&pdf)).is_none());
        assert!(run("a1b2", abs(&script)).is_none());
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Flows { id: Some("a/b".into()), change: None }
        ))
        .is_none());

        // Valid and invalid job events.
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Job {
                origin: JobOrigin::Cli,
                tool: "merge".into(),
                phase: JobPhase::Started,
                inputs: vec![abs(&pdf)],
                outputs: vec![],
                done: 0,
                total: 1,
                message: None,
            }
        ))
        .is_some());
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Job {
                origin: JobOrigin::Cli,
                tool: "rm-rf".into(),
                phase: JobPhase::Started,
                inputs: vec![],
                outputs: vec![],
                done: 0,
                total: 1,
                message: None,
            }
        ))
        .is_none());
        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Job {
                origin: JobOrigin::Cli,
                tool: "merge".into(),
                phase: JobPhase::Started,
                inputs: vec!["relative.pdf".into()],
                outputs: vec![],
                done: 0,
                total: 1,
                message: None,
            }
        ))
        .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_with_pdf_name_pointing_to_script() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        fs::write(&script, b"#!/bin/sh").unwrap();
        let fake_pdf = dir.path().join("innocent.pdf");
        symlink(&script, &fake_pdf).unwrap();

        assert!(validate_event(LiveEvent::new(
            "r1",
            LivePayload::Open {
                path: abs(&fake_pdf),
                page: None,
            }
        ))
        .is_none());
    }

    #[test]
    fn watcher_tails_batches_off_main_thread_and_deletes_live_file_on_stop() {
        let dir = tempfile::tempdir().unwrap();
        let live_dir = dir.path().join("live");
        let pdf = dir.path().join("doc.pdf");
        fs::write(&pdf, b"%PDF-1.4").unwrap();

        let received = Arc::new(Mutex::new(Vec::<Vec<LiveEvent>>::new()));
        let received_c = Arc::clone(&received);

        let watcher = LiveWatcher::start_in(&live_dir, Duration::from_millis(25), move |batch| {
            received_c.lock().unwrap().push(batch);
        })
        .unwrap();
        let live_path = watcher.path().to_path_buf();
        assert!(live_path.is_file());

        let writer = LiveWriter::in_dir(live_dir.clone());
        // Emit one invalid event (missing file) and two valid ones.
        writer.emit(LivePayload::Open {
            path: abs(&dir.path().join("missing.pdf")),
            page: None,
        });
        writer.emit(LivePayload::Open {
            path: abs(&pdf),
            page: Some(1),
        });
        writer.emit(LivePayload::Flows { id: None, change: None });

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let count: usize = received.lock().unwrap().iter().map(Vec::len).sum();
            if count >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }

        let flat: Vec<LiveEvent> = received
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .cloned()
            .collect();
        assert_eq!(flat.len(), 2);
        assert!(matches!(flat[0].payload, LivePayload::Open { page: Some(1), .. }));
        assert_eq!(flat[1].payload, LivePayload::Flows { id: None, change: None });

        watcher.stop();
        assert!(!live_path.exists(), "live file must be deleted on stop");
    }
}
