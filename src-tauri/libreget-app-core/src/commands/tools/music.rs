//! Comandos da categoria Música: playlist -> m3u8/pls, letra sincronizada
//! e análise do histórico do Spotify.

use libreget_core::core::tools::music::{history, lyrics, playlist};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_music_playlist(
    app: tauri::AppHandle,
    mut opts: playlist::PlaylistOptions,
) -> Result<playlist::PlaylistResult, String> {
    let out_target = VirtualDirTarget::prepare(&opts.out_dir, true)?;
    if out_target.is_virtual() {
        opts.out_dir = out_target.local_str();
    }
    let copy_target = opts
        .copy_to
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(|d| VirtualDirTarget::prepare(d, true))
        .transpose()?;
    if let Some(ref ct) = copy_target {
        if ct.is_virtual() {
            opts.copy_to = Some(ct.local_str());
        }
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || playlist::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    res.m3u_path = out_target.export_file(&app, &res.m3u_path).await;
    out_target.export_opt_path(&app, &mut res.pls_path).await;
    out_target.cleanup();
    if let Some(ct) = copy_target {
        for m in &mut res.matched {
            ct.export_opt_path(&app, &mut m.copied_to).await;
        }
        ct.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_lyrics_sync(
    app: tauri::AppHandle,
    mut opts: lyrics::LyricsOptions,
) -> Result<lyrics::LyricsResult, String> {
    let raw_out = opts.out_dir.as_deref().unwrap_or("");
    let target = if !raw_out.trim().is_empty() || cfg!(target_os = "android") {
        let t = VirtualDirTarget::prepare(raw_out, true)?;
        if t.is_virtual() {
            opts.out_dir = Some(t.local_str());
        }
        Some(t)
    } else {
        None
    };
    let mut res = lyrics::run(opts, progress(&app)).await.map_err(err)?;
    if let Some(t) = target {
        for tr in &mut res.tracks {
            t.export_opt_path(&app, &mut tr.lrc_path).await;
            t.export_opt_path(&app, &mut tr.txt_path).await;
        }
        t.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_music_history(
    app: tauri::AppHandle,
    mut opts: history::HistoryOptions,
) -> Result<history::HistoryResult, String> {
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
    let mut res = tokio::task::spawn_blocking(move || history::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if let Some(t) = target {
        t.export_paths(&app, &mut res.exports).await;
        t.cleanup();
    }
    Ok(res)
}
