use libreget_core::core::tools::{pdf_form, pdf_write};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_pdf_password(
    app: tauri::AppHandle,
    mut opts: pdf_write::PasswordOptions,
) -> Result<pdf_write::WriteResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || pdf_write::password(&opts, &p))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_pdf_watermark(
    app: tauri::AppHandle,
    mut opts: pdf_write::WatermarkOptions,
) -> Result<pdf_write::WriteResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || pdf_write::watermark(&opts, &p))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_pdf_crop(
    app: tauri::AppHandle,
    mut opts: pdf_write::CropOptions,
) -> Result<pdf_write::WriteResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || pdf_write::crop(&opts, &p))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_pdf_outline_read(input: String) -> Result<Vec<pdf_write::OutlineEntry>, String> {
    tokio::task::spawn_blocking(move || pdf_write::read_outline(&input))
        .await
        .map_err(err)?
        .map_err(err)
}

#[tauri::command]
pub async fn tool_pdf_outline_write(
    app: tauri::AppHandle,
    mut opts: pdf_write::OutlineOptions,
) -> Result<pdf_write::WriteItem, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut item = tokio::task::spawn_blocking(move || pdf_write::write_outline(&opts))
        .await
        .map_err(err)?
        .map_err(err)?;
    target.export_opt_path(&app, &mut item.output).await;
    target.cleanup();
    Ok(item)
}

#[tauri::command]
pub async fn tool_pdf_form_fields(
    input: String,
    password: Option<String>,
) -> Result<Vec<pdf_form::Field>, String> {
    tokio::task::spawn_blocking(move || {
        pdf_form::read_fields(&input, password.as_deref().unwrap_or(""))
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
pub async fn tool_pdf_form_fill(
    app: tauri::AppHandle,
    mut opts: pdf_form::Options,
) -> Result<pdf_form::FillResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || pdf_form::fill(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    res.output = target.export_file(&app, &res.output).await;
    target.cleanup();
    Ok(res)
}
