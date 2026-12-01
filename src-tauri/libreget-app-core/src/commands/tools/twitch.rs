//! Comandos da categoria Twitch. Tudo aqui usa só endpoint público: o
//! GraphQL do site com o Client-ID do player web, mais as APIs abertas de
//! BTTV, FFZ e 7TV. Nenhum login, nenhum token de app.

use libreget_core::core::tools::twitch::{chat, emotes};

use super::{err, progress, VirtualDirTarget};

/// Bulk-download de emotes e badges de um canal (e dos conjuntos globais).
#[tauri::command]
pub async fn tool_tw_emotes(
    app: tauri::AppHandle,
    mut opts: emotes::Options,
) -> Result<emotes::Result, String> {
    let target = VirtualDirTarget::prepare(&opts.out_dir, true)?;
    if target.is_virtual() {
        opts.out_dir = target.local_str();
    }
    let mut res = emotes::run(&opts, &progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        let map = target.export_all_and_map(&app).await;
        if let Some(u) = map.get(&res.index_path) {
            res.index_path = u.clone();
        }
        if let Some(sheet) = res.sheet_path.as_mut() {
            if let Some(u) = map.get(sheet) {
                *sheet = u.clone();
            }
        }
        for item in &mut res.items {
            if let Some(u) = map.get(&item.file) {
                item.file = u.clone();
            }
        }
        res.dir = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

/// Replay de chat de um VOD ou clipe exportado em JSON/CSV/SRT/ASS.
#[tauri::command]
pub async fn tool_tw_chat_replay(
    app: tauri::AppHandle,
    mut opts: chat::Options,
) -> Result<chat::Result, String> {
    let target = VirtualDirTarget::prepare(&opts.out_dir, true)?;
    if target.is_virtual() {
        opts.out_dir = target.local_str();
    }
    let mut res = chat::export(&opts, &progress(&app)).await.map_err(err)?;
    target.export_paths(&app, &mut res.files).await;
    target.cleanup();
    Ok(res)
}
