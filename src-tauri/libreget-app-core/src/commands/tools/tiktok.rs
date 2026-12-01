//! Comandos da categoria TikTok: vídeo sem marca d'água em lote, o som com
//! atribuição e o índice dos favoritos/da mídia do perfil.
//!
//! O vídeo e o som são conteúdo público — a sessão só entra como reforço,
//! para conta privada e para o site não tratar a gente como robô. Os
//! favoritos, esses, não existem sem a sessão do usuário.

use libreget_core::core::tools::tiktok::{download, favorites, sound};

use super::{err, progress, VirtualDirTarget};

const DOMAIN: &str = "tiktok.com";

/// Cookies da conta escolhida no gerenciador (None = `_default`).
fn session_of(slug: Option<&str>) -> Option<String> {
    let slug = slug.unwrap_or("_default");
    let content = crate::cookies::storage::read_account_file(DOMAIN, slug).ok()?;
    if content.trim().is_empty() {
        return None;
    }
    crate::cookies::touch_last_used(DOMAIN, slug);
    Some(content)
}

#[tauri::command]
pub async fn tool_tt_download(
    app: tauri::AppHandle,
    mut opts: download::Options,
) -> Result<download::DownloadResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = download::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        let map = target.export_all_and_map(&app).await;
        for item in &mut res.items {
            for f in &mut item.files {
                if let Some(u) = map.get(f) {
                    *f = u.clone();
                }
            }
        }
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_tt_sound(
    app: tauri::AppHandle,
    mut opts: sound::Options,
) -> Result<sound::SoundResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = sound::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        let map = target.export_all_and_map(&app).await;
        for item in &mut res.items {
            if let Some(u) = map.get(&item.file) {
                item.file = u.clone();
            }
            if let Some(u) = map.get(&item.sidecar) {
                item.sidecar = u.clone();
            }
        }
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_tt_favorites(
    app: tauri::AppHandle,
    mut opts: favorites::Options,
) -> Result<favorites::FavoritesResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = favorites::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        let map = target.export_all_and_map(&app).await;
        for f in &mut res.files {
            if let Some(u) = map.get(f) {
                *f = u.clone();
            }
        }
        for e in &mut res.entries {
            if let Some(u) = map.get(&e.local_path) {
                e.local_path = u.clone();
            }
        }
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}
