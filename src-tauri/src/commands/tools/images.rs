pub use libreget_app_core::commands::tools::images::*;

use libreget_core::core::tools::{image_dupes, img_bg, onnx, upscale};

use super::{err, progress};

#[tauri::command]
pub fn tool_upscale_status() -> upscale::UpscaleStatus {
    upscale::status()
}

#[tauri::command]
pub async fn tool_upscale_install(app: tauri::AppHandle) -> Result<String, String> {
    upscale::install(progress(&app)).await.map_err(err)
}

#[tauri::command]
pub async fn tool_upscale_run(
    app: tauri::AppHandle,
    opts: upscale::UpscaleOptions,
) -> Result<upscale::UpscaleResult, String> {
    upscale::run(opts, progress(&app)).await.map_err(err)
}

#[tauri::command]
pub async fn tool_ocr_status() -> libreget_core::core::tools::ocr::OcrStatus {
    libreget_core::core::tools::ocr::status().await
}

#[tauri::command]
pub async fn tool_ocr_run(
    app: tauri::AppHandle,
    inputs: Vec<String>,
    langs: String,
) -> Result<Vec<libreget_core::core::tools::ocr::OcrResult>, String> {
    libreget_core::core::tools::ocr::run(&inputs, &langs, progress(&app))
        .await
        .map_err(err)
}

// ── Fotos duplicadas (img-dedupe) ──────────────────────────────────────

#[tauri::command]
pub async fn tool_img_dupes(
    app: tauri::AppHandle,
    opts: image_dupes::ImgDupesOptions,
) -> Result<image_dupes::ImgDupesResult, String> {
    let p = progress(&app);
    tokio::task::spawn_blocking(move || image_dupes::scan(&opts, &p))
        .await
        .map_err(err)
}

// ── ONNX: runtime e modelos geridos (infra-onnx) ───────────────────────

#[tauri::command]
pub fn tool_onnx_status(family: Option<String>) -> onnx::OnnxStatus {
    onnx::status(family.as_deref())
}

#[tauri::command]
pub async fn tool_onnx_runtime_install(
    app: tauri::AppHandle,
    variant: Option<String>,
) -> Result<String, String> {
    onnx::install_runtime(variant.as_deref(), progress(&app))
        .await
        .map(|p| p.to_string_lossy().to_string())
        .map_err(err)
}

#[tauri::command]
pub async fn tool_onnx_runtime_install_local(path: String) -> Result<String, String> {
    onnx::install_runtime_from_file(std::path::Path::new(&path))
        .await
        .map(|p| p.to_string_lossy().to_string())
        .map_err(err)
}

#[tauri::command]
pub async fn tool_onnx_runtime_remove() -> Result<(), String> {
    onnx::remove_runtime().map_err(err)
}

#[tauri::command]
pub async fn tool_onnx_model_download(
    app: tauri::AppHandle,
    id: String,
) -> Result<String, String> {
    onnx::download_model(&id, progress(&app))
        .await
        .map(|p| p.to_string_lossy().to_string())
        .map_err(err)
}

#[tauri::command]
pub async fn tool_onnx_model_remove(id: String) -> Result<(), String> {
    onnx::remove_model(&id).map_err(err)
}

// ── Remover fundo (img-bg) ─────────────────────────────────────────────

#[tauri::command]
pub async fn tool_img_bg(
    app: tauri::AppHandle,
    opts: img_bg::BgOptions,
) -> Result<img_bg::BgResult, String> {
    let p = progress(&app);
    tokio::task::spawn_blocking(move || img_bg::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)
}
