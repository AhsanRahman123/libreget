//! Comandos da categoria Bilibili: export dos comentários flutuantes
//! (danmaku) e queima do ASS num clipe. O motor mora em
//! `crate::platforms::bilibili::danmaku`; aqui só entra a ponte com o Tauri.

use libreget_core::platforms::bilibili::danmaku::{burn, export};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_bili_danmaku_export(
    app: tauri::AppHandle,
    mut opts: export::ExportOptions,
) -> Result<export::ExportResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = export::run(&opts, &progress(&app)).await.map_err(err)?;
    for f in &mut res.files {
        f.path = target.export_file(&app, &f.path).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_bili_danmaku_burn(
    app: tauri::AppHandle,
    mut opts: burn::BurnOptions,
) -> Result<burn::BurnResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = burn::run(&opts, &progress(&app)).await.map_err(err)?;
    res.output = target.export_file(&app, &res.output).await;
    target.cleanup();
    Ok(res)
}
