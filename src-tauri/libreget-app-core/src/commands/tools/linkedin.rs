//! Categoria LinkedIn: quatro leitores do export oficial de dados. Tudo roda
//! em cima de arquivo local, sem nenhuma chamada de rede.

use libreget_core::core::tools::linkedin::{checklist, connections, messages, overview};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_li_overview(
    app: tauri::AppHandle,
    mut opts: overview::Options,
) -> Result<overview::Overview, String> {
    let target = opts
        .out_dir
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(|d| VirtualDirTarget::prepare(d, true))
        .transpose()?;
    if let Some(ref t) = target {
        if t.is_virtual() {
            opts.out_dir = Some(t.local_str());
        }
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || overview::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if let Some(t) = target {
        t.export_paths(&app, &mut res.exports).await;
        t.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_li_connections(
    app: tauri::AppHandle,
    mut opts: connections::Options,
) -> Result<connections::ConnectionsResult, String> {
    let target = opts
        .out_dir
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(|d| VirtualDirTarget::prepare(d, true))
        .transpose()?;
    if let Some(ref t) = target {
        if t.is_virtual() {
            opts.out_dir = Some(t.local_str());
        }
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || connections::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if let Some(t) = target {
        t.export_paths(&app, &mut res.exports).await;
        t.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_li_messages(
    app: tauri::AppHandle,
    mut opts: messages::Options,
) -> Result<messages::MessagesResult, String> {
    let target = opts
        .out_dir
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(|d| VirtualDirTarget::prepare(d, true))
        .transpose()?;
    if let Some(ref t) = target {
        if t.is_virtual() {
            opts.out_dir = Some(t.local_str());
        }
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || messages::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if let Some(t) = target {
        t.export_paths(&app, &mut res.exports).await;
        t.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_li_checklist(
    app: tauri::AppHandle,
    opts: checklist::Options,
) -> Result<checklist::ChecklistResult, String> {
    let p = progress(&app);
    tokio::task::spawn_blocking(move || checklist::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)
}
