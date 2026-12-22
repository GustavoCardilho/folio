pub mod config;
pub mod converter;
pub mod obsidian;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_cli::inputs::Expansion;
use folio_cli::ConvertOptions;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::config::AppConfig;
use crate::converter::{
    default_worker_count, ConversionProgressEvent, ConversionQueue, ConvertBatchRequest,
    DEFAULT_FLUSH_INTERVAL, PROGRESS_EVENT,
};

struct AppState {
    queue: ConversionQueue,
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let emit_app = app.handle().clone();
            let emit = Arc::new(move |events: Vec<ConversionProgressEvent>| {
                let _ = emit_app.emit(PROGRESS_EVENT, events);
            });
            app.manage(AppState {
                queue: ConversionQueue::new(default_worker_count(), DEFAULT_FLUSH_INTERVAL, emit),
            });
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
            open_in_obsidian
        ])
        .run(tauri::generate_context!())
        .expect("error while running Folio desktop app");
}
