pub use libreget_app_core::commands::tools::downloads::*;

use libreget_core::core::tools::aria2;

use super::{err, progress};

#[tauri::command]
pub async fn tool_aria2_status() -> aria2::Aria2Status {
    aria2::status().await
}

#[tauri::command]
pub async fn tool_aria2_download(
    app: tauri::AppHandle,
    opts: aria2::Aria2Options,
) -> Result<aria2::Aria2Result, String> {
    aria2::download(opts, progress(&app)).await.map_err(err)
}
