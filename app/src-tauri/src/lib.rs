pub mod agent;
pub mod config;
pub mod converter;
pub mod flows;
pub mod live;
pub mod merger;
pub mod notes;
pub mod obsidian;
pub mod pdf_tools;
pub mod pdf_view;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_cli::inputs::Expansion;
use folio_cli::live::{LivePayload, LiveWriter};
use folio_cli::ConvertOptions;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::agent::{AgentInfo, AgentManager, AgentSendRequest, AGENT_EVENT};
use crate::config::AppConfig;
use crate::converter::{
    default_worker_count, ConversionProgressEvent, ConversionQueue, ConvertBatchRequest,
    DEFAULT_FLUSH_INTERVAL, PROGRESS_EVENT,
};
use crate::merger::{MergeError, MergeReport, Merger, PdfSummary, MERGE_PROGRESS_EVENT};
use crate::notes::{NoteDocument, NoteError, NoteSummary};
use crate::pdf_tools::{
    EditReportDto, NumberPagesPdfRequest, OrganizePdfRequest, PdfInfoDto, PdfToolError, PdfTools,
    PlannedPartDto, ProtectPdfRequest, RotatePdfRequest, SecurityReportDto, SplitPdfRequest,
    SplitPlanRequest, SplitReportDto, StampInput, UnlockPdfRequest, WatermarkPdfRequest,
    EDIT_PROGRESS_EVENT, SPLIT_PROGRESS_EVENT,
};
use crate::pdf_view::{PageSearchHitsDto, PdfViewInfo, PdfViewStore, TextLineDto};

struct AppState {
    queue: ConversionQueue,
    merger: Merger,
    pdf_tools: PdfTools,
    pdf_views: PdfViewStore,
    live: Option<live::LiveWatcher>,
    agent: Arc<AgentManager>,
}

#[tauri::command]
fn get_config() -> Result<AppConfig, String> {
    config::load().map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn save_config(config: AppConfig) -> Result<AppConfig, String> {
    config::save(&config).map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn default_destination(app: AppHandle) -> Option<String> {
    app.path()
        .document_dir()
        .ok()
        .map(|dir| dir.join("Folio").to_string_lossy().into_owned())
}

#[tauri::command]
async fn expand_inputs(paths: Vec<String>) -> Result<Expansion, String> {
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tokio::task::spawn_blocking(move || folio_cli::inputs::expand(&path_bufs))
        .await
        .map_err(|err| format!("failed to expand inputs: {err}"))
}

#[tauri::command]
async fn convert_files(
    state: State<'_, AppState>,
    request: ConvertBatchRequest,
) -> Result<(), String> {
    if request.files.is_empty() {
        return Ok(());
    }

    let cfg = config::load().map_err(|err| format!("{err:#}"))?;
    let vault = cfg
        .vault
        .map(PathBuf::from)
        .ok_or_else(|| "Destination folder is not configured".to_string())?;

    let options = ConvertOptions {
        vault,
        folder: cfg.folder,
        keep_alignment: request.keep_alignment,
        no_images: request.no_images,
        overwrite: request.overwrite,
        crossref: false,
    };

    state.queue.enqueue(request.files, options);
    Ok(())
}

#[tauri::command]
fn cancel_conversions(state: State<'_, AppState>, ids: Option<Vec<String>>) -> usize {
    state.queue.cancel(ids)
}

#[tauri::command]
fn open_in_obsidian(app: AppHandle, note_path: String) -> Result<(), String> {
    let uri = obsidian::build_open_uri(Path::new(&note_path)).map_err(|err| format!("{err:#}"))?;
    app.opener()
        .open_url(uri, None::<&str>)
        .map_err(|err| format!("failed to open Obsidian URI: {err}"))
}

/// Where the notes live, once a destination is configured.
fn destination() -> Result<Option<PathBuf>, String> {
    let cfg = config::load().map_err(|err| format!("{err:#}"))?;
    Ok(cfg.vault.map(|vault| PathBuf::from(vault).join(cfg.folder)))
}

/// Runs file work away from the UI thread.
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
async fn list_notes() -> Result<Vec<NoteSummary>, String> {
    off_thread(|| Ok(destination()?.map_or_else(Vec::new, |dir| notes::list(&dir)))).await?
}

#[tauri::command]
async fn read_note(path: PathBuf) -> Result<NoteDocument, NoteError> {
    off_thread(move || notes::read(&path)).await.map_err(NoteError::Io)?
}

#[tauri::command]
async fn read_note_image(note_path: PathBuf, target: String) -> Result<tauri::ipc::Response, NoteError> {
    off_thread(move || {
        // Without a readable config, only the note's own folder is allowed.
        let destination = destination().unwrap_or_default();
        notes::read_image(&note_path, &target, destination.as_deref())
    })
    .await
    .map_err(NoteError::Io)?
    .map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn resolve_note_link(note_path: PathBuf, target: String) -> Result<Option<String>, String> {
    off_thread(move || {
        let destination = destination().unwrap_or_default();
        notes::resolve_link(&note_path, &target, destination.as_deref()).map(|path| notes::display_path(&path))
    })
    .await
}

#[tauri::command]
fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    let url = notes::external_url(&url).ok_or_else(|| "only web and mail links can be opened".to_string())?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| format!("failed to open the link: {err}"))
}

#[tauri::command]
async fn inspect_pdfs(paths: Vec<String>) -> Result<Vec<PdfSummary>, String> {
    off_thread(move || merger::inspect(paths)).await
}

#[tauri::command]
async fn merge_pdfs(
    app: AppHandle,
    state: State<'_, AppState>,
    inputs: Vec<String>,
    output: String,
) -> Result<MergeReport, MergeError> {
    // Reserved before leaving this thread, so that a cancel right after counts.
    let job = state.merger.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_live(inputs, output, &live, |progress| {
            let _ = app.emit(MERGE_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(MergeError::internal)?
}

#[tauri::command]
fn cancel_merge(state: State<'_, AppState>) {
    state.merger.cancel();
}

#[tauri::command]
async fn inspect_pdf(path: String, password: Option<String>) -> Result<PdfSummary, String> {
    off_thread(move || pdf_tools::inspect_one(path, password)).await
}

#[tauri::command]
async fn pdf_info(path: String, password: Option<String>) -> Result<PdfInfoDto, PdfToolError> {
    off_thread(move || pdf_tools::pdf_info(path, password))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn plan_split_pdf(request: SplitPlanRequest) -> Result<Vec<PlannedPartDto>, PdfToolError> {
    off_thread(move || pdf_tools::plan_split(request))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn split_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SplitPdfRequest,
) -> Result<SplitReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_split(request, &live, |progress| {
            let _ = app.emit(SPLIT_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn protect_pdf(
    state: State<'_, AppState>,
    request: ProtectPdfRequest,
) -> Result<SecurityReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_protect(request, &live)
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn unlock_pdf(
    state: State<'_, AppState>,
    request: UnlockPdfRequest,
) -> Result<SecurityReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_unlock(request, &live)
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn rotate_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    request: RotatePdfRequest,
) -> Result<EditReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_rotate(request, &live, |progress| {
            let _ = app.emit(EDIT_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn organize_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    request: OrganizePdfRequest,
) -> Result<EditReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_organize(request, &live, |progress| {
            let _ = app.emit(EDIT_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn watermark_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    request: WatermarkPdfRequest,
) -> Result<EditReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_watermark(request, &live, |progress| {
            let _ = app.emit(EDIT_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn number_pages_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    request: NumberPagesPdfRequest,
) -> Result<EditReportDto, PdfToolError> {
    let job = state.pdf_tools.start()?;
    off_thread(move || {
        let live = pdf_tools::app_live_writer();
        job.run_number_pages(request, &live, |progress| {
            let _ = app.emit(EDIT_PROGRESS_EVENT, progress);
        })
    })
    .await
    .map_err(PdfToolError::internal)?
}

#[tauri::command]
fn cancel_pdf_tool(state: State<'_, AppState>) {
    state.pdf_tools.cancel();
}

#[tauri::command]
async fn pdf_view_open(
    state: State<'_, AppState>,
    path: String,
    password: Option<String>,
) -> Result<PdfViewInfo, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.open(path, password))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
fn pdf_view_close(state: State<'_, AppState>, id: String) -> bool {
    state.pdf_views.close(&id)
}

#[tauri::command]
async fn pdf_view_render(
    state: State<'_, AppState>,
    id: String,
    page: u32,
    scale: f32,
) -> Result<tauri::ipc::Response, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.render(&id, page, scale))
        .await
        .map_err(PdfToolError::internal)?
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn pdf_view_preview(
    state: State<'_, AppState>,
    id: String,
    page: u32,
    scale: f32,
    stamp: StampInput,
) -> Result<tauri::ipc::Response, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.preview(&id, page, scale, &stamp))
        .await
        .map_err(PdfToolError::internal)?
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn pdf_view_text(
    state: State<'_, AppState>,
    id: String,
    page: u32,
) -> Result<Vec<TextLineDto>, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.text(&id, page))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn pdf_view_search(
    state: State<'_, AppState>,
    id: String,
    query: String,
) -> Result<Vec<PageSearchHitsDto>, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.search(&id, &query))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn pdf_view_check_changed(
    state: State<'_, AppState>,
    id: String,
) -> Result<bool, PdfToolError> {
    let store = state.pdf_views.clone();
    off_thread(move || store.check_changed(&id))
        .await
        .map_err(PdfToolError::internal)?
}

#[tauri::command]
async fn open_pdf(app: AppHandle, path: String) -> Result<(), String> {
    off_thread(move || {
        let path = merger::existing_pdf(&path)?;
        app.opener()
            .open_path(path, None::<&str>)
            .map_err(|err| format!("failed to open the PDF: {err}"))
    })
    .await?
}

#[tauri::command]
async fn reveal_file(app: AppHandle, path: String) -> Result<(), String> {
    off_thread(move || {
        let path = merger::existing_pdf(&path)?;
        let opener = app.opener();
        merger::reveal_or_open_folder(
            &path,
            |file| opener.reveal_item_in_dir(file),
            |folder| opener.open_path(folder, None::<&str>),
        )
    })
    .await?
}

#[tauri::command]
async fn agent_list(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> Result<Vec<AgentInfo>, String> {
    Ok(state.agent.list(refresh.unwrap_or(false)).await)
}

#[tauri::command]
fn agent_send(
    app: AppHandle,
    state: State<'_, AppState>,
    mut request: AgentSendRequest,
) -> Result<u64, String> {
    if request.context.destination.is_none() {
        request.context.destination = destination()
            .ok()
            .flatten()
            .map(|dir| dir.to_string_lossy().into_owned());
    }
    state.agent.send(request, move |event| {
        let _ = app.emit(AGENT_EVENT, event);
    })
}

#[tauri::command]
fn agent_stop(state: State<'_, AppState>, chat_id: String) -> bool {
    state.agent.stop(&chat_id)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let emit_app = app.handle().clone();
            let emit = Arc::new(move |events: Vec<ConversionProgressEvent>| {
                let _ = emit_app.emit(PROGRESS_EVENT, events);
            });
            let agent = Arc::new(AgentManager::new());
            let flow_engine = flows::commands::engine(app.handle(), Arc::clone(&agent));
            let live_app = app.handle().clone();
            let live_flows = flow_engine.clone();
            let live = match live::LiveWatcher::start(live::DEFAULT_POLL_INTERVAL, move |mut events| {
                if let Some(engine) = &live_flows {
                    engine.on_live(&events);
                }
                // The pages hear about flows from the engine, as `flow-event`.
                events.retain(|e| !matches!(e.payload, LivePayload::Flows { .. } | LivePayload::Run { .. }));
                if !events.is_empty() {
                    let _ = live_app.emit(live::LIVE_EVENTS_EVENT, events);
                }
            }) {
                Ok(watcher) => Some(watcher),
                Err(err) => {
                    eprintln!("folio: live events disabled: {err}");
                    None
                }
            };
            app.manage(AppState {
                queue: ConversionQueue::new(default_worker_count(), DEFAULT_FLUSH_INTERVAL, emit)
                    .with_batch_observer(converter::live_batches(LiveWriter::new)),
                merger: Merger::default(),
                pdf_tools: PdfTools::default(),
                pdf_views: PdfViewStore::default(),
                live,
                agent,
            });
            if let Some(engine) = &flow_engine {
                engine.start();
            }
            app.manage(flows::commands::Flows(flow_engine));
            Ok(())
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            default_destination,
            expand_inputs,
            convert_files,
            cancel_conversions,
            open_in_obsidian,
            list_notes,
            read_note,
            read_note_image,
            resolve_note_link,
            open_external,
            inspect_pdfs,
            merge_pdfs,
            cancel_merge,
            inspect_pdf,
            pdf_info,
            plan_split_pdf,
            split_pdf,
            protect_pdf,
            unlock_pdf,
            rotate_pdf,
            organize_pdf,
            watermark_pdf,
            number_pages_pdf,
            cancel_pdf_tool,
            pdf_view_open,
            pdf_view_close,
            pdf_view_render,
            pdf_view_preview,
            pdf_view_text,
            pdf_view_search,
            pdf_view_check_changed,
            open_pdf,
            reveal_file,
            agent_list,
            agent_send,
            agent_stop,
            flows::commands::flow_catalogue,
            flows::commands::flow_templates,
            flows::commands::flow_validate,
            flows::commands::flow_list,
            flows::commands::flow_get,
            flows::commands::flow_save,
            flows::commands::flow_remove,
            flows::commands::flow_enable,
            flows::commands::flow_run,
            flows::commands::flow_test,
            flows::commands::flow_open_test_folder,
            flows::commands::flow_cancel,
            flows::commands::flow_answer,
            flows::commands::flow_waiting,
            flows::commands::flow_runs,
            flows::commands::flow_set_default_agent
        ])
        .build(tauri::generate_context!())
        .expect("error while building Folio desktop app")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                let state = app_handle.state::<AppState>();
                state.pdf_views.close_all();
                // First: a killed agent must not look like a step that failed.
                if let Some(engine) = &app_handle.state::<flows::commands::Flows>().0 {
                    engine.shutdown();
                }
                state.agent.stop_all();
                state.merger.shutdown();
                state.pdf_tools.shutdown();
                if let Some(watcher) = &state.live {
                    watcher.stop();
                }
            }
        });
}
