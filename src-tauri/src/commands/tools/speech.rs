pub use libreget_app_core::commands::tools::speech::*;

use libreget_core::core::tools::whisper;

use super::{err, progress};

#[tauri::command]
pub async fn tool_whisper_status() -> whisper::WhisperStatus {
    whisper::status().await
}

#[tauri::command]
pub async fn tool_whisper_install(
    app: tauri::AppHandle,
    variant: String,
) -> Result<String, String> {
    whisper::install(&variant, progress(&app))
        .await
        .map(|p| p.to_string_lossy().to_string())
        .map_err(err)
}

#[tauri::command]
pub async fn tool_whisper_model_download(
    app: tauri::AppHandle,
    id: String,
) -> Result<String, String> {
    whisper::download_model(&id, progress(&app))
        .await
        .map(|p| p.to_string_lossy().to_string())
        .map_err(err)
}

#[tauri::command]
pub async fn tool_whisper_model_remove(id: String) -> Result<(), String> {
    whisper::remove_model(&id).map_err(err)
}

#[tauri::command]
pub async fn tool_whisper_transcribe(
    app: tauri::AppHandle,
    opts: whisper::TranscribeOptions,
) -> Result<whisper::TranscribeResult, String> {
    whisper::transcribe(opts, progress(&app)).await.map_err(err)
}
