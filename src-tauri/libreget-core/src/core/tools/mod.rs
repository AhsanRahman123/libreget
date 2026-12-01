//! Seção Tools: cada módulo aqui é uma capacidade isolada com entrada e saída
//! serializáveis, para a UI Svelte e (mais tarde) um servidor MCP chamarem o
//! mesmo código. Nada de estado de janela; progresso sai por callback.

pub mod ai_keys;
pub mod ai_tokens;
pub mod aria2;
pub mod arxiv;
pub mod audio_clean;
pub mod audio_tag;
#[cfg(feature = "desktop")]
pub mod autoclick;
pub mod blogs;
pub mod calameo;
pub mod ctf;
#[cfg(feature = "desktop")]
pub mod dictation;
#[cfg(feature = "desktop")]
pub mod disk;
pub mod dub;
pub mod dupes;
pub mod edge_tts;
pub mod exif;
#[cfg(feature = "desktop")]
pub mod file_search;
pub mod gallery;
#[cfg(feature = "desktop")]
pub mod games;
pub mod gdocs;
pub mod github;
pub mod gslides;
#[cfg(feature = "desktop")]
pub mod hosts_block;
pub mod humanize;
pub mod icon_pack;
pub mod image_compress;
pub mod image_dupes;
pub mod image_resize;
pub mod image_sprite;
pub mod image_stitch;
#[cfg(feature = "desktop")]
pub mod img_bg;
pub mod instagram;
pub mod jpeg_pdf;
#[cfg(feature = "desktop")]
pub mod kdeconnect;
pub mod linkedin;
pub mod lists;
pub mod manifest_dl;
pub mod music;
pub mod ocr;
pub mod ollama;
#[cfg(feature = "desktop")]
pub mod onnx;
#[cfg(feature = "desktop")]
pub mod pdf;
pub mod pdf_form;
#[cfg(feature = "desktop")]
pub mod pdf_markdown;
#[cfg(feature = "desktop")]
pub mod pdf_redact;
pub mod pdf_repair;
#[cfg(feature = "desktop")]
pub mod pdf_table;
pub mod pdf_write;
pub mod pinterest;
pub mod pricing;
pub mod reddit;
pub mod rename;
pub mod ryd;
#[cfg(feature = "desktop")]
pub mod screen_record;
pub mod shred;
pub mod silence_cut;
pub mod slides;
pub mod sponsorblock;
pub mod srt_translate;
#[cfg(feature = "desktop")]
pub mod startup;
pub mod sticker;
pub mod subtitle;
#[cfg(feature = "desktop")]
pub mod sysclean;
pub mod tiktok;
pub mod tumblr;
pub mod twitch;
#[cfg(feature = "desktop")]
pub mod uninstall;
pub mod upscale;
pub mod usage;
pub mod video_compress;
pub mod video_gif;
pub mod video_restore;
pub mod vimeo;
#[cfg(feature = "desktop")]
pub mod voicestudio;
pub mod whisper;
#[cfg(feature = "desktop")]
pub mod win_apps;
#[cfg(feature = "desktop")]
pub mod win_registry;
#[cfg(feature = "desktop")]
pub mod win_tweaks;
#[cfg(feature = "desktop")]
pub mod win_updater;
pub mod x;
pub mod yt_archive;
pub mod yt_chapters;
pub mod yt_dataset;
pub mod yt_notes;
pub mod yt_search;

use std::sync::Arc;

use serde::Serialize;

/// Progresso genérico de uma ferramenta. `id` identifica a operação na UI
/// (a mesma tela pode ter vários downloads de modelo ao mesmo tempo).
#[derive(Debug, Clone, Serialize)]
pub struct ToolProgress {
    pub id: String,
    /// "started" | "progress" | "done" | "error" | texto livre da etapa
    pub stage: String,
    pub done: u64,
    pub total: Option<u64>,
    pub message: Option<String>,
}

pub type ProgressFn = Arc<dyn Fn(ToolProgress) + Send + Sync>;

pub fn noop_progress() -> ProgressFn {
    Arc::new(|_| {})
}

pub fn report(
    p: &ProgressFn,
    id: &str,
    stage: &str,
    done: u64,
    total: Option<u64>,
    message: Option<String>,
) {
    p(ToolProgress {
        id: id.to_string(),
        stage: stage.to_string(),
        done,
        total,
        message,
    });
}

/// Pasta de dados das ferramentas (`<app_data>/tools`).
pub fn tools_dir() -> Option<std::path::PathBuf> {
    crate::core::paths::app_data_dir().map(|d| d.join("tools"))
}

/// Pasta temporária própria, para não deixar lixo no `/tmp` do sistema.
pub fn temp_dir() -> std::path::PathBuf {
    let base = tools_dir()
        .unwrap_or_else(crate::core::paths::app_temp_dir)
        .join("tmp");
    let _ = std::fs::create_dir_all(&base);
    base
}

pub fn client() -> anyhow::Result<reqwest::Client> {
    use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36",
        ),
    );
    Ok(
        crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(600))
            .build()?,
    )
}

/// Baixa uma URL para um arquivo, em streaming, reportando bytes.
pub async fn download_to(
    client: &reqwest::Client,
    url: &str,
    dest: &std::path::Path,
    progress: &ProgressFn,
    id: &str,
) -> anyhow::Result<u64> {
    use futures::StreamExt;
    use tokio::io::AsyncWriteExt;

    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("download de {} falhou: HTTP {}", url, resp.status());
    }
    let total = resp.content_length();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&part).await?;
    let mut stream = resp.bytes_stream();
    let mut done: u64 = 0;
    let mut last = std::time::Instant::now();
    report(progress, id, "started", 0, total, None);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if last.elapsed() > std::time::Duration::from_millis(200) {
            report(progress, id, "progress", done, total, None);
            last = std::time::Instant::now();
        }
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&part, dest).await?;
    report(progress, id, "done", done, total, None);
    Ok(done)
}

pub fn sanitize_name(name: &str) -> String {
    let s = sanitize_filename::sanitize(name.trim());
    if s.is_empty() {
        "arquivo".to_string()
    } else {
        s
    }
}

fn native_tool_command(tool: &str, bin: &std::path::Path) -> tokio::process::Command {
    if tool == "yt-dlp" {
        crate::core::ytdlp::ytdlp_command(bin)
    } else {
        crate::core::process::command(bin)
    }
}

/// Runs an external tool (`ffmpeg`, `ffprobe`, `yt-dlp`, `gallery-dl`),
/// delegating to `external_runner()` on mobile/Android or spawning `bin` on
/// desktop.
pub async fn run_external_captured(
    tool: &str,
    bin: &std::path::Path,
    args: &[String],
) -> anyhow::Result<crate::core::external_runner::RunnerOutput> {
    if let Some(runner) = crate::core::external_runner::external_runner() {
        return runner.run(tool, args, None).await;
    }
    let output = native_tool_command(tool, bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to run {}: {}", tool, e))?;
    Ok(crate::core::external_runner::RunnerOutput {
        success: output.status.success(),
        exit_code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

/// Streams stdout and stderr lines from an external tool while collecting its
/// exit state. Routes through `external_runner()` when registered.
pub async fn run_external_streaming(
    tool: &str,
    bin: &std::path::Path,
    args: &[String],
    on_stdout: Option<crate::core::external_runner::LineCallback>,
    on_stderr: Option<crate::core::external_runner::LineCallback>,
) -> anyhow::Result<crate::core::external_runner::RunnerOutput> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    if let Some(runner) = crate::core::external_runner::external_runner() {
        let out_cb = on_stdout.unwrap_or_else(|| Box::new(|_| {}));
        let err_cb = on_stderr.unwrap_or_else(|| Box::new(|_| {}));
        return runner
            .run_streaming(
                tool,
                args,
                tokio_util::sync::CancellationToken::new(),
                out_cb,
                err_cb,
            )
            .await;
    }

    let mut child = native_tool_command(tool, bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("Failed to start {}: {}", tool, e))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut on_stdout = on_stdout;
        if let Some(o) = stdout {
            let mut lines = BufReader::new(o).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(cb) = on_stdout.as_mut() {
                    cb(&line);
                }
                buf.extend_from_slice(line.as_bytes());
                buf.push(b'\n');
            }
        }
        buf
    });

    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut on_stderr = on_stderr;
        if let Some(e) = stderr {
            let mut lines = BufReader::new(e).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(cb) = on_stderr.as_mut() {
                    cb(&line);
                }
                buf.extend_from_slice(line.as_bytes());
                buf.push(b'\n');
            }
        }
        buf
    });

    let status = child.wait().await?;
    let stdout_bytes = out_task.await.unwrap_or_default();
    let stderr_bytes = err_task.await.unwrap_or_default();
    Ok(crate::core::external_runner::RunnerOutput {
        success: status.success(),
        exit_code: status.code(),
        stdout: stdout_bytes,
        stderr: stderr_bytes,
    })
}
