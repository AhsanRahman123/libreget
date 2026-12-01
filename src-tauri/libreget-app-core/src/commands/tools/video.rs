//! Tools de edição de vídeo que não são gravação de tela: comprimir para um
//! alvo de tamanho, virar GIF/WebP ou figurinha, cortar silêncio e mexer em
//! legenda.
//! A lógica mora em `libreget_core::core::tools`.

use libreget_core::core::tools::{
    silence_cut, sticker, subtitle, video_compress, video_gif, video_restore,
};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_video_compress(
    app: tauri::AppHandle,
    mut opts: video_compress::CompressOptions,
) -> Result<video_compress::CompressResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = video_compress::run(opts, progress(&app))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_video_gif(
    app: tauri::AppHandle,
    mut opts: video_gif::GifOptions,
) -> Result<video_gif::GifResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = video_gif::run(opts, progress(&app)).await.map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_video_silence(
    app: tauri::AppHandle,
    mut opts: silence_cut::SilenceOptions,
) -> Result<silence_cut::SilenceResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = silence_cut::run(opts, progress(&app))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_subtitle_convert(
    app: tauri::AppHandle,
    mut opts: subtitle::ConvertOptions,
) -> Result<subtitle::SubtitleResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || subtitle::convert(&opts, &p))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_subtitle_burn(
    app: tauri::AppHandle,
    mut opts: subtitle::BurnOptions,
) -> Result<String, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let out = subtitle::burn(opts, progress(&app)).await.map_err(err)?;
    let exported = target.export_file(&app, &out).await;
    target.cleanup();
    Ok(exported)
}

#[tauri::command]
pub async fn tool_video_restore(
    app: tauri::AppHandle,
    mut opts: video_restore::RestoreOptions,
) -> Result<video_restore::RestoreResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = video_restore::run(opts, progress(&app))
        .await
        .map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub async fn tool_sticker(
    app: tauri::AppHandle,
    mut opts: sticker::StickerOptions,
) -> Result<sticker::StickerResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = sticker::run(opts, progress(&app)).await.map_err(err)?;
    for item in &mut res.items {
        target.export_opt_path(&app, &mut item.output).await;
    }
    target.export_opt_path(&app, &mut res.pack).await;
    target.export_opt_path(&app, &mut res.tray).await;
    target.cleanup();
    Ok(res)
}
