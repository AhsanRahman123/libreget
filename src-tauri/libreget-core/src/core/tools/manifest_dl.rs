//! Baixar um manifesto HLS (.m3u8) ou DASH (.mpd) direto pelo FFmpeg
//! (estudos 34 e 54): `-c copy`, cabeçalhos e cookies do usuário, sem DRM.

use std::path::PathBuf;

use anyhow::anyhow;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestOptions {
    pub url: String,
    pub dest_dir: String,
    pub file_name: String,
    #[serde(default)]
    pub referer: String,
    #[serde(default)]
    pub user_agent: String,
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub extra_headers: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManifestResult {
    pub path: String,
    pub seconds: f64,
}

pub fn headers_arg(opts: &ManifestOptions) -> Option<String> {
    let mut h = Vec::new();
    if !opts.referer.trim().is_empty() {
        h.push(format!("Referer: {}", opts.referer.trim()));
        h.push(format!(
            "Origin: {}",
            opts.referer.trim().trim_end_matches('/')
        ));
    }
    if !opts.cookie.trim().is_empty() {
        h.push(format!("Cookie: {}", opts.cookie.trim()));
    }
    for e in &opts.extra_headers {
        if e.contains(':') {
            h.push(e.trim().to_string());
        }
    }
    if h.is_empty() {
        None
    } else {
        Some(h.join("\r\n") + "\r\n")
    }
}

pub async fn download(
    opts: ManifestOptions,
    progress: super::ProgressFn,
) -> anyhow::Result<ManifestResult> {
    let ffmpeg = crate::core::dependencies::ensure_ffmpeg().await?;
    let url = opts.url.trim().to_string();
    if !(url.contains(".m3u8") || url.contains(".mpd") || url.starts_with("http")) {
        return Err(anyhow!("cole a URL de um .m3u8 ou .mpd"));
    }
    std::fs::create_dir_all(&opts.dest_dir)?;
    let mut name = super::sanitize_name(opts.file_name.trim());
    if !name.to_lowercase().ends_with(".mp4") && !name.to_lowercase().ends_with(".mkv") {
        name.push_str(".mp4");
    }
    let out = PathBuf::from(&opts.dest_dir).join(name);
    let mut args = vec![
        "-y".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-nostats".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
    ];
    if !opts.user_agent.trim().is_empty() {
        args.push("-user_agent".to_string());
        args.push(opts.user_agent.trim().to_string());
    }
    if let Some(h) = headers_arg(&opts) {
        args.push("-headers".to_string());
        args.push(h);
    }
    args.extend([
        "-protocol_whitelist".to_string(),
        "file,http,https,tcp,tls,crypto,data".to_string(),
        "-allowed_extensions".to_string(),
        "ALL".to_string(),
        "-i".to_string(),
        url.clone(),
        "-c".to_string(),
        "copy".to_string(),
        "-bsf:a".to_string(),
        "aac_adtstoasc".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        out.to_string_lossy().to_string(),
    ]);
    let id = format!("manifest:{}", url);
    let p2 = progress.clone();
    let id2 = id.clone();
    let secs_cell = std::sync::Arc::new(std::sync::Mutex::new(0.0f64));
    let secs_cb = secs_cell.clone();
    let on_out: crate::core::external_runner::LineCallback = Box::new(move |line: &str| {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.trim().parse::<u64>().ok())
        {
            let secs = us as f64 / 1_000_000.0;
            if let Ok(mut s) = secs_cb.lock() {
                *s = secs;
            }
            super::report(
                &p2,
                &id2,
                "progress",
                us / 1_000_000,
                None,
                Some(format!("{:.0}s", secs)),
            );
        }
    });
    let tail_cell = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let tail_cb = tail_cell.clone();
    let on_err: crate::core::external_runner::LineCallback = Box::new(move |line: &str| {
        if !line.trim().is_empty() {
            if let Ok(mut t) = tail_cb.lock() {
                *t = line.to_string();
            }
        }
    });
    let res =
        super::run_external_streaming("ffmpeg", &ffmpeg, &args, Some(on_out), Some(on_err)).await?;
    let secs = secs_cell.lock().map(|g| *g).unwrap_or(0.0);
    let tail = tail_cell.lock().map(|g| g.clone()).unwrap_or_default();
    if !res.success {
        let hint = if tail.contains("403") || tail.contains("401") {
            " (o servidor recusou: falta Referer/cookie ou o link expirou)"
        } else if tail.to_lowercase().contains("drm") || tail.contains("cenc") {
            " (conteudo com DRM nao e suportado)"
        } else {
            ""
        };
        return Err(anyhow!("ffmpeg falhou: {}{}", tail, hint));
    }
    super::report(&progress, &id, "done", secs as u64, Some(secs as u64), None);
    Ok(ManifestResult {
        path: out.to_string_lossy().to_string(),
        seconds: secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_headers() {
        let o = ManifestOptions {
            url: "".into(),
            dest_dir: "".into(),
            file_name: "".into(),
            referer: "https://x.com/".into(),
            user_agent: "".into(),
            cookie: "a=1".into(),
            extra_headers: vec!["X-Y: z".into()],
        };
        assert_eq!(
            headers_arg(&o).unwrap(),
            "Referer: https://x.com/\r\nOrigin: https://x.com\r\nCookie: a=1\r\nX-Y: z\r\n"
        );
    }
}
