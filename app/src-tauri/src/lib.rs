pub mod config;
pub mod converter;
pub mod obsidian;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_cli::ConvertOptions;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::config::AppConfig;
use crate::converter::{
    ConversionProgressEvent, ConversionQueue, ConvertBatchRequest, PROGRESS_EVENT,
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
async fn convert_files(
    app: AppHandle,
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
        .ok_or_else(|| "Obsidian vault is not configured".to_string())?;

    let options = ConvertOptions {
        vault,
        folder: cfg.folder,
        keep_alignment: request.keep_alignment,
        no_images: request.no_images,
        overwrite: request.overwrite,
        crossref: false,
    };

    let emit_app = app.clone();
    let emit = Arc::new(move |event: ConversionProgressEvent| {
        let _ = emit_app.emit(PROGRESS_EVENT, event);
    });

    let _handles = state
        .queue
        .enqueue(request.files, options, Arc::new(folio_cli::convert_file), emit);

    Ok(())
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
        .manage(AppState {
            queue: ConversionQueue::default(),
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            convert_files,
            open_in_obsidian
        ])
        .run(tauri::generate_context!())
        .expect("error while running Folio desktop app");
}
