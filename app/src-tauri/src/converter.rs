//! Bounded-concurrency conversion queue running off the UI thread.
//!
//! Runs up to `MAX_CONCURRENT_CONVERSIONS` (2) blocking conversions at once
//! via `tokio::sync::Semaphore` + `tokio::task::spawn_blocking`, emitting
//! typed progress events on every state transition.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_cli::{ConvertOptions, ConvertReport, ConvertStatus};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

pub const MAX_CONCURRENT_CONVERSIONS: usize = 2;
pub const PROGRESS_EVENT: &str = "conversion-progress";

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionProgressEvent {
    pub id: String,
    pub source: String,
    pub status: FileProgressStatus,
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
            note: None,
            title: None,
            figures: None,
            warnings: Vec::new(),
            error: Some(message),
        }
    }
}

/// Shared queue enforcing `MAX_CONCURRENT_CONVERSIONS` across all batches.
pub struct ConversionQueue {
    semaphore: Arc<Semaphore>,
}

impl Default for ConversionQueue {
    fn default() -> Self {
        Self::new(MAX_CONCURRENT_CONVERSIONS)
    }
}

impl ConversionQueue {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
        }
    }

    /// Enqueue a batch of files for background conversion.
    ///
    /// Emits `Queued` immediately for every file in order, then spawns a task
    /// per file that acquires a semaphore permit, emits `Converting`, runs
    /// `convert_fn` inside `spawn_blocking`, and emits the terminal event.
    pub fn enqueue<F, E>(
        &self,
        items: Vec<ConvertFileItem>,
        options: ConvertOptions,
        convert_fn: Arc<F>,
        emit: Arc<E>,
    ) -> Vec<JoinHandle<()>>
    where
        F: Fn(&Path, &ConvertOptions) -> anyhow::Result<ConvertReport> + Send + Sync + 'static,
        E: Fn(ConversionProgressEvent) + Send + Sync + 'static,
    {
        let mut handles = Vec::with_capacity(items.len());

        for item in items {
            emit(ConversionProgressEvent::queued(
                item.id.clone(),
                item.path.clone(),
            ));

            let semaphore = Arc::clone(&self.semaphore);
            let convert_fn = Arc::clone(&convert_fn);
            let emit = Arc::clone(&emit);
            let opts = options.clone();

            let handle = tokio::spawn(async move {
                let Ok(_permit) = semaphore.acquire_owned().await else {
                    emit(ConversionProgressEvent::error(
                        item.id,
                        item.path,
                        "conversion queue closed".to_string(),
                    ));
                    return;
                };

                emit(ConversionProgressEvent::converting(
                    item.id.clone(),
                    item.path.clone(),
                ));

                let pdf_path = PathBuf::from(&item.path);
                let result = tokio::task::spawn_blocking(move || convert_fn(&pdf_path, &opts)).await;

                let event = match result {
                    Ok(Ok(report)) => {
                        ConversionProgressEvent::from_report(item.id, item.path, report)
                    }
                    Ok(Err(err)) => {
                        ConversionProgressEvent::error(item.id, item.path, format!("{err:#}"))
                    }
                    Err(join_err) => ConversionProgressEvent::error(
                        item.id,
                        item.path,
                        format!("conversion worker failed: {join_err}"),
                    ),
                };

                emit(event);
            });

            handles.push(handle);
        }

        handles
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    fn sample_options() -> ConvertOptions {
        ConvertOptions {
            vault: PathBuf::from("/vault"),
            folder: "Articles".to_string(),
            keep_alignment: true,
            no_images: false,
            overwrite: true,
            crossref: false,
        }
    }

    #[tokio::test]
    async fn enforces_max_two_concurrent_conversions() {
        let queue = ConversionQueue::default();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));

        let active_c = Arc::clone(&active);
        let peak_c = Arc::clone(&peak);
        let converter = Arc::new(move |pdf: &Path, _opts: &ConvertOptions| {
            let now = active_c.fetch_add(1, Ordering::SeqCst) + 1;
            peak_c.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(40));
            active_c.fetch_sub(1, Ordering::SeqCst);

            Ok(ConvertReport {
                source: pdf.to_path_buf(),
                note: PathBuf::from("/vault/Articles/out.md"),
                status: ConvertStatus::Written,
                title: Some("Sample".to_string()),
                figures: 2,
                warnings: vec![],
            })
        });

        let events_c = Arc::clone(&events);
        let emit = Arc::new(move |ev: ConversionProgressEvent| {
            events_c.lock().unwrap().push(ev);
        });

        let items: Vec<ConvertFileItem> = (1..=6)
            .map(|i| ConvertFileItem {
                id: format!("job-{i}"),
                path: format!("/tmp/paper-{i}.pdf"),
            })
            .collect();

        let handles = queue.enqueue(items, sample_options(), converter, emit);
        for h in handles {
            h.await.unwrap();
        }

        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(peak.load(Ordering::SeqCst) <= MAX_CONCURRENT_CONVERSIONS);
        assert_eq!(peak.load(Ordering::SeqCst), MAX_CONCURRENT_CONVERSIONS);

        let all = events.lock().unwrap();
        // 6 items * 3 transitions (queued, converting, written)
        assert_eq!(all.len(), 18);
        assert_eq!(
            all.iter()
                .filter(|e| e.status == FileProgressStatus::Queued)
                .count(),
            6
        );
        assert_eq!(
            all.iter()
                .filter(|e| e.status == FileProgressStatus::Written)
                .count(),
            6
        );
    }

    #[tokio::test]
    async fn emits_written_skipped_and_error_with_details() {
        let queue = ConversionQueue::default();
        let events = Arc::new(Mutex::new(Vec::<ConversionProgressEvent>::new()));

        let converter = Arc::new(|pdf: &Path, opts: &ConvertOptions| {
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
                    title: Some("A Great Paper".to_string()),
                    figures: 3,
                    warnings: vec!["python engine slow".to_string()],
                }),
                "exists.pdf" => Ok(ConvertReport {
                    source: pdf.to_path_buf(),
                    note: PathBuf::from("/vault/Articles/Existing.md"),
                    status: ConvertStatus::Skipped,
                    title: Some("Existing".to_string()),
                    figures: 0,
                    warnings: vec!["already exists".to_string()],
                }),
                _ => anyhow::bail!("corrupt pdf header"),
            }
        });

        let events_c = Arc::clone(&events);
        let emit = Arc::new(move |ev: ConversionProgressEvent| {
            events_c.lock().unwrap().push(ev);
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

        let handles = queue.enqueue(items, sample_options(), converter, emit);
        for h in handles {
            h.await.unwrap();
        }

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
        assert_eq!(skip_final.note.as_deref(), Some("/vault/Articles/Existing.md"));
        assert_eq!(skip_final.warnings, vec!["already exists"]);

        let err_final = all
            .iter()
            .find(|e| e.id == "3" && e.status == FileProgressStatus::Error)
            .expect("missing error event");
        assert_eq!(err_final.error.as_deref(), Some("corrupt pdf header"));
    }
}
