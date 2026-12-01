use libreget_core::core::tools::manifest_dl;

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_manifest_download(
    app: tauri::AppHandle,
    mut opts: manifest_dl::ManifestOptions,
) -> Result<manifest_dl::ManifestResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest_dir, true)?;
    if target.is_virtual() {
        opts.dest_dir = target.local_str();
    }
    let mut res = manifest_dl::download(opts, progress(&app))
        .await
        .map_err(err)?;
    if target.is_virtual() {
        res.path = target.export_file(&app, &res.path).await;
        target.cleanup();
    }
    Ok(res)
}
