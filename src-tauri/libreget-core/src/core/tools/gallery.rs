//! gallery-dl (estudo 52) como processo: lista antes (`-j`) e baixa depois,
//! contando arquivos pela saída.

use anyhow::anyhow;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct GalleryStatus {
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

pub async fn status() -> GalleryStatus {
    let path = crate::core::dependencies::find_tool("gallery-dl").await;
    let version = match &path {
        Some(p) => crate::core::dependencies::check_version_at_path(p, "gallery-dl").await,
        None => None,
    };
    GalleryStatus {
        installed: path.is_some(),
        path: path.map(|p| p.to_string_lossy().to_string()),
        version,
    }
}

pub async fn install() -> anyhow::Result<String> {
    crate::core::dependencies::ensure_gallerydl()
        .await
        .map(|p| p.to_string_lossy().to_string())
        .ok_or_else(|| anyhow!("nao foi possivel baixar o gallery-dl para este sistema"))
}

#[derive(Debug, Clone, Serialize)]
pub struct GalleryResult {
    pub files: Vec<String>,
    pub dest: String,
    pub log_tail: String,
}

pub async fn download(
    url: &str,
    dest: &str,
    cookies_file: Option<&str>,
    progress: super::ProgressFn,
) -> anyhow::Result<GalleryResult> {
    use std::sync::{Arc, Mutex};

    let bin = crate::core::dependencies::ensure_gallerydl()
        .await
        .ok_or_else(|| anyhow!("gallery-dl nao esta instalado"))?;
    std::fs::create_dir_all(dest)?;
    let mut args = vec![
        "-d".to_string(),
        dest.to_string(),
        "--write-metadata".to_string(),
    ];
    if let Some(c) = cookies_file.filter(|c| !c.trim().is_empty()) {
        args.push("--cookies".to_string());
        args.push(c.to_string());
    }
    args.push(url.to_string());

    let id = format!("gallery:{}", url);
    let files = Arc::new(Mutex::new(Vec::new()));
    let tail = Arc::new(Mutex::new(String::new()));

    let p2 = progress.clone();
    let id2 = id.clone();
    let files_cb = files.clone();
    let on_out: crate::core::external_runner::LineCallback = Box::new(move |line: &str| {
        let l = line.trim().trim_start_matches("# ").to_string();
        if !l.is_empty() {
            let count = if let Ok(mut list) = files_cb.lock() {
                list.push(l.clone());
                list.len() as u64
            } else {
                0
            };
            super::report(&p2, &id2, "download", count, None, Some(l));
        }
    });

    let tail_cb = tail.clone();
    let on_err: crate::core::external_runner::LineCallback = Box::new(move |line: &str| {
        if let Ok(mut t) = tail_cb.lock() {
            *t = line.to_string();
        }
    });

    let out = super::run_external_streaming("gallery-dl", &bin, &args, Some(on_out), Some(on_err))
        .await?;
    let files = files.lock().map(|g| g.clone()).unwrap_or_default();
    let tail = tail.lock().map(|g| g.clone()).unwrap_or_default();
    if !out.success && files.is_empty() {
        return Err(anyhow!("gallery-dl falhou: {}", tail));
    }
    super::report(
        &progress,
        &id,
        "done",
        files.len() as u64,
        Some(files.len() as u64),
        None,
    );
    Ok(GalleryResult {
        files,
        dest: dest.to_string(),
        log_tail: tail,
    })
}
