use libreget_core::core::tools::{calameo, gallery, gdocs, gslides, slides};

use super::{err, progress, VirtualDirTarget, VirtualSaveTarget};

#[tauri::command]
pub async fn tool_slideshare(
    app: tauri::AppHandle,
    url: String,
    dest: String,
) -> Result<slides::SlidesResult, String> {
    let target = VirtualDirTarget::prepare(&dest, true)?;
    let local_dest = target.local_str();
    let mut res = slides::download(&url, &local_dest, progress(&app))
        .await
        .map_err(err)?;
    res.pdf_path = target.export_file(&app, &res.pdf_path).await;
    target.cleanup();
    Ok(res)
}

#[tauri::command]
pub fn tool_gdocs_parse(url: String) -> Option<gdocs::GdocInfo> {
    gdocs::parse(&url)
}

#[tauri::command]
pub async fn tool_gdocs_download(
    app: tauri::AppHandle,
    url: String,
    format: String,
    dest: String,
) -> Result<String, String> {
    let target = VirtualDirTarget::prepare(&dest, true)?;
    let local_dest = target.local_str();
    let path = gdocs::download(&url, &format, &local_dest, progress(&app))
        .await
        .map_err(err)?;
    let out = target.export_file(&app, &path).await;
    target.cleanup();
    Ok(out)
}

#[tauri::command]
pub async fn tool_gslides_compile_dir(
    app: tauri::AppHandle,
    svg_dir: String,
    output_pdf: Option<String>,
) -> Result<gslides::GslidesDownloadResult, String> {
    let raw_dest = output_pdf.as_deref().unwrap_or("").trim();
    if cfg!(target_os = "android") || libreget_core::fs_paths::is_virtual_output_uri(raw_dest) {
        let target = VirtualSaveTarget::prepare(raw_dest, "slides.pdf")?;
        let local_pdf = target.local_str();
        let mut res = gslides::compile_svg_dir_to_pdf(&svg_dir, Some(&local_pdf), progress(&app))
            .await
            .map_err(err)?;
        if target.is_virtual() {
            res.output_path = target.commit(&app).await?;
        }
        return Ok(res);
    }

    gslides::compile_svg_dir_to_pdf(&svg_dir, output_pdf.as_deref(), progress(&app))
        .await
        .map_err(err)
}

#[tauri::command]
pub fn tool_gslides_bridge_info() -> crate::local_bridge::SlidesBridgeStatus {
    crate::local_bridge::slides_bridge_status()
}

#[tauri::command]
pub async fn tool_calameo(
    app: tauri::AppHandle,
    url: String,
    dest: String,
) -> Result<calameo::CalameoResult, String> {
    let target = VirtualDirTarget::prepare(&dest, true)?;
    let local_dest = target.local_str();
    let mut res = calameo::download(&url, &local_dest, progress(&app))
        .await
        .map_err(err)?;
    if target.is_virtual() {
        let _ = target.export_all_and_map(&app).await;
        res.folder = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_gallery_status() -> gallery::GalleryStatus {
    gallery::status().await
}

#[tauri::command]
pub async fn tool_gallery_install() -> Result<String, String> {
    gallery::install().await.map_err(err)
}

#[tauri::command]
pub async fn tool_gallery_download(
    app: tauri::AppHandle,
    url: String,
    dest: String,
    cookies_file: Option<String>,
) -> Result<gallery::GalleryResult, String> {
    let target = VirtualDirTarget::prepare(&dest, true)?;
    let local_dest = target.local_str();
    let mut res = gallery::download(&url, &local_dest, cookies_file.as_deref(), progress(&app))
        .await
        .map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}
