//! Comandos Tauri da seção Tools. Cada submódulo é um grupo da UI
//! (fala, IA, YouTube, documentos, imagens, arquivos, downloads, sistema,
//! celular); a lógica mora em `libreget_core::core::tools`. Progresso sai
//! pelo evento `tool-progress` com o payload `ToolProgress`.

pub mod ai;
pub mod desktop;
pub mod downloads;
pub mod files;
pub mod games;
pub mod images;
pub mod pdf;
pub mod phone;
pub mod speech;
pub mod system;

pub use libreget_app_core::commands::tools::{
    audio, bilibili, blogs, ctf, documents, instagram, linkedin, lists, music, pinterest, reddit,
    text, tiktok, tumblr, twitch, video, vimeo, x, youtube,
};

use std::sync::Arc;

use libreget_core::core::tools::ProgressFn;
use tauri::Emitter;

pub(crate) fn progress(app: &tauri::AppHandle) -> ProgressFn {
    let app = app.clone();
    Arc::new(move |p| {
        let _ = app.emit("tool-progress", p);
    })
}

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
