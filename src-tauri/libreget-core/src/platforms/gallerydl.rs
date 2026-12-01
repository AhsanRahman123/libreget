use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::SystemTime;

use anyhow::anyhow;
use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::models::media::{DownloadOptions, DownloadResult, MediaInfo, MediaType, VideoQuality};
use crate::models::progress::ProgressUpdate;
use crate::platforms::traits::PlatformDownloader;

const GALLERY_HOSTS: &[&str] = &[
    "deviantart.com",
    "pixiv.net",
    "artstation.com",
    "flickr.com",
    "tumblr.com",
    "danbooru.donmai.us",
    "gelbooru.com",
    "e621.net",
    "rule34.xxx",
    "konachan.com",
    "yande.re",
    "newgrounds.com",
    "kemono.su",
    "kemono.party",
    "coomer.su",
    "fanbox.cc",
    "weibo.com",
    "boards.4chan.org",
    "boards.4channel.org",
    "imgur.com",
    "imgchest.com",
    "nhentai.net",
    "hentai-foundry.com",
    "baraag.net",
    "wallhaven.cc",
    "subscribestar.adult",
];

pub fn is_gallery_url(url: &str) -> bool {
    let host = match url::Url::parse(url) {
        Ok(u) => u
            .host_str()
            .map(|h| h.trim_start_matches("www.").to_lowercase()),
        Err(_) => None,
    };
    let Some(host) = host else {
        return false;
    };
    GALLERY_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{}", h)))
}

/// Twitter path segments that are app routes, not usernames.
const TWITTER_RESERVED: &[&str] = &[
    "home",
    "explore",
    "notifications",
    "messages",
    "settings",
    "search",
    "hashtag",
    "intent",
    "share",
    "login",
    "logout",
    "signup",
    "i",
    "about",
    "tos",
    "privacy",
    "compose",
    "jobs",
];

/// Bulk-listing URLs (profiles, subreddits) that the single-post platform
/// downloaders can't handle but gallery-dl can enumerate and download.
pub fn is_bulk_media_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed
        .host_str()
        .map(|h| h.trim_start_matches("www.").to_lowercase())
    else {
        return false;
    };
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();

    if host == "reddit.com" || host.ends_with(".reddit.com") {
        return match segments.as_slice() {
            ["r", _] => true,
            ["r", _, sort] => matches!(*sort, "hot" | "new" | "top" | "rising" | "best"),
            ["user" | "u", _] => true,
            ["user" | "u", _, tail] => matches!(*tail, "submitted" | "posts"),
            _ => false,
        };
    }

    if host == "twitter.com" || host == "x.com" {
        return match segments.as_slice() {
            [user] => !TWITTER_RESERVED.contains(user),
            [user, tail] => !TWITTER_RESERVED.contains(user) && matches!(*tail, "media" | "likes"),
            _ => false,
        };
    }

    false
}

pub struct GalleryDlDownloader;

impl GalleryDlDownloader {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GalleryDlDownloader {
    fn default() -> Self {
        Self::new()
    }
}

fn title_from_url(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        let host = parsed
            .host_str()
            .unwrap_or("gallery")
            .trim_start_matches("www.")
            .to_string();
        let last = parsed
            .path_segments()
            .and_then(|s| s.filter(|p| !p.is_empty()).next_back())
            .unwrap_or("")
            .to_string();
        if last.is_empty() {
            host
        } else {
            format!("{} - {}", host, last)
        }
    } else {
        "gallery".to_string()
    }
}

fn resolve_gallery_cookie_file(url: &str) -> Option<PathBuf> {
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let normalized = host.trim_start_matches("www.").to_lowercase();
            if let Some(path) = crate::platforms::cookie_provider::cookie_path_for(&normalized) {
                let valid = std::fs::metadata(&path)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false);
                if valid {
                    return Some(path);
                }
            }
        }
    }

    let ext_cookies = crate::core::paths::app_data_dir()?.join("chrome-extension-cookies.txt");
    let valid = std::fs::metadata(&ext_cookies)
        .map(|m| m.len() > 0)
        .unwrap_or(false);
    valid.then_some(ext_cookies)
}

fn extract_gallery_error_detail(stderr_content: &str) -> String {
    stderr_content
        .lines()
        .rev()
        .find(|l| {
            let l = l.to_lowercase();
            l.contains("error")
                || l.contains("forbidden")
                || l.contains("not found")
                || l.contains("unsupported")
        })
        .unwrap_or("gallery-dl failed")
        .trim()
        .to_string()
}

fn gallery_progress_percent(count: u64) -> f64 {
    ((count as f64 / (count as f64 + 4.0)) * 100.0).min(95.0)
}

#[async_trait]
impl PlatformDownloader for GalleryDlDownloader {
    fn name(&self) -> &str {
        "gallery"
    }

    fn can_handle(&self, url: &str) -> bool {
        is_gallery_url(url) || is_bulk_media_url(url)
    }

    async fn get_media_info(&self, url: &str) -> anyhow::Result<MediaInfo> {
        let title = title_from_url(url);
        Ok(MediaInfo {
            title,
            author: String::new(),
            platform: "gallery".to_string(),
            duration_seconds: None,
            thumbnail_url: None,
            available_qualities: vec![VideoQuality {
                label: "Gallery".to_string(),
                width: 0,
                height: 0,
                url: url.to_string(),
                format: "gallery".to_string(),
            }],
            media_type: MediaType::Carousel,
            file_size_bytes: None,
        })
    }

    async fn download(
        &self,
        info: &MediaInfo,
        opts: &DownloadOptions,
        progress: mpsc::Sender<ProgressUpdate>,
    ) -> anyhow::Result<DownloadResult> {
        let url = info
            .available_qualities
            .first()
            .map(|q| q.url.clone())
            .ok_or_else(|| anyhow!("No gallery URL available"))?;

        let bin = crate::core::dependencies::ensure_gallerydl()
            .await
            .ok_or_else(|| {
                anyhow!(
                    "gallery-dl is not available. Install gallery-dl to download from this site."
                )
            })?;

        std::fs::create_dir_all(&opts.output_dir)?;
        let _ = progress.send(ProgressUpdate::percent(-2.0)).await;

        let mut args = vec![
            "--no-colors".to_string(),
            "-D".to_string(),
            opts.output_dir.to_string_lossy().to_string(),
        ];

        if let Some(data_dir) = crate::core::paths::app_data_dir() {
            let archive_dir = data_dir.join("archive");
            if std::fs::create_dir_all(&archive_dir).is_ok() {
                let archive_file = archive_dir.join("gallery-dl.txt");
                args.push("--download-archive".to_string());
                args.push(archive_file.to_string_lossy().to_string());
            }
        }

        if let Some(cookie_file) = resolve_gallery_cookie_file(&url) {
            args.push("--cookies".to_string());
            args.push(cookie_file.to_string_lossy().to_string());
        }

        args.push("--".to_string());
        args.push(url);

        let started_at = SystemTime::now();

        if let Some(runner) = crate::core::external_runner::external_runner() {
            let progress_tx = progress.clone();
            let mut count: u64 = 0;
            let mut last_emit = std::time::Instant::now();
            let on_stdout: crate::core::external_runner::LineCallback = Box::new(move |line| {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
                    return;
                }
                count += 1;
                if last_emit.elapsed() >= std::time::Duration::from_millis(250) {
                    let pct = gallery_progress_percent(count);
                    let _ = progress_tx.try_send(ProgressUpdate::percent(pct));
                    last_emit = std::time::Instant::now();
                }
            });
            let on_stderr: crate::core::external_runner::LineCallback = Box::new(|_| {});

            let output = runner
                .run_streaming(
                    "gallery-dl",
                    &args,
                    opts.cancel_token.clone(),
                    on_stdout,
                    on_stderr,
                )
                .await?;

            if opts.cancel_token.is_cancelled() {
                anyhow::bail!("Download cancelled");
            }
            if !output.success {
                let stderr_content = String::from_utf8_lossy(&output.stderr);
                return Err(anyhow!(extract_gallery_error_detail(&stderr_content)));
            }
        } else {
            let mut cmd = crate::core::process::command(&bin);
            cmd.args(&args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            let mut child = cmd
                .spawn()
                .map_err(|e| anyhow!("Failed to start gallery-dl: {}", e))?;

            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("No stdout from gallery-dl"))?;
            let stderr_pipe = child
                .stderr
                .take()
                .ok_or_else(|| anyhow!("No stderr from gallery-dl"))?;

            let progress_tx = progress.clone();
            let reader_task = tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                let mut count: u64 = 0;
                let mut last_emit = std::time::Instant::now();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
                        continue;
                    }
                    count += 1;
                    if last_emit.elapsed() >= std::time::Duration::from_millis(250) {
                        let pct = gallery_progress_percent(count);
                        let _ = progress_tx.send(ProgressUpdate::percent(pct)).await;
                        last_emit = std::time::Instant::now();
                    }
                }
                count
            });

            let stderr_task = tokio::spawn(async move {
                let mut buf = String::new();
                let mut lines = BufReader::new(stderr_pipe).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    buf.push_str(&line);
                    buf.push('\n');
                }
                buf
            });

            let status = tokio::select! {
                s = child.wait() => s.map_err(|e| anyhow!("gallery-dl process failed: {}", e))?,
                _ = opts.cancel_token.cancelled() => {
                    let _ = child.kill().await;
                    let _ = reader_task.await;
                    let _ = stderr_task.await;
                    anyhow::bail!("Download cancelled");
                }
            };

            let _ = reader_task.await;
            let stderr_content = stderr_task.await.unwrap_or_default();

            if !status.success() {
                return Err(anyhow!(extract_gallery_error_detail(&stderr_content)));
            }
        }

        let (file_path, total_bytes) = collect_new_files(&opts.output_dir, started_at);
        if total_bytes == 0 {
            return Err(anyhow!(
                "gallery-dl completed but downloaded no new files (already archived or empty gallery)"
            ));
        }

        let _ = progress.send(ProgressUpdate::percent(100.0)).await;

        Ok(DownloadResult {
            file_path,
            file_size_bytes: total_bytes,
            duration_seconds: 0.0,
            torrent_id: None,
        })
    }
}

fn collect_new_files(dir: &Path, since: SystemTime) -> (PathBuf, u64) {
    let mut total: u64 = 0;
    let mut new_count = 0usize;
    let mut single: Option<PathBuf> = None;

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if modified < since {
                continue;
            }
            total += meta.len();
            new_count += 1;
            single = Some(path);
        }
    }

    let file_path = if new_count == 1 {
        single.unwrap_or_else(|| dir.to_path_buf())
    } else {
        dir.to_path_buf()
    };
    (file_path, total)
}

#[cfg(test)]
mod tests {
    use super::{is_bulk_media_url, is_gallery_url};

    #[test]
    fn matches_curated_gallery_hosts() {
        assert!(is_gallery_url(
            "https://www.deviantart.com/someartist/gallery"
        ));
        assert!(is_gallery_url("https://www.pixiv.net/en/users/12345"));
        assert!(is_gallery_url("https://danbooru.donmai.us/posts?tags=foo"));
        assert!(is_gallery_url("https://imgur.com/a/abcd"));
        assert!(is_gallery_url("https://blog.tumblr.com/"));
    }

    #[test]
    fn ignores_non_gallery_hosts() {
        assert!(!is_gallery_url("https://www.youtube.com/watch?v=x"));
        assert!(!is_gallery_url("https://www.instagram.com/p/abc/"));
        assert!(!is_gallery_url("https://example.com/image.jpg"));
        assert!(!is_gallery_url("not a url"));
    }

    #[test]
    fn bulk_matches_subreddits_and_profiles() {
        assert!(is_bulk_media_url("https://www.reddit.com/r/pics"));
        assert!(is_bulk_media_url("https://www.reddit.com/r/pics/top"));
        assert!(is_bulk_media_url("https://reddit.com/user/spez"));
        assert!(is_bulk_media_url("https://www.reddit.com/u/spez/submitted"));
        assert!(is_bulk_media_url("https://twitter.com/nasa"));
        assert!(is_bulk_media_url("https://x.com/nasa/media"));
    }

    #[test]
    fn bulk_ignores_single_posts_and_app_routes() {
        assert!(!is_bulk_media_url(
            "https://www.reddit.com/r/pics/comments/abc123/title/"
        ));
        assert!(!is_bulk_media_url("https://v.redd.it/abc"));
        assert!(!is_bulk_media_url("https://x.com/nasa/status/123456"));
        assert!(!is_bulk_media_url("https://x.com/home"));
        assert!(!is_bulk_media_url("https://twitter.com/i/web/status/1"));
        assert!(!is_bulk_media_url("https://x.com/search?q=foo"));
        assert!(!is_bulk_media_url("https://www.reddit.com/"));
    }
}
