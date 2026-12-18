use std::sync::Arc;

use serde::Serialize;

use crate::core::queue::{self, emit_queue_state_from_state};
use crate::core::url_parser;
use crate::platforms::Platform;
use crate::storage::config;
use crate::AppState;

#[cfg(not(target_os = "android"))]
use crate::core::ytdlp;
#[cfg(not(target_os = "android"))]
use crate::models::media::{FormatInfo, MediaInfo, MediaType};

#[derive(Clone, Serialize)]
pub struct PlatformInfo {
    pub platform: String,
    pub supported: bool,
    pub content_id: Option<String>,
    pub content_type: Option<String>,
}

#[tauri::command]
pub fn check_cookie_error() -> bool {
    let has_error = crate::core::ytdlp::has_cookie_error();
    if has_error {
        crate::core::ytdlp::clear_cookie_error();
    }
    has_error
}

#[derive(Clone, Serialize)]
pub struct PathLimitInfo {
    pub limit: usize,
    pub current: usize,
    pub reserve: usize,
    pub ok: bool,
}

#[tauri::command]
pub fn validate_output_path(output_dir: String) -> PathLimitInfo {
    match crate::core::path_limits::validate_output_dir(&output_dir) {
        Ok(()) => PathLimitInfo {
            limit: crate::core::path_limits::MAX_PATH_LEN,
            current: output_dir.chars().count() + crate::core::path_limits::SEPARATOR_RESERVE,
            reserve: crate::core::path_limits::MIN_FILENAME_RESERVE,
            ok: true,
        },
        Err(err) => PathLimitInfo {
            limit: err.limit,
            current: err.current,
            reserve: err.reserve,
            ok: false,
        },
    }
}

#[tauri::command]
pub async fn detect_platform(url: String) -> Result<PlatformInfo, String> {
    let _timer_start = std::time::Instant::now();
    match Platform::from_url(&url) {
        Some(platform) => {
            let parsed = url_parser::parse_url(&url);
            let platform_name = platform.to_string();
            let content_type = if platform_name == "direct_file" {
                Some("file".to_string())
            } else {
                parsed
                    .as_ref()
                    .map(|p| format!("{:?}", p.content_type).to_lowercase())
            };
            let result = Ok(PlatformInfo {
                platform: platform_name,
                supported: true,
                content_id: parsed.as_ref().and_then(|p| p.content_id.clone()),
                content_type,
            });
            tracing::debug!("[perf] detect_platform took {:?}", _timer_start.elapsed());
            result
        }
        None => {
            let is_valid_url = url::Url::parse(&url)
                .map(|u| u.scheme() == "http" || u.scheme() == "https")
                .unwrap_or(false);
            if is_valid_url
                && libreget_core::platforms::direct_file::looks_like_direct_file(&url).await
            {
                tracing::debug!("[perf] detect_platform took {:?}", _timer_start.elapsed());
                return Ok(PlatformInfo {
                    platform: "direct_file".to_string(),
                    supported: true,
                    content_id: None,
                    content_type: Some("file".to_string()),
                });
            }
            let result = Ok(PlatformInfo {
                platform: if is_valid_url {
                    "generic".to_string()
                } else {
                    "unknown".to_string()
                },
                supported: is_valid_url,
                content_id: None,
                content_type: None,
            });
            tracing::debug!("[perf] detect_platform took {:?}", _timer_start.elapsed());
            result
        }
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn get_media_formats(
    url: String,
    background: Option<bool>,
) -> Result<Vec<FormatInfo>, String> {
    let _timer_start = std::time::Instant::now();
    let ytdlp_path = ytdlp::ensure_ytdlp()
        .await
        .map_err(|e| format!("yt-dlp unavailable: {}", e))?;

    // Round 5: the size-estimation loop passes `background: true` so its
    // info fetches take the background yt-dlp slot lane and never hold
    // up a real download's starting-phase fetch; the single-download
    // format picker omits it and keeps the priority lane.
    let json = if background.unwrap_or(false) {
        ytdlp::get_video_info_with_priority(&ytdlp_path, &url, &[], ytdlp::SlotPriority::Background)
            .await
    } else {
        ytdlp::get_video_info(&ytdlp_path, &url, &[]).await
    }
    .map_err(|e| format!("Failed to get formats: {}", e))?;

    tracing::debug!("[perf] get_media_formats took {:?}", _timer_start.elapsed());
    Ok(ytdlp::parse_formats(&json))
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn prefetch_media_info(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
) -> Result<(), String> {
    let settings = config::load_settings(&app);
    crate::core::http_client::init_proxy(settings.proxy);

    let resolved = match crate::core::url_resolver::resolve_downloader(&state.registry, &url).await
    {
        Some(r) => r,
        None => return Err("No downloader available".to_string()),
    };
    let downloader = resolved.downloader;
    let platform_name = resolved.platform_name;

    let ytdlp_path = ytdlp::find_ytdlp_cached().await;

    tokio::spawn(async move {
        queue::prefetch_info_with_emit(
            &url,
            &*downloader,
            &platform_name,
            ytdlp_path.as_deref(),
            Some(app),
        )
        .await;
    });

    Ok(())
}

#[derive(Clone, Serialize)]
pub struct DownloadStarted {
    pub id: u64,
    pub title: String,
}

fn is_valid_time_range(r: &str) -> bool {
    let Some((a, b)) = r.split_once('-') else {
        return false;
    };
    let part_ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_digit() || c == ':' || c == '.')
    };
    part_ok(a) && (b == "inf" || part_ok(b))
}

#[derive(Clone, Serialize)]
pub struct PlaylistEntryInfo {
    pub index: u32,
    pub title: String,
    pub url: String,
    /// Round 4 (item 17): true when the entry cannot be downloaded —
    /// deleted/private/placeholder title or no usable URL — so the
    /// picker can start it unticked and out of the selected count.
    pub unavailable: bool,
    /// Round 4 (item 19): the entry's own thumbnail, so the playlist
    /// picker shows the video itself, not a bare link. The flat
    /// playlist fetch carries no thumbnail field, so for YouTube
    /// entries it is derived from the video id; `None` elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
}

/// Round 4 (item 17): is this flat-playlist entry unavailable? Matches
/// what `ytdlp::get_playlist_info` actually yields for dead entries:
/// yt-dlp flat output carries the literal titles "[Deleted video]" /
/// "[Private video]" for removed entries, an empty title when the entry
/// has none, and `parse_playlist_dump` substitutes "unknown" when the
/// title field is absent. An entry with no usable (http/magnet) URL is
/// likewise unavailable.
pub fn playlist_entry_unavailable(title: &str, url: &str) -> bool {
    let t = title.trim();
    if t.is_empty()
        || t == "[Deleted video]"
        || t == "[Private video]"
        || t == "NA"
        || t == "N/A"
        || t.eq_ignore_ascii_case("unknown")
    {
        return true;
    }
    let u = url.trim();
    !(u.starts_with("http://") || u.starts_with("https://") || u.starts_with("magnet:"))
}

#[derive(Clone, Serialize)]
pub struct MetadataFetchResult {
    pub title: String,
    pub saved: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct TorrentFileEntry {
    pub index: usize,
    pub path: String,
    pub size_bytes: u64,
}

#[cfg(not(target_os = "android"))]
fn is_torrent_source(url: &str) -> bool {
    url.starts_with("magnet:")
        || url.ends_with(".torrent")
        || (std::path::Path::new(url).exists()
            && std::path::Path::new(url)
                .extension()
                .map(|e| e == "torrent")
                .unwrap_or(false))
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn torrent_contents(url: String) -> Result<Vec<TorrentFileEntry>, String> {
    if !is_torrent_source(&url) {
        return Err("Not a torrent source".to_string());
    }

    let add_torrent = if url.starts_with("magnet:")
        || url.starts_with("http://")
        || url.starts_with("https://")
    {
        librqbit::AddTorrent::from_url(&url)
    } else {
        let path = std::path::Path::new(&url);
        if path.exists() && path.extension().map(|e| e == "torrent").unwrap_or(false) {
            let bytes = tokio::fs::read(path)
                .await
                .map_err(|e| format!("Failed to read .torrent file: {}", e))?;
            librqbit::AddTorrent::from_bytes(bytes)
        } else {
            librqbit::AddTorrent::from_url(&url)
        }
    };

    let tmp_dir = std::env::temp_dir().join("libreget-torrent-list");
    let session = librqbit::Session::new(tmp_dir)
        .await
        .map_err(|e| format!("Failed to init torrent session: {}", e))?;

    let opts = librqbit::AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };

    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        session.add_torrent(add_torrent, Some(opts)),
    )
    .await
    .map_err(|_| "Timed out resolving torrent metadata".to_string())?
    .map_err(|e| format!("Failed to resolve torrent: {}", e))?;

    let list = match resp {
        librqbit::AddTorrentResponse::ListOnly(l) => l,
        _ => return Err("Torrent did not return a file listing".to_string()),
    };

    let entries: Vec<TorrentFileEntry> = match list.info.iter_file_details() {
        Ok(iter) => iter
            .enumerate()
            .map(|(index, d)| TorrentFileEntry {
                index,
                path: d
                    .filename
                    .to_string()
                    .unwrap_or_else(|_| format!("file {}", index + 1)),
                size_bytes: d.len,
            })
            .collect(),
        Err(e) => return Err(format!("Failed to read torrent files: {}", e)),
    };

    Ok(entries)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn metadata_fetch(
    url: String,
    output_dir: String,
) -> Result<MetadataFetchResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let json = ytdlp::get_video_info(&ytdlp_path, &url, &[])
        .await
        .map_err(|e| e.to_string())?;

    let raw_title = json
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("metadata");
    let title = sanitize_filename::sanitize(raw_title);
    let dir = std::path::Path::new(&output_dir);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;

    let mut saved = Vec::new();

    let info_name = format!("{title}.info.json");
    let info_body = serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?;
    tokio::fs::write(dir.join(&info_name), info_body)
        .await
        .map_err(|e| e.to_string())?;
    saved.push(info_name);

    if let Some(desc) = json.get("description").and_then(|v| v.as_str()) {
        if !desc.trim().is_empty() {
            let dname = format!("{title}.description.txt");
            if tokio::fs::write(dir.join(&dname), desc).await.is_ok() {
                saved.push(dname);
            }
        }
    }

    if let Some(thumb) = json.get("thumbnail").and_then(|v| v.as_str()) {
        if let Ok(client) =
            crate::core::http_client::apply_global_proxy(reqwest::Client::builder()).build()
        {
            if let Ok(resp) = client.get(thumb).send().await {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        let tname = format!("{title}.jpg");
                        if tokio::fs::write(dir.join(&tname), &bytes).await.is_ok() {
                            saved.push(tname);
                        }
                    }
                }
            }
        }
    }

    Ok(MetadataFetchResult { title, saved })
}

#[derive(Clone, Serialize)]
pub struct ThumbnailInfo {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Serialize)]
pub struct ThumbnailListResult {
    pub title: String,
    pub thumbnails: Vec<ThumbnailInfo>,
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn thumbnails_list(url: String) -> Result<ThumbnailListResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let json = ytdlp::get_video_info(&ytdlp_path, &url, &[])
        .await
        .map_err(|e| e.to_string())?;

    let raw_title = json
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("thumbnail");
    let title = sanitize_filename::sanitize(raw_title);

    let mut seen: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    let mut thumbnails: Vec<ThumbnailInfo> = Vec::new();
    if let Some(arr) = json.get("thumbnails").and_then(|v| v.as_array()) {
        for entry in arr {
            let u = entry.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let w = entry.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let h = entry.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            if u.is_empty() || w == 0 || h == 0 {
                continue;
            }
            if seen.insert((w, h)) {
                thumbnails.push(ThumbnailInfo {
                    url: u.to_string(),
                    width: w,
                    height: h,
                });
            }
        }
    }
    thumbnails.sort_by(|a, b| (b.width * b.height).cmp(&(a.width * a.height)));

    if thumbnails.is_empty() {
        if let Some(single) = json.get("thumbnail").and_then(|v| v.as_str()) {
            if !single.is_empty() {
                thumbnails.push(ThumbnailInfo {
                    url: single.to_string(),
                    width: 0,
                    height: 0,
                });
            }
        }
    }

    Ok(ThumbnailListResult { title, thumbnails })
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn thumbnail_save(
    thumb_url: String,
    output_dir: String,
    file_name: String,
) -> Result<String, String> {
    let client = crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(&thumb_url)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let safe = sanitize_filename::sanitize(&file_name);
    let safe = if safe.to_lowercase().ends_with(".jpg") || safe.to_lowercase().ends_with(".webp") {
        safe
    } else {
        format!("{safe}.jpg")
    };
    let dir = std::path::Path::new(&output_dir);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::write(dir.join(&safe), &bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(safe)
}

#[derive(Clone, Serialize)]
pub struct SubtitleFormat {
    pub ext: String,
    pub url: String,
}

#[derive(Clone, Serialize)]
pub struct SubtitleTrack {
    pub lang: String,
    pub name: String,
    pub auto: bool,
    pub formats: Vec<SubtitleFormat>,
}

#[derive(Clone, Serialize)]
pub struct SubtitleListResult {
    pub title: String,
    pub tracks: Vec<SubtitleTrack>,
}

#[cfg(not(target_os = "android"))]
fn collect_sub_tracks(map: Option<&serde_json::Value>, auto: bool, out: &mut Vec<SubtitleTrack>) {
    let Some(obj) = map.and_then(|v| v.as_object()) else {
        return;
    };
    for (lang, arr) in obj {
        let Some(items) = arr.as_array() else {
            continue;
        };
        let mut formats = Vec::new();
        for f in items {
            let ext = f
                .get("ext")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let url = f
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !url.is_empty() {
                formats.push(SubtitleFormat { ext, url });
            }
        }
        if formats.is_empty() {
            continue;
        }
        let name = items
            .first()
            .and_then(|f| f.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or(lang)
            .to_string();
        out.push(SubtitleTrack {
            lang: lang.clone(),
            name,
            auto,
            formats,
        });
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn subtitles_list(url: String) -> Result<SubtitleListResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let json = ytdlp::get_video_info(&ytdlp_path, &url, &[])
        .await
        .map_err(|e| e.to_string())?;
    let title = sanitize_filename::sanitize(
        json.get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("subtitles"),
    );
    let mut tracks = Vec::new();
    collect_sub_tracks(json.get("subtitles"), false, &mut tracks);
    collect_sub_tracks(json.get("automatic_captions"), true, &mut tracks);
    Ok(SubtitleListResult { title, tracks })
}

#[cfg(not(target_os = "android"))]
async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    resp.text().await.map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
fn ensure_ext(name: &str, ext: &str) -> String {
    let safe = sanitize_filename::sanitize(name);
    if safe
        .to_lowercase()
        .ends_with(&format!(".{}", ext.to_lowercase()))
    {
        safe
    } else {
        format!("{safe}.{ext}")
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn subtitles_save(
    sub_url: String,
    ext: String,
    output_dir: String,
    file_name: String,
) -> Result<String, String> {
    let client = crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .build()
        .map_err(|e| e.to_string())?;
    let body = fetch_text(&client, &sub_url).await?;
    let dir = std::path::Path::new(&output_dir);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;
    let safe = ensure_ext(&file_name, if ext.is_empty() { "srt" } else { &ext });
    tokio::fs::write(dir.join(&safe), body)
        .await
        .map_err(|e| e.to_string())?;
    Ok(safe)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn subtitles_merge(
    primary_url: String,
    secondary_url: String,
    format: String,
    output_dir: String,
    file_name: String,
) -> Result<String, String> {
    let client = crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .build()
        .map_err(|e| e.to_string())?;
    let primary = fetch_text(&client, &primary_url).await?;
    let secondary = fetch_text(&client, &secondary_url).await?;
    let is_vtt = format.eq_ignore_ascii_case("vtt");
    let merged = if is_vtt {
        libreget_core::core::subtitle_merge::merge_bilingual_vtt(&primary, &secondary)
    } else {
        libreget_core::core::subtitle_merge::merge_bilingual_srt(&primary, &secondary)
    };
    let dir = std::path::Path::new(&output_dir);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;
    let safe = ensure_ext(&file_name, if is_vtt { "vtt" } else { "srt" });
    tokio::fs::write(dir.join(&safe), merged)
        .await
        .map_err(|e| e.to_string())?;
    Ok(safe)
}

#[derive(Clone, Serialize)]
pub struct VideoComment {
    pub id: String,
    pub parent: String,
    pub author: String,
    pub text: String,
    pub timestamp: i64,
    pub like_count: i64,
    pub is_uploader: bool,
}

#[derive(Clone, Serialize)]
pub struct CommentsResult {
    pub title: String,
    pub count: i64,
    pub comments: Vec<VideoComment>,
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn comments_fetch(
    url: String,
    max_comments: u32,
    sort: String,
) -> Result<CommentsResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let sort_v = if sort.eq_ignore_ascii_case("new") {
        "new"
    } else {
        "top"
    };
    let ea = format!(
        "youtube:max_comments={};comment_sort={}",
        max_comments.max(1),
        sort_v
    );
    let flags = vec![
        "--write-comments".to_string(),
        "--extractor-args".to_string(),
        ea,
    ];
    let json = ytdlp::get_video_info(&ytdlp_path, &url, &flags)
        .await
        .map_err(|e| e.to_string())?;
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("comments")
        .to_string();
    let count = json
        .get("comment_count")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let mut comments = Vec::new();
    if let Some(arr) = json.get("comments").and_then(|v| v.as_array()) {
        for c in arr {
            comments.push(VideoComment {
                id: c
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                parent: c
                    .get("parent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("root")
                    .to_string(),
                author: c
                    .get("author")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                text: c
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                timestamp: c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0),
                like_count: c.get("like_count").and_then(|v| v.as_i64()).unwrap_or(0),
                is_uploader: c
                    .get("author_is_uploader")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            });
        }
    }
    Ok(CommentsResult {
        title,
        count,
        comments,
    })
}

#[derive(Clone, Serialize)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Clone, Serialize)]
pub struct ChaptersResult {
    pub title: String,
    pub chapters: Vec<Chapter>,
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn chapters_fetch(url: String) -> Result<ChaptersResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let json = ytdlp::get_video_info(&ytdlp_path, &url, &[])
        .await
        .map_err(|e| e.to_string())?;
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("chapters")
        .to_string();
    let mut chapters = Vec::new();
    if let Some(arr) = json.get("chapters").and_then(|v| v.as_array()) {
        for ch in arr {
            chapters.push(Chapter {
                start: ch.get("start_time").and_then(|v| v.as_f64()).unwrap_or(0.0),
                end: ch.get("end_time").and_then(|v| v.as_f64()).unwrap_or(0.0),
                title: ch
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    Ok(ChaptersResult { title, chapters })
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn tools_save_text(
    output_dir: String,
    file_name: String,
    content: String,
) -> Result<String, String> {
    let safe = sanitize_filename::sanitize(&file_name);
    if safe.is_empty() {
        return Err("invalid file name".to_string());
    }
    let dir = std::path::Path::new(&output_dir);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::write(dir.join(&safe), content)
        .await
        .map_err(|e| e.to_string())?;
    Ok(safe)
}

#[derive(Clone, Serialize)]
pub struct LiveChatResult {
    pub count: usize,
    pub messages: Vec<libreget_core::core::livechat::LiveChatMessage>,
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn livechat_fetch(url: String) -> Result<LiveChatResult, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("libreget-livechat-{stamp}"));
    tokio::fs::create_dir_all(&tmp)
        .await
        .map_err(|e| e.to_string())?;

    let out_template = tmp.join("chat.%(ext)s");
    let result = (|| async {
        let output = libreget_core::core::ytdlp::ytdlp_command(&ytdlp_path)
            .arg("--skip-download")
            .arg("--write-subs")
            .arg("--sub-langs")
            .arg("live_chat")
            .arg("--no-warnings")
            .arg("-o")
            .arg(&out_template)
            .arg(&url)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            let line = err
                .lines()
                .find(|l| l.contains("ERROR"))
                .unwrap_or("yt-dlp failed");
            return Err(line.chars().take(240).collect::<String>());
        }

        let mut entries = tokio::fs::read_dir(&tmp).await.map_err(|e| e.to_string())?;
        let mut chat_file: Option<std::path::PathBuf> = None;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let p = entry.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".live_chat.json") {
                chat_file = Some(p);
                break;
            }
            if chat_file.is_none() && name.ends_with(".json") {
                chat_file = Some(p);
            }
        }
        let Some(chat_file) = chat_file else {
            return Err("no live chat available for this video".to_string());
        };
        let body = tokio::fs::read_to_string(&chat_file)
            .await
            .map_err(|e| e.to_string())?;
        let messages = libreget_core::core::livechat::parse_live_chat(&body);
        Ok(LiveChatResult {
            count: messages.len(),
            messages,
        })
    })()
    .await;

    let _ = tokio::fs::remove_dir_all(&tmp).await;
    result
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn playlist_entries(url: String) -> Result<Vec<PlaylistEntryInfo>, String> {
    let ytdlp_path = ytdlp::find_ytdlp_cached()
        .await
        .ok_or_else(|| "yt-dlp unavailable".to_string())?;
    let (_title, entries) = ytdlp::get_playlist_info(&ytdlp_path, &url, &[])
        .await
        .map_err(|e| e.to_string())?;
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let unavailable = playlist_entry_unavailable(&e.title, &e.url);
            let thumbnail_url = if unavailable {
                None
            } else {
                youtube_thumbnail_for_url(&e.url)
            };
            PlaylistEntryInfo {
                index: (i + 1) as u32,
                title: e.title,
                url: e.url,
                unavailable,
                thumbnail_url,
            }
        })
        .collect())
}

/// Aplica a seleção de itens de playlist (`playlist_items`, índices
/// 1-based) sobre o `MediaInfo` em cache, filtrando `available_qualities`
/// para os itens escolhidos.
///
/// Round 3 (Home item B, defesa em profundidade): uma seleção não-vazia
/// que NÃO pode ser honrada é erro explícito — nunca ignorar em silêncio
/// e baixar só o vídeo único. Isso vale para cache vazio, para info que
/// não é playlist e para índices que não casam com nenhum item.
#[cfg(not(target_os = "android"))]
fn apply_playlist_selection(
    info: Option<MediaInfo>,
    playlist_items: &Option<Vec<u32>>,
) -> Result<Option<MediaInfo>, String> {
    let Some(sel) = playlist_items.as_ref().filter(|s| !s.is_empty()) else {
        return Ok(info);
    };
    let Some(mut info) = info else {
        return Err(
            "Playlist selection could not be applied: no playlist info is cached for this URL. Fetch the playlist first, then start the download again."
                .to_string(),
        );
    };
    if info.media_type != MediaType::Playlist {
        return Err(
            "Playlist selection could not be applied: this URL did not resolve to a playlist. Refusing to download just the single item."
                .to_string(),
        );
    }
    let set: std::collections::HashSet<u32> = sel.iter().copied().collect();
    let filtered: Vec<_> = info
        .available_qualities
        .iter()
        .enumerate()
        .filter(|(i, _)| set.contains(&((*i as u32) + 1)))
        .map(|(_, q)| q.clone())
        .collect();
    if filtered.is_empty() {
        return Err(
            "Playlist selection could not be applied: none of the selected items exist in this playlist."
                .to_string(),
        );
    }
    info.available_qualities = filtered;
    Ok(Some(info))
}

/// One playlist entry chosen by the user, ready to become its OWN queue
/// item (round 4, item 19). Selections no longer ride inside one opaque
/// aggregate playlist item: each selected entry materialises as an
/// individual queue item with its own title, thumbnail and URL, governed
/// by the same spawn gate and concurrency limit as any single download.
#[cfg(not(target_os = "android"))]
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedEntry {
    pub index: u32,
    pub title: String,
    pub url: String,
    pub thumbnail_url: Option<String>,
}

/// The `list=` playlist id carried by a URL, if any (round 4, item 4).
#[cfg(not(target_os = "android"))]
pub fn extract_list_param(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    parsed
        .query_pairs()
        .find(|(k, v)| k == "list" && !v.is_empty())
        .map(|(_, v)| v.into_owned())
}

/// Where a playlist selection can be resolved from (round 4, item 4 —
/// the watch-URL join). Pure decision logic, unit-tested; the fetch
/// itself happens in `download_from_url`.
#[cfg(not(target_os = "android"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionSource {
    /// Cached info already IS the playlist: filter it.
    CachedPlaylist,
    /// Cached info is a single video, but the URL carries a playlist id:
    /// resolve the playlist through `get_playlist_info` and apply the
    /// selection against THAT.
    FetchPlaylist,
}

#[cfg(not(target_os = "android"))]
pub fn selection_source(cached_is_playlist: bool, url: &str) -> Result<SelectionSource, String> {
    if cached_is_playlist {
        return Ok(SelectionSource::CachedPlaylist);
    }
    if extract_list_param(url).is_some() {
        return Ok(SelectionSource::FetchPlaylist);
    }
    Err(
        "Playlist selection could not be applied: this URL did not resolve to a playlist and carries no playlist (list=) of its own. Refusing to download just the single item."
            .to_string(),
    )
}

/// Entries of a cached playlist MediaInfo as (index, title, url,
/// thumbnail). Labels are `"<n>. <title>"` for playlists (see the
/// playlist builders); the prefix is stripped for the item title.
#[cfg(not(target_os = "android"))]
fn entries_from_cached_info(info: &MediaInfo) -> Vec<SelectedEntry> {
    info.available_qualities
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let label = q.label.trim();
            let title = match label.split_once(". ") {
                Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
                _ => label.to_string(),
            };
            SelectedEntry {
                index: (i + 1) as u32,
                title,
                url: q.url.clone(),
                thumbnail_url: youtube_thumbnail_for_url(&q.url),
            }
        })
        .collect()
}

/// YouTube's per-video thumbnail, derivable from the entry's video id —
/// the flat playlist fetch carries no thumbnail field.
#[cfg(not(target_os = "android"))]
fn youtube_thumbnail_for_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let id = if host.contains("youtu.be") {
        parsed
            .path()
            .trim_matches('/')
            .split('/')
            .next()
            .map(|s| s.to_string())
    } else if host.contains("youtube") {
        parsed
            .query_pairs()
            .find(|(k, _)| k == "v")
            .map(|(_, v)| v.into_owned())
    } else {
        None
    }?;
    if id.is_empty() {
        None
    } else {
        Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id))
    }
}

/// Filter (index, title, url, thumbnail) entries to the user's 1-based
/// selection. Matching nothing is an explicit error, never a silent
/// fall-back to the whole list or the single video.
#[cfg(not(target_os = "android"))]
pub fn filter_selected_entries(
    entries: &[SelectedEntry],
    playlist_items: &[u32],
) -> Result<Vec<SelectedEntry>, String> {
    let set: std::collections::HashSet<u32> = playlist_items.iter().copied().collect();
    let chosen: Vec<SelectedEntry> = entries
        .iter()
        .filter(|e| set.contains(&e.index))
        .cloned()
        .collect();
    if chosen.is_empty() {
        return Err(
            "Playlist selection could not be applied: none of the selected items exist in this playlist."
                .to_string(),
        );
    }
    Ok(chosen)
}

/// Round 4 (item 3) defence in depth: the two halves of "Download both"
/// are two separate `download_from_url` calls, dispatched sequentially
/// by the frontend with the SAME selection on the first (video) call.
/// If the audio companion call arrives without a selection, the most
/// recent selection recorded for the same URL + output folder (within a
/// short window — the halves are dispatched seconds apart) is applied
/// to it, so the audio half can never silently walk the whole playlist
/// the way it did in FIXED3 test 8.
#[cfg(not(target_os = "android"))]
static RECENT_SELECTIONS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, (Vec<u32>, std::time::Instant)>>,
> = std::sync::OnceLock::new();

#[cfg(not(target_os = "android"))]
fn recent_selections(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (Vec<u32>, std::time::Instant)>> {
    RECENT_SELECTIONS.get_or_init(|| std::sync::Mutex::new(Default::default()))
}

#[cfg(not(target_os = "android"))]
pub fn record_recent_selection(url: &str, output_dir: &str, selection: &[u32]) {
    if selection.is_empty() {
        return;
    }
    if let Ok(mut map) = recent_selections().lock() {
        map.insert(
            format!("{}\n{}", url, output_dir),
            (selection.to_vec(), std::time::Instant::now()),
        );
    }
}

#[cfg(not(target_os = "android"))]
pub fn recent_selection(url: &str, output_dir: &str) -> Option<Vec<u32>> {
    let map = recent_selections().lock().ok()?;
    let (sel, at) = map.get(&format!("{}\n{}", url, output_dir))?;
    if at.elapsed() < std::time::Duration::from_secs(60) {
        Some(sel.clone())
    } else {
        None
    }
}

/// Enqueue one queue item per selected entry (round 4, item 19). Every
/// item carries the entry's own URL and title, a preview MediaInfo (its
/// thumbnail; the real info is fetched when the item starts, like any
/// single download), the request's mode/quality, and the origin label
/// ("Playlist: <title>"). Returns the new item ids in selection order.
/// Entries already queued in the same mode are skipped by the queue's
/// own duplicate guard and by the explicit check here.
#[cfg(not(target_os = "android"))]
#[allow(clippy::too_many_arguments)]
pub fn enqueue_selected_entries(
    q: &mut queue::DownloadQueue,
    first_id: u64,
    entries: &[SelectedEntry],
    platform_name: &str,
    output_dir: &str,
    download_mode: Option<String>,
    quality: Option<String>,
    referer: Option<String>,
    downloader: Arc<dyn crate::platforms::traits::PlatformDownloader>,
    ytdlp_path: Option<std::path::PathBuf>,
    cookie_slug: Option<String>,
    custom_ytdlp_args: Option<Vec<String>>,
    scheduled_at: Option<u64>,
    stop_at: Option<u64>,
    origin_label: Option<String>,
) -> Vec<u64> {
    let mut ids = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        if q.has_url_with_mode(&entry.url, download_mode.as_deref()) {
            continue;
        }
        let id = q.next_available_id(first_id + i as u64);
        let preview = MediaInfo {
            title: entry.title.clone(),
            author: String::new(),
            platform: platform_name.to_string(),
            duration_seconds: None,
            thumbnail_url: entry.thumbnail_url.clone(),
            available_qualities: Vec::new(),
            media_type: MediaType::Video,
            file_size_bytes: None,
        };
        q.enqueue(
            id,
            entry.url.clone(),
            platform_name.to_string(),
            entry.title.clone(),
            output_dir.to_string(),
            download_mode.clone(),
            quality.clone(),
            None,
            referer.clone(),
            None,
            None,
            None,
            Some(preview),
            None,
            None,
            downloader.clone(),
            ytdlp_path.clone(),
            false,
            cookie_slug.clone(),
            custom_ytdlp_args.clone(),
            None,
            scheduled_at,
            stop_at,
            origin_label.clone(),
        );
        ids.push(id);
    }
    ids
}

#[cfg(not(target_os = "android"))]
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn download_from_url(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    output_dir: String,
    download_mode: Option<String>,
    quality: Option<String>,
    format_id: Option<String>,
    referer: Option<String>,
    cookie_slug: Option<String>,
    time_range: Option<String>,
    playlist_items: Option<Vec<u32>>,
    torrent_files: Option<Vec<usize>>,
    scheduled_at: Option<u64>,
    stop_at: Option<u64>,
    audio_format: Option<String>,
) -> Result<DownloadStarted, String> {
    let _timer_start = std::time::Instant::now();
    let platform = Platform::from_url(&url);

    if matches!(platform, Some(Platform::Hotmart) | Some(Platform::Udemy)) {
        return Err("Course platforms can't be downloaded from a URL. Open the Courses page (requires the Courses plugin and a logged-in account).".to_string());
    }

    let custom_ytdlp_args = match time_range.as_deref().map(str::trim) {
        Some(r) if !r.is_empty() && is_valid_time_range(r) => {
            Some(vec!["--download-sections".to_string(), format!("*{}", r)])
        }
        _ => None,
    };

    if let Err(err) = crate::core::path_limits::validate_output_dir(&output_dir) {
        return Err(format!(
            "PathTooLong|{}|{}|{}",
            err.limit, err.current, err.reserve
        ));
    }

    let mut download_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let download_queue = state.download_queue.clone();

    {
        let settings = config::load_settings(&app);
        crate::core::http_client::init_proxy(settings.proxy.clone());
        crate::core::http_fetcher::set_global_max_concurrent_segments(
            settings.advanced.max_concurrent_segments as usize,
        );
        let mut q = download_queue.lock().await;
        q.max_concurrent = settings.advanced.max_concurrent_downloads.max(1);
        q.stagger_delay_ms = settings.advanced.stagger_delay_ms;
        q.default_max_retries = settings.advanced.max_retries;
        if q.has_url_with_mode(&url, download_mode.as_deref()) {
            tracing::debug!("[perf] download_from_url took {:?}", _timer_start.elapsed());
            return Err("Download already in progress for this URL".to_string());
        }
        download_id = q.next_available_id(download_id);
    }

    let resolved = match crate::core::url_resolver::resolve_downloader(&state.registry, &url).await
    {
        Some(r) => r,
        None => {
            tracing::debug!("[perf] download_from_url took {:?}", _timer_start.elapsed());
            return Err("No downloader available for this URL".to_string());
        }
    };
    let downloader = resolved.downloader;
    let platform_name = resolved.platform_name;
    let title = url.clone();
    let ytdlp_path = ytdlp::find_ytdlp_cached().await;

    // ── Round 4 (items 4 + 19 + 3): a playlist selection materialises as
    // ONE QUEUE ITEM PER SELECTED ENTRY — never one opaque aggregate.
    // The selection is resolved from the cached playlist info when there
    // is one, and otherwise (watch URL: the cached info is the single
    // video) by joining through `get_playlist_info` on the URL's list=
    // id. An audio companion call that arrives without a selection
    // inherits the selection recorded moments earlier for the same URL.
    let mut effective_selection: Option<Vec<u32>> =
        playlist_items.clone().filter(|s| !s.is_empty());
    if effective_selection.is_none() && download_mode.as_deref() == Some("audio") {
        effective_selection = recent_selection(&url, &output_dir);
    }
    if let Some(sel) = effective_selection.clone() {
        let cached = queue::try_get_cached_info(&url).await;
        let cached_is_playlist = cached
            .as_ref()
            .map(|i| i.media_type == MediaType::Playlist)
            .unwrap_or(false);
        let (chosen, playlist_title) = match selection_source(cached_is_playlist, &url) {
            Ok(SelectionSource::CachedPlaylist) => {
                // apply_playlist_selection stays the cached-playlist
                // filter contract (explicit errors, never a silent drop);
                // the filtered info's entries become the items.
                match apply_playlist_selection(cached, &Some(sel.clone())) {
                    Ok(Some(info)) => {
                        let title = info.title.clone();
                        (entries_from_cached_info(&info), title)
                    }
                    Ok(None) => {
                        return Err(
                            "Playlist selection could not be applied: no playlist info is cached for this URL."
                                .to_string(),
                        )
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(SelectionSource::FetchPlaylist) => {
                let Some(yp) = ytdlp_path.clone() else {
                    return Err("yt-dlp unavailable".to_string());
                };
                match ytdlp::get_playlist_info(&yp, &url, &[]).await {
                    Ok((plist_title, raw_entries)) => {
                        let entries: Vec<SelectedEntry> = raw_entries
                            .into_iter()
                            .enumerate()
                            .map(|(i, e)| SelectedEntry {
                                index: (i + 1) as u32,
                                thumbnail_url: youtube_thumbnail_for_url(&e.url),
                                title: e.title,
                                url: e.url,
                            })
                            .collect();
                        match filter_selected_entries(&entries, &sel) {
                            Ok(c) => (c, plist_title),
                            Err(e) => return Err(e),
                        }
                    }
                    Err(e) => {
                        return Err(format!(
                            "Playlist selection could not be applied: could not load the playlist for this URL: {}",
                            e
                        ))
                    }
                }
            }
            Err(e) => return Err(e),
        };
        record_recent_selection(&url, &output_dir, &sel);
        let origin_label = if playlist_title.trim().is_empty() {
            "Playlist".to_string()
        } else {
            format!("Playlist: {}", playlist_title)
        };
        let (new_ids, state_to_emit) = {
            let mut q = download_queue.lock().await;
            let ids = enqueue_selected_entries(
                &mut q,
                download_id,
                &chosen,
                &platform_name,
                &output_dir,
                download_mode.clone(),
                quality.clone(),
                referer.clone(),
                downloader.clone(),
                ytdlp_path.clone(),
                cookie_slug.clone(),
                custom_ytdlp_args.clone(),
                scheduled_at,
                stop_at,
                Some(origin_label),
            );
            let next_ids = q.next_queued_ids();
            for nid in &next_ids {
                q.mark_active(*nid);
            }
            (ids, q.get_state())
        };
        if new_ids.is_empty() {
            return Err("Download already in progress for this URL".to_string());
        }
        for id in &new_ids {
            queue::set_audio_format_override(*id, audio_format.clone());
        }
        emit_queue_state_from_state(&app, state_to_emit);
        let q_clone = download_queue.clone();
        let app_clone = app.clone();
        let start_ids = new_ids.clone();
        tokio::spawn(async move {
            let ids_to_start = {
                let q = q_clone.lock().await;
                q.items
                    .iter()
                    .filter(|i| i.status == queue::QueueStatus::Active)
                    .filter(|i| start_ids.contains(&i.id))
                    .map(|i| i.id)
                    .collect::<Vec<_>>()
            };
            for nid in ids_to_start {
                let a = app_clone.clone();
                let qc = q_clone.clone();
                tokio::spawn(async move {
                    queue::spawn_download(a, qc, nid).await;
                });
            }
        });
        tracing::debug!("[perf] download_from_url took {:?}", _timer_start.elapsed());
        return Ok(DownloadStarted {
            id: new_ids[0],
            title: playlist_title,
        });
    }

    let cached_info = {
        let info = queue::try_get_cached_info(&url).await;
        // Sem seleção, o info em cache segue intacto (o caminho agregado
        // de playlist inteira, sem itens marcados, continua como estava).
        match apply_playlist_selection(info, &None) {
            Ok(info) => info,
            Err(e) => {
                tracing::debug!("[perf] download_from_url took {:?}", _timer_start.elapsed());
                return Err(e);
            }
        }
    };

    let state_to_emit = {
        let mut q = download_queue.lock().await;
        q.enqueue(
            download_id,
            url,
            platform_name,
            title.clone(),
            output_dir,
            download_mode,
            quality,
            format_id,
            referer,
            None,
            None,
            None,
            cached_info,
            None,
            None,
            downloader,
            ytdlp_path,
            false,
            cookie_slug,
            custom_ytdlp_args,
            torrent_files,
            scheduled_at,
            stop_at,
            None,
        );
        // Round 3 (Home item E): formato de áudio POR download (opus/m4a/
        // mp3 do seletor do Home) — o override da fila vence a setting
        // global `music_audio_format` e é limpo quando o item sai.
        queue::set_audio_format_override(download_id, audio_format);

        let next_ids = q.next_queued_ids();
        for nid in &next_ids {
            q.mark_active(*nid);
        }
        q.get_state()
    };
    emit_queue_state_from_state(&app, state_to_emit);

    let q_clone = download_queue.clone();
    let app_clone = app.clone();
    tokio::spawn(async move {
        let ids_to_start = {
            let q = q_clone.lock().await;
            q.items
                .iter()
                .filter(|i| i.status == queue::QueueStatus::Active)
                .filter(|i| i.id == download_id)
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };

        let stagger = {
            let q = q_clone.lock().await;
            q.stagger_delay_ms
        };

        for (i, nid) in ids_to_start.into_iter().enumerate() {
            if i > 0 && stagger > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(stagger)).await;
            }
            let a = app_clone.clone();
            let qc = q_clone.clone();
            tokio::spawn(async move {
                queue::spawn_download(a, qc, nid).await;
            });
        }
    });

    tracing::debug!("[perf] download_from_url took {:?}", _timer_start.elapsed());
    Ok(DownloadStarted {
        id: download_id,
        title,
    })
}

fn validate_custom_ytdlp_args(args: &[String]) -> Result<(), String> {
    for arg in args {
        let trimmed = arg.trim();
        let lower = trimmed.to_ascii_lowercase();
        let name = lower.split('=').next().unwrap_or(&lower);
        if matches!(
            name,
            "--exec"
                | "--exec-before-download"
                | "--external-downloader"
                | "--downloader"
                | "--external-downloader-args"
                | "--downloader-args"
                | "--config-locations"
                | "--config-location"
                | "--alias"
                | "--print-to-file"
                | "--netrc-cmd"
                | "--ffmpeg-location"
                | "--postprocessor-args"
                | "--ppa"
                | "--batch-file"
                | "-a"
        ) {
            return Err(format!("Disallowed yt-dlp argument for security: {name}"));
        }
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn download_with_custom_args(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    output_dir: String,
    custom_args: Vec<String>,
    cookie_slug: Option<String>,
) -> Result<DownloadStarted, String> {
    if url.trim().is_empty() {
        return Err("URL is required".to_string());
    }
    validate_custom_ytdlp_args(&custom_args)?;
    if let Err(err) = crate::core::path_limits::validate_output_dir(&output_dir) {
        return Err(format!(
            "PathTooLong|{}|{}|{}",
            err.limit, err.current, err.reserve
        ));
    }

    let mut download_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let download_queue = state.download_queue.clone();
    {
        let settings = config::load_settings(&app);
        let mut q = download_queue.lock().await;
        q.max_concurrent = settings.advanced.max_concurrent_downloads.max(1);
        q.stagger_delay_ms = settings.advanced.stagger_delay_ms;
        q.default_max_retries = settings.advanced.max_retries;
        if q.has_url_with_mode(&url, None) {
            return Err("Download already in progress for this URL".to_string());
        }
        download_id = q.next_available_id(download_id);
    }

    let downloader: Arc<dyn crate::platforms::traits::PlatformDownloader> =
        Arc::new(crate::platforms::generic_ytdlp::GenericYtdlpDownloader::new());

    let title = url.clone();
    let ytdlp_path = ytdlp::find_ytdlp_cached().await;

    let state_to_emit = {
        let mut q = download_queue.lock().await;
        q.enqueue(
            download_id,
            url,
            "generic".to_string(),
            title.clone(),
            output_dir,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            downloader,
            ytdlp_path,
            false,
            cookie_slug,
            Some(custom_args),
            None,
            None,
            None,
            None,
        );
        let next_ids = q.next_queued_ids();
        for nid in &next_ids {
            q.mark_active(*nid);
        }
        q.get_state()
    };
    emit_queue_state_from_state(&app, state_to_emit);

    let q_clone = download_queue.clone();
    let app_clone = app.clone();
    tokio::spawn(async move {
        let ids_to_start = {
            let q = q_clone.lock().await;
            q.items
                .iter()
                .filter(|i| i.status == queue::QueueStatus::Active)
                .filter(|i| i.id == download_id)
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        for nid in ids_to_start {
            let a = app_clone.clone();
            let qc = q_clone.clone();
            tokio::spawn(async move {
                queue::spawn_download(a, qc, nid).await;
            });
        }
    });

    Ok(DownloadStarted {
        id: download_id,
        title,
    })
}

#[tauri::command]
pub async fn cancel_generic_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<String, String> {
    let (state_to_emit, seeding_torrent_id) = {
        let mut q = state.download_queue.lock().await;
        let (cancelled, torrent_id) = q.cancel(download_id);
        if cancelled {
            (Some(q.get_state()), torrent_id)
        } else {
            (None, None)
        }
    };
    if let Some(tid) = seeding_torrent_id {
        if let Some(session) = state.torrent_session.lock().await.as_ref() {
            let _ = session
                .delete(librqbit::api::TorrentIdOrHash::Id(tid), false)
                .await;
        }
    }
    if let Some(s) = state_to_emit {
        emit_queue_state_from_state(&app, s);
        queue::try_start_next(app, state.download_queue.clone()).await;
        Ok("Download cancelled".to_string())
    } else if crate::commands::nami::dispatcher::cancel_running_download(&download_id.to_string())
        .is_ok()
    {
        Ok("Download cancelled".to_string())
    } else {
        Err("No active download for this ID".to_string())
    }
}

#[tauri::command]
pub async fn pause_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<String, String> {
    let (state_to_emit, torrent_id) = {
        let mut q = state.download_queue.lock().await;
        if q.pause(download_id) {
            let tid = q
                .items
                .iter()
                .find(|i| i.id == download_id)
                .and_then(|i| i.torrent_id);
            (Some(q.get_state()), tid)
        } else {
            (None, None)
        }
    };
    if let Some(tid) = torrent_id {
        if let Some(session) = state.torrent_session.lock().await.as_ref() {
            if let Some(handle) = session.get(librqbit::api::TorrentIdOrHash::Id(tid)) {
                let _ = session.pause(&handle).await;
            }
        }
    }
    if let Some(s) = state_to_emit {
        emit_queue_state_from_state(&app, s);
        queue::try_start_next(app, state.download_queue.clone()).await;
        Ok("Download paused".to_string())
    } else {
        Err("Download cannot be paused".to_string())
    }
}

#[tauri::command]
pub async fn resume_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<String, String> {
    let (state_to_emit, torrent_id) = {
        let mut q = state.download_queue.lock().await;
        if q.resume(download_id) {
            let tid = q
                .items
                .iter()
                .find(|i| i.id == download_id)
                .and_then(|i| i.torrent_id);
            (Some(q.get_state()), tid)
        } else {
            (None, None)
        }
    };
    if let Some(tid) = torrent_id {
        if let Some(session) = state.torrent_session.lock().await.as_ref() {
            if let Some(handle) = session.get(librqbit::api::TorrentIdOrHash::Id(tid)) {
                let _ = session.unpause(&handle).await;
            }
        }
    }
    if let Some(s) = state_to_emit {
        emit_queue_state_from_state(&app, s);
        // A download paused during its starting phase has no live process
        // to resume; resume() re-queued it, so give the starter a chance
        // to pick it up (this is a no-op for process-resumed items).
        queue::try_start_next(app, state.download_queue.clone()).await;
        Ok("Download resumed".to_string())
    } else {
        Err("Download cannot be resumed".to_string())
    }
}

#[tauri::command]
pub async fn retry_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<String, String> {
    let state_to_emit = {
        let mut q = state.download_queue.lock().await;
        if q.retry(download_id) {
            Some(q.get_state())
        } else {
            None
        }
    };
    if let Some(s) = state_to_emit {
        emit_queue_state_from_state(&app, s);
        queue::try_start_next(app, state.download_queue.clone()).await;
        Ok("Download re-queued".to_string())
    } else if let Some(params) =
        crate::commands::nami::dispatcher::pull_retry_params(&download_id.to_string())
    {
        // Round 8: a failed Nami profile-pull card retries through
        // the same command. The pull re-runs under the same id
        // (progress events keep flowing to the card) and the
        // download archives make it incremental — already-landed
        // files are skipped, only the missing ones are fetched.
        let app_clone = app.clone();
        let id_string = download_id.to_string();
        tokio::spawn(async move {
            let result = crate::commands::nami::dispatcher::execute_download_workflow(
                app_clone.clone(),
                params.url,
                params.output_dir,
                params.cookies_file,
                params.content_type,
                id_string.clone(),
                params.app_data_dir,
                params.skip_replies,
                None,
                params.full_check,
            )
            .await;
            if let Ok(result) = result {
                crate::commands::nami::dispatcher::emit_pull_finished(
                    &app_clone, &id_string, &result,
                );
            }
        });
        Ok("Download re-queued".to_string())
    } else {
        Err("Download cannot be retried".to_string())
    }
}

// Deletes only the exact recorded final path (file → unlink, dir → recursive)
// when it exists, plus http_fetcher sidecars derived from that exact path.
// Bounded by construction: every target is derived from the stored file_path,
// so it can never touch an unrelated file. Best-effort: failures here never
// fail the list removal.
fn delete_downloaded_path(path: &str) {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return;
    }
    match p.metadata() {
        Ok(meta) if meta.is_dir() => {
            if let Err(e) = std::fs::remove_dir_all(p) {
                tracing::warn!("[remove] failed to delete directory: {}", e);
            }
        }
        Ok(_) => {
            if let Err(e) = std::fs::remove_file(p) {
                tracing::warn!("[remove] failed to delete file: {}", e);
            }
        }
        Err(_) => {}
    }
    for suffix in [".part", ".resume.json"] {
        let sidecar = format!("{}{}", path, suffix);
        let sp = std::path::Path::new(&sidecar);
        if sp.is_file() {
            let _ = std::fs::remove_file(sp);
        }
    }
}

#[tauri::command]
pub async fn failed_download_leftovers(
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<Vec<libreget_core::core::leftovers::LeftoverFile>, String> {
    let q = state.download_queue.lock().await;
    let Some(item) = q
        .items
        .iter()
        .find(|i| i.id == download_id && matches!(i.status, queue::QueueStatus::Error { .. }))
    else {
        return Ok(Vec::new());
    };
    let finished = item.file_path.as_deref().map(std::path::Path::new);
    let mut files = libreget_core::core::leftovers::task_leftovers(download_id, finished);
    if files.is_empty() {
        if let Some(fp) = item.file_path.as_deref() {
            files = libreget_core::core::leftovers::find_leftovers(
                &[std::path::PathBuf::from(fp)],
                finished,
            )
            .into_iter()
            .map(|p| libreget_core::core::leftovers::LeftoverFile {
                size_bytes: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.to_string_lossy().into_owned()),
                path: p.to_string_lossy().into_owned(),
            })
            .collect();
        }
    }
    Ok(files)
}

#[tauri::command]
pub async fn remove_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
    delete_file: Option<bool>,
    delete_partials: Option<bool>,
) -> Result<String, String> {
    let (state_to_emit, seeding_torrent_id, file_path) = {
        let mut q = state.download_queue.lock().await;
        if delete_partials.unwrap_or(false) {
            if let Some(item) = q.items.iter().find(|i| {
                i.id == download_id && matches!(i.status, queue::QueueStatus::Error { .. })
            }) {
                let finished = item.file_path.as_deref().map(std::path::Path::new);
                libreget_core::core::leftovers::delete_task_leftovers(download_id, finished);
                if let Some(fp) = item.file_path.as_deref() {
                    let orphans = libreget_core::core::leftovers::find_leftovers(
                        &[std::path::PathBuf::from(fp)],
                        finished,
                    );
                    for o in orphans {
                        let _ = std::fs::remove_file(o);
                    }
                }
            }
        }
        libreget_core::core::leftovers::forget_task_destinations(download_id);
        let path = if delete_file.unwrap_or(false) {
            q.items
                .iter()
                .find(|i| i.id == download_id)
                .and_then(|i| i.file_path.clone())
        } else {
            None
        };
        match q.remove(download_id) {
            Some(torrent_id) => (Some(q.get_state()), torrent_id, path),
            None => (None, None, None),
        }
    };
    if let Some(tid) = seeding_torrent_id {
        if let Some(session) = state.torrent_session.lock().await.as_ref() {
            let _ = session
                .delete(librqbit::api::TorrentIdOrHash::Id(tid), false)
                .await;
        }
    }
    if let Some(path) = file_path {
        delete_downloaded_path(&path);
    }
    if let Some(s) = state_to_emit {
        crate::core::download_log::clear(download_id);
        emit_queue_state_from_state(&app, s);
        queue::try_start_next(app, state.download_queue.clone()).await;
        Ok("Download removed".to_string())
    } else {
        Err("Download not found".to_string())
    }
}

/// Último comando yt-dlp rodado para este download (argv redigido). `None`
/// quando o item nunca chegou a rodar o yt-dlp (arquivo direto, torrent…).
#[tauri::command]
pub fn get_download_command(download_id: u64) -> Option<libreget_core::core::ytdlp::CommandRecord> {
    libreget_core::core::ytdlp::get_command(download_id)
}

/// "Editar e tentar de novo": recebe o comando como texto, tokeniza como um
/// shell faria (sem rodar shell nenhum) e re-enfileira o item com esse argv.
#[tauri::command]
pub async fn retry_download_with_command(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
    command: String,
) -> Result<String, String> {
    let argv = libreget_core::core::shell_words::split(&command)
        .map_err(|e| format!("Invalid command: {}", e))?;
    if argv.is_empty() {
        return Err("Command is empty".to_string());
    }
    let state_to_emit = {
        let mut q = state.download_queue.lock().await;
        q.retry_with_command(download_id, argv)?;
        q.get_state()
    };
    emit_queue_state_from_state(&app, state_to_emit);
    queue::try_start_next(app, state.download_queue.clone()).await;
    Ok("Download re-queued with custom command".to_string())
}

/// Uma linha bruta do `--progress-template` do yt-dlp:
/// ` 75.9%|eta:12|spd:1048576|dl:123456|tot:NA|fid:…`. É formato de máquina
/// (os campos que o parser de progresso consome), nunca texto de status
/// para o usuário — o card já mostra percentual/ETA/velocidade limpos.
pub fn is_raw_progress_line(line: &str) -> bool {
    let t = line.trim();
    t.contains("|eta:") && t.contains("|spd:")
}

/// O status inline do card ("a última coisa que o motor disse") é derivado
/// destas linhas pelo frontend; as linhas de progresso em formato pipe
/// vazavam como "status" cru (D-ui, round 3). Elas não passam daqui: o log
/// devolvido só carrega linhas legíveis.
pub fn sanitize_download_log(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .filter(|l| !is_raw_progress_line(l))
        .collect()
}

#[tauri::command]
pub fn get_download_log(download_id: u64) -> Vec<String> {
    sanitize_download_log(crate::core::download_log::get(download_id))
}

/// Resultado de apagar o arquivo gravado de um item (ITEM H, round 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteFileStatus {
    /// O arquivo existia e foi apagado (com os sidecars `.part`/`.resume.json`).
    Deleted,
    /// O arquivo já não estava no disco; a entrada sai do mesmo jeito.
    AlreadyMissing,
    /// O item não tinha caminho gravado; só a entrada sai.
    NoFileRecorded,
    /// Caminho relativo recusado (mesma guarda do `delete_downloaded_path`:
    /// só caminhos absolutos são apagados).
    RefusedPath,
}

#[derive(Clone, Serialize)]
pub struct DeleteWithFileResult {
    pub file_status: DeleteFileStatus,
    pub file_name: Option<String>,
}

fn delete_result(status: DeleteFileStatus, path: Option<&str>) -> DeleteWithFileResult {
    let file_name = path.and_then(|p| {
        std::path::Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    });
    DeleteWithFileResult {
        file_status: status,
        file_name,
    }
}

/// Apaga o arquivo de `path` reportando o que aconteceu, sem falhar quando
/// ele já sumiu. Não existe no app um conjunto fixo de "pastas de download
/// conhecidas" (a pasta de saída é escolhida por download), então a guarda
/// é a mesma do caminho existente: só caminhos absolutos.
fn delete_recorded_file(path: Option<&str>) -> DeleteFileStatus {
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return DeleteFileStatus::NoFileRecorded;
    };
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return DeleteFileStatus::RefusedPath;
    }
    match p.symlink_metadata() {
        Err(_) => DeleteFileStatus::AlreadyMissing,
        Ok(_) => {
            delete_downloaded_path(path);
            DeleteFileStatus::Deleted
        }
    }
}

/// Round 4 (item 8): exactly what a delete-with-file would remove for a
/// recorded path — the preview the confirm dialog shows, and the list
/// the delete itself consumes. ONE enumeration function for both, so
/// what was previewed is what gets deleted.
#[derive(Clone, Serialize)]
pub struct DeletePreview {
    pub target_path: String,
    pub is_folder: bool,
    pub file_count: u32,
    pub total_size_bytes: u64,
    pub files: Vec<String>,
}

/// Enumerate the files an item produced at `path`: the file itself for a
/// single download; every file under the folder (recursively) for a
/// batch/playlist item. A missing path enumerates to an empty list —
/// graceful, never an error. Directories themselves are not listed;
/// deletion removes the enumerated files and then any folders left
/// empty, so a file the item did NOT produce (a foreign file sharing
/// the folder) is never taken.
pub fn enumerate_produced_files(path: &std::path::Path) -> DeletePreview {
    let target = path.to_string_lossy().to_string();
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => {
            return DeletePreview {
                target_path: target,
                is_folder: false,
                file_count: 0,
                total_size_bytes: 0,
                files: Vec::new(),
            }
        }
    };
    if meta.is_file() {
        return DeletePreview {
            target_path: target,
            is_folder: false,
            file_count: 1,
            total_size_bytes: meta.len(),
            files: vec![path.to_string_lossy().to_string()],
        };
    }
    let mut files = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    if let Ok(m) = entry.metadata() {
                        total += m.len();
                    }
                    files.push(p.to_string_lossy().to_string());
                }
            }
        }
    }
    files.sort();
    DeletePreview {
        target_path: target,
        is_folder: true,
        file_count: files.len() as u32,
        total_size_bytes: total,
        files,
    }
}

/// Delete exactly the files `enumerate_produced_files` listed (plus each
/// file's `.part` / `.resume.json` sidecars), then remove folders left
/// empty — deepest first, and the target folder itself only if it ends
/// up empty. A folder holding anything the item did not produce keeps
/// that content and stays on disk.
fn delete_enumerated_files(preview: &DeletePreview) {
    for f in &preview.files {
        delete_downloaded_path(f);
    }
    if preview.is_folder {
        // Collect candidate dirs (target + every parent dir of a deleted
        // file up to the target), deepest first; remove only empties.
        let target = std::path::Path::new(&preview.target_path);
        let mut dirs: Vec<std::path::PathBuf> = vec![target.to_path_buf()];
        for f in &preview.files {
            let mut cur = std::path::Path::new(f).parent().map(|p| p.to_path_buf());
            while let Some(d) = cur {
                if d == target {
                    break;
                }
                if !dirs.contains(&d) {
                    dirs.push(d.clone());
                }
                cur = d.parent().map(|p| p.to_path_buf());
            }
        }
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in dirs {
            let _ = std::fs::remove_dir(&d); // fails harmlessly when non-empty
        }
    }
}

/// Round 4 (item 8): preview what deleting this queue item's file(s)
/// would remove — the confirm names the folder, the file count and the
/// total size, instead of the old vague "the downloaded file" that let
/// one click take a whole shared playlist folder in FIXED3 test 8.
#[tauri::command]
pub async fn preview_queue_delete(
    state: tauri::State<'_, AppState>,
    item_id: u64,
) -> Result<DeletePreview, String> {
    let q = state.download_queue.lock().await;
    let item = q
        .items
        .iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| "Download not found".to_string())?;
    let Some(path) = item.file_path.clone() else {
        return Ok(DeletePreview {
            target_path: String::new(),
            is_folder: false,
            file_count: 0,
            total_size_bytes: 0,
            files: Vec::new(),
        });
    };
    Ok(enumerate_produced_files(std::path::Path::new(&path)))
}

/// ITEM H: apaga o arquivo REAL de um download concluído e remove o item
/// pela via da verdade da fila (`Queue::remove`, que tombstona o id — ele
/// nunca ressuscita — e também derruba a linha de histórico espelhada).
#[tauri::command]
pub async fn delete_queue_download_with_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    download_id: u64,
) -> Result<DeleteWithFileResult, String> {
    let (state_to_emit, seeding_torrent_id, file_path) = {
        let mut q = state.download_queue.lock().await;
        let (status_ok, path) = match q.items.iter().find(|i| i.id == download_id) {
            Some(item) => (
                matches!(
                    item.status,
                    queue::QueueStatus::Complete { .. } | queue::QueueStatus::Seeding
                ),
                item.file_path.clone(),
            ),
            None => return Err("Download not found".to_string()),
        };
        if !status_ok {
            return Err(
                "Only a completed download can be deleted together with its file".to_string(),
            );
        }
        match q.remove(download_id) {
            Some(torrent_id) => (Some(q.get_state()), torrent_id, path),
            None => (None, None, None),
        }
    };
    if let Some(tid) = seeding_torrent_id {
        if let Some(session) = state.torrent_session.lock().await.as_ref() {
            let _ = session
                .delete(librqbit::api::TorrentIdOrHash::Id(tid), false)
                .await;
        }
    }
    let status = delete_recorded_path_enumerated(file_path.as_deref());
    if let Some(s) = state_to_emit {
        crate::core::download_log::clear(download_id);
        emit_queue_state_from_state(&app, s);
        queue::try_start_next(app, state.download_queue.clone()).await;
    }
    Ok(delete_result(status, file_path.as_deref()))
}

/// Round 4 (item 8): delete-with-file goes through the SAME enumeration
/// as `preview_queue_delete` — for a folder target it deletes exactly
/// the enumerated files (never a foreign file sharing the folder);
/// for a single file it is the old recorded-file path.
fn delete_recorded_path_enumerated(path: Option<&str>) -> DeleteFileStatus {
    let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) else {
        return DeleteFileStatus::NoFileRecorded;
    };
    let pb = std::path::Path::new(p);
    if !pb.is_absolute() {
        return DeleteFileStatus::RefusedPath;
    }
    match pb.symlink_metadata() {
        Err(_) => DeleteFileStatus::AlreadyMissing,
        Ok(meta) if meta.is_dir() => {
            let preview = enumerate_produced_files(pb);
            delete_enumerated_files(&preview);
            DeleteFileStatus::Deleted
        }
        Ok(_) => delete_recorded_file(path),
    }
}

/// ITEM H: idem para uma entrada da aba Histórico. Se o mesmo id ainda
/// existe como item da fila, ele sai pela mesma via tombstonada; a linha de
/// histórico sai por `queue_history::remove`.
#[tauri::command]
pub async fn delete_history_entry_with_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    entry_id: u64,
) -> Result<DeleteWithFileResult, String> {
    let entry = crate::core::queue_history::list()
        .into_iter()
        .find(|e| e.id == entry_id)
        .ok_or_else(|| "History entry not found".to_string())?;
    let file_path = entry.file_path.clone();
    let state_to_emit = {
        let mut q = state.download_queue.lock().await;
        if q.items.iter().any(|i| i.id == entry_id) {
            q.remove(entry_id);
            Some(q.get_state())
        } else {
            None
        }
    };
    crate::core::queue_history::remove(entry_id);
    let status = delete_recorded_path_enumerated(file_path.as_deref());
    if let Some(s) = state_to_emit {
        crate::core::download_log::clear(entry_id);
        emit_queue_state_from_state(&app, s);
    }
    Ok(delete_result(status, file_path.as_deref()))
}

#[tauri::command]
pub fn get_recovery_items() -> Vec<crate::core::recovery::RecoveryItem> {
    crate::core::recovery::list()
}

#[tauri::command]
pub fn get_download_history() -> Vec<crate::core::queue_history::HistoryEntry> {
    crate::core::queue_history::list()
}

#[tauri::command]
pub fn clear_download_history() {
    crate::core::queue_history::clear_all();
}

#[tauri::command]
pub fn discard_recovery() {
    crate::core::recovery::clear_all();
}

#[tauri::command]
pub async fn restore_recovery(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<u32, String> {
    let items = crate::core::recovery::list();
    crate::core::recovery::clear_all();
    let mut restored: u32 = 0;
    for item in items {
        match download_from_url(
            app.clone(),
            state.clone(),
            item.url,
            item.output_dir,
            item.download_mode,
            item.quality,
            item.format_id,
            item.referer,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await
        {
            Ok(_) => restored += 1,
            Err(e) => tracing::warn!("[recovery] restore failed: {}", e),
        }
    }
    Ok(restored)
}

#[tauri::command]
pub fn parse_batch_file(path: String) -> Result<Vec<String>, String> {
    let content = std::fs::read_to_string(&path).map_err(|e| format!("Read error: {}", e))?;
    let mut urls = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = line.split('|').next().unwrap_or(line).trim();
        if candidate.starts_with("http://")
            || candidate.starts_with("https://")
            || candidate.starts_with("magnet:")
            || candidate.starts_with("p2p:")
        {
            urls.push(candidate.to_string());
        }
    }
    Ok(urls)
}

/// Round 4 (item 18): ONE concurrency truth. The queue's limit and
/// `settings.advanced.max_concurrent_downloads` are the same value with
/// two doors: this command (the Downloads header control) and the
/// Settings page. Changing it here persists it into settings (so
/// Settings and a restart agree); saving it in Settings pokes the queue
/// the same way (see `update_settings`). Raising the limit starts
/// queued items immediately via `try_start_next`; lowering it never
/// kills a running download — the spawn gate simply admits no new ones
/// until the active count falls below the limit.
pub fn clamp_max_concurrent(value: u32) -> u32 {
    value.clamp(1, 10)
}

#[tauri::command]
pub async fn update_max_concurrent(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    max: u32,
) -> Result<String, String> {
    if !(1..=10).contains(&max) {
        return Err("Value must be between 1 and 10".to_string());
    }
    // Persist first, so the value on disk and the live queue never
    // disagree about which door was used last.
    let mut settings = config::load_settings(&app);
    if settings.advanced.max_concurrent_downloads != max {
        settings.advanced.max_concurrent_downloads = max;
        config::save_settings(&app, &settings).map_err(|e| format!("Save: {}", e))?;
    }
    let state_to_emit = {
        let mut q = state.download_queue.lock().await;
        q.max_concurrent = max;
        q.get_state()
    };
    emit_queue_state_from_state(&app, state_to_emit);
    queue::try_start_next(app, state.download_queue.clone()).await;
    Ok(format!("Max concurrent set to {}", max))
}

#[tauri::command]
pub async fn pause_all_downloads(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<u32, String> {
    let (state_to_emit, count, paused_torrents) = {
        let mut q = state.download_queue.lock().await;
        let paused = q.pause_all();
        let n = paused.len() as u32;
        let torrents: Vec<usize> = paused.iter().filter_map(|(_, tid)| *tid).collect();
        (q.get_state(), n, torrents)
    };
    if let Some(session) = state.torrent_session.lock().await.as_ref() {
        for tid in paused_torrents {
            if let Some(handle) = session.get(librqbit::api::TorrentIdOrHash::Id(tid)) {
                let _ = session.pause(&handle).await;
            }
        }
    }
    emit_queue_state_from_state(&app, state_to_emit);
    Ok(count)
}

/// Round 5 (Cancel all): how many downloads a `cancel_all_downloads`
/// call stopped, split by whether they were running (Active or
/// Seeding) or still waiting (Queued). Round 6: `cancelled_ids` is
/// the exact snapshot an Undo cancel restores from.
#[derive(Clone, Serialize)]
pub struct CancelAllResult {
    pub active: u32,
    pub queued: u32,
    pub cancelled_ids: Vec<u64>,
}

#[tauri::command]
pub async fn cancel_all_downloads(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<CancelAllResult, String> {
    let (state_to_emit, result, seeding_torrents) = {
        let mut q = state.download_queue.lock().await;
        // Count BEFORE cancelling, from the live statuses: Active and
        // Seeding were running, Queued never started. Paused items are
        // not counted — cancel_all leaves them alone.
        let mut result = CancelAllResult {
            active: 0,
            queued: 0,
            cancelled_ids: Vec::new(),
        };
        for item in q.items.iter() {
            match item.status {
                queue::QueueStatus::Active | queue::QueueStatus::Seeding => {
                    result.active += 1;
                }
                queue::QueueStatus::Queued => result.queued += 1,
                _ => {}
            }
        }
        let cancelled = q.cancel_all();
        result.cancelled_ids = cancelled.iter().map(|(id, _)| *id).collect();
        let torrents: Vec<usize> = cancelled.iter().filter_map(|(_, tid)| *tid).collect();
        (q.get_state(), result, torrents)
    };
    // Seeding torrents leave the session entirely, like a single
    // cancel of a seeding item does.
    if let Some(session) = state.torrent_session.lock().await.as_ref() {
        for tid in seeding_torrents {
            let _ = session
                .delete(librqbit::api::TorrentIdOrHash::Id(tid), false)
                .await;
        }
    }
    // Emit the queue state ONCE, and deliberately no try_start_next:
    // everything else was cancelled too, so nothing may auto-start.
    emit_queue_state_from_state(&app, state_to_emit);
    Ok(result)
}

/// Round 6 (Undo cancel): restore the downloads one cancel action
/// stopped. `ids` is the snapshot the cancel returned (Cancel all) or
/// the ids the user cancelled (single / bulk cancel). Items that are
/// no longer Cancelled are skipped by the queue itself. Restored
/// items re-enter as Queued and the starter is poked, so they run
/// again under the concurrency gate — resuming from the partial
/// files the cancel left on disk.
#[tauri::command]
pub async fn undo_cancel_downloads(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<u64>,
) -> Result<Vec<u64>, String> {
    // Round 7: return the ids actually restored, so the frontend can
    // un-latch exactly those cards (its cancelled-is-terminal merge
    // otherwise ghosts restored items as "Cancelled" while they run).
    let (state_to_emit, restored) = {
        let mut q = state.download_queue.lock().await;
        let restored = q.undo_cancel(&ids);
        (q.get_state(), restored)
    };
    emit_queue_state_from_state(&app, state_to_emit);
    queue::try_start_next(app, state.download_queue.clone()).await;
    Ok(restored)
}

#[tauri::command]
pub async fn resume_all_downloads(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<u32, String> {
    let (state_to_emit, count, resumed_torrents) = {
        let mut q = state.download_queue.lock().await;
        let resumed = q.resume_all();
        let n = resumed.len() as u32;
        let torrents: Vec<usize> = resumed.iter().filter_map(|(_, tid)| *tid).collect();
        (q.get_state(), n, torrents)
    };
    if let Some(session) = state.torrent_session.lock().await.as_ref() {
        for tid in resumed_torrents {
            if let Some(handle) = session.get(librqbit::api::TorrentIdOrHash::Id(tid)) {
                let _ = session.unpause(&handle).await;
            }
        }
    }
    emit_queue_state_from_state(&app, state_to_emit);
    queue::try_start_next(app, state.download_queue.clone()).await;
    Ok(count)
}

#[tauri::command]
pub async fn reorder_queue(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<u64>,
) -> Result<bool, String> {
    let (changed, state_to_emit) = {
        let mut q = state.download_queue.lock().await;
        let ok = q.reorder(ids);
        (ok, q.get_state())
    };
    if changed {
        emit_queue_state_from_state(&app, state_to_emit);
    }
    Ok(changed)
}

/// Clear finished downloads for one section/tab.
/// Contract: `clear_finished_downloads(scope: String) -> Result<u32, String>`
/// - `scope` is `"completed"` (only Complete), `"failed"` (only Error —
///   Cancelled does NOT count as failed) or `"all"` (Complete + Error +
///   Cancelled).
/// - Returns the number of downloads removed.
/// Removed ids are tombstoned in the queue, so they never reappear in
/// emitted queue state this session.
#[tauri::command]
pub async fn clear_finished_downloads(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    scope: String,
) -> Result<u32, String> {
    let scope = queue::ClearScope::parse(&scope)?;
    let (removed, state_to_emit) = {
        let mut q = state.download_queue.lock().await;
        let removed = q.clear_finished(scope);
        (removed as u32, q.get_state())
    };
    emit_queue_state_from_state(&app, state_to_emit);
    Ok(removed)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn reveal_file(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let sanitized = sanitize_explorer_path(&path);
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", sanitized))
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", &path])
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "linux")]
    {
        use std::path::{Path, PathBuf};
        use std::process::Stdio;

        let file_path = Path::new(&path);
        let abs_path: PathBuf = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(file_path))
                .unwrap_or_else(|_| file_path.to_path_buf())
        };

        let dir_path = abs_path.parent().unwrap_or(&abs_path);
        let item_uri = url::Url::from_file_path(&abs_path)
            .or_else(|_| url::Url::from_file_path(file_path))
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("file://{}", abs_path.display()));
        let dir_uri = url::Url::from_directory_path(dir_path)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("file://{}", dir_path.display()));

        let gdbus_show_items_arg = format!(
            "[\"{}\"]",
            item_uri.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let show_items_with_gdbus = tokio::process::Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.FileManager1",
                "--object-path",
                "/org/freedesktop/FileManager1",
                "--method",
                "org.freedesktop.FileManager1.ShowItems",
                &gdbus_show_items_arg,
                "",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false);

        let show_items_ok = if show_items_with_gdbus {
            true
        } else {
            let dbus_send_array_arg = format!("array:string:{}", item_uri);
            tokio::process::Command::new("dbus-send")
                .args([
                    "--session",
                    "--dest=org.freedesktop.FileManager1",
                    "--type=method_call",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                    &dbus_send_array_arg,
                    "string:",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map(|s| s.success())
                .unwrap_or(false)
        };

        if !show_items_ok {
            let portal_ok = tokio::process::Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.portal.Desktop",
                    "--object-path",
                    "/org/freedesktop/portal/desktop",
                    "--method",
                    "org.freedesktop.portal.OpenURI.OpenDirectory",
                    "",
                    &dir_uri,
                    "{}",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map(|s| s.success())
                .unwrap_or(false);

            if !portal_ok {
                std::process::Command::new("xdg-open")
                    .arg(dir_path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| e.to_string())?;
            }
        }
    }

    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn open_path_default(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).exists() {
        return Err(format!("File or directory does not exist: {}", path));
    }
    open::that_detached(&path).map_err(|e| e.to_string())
}

pub fn sanitize_explorer_path(path: &str) -> String {
    let without_quotes = path.replace('"', "");
    without_quotes.trim_end_matches('\\').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_custom_ytdlp_args_rejects_dangerous_flags() {
        let dangerous = [
            "--netrc-cmd",
            "--netrc-cmd=whoami",
            "--ffmpeg-location",
            "--ffmpeg-location=/bin/sh",
            "--postprocessor-args",
            "--postprocessor-args='-v'",
            "--ppa",
            "--ppa='-v'",
            "--batch-file",
            "--batch-file=/etc/passwd",
            "-a",
            "-a=/etc/passwd",
        ];
        for flag in dangerous {
            let arg = vec![flag.to_string()];
            assert!(
                validate_custom_ytdlp_args(&arg).is_err(),
                "Expected flag {flag} to be rejected"
            );
        }
    }

    #[test]
    fn test_sanitize_explorer_path_strips_quotes_and_trailing_slashes() {
        assert_eq!(
            sanitize_explorer_path(r#"C:\downloads\"malicious" /select"#),
            r#"C:\downloads\malicious /select"#
        );
        assert_eq!(
            sanitize_explorer_path(r#"C:\downloads\video.mp4\"#),
            r#"C:\downloads\video.mp4"#
        );
        assert_eq!(
            sanitize_explorer_path(r#"C:\downloads\normal_video.mp4"#),
            r#"C:\downloads\normal_video.mp4"#
        );
    }

    // ---- ITEM H (round 3): delete_recorded_file path handling ----

    fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("libreget-del-test-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn delete_recorded_file_missing_file_reports_already_missing() {
        let dir = unique_temp_dir("missing");
        let missing = dir.join("gone.mp4");
        let status = delete_recorded_file(missing.to_str());
        assert_eq!(status, DeleteFileStatus::AlreadyMissing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_recorded_file_deletes_real_file_and_sidecars() {
        let dir = unique_temp_dir("real");
        let file = dir.join("video.mp4");
        std::fs::write(&file, b"data").expect("write file");
        std::fs::write(dir.join("video.mp4.part"), b"partial").expect("write sidecar");
        let status = delete_recorded_file(file.to_str());
        assert_eq!(status, DeleteFileStatus::Deleted);
        assert!(!file.exists(), "the real file must be gone");
        assert!(
            !dir.join("video.mp4.part").exists(),
            "the .part sidecar must be gone too"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_recorded_file_refuses_relative_and_empty_paths() {
        assert_eq!(delete_recorded_file(None), DeleteFileStatus::NoFileRecorded);
        assert_eq!(
            delete_recorded_file(Some("")),
            DeleteFileStatus::NoFileRecorded
        );
        assert_eq!(
            delete_recorded_file(Some("relative/video.mp4")),
            DeleteFileStatus::RefusedPath
        );
    }

    // ---- D-ui (round 3): raw pipe-format progress lines never pass ----

    #[test]
    fn raw_pipe_progress_line_is_not_passed_through_the_log() {
        // A linha exata vista vazando como "status" do card (round 2/3).
        let raw = " 75.9%|eta:12|spd:1048576|dl:795609|tot:NA|fid:137";
        assert!(is_raw_progress_line(raw));
        assert!(is_raw_progress_line(
            "download: 75.9%|eta:12|spd:1048576|dl:795609|tot:NA"
        ));
        let lines = vec![
            "[youtube] Extracting URL".to_string(),
            raw.to_string(),
            "[download] Destination: video.mp4".to_string(),
        ];
        let clean = sanitize_download_log(lines);
        assert_eq!(
            clean,
            vec![
                "[youtube] Extracting URL".to_string(),
                "[download] Destination: video.mp4".to_string(),
            ],
            "a linha crua do template nao pode chegar ao card; as legiveis ficam"
        );
    }

    // ---- Round 3 (Home item B): playlist selection is never dropped ----

    #[cfg(not(target_os = "android"))]
    fn media_info(media_type: MediaType, n: usize) -> MediaInfo {
        MediaInfo {
            title: "t".to_string(),
            author: "a".to_string(),
            platform: "youtube".to_string(),
            duration_seconds: None,
            thumbnail_url: None,
            available_qualities: (0..n)
                .map(|i| crate::models::media::VideoQuality {
                    label: format!("entry-{i}"),
                    width: 0,
                    height: 0,
                    url: format!("https://example.com/{i}"),
                    format: "mp4".to_string(),
                })
                .collect(),
            media_type,
            file_size_bytes: None,
        }
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn playlist_selection_filters_to_chosen_items() {
        let info = media_info(MediaType::Playlist, 4);
        let out = apply_playlist_selection(Some(info), &Some(vec![1, 3]))
            .expect("selection honoured")
            .expect("info present");
        let labels: Vec<&str> = out
            .available_qualities
            .iter()
            .map(|q| q.label.as_str())
            .collect();
        assert_eq!(labels, vec!["entry-0", "entry-2"]);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn playlist_selection_on_non_playlist_info_is_an_error_not_a_silent_drop() {
        let info = media_info(MediaType::Video, 1);
        let err = apply_playlist_selection(Some(info), &Some(vec![1]))
            .expect_err("must not silently download the single video");
        assert!(err.contains("did not resolve to a playlist"), "got: {err}");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn playlist_selection_with_cache_miss_is_an_error_not_a_silent_drop() {
        let err = apply_playlist_selection(None, &Some(vec![2]))
            .expect_err("must not silently download the single video");
        assert!(err.contains("no playlist info is cached"), "got: {err}");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn playlist_selection_matching_nothing_is_an_error() {
        let info = media_info(MediaType::Playlist, 2);
        let err = apply_playlist_selection(Some(info), &Some(vec![9]))
            .expect_err("out-of-range selection must not fall back to everything");
        assert!(err.contains("none of the selected items"), "got: {err}");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn no_playlist_selection_passes_info_through_untouched() {
        let info = media_info(MediaType::Playlist, 3);
        let out = apply_playlist_selection(Some(info), &None)
            .expect("no selection")
            .expect("info present");
        assert_eq!(out.available_qualities.len(), 3);
        let info = media_info(MediaType::Video, 1);
        let out = apply_playlist_selection(Some(info), &Some(vec![]))
            .expect("empty selection means no selection")
            .expect("info present");
        assert_eq!(out.available_qualities.len(), 1);
        assert!(apply_playlist_selection(None, &None)
            .expect("no info, no selection")
            .is_none());
    }

    #[test]
    fn human_log_lines_are_not_raw_progress_lines() {
        assert!(!is_raw_progress_line(
            "[download]  45.2% of 10.00MiB at 1.00MiB/s ETA 00:05"
        ));
        assert!(!is_raw_progress_line(
            "[Merger] Merging formats into \"video.mkv\""
        ));
        assert!(!is_raw_progress_line(""));
    }

    // ── Round 4, item 17: unavailable playlist entries ──────────────────

    #[test]
    fn unavailable_entries_are_detected_from_flat_playlist_data() {
        assert!(playlist_entry_unavailable(
            "[Deleted video]",
            "https://www.youtube.com/watch?v=x"
        ));
        assert!(playlist_entry_unavailable(
            "[Private video]",
            "https://www.youtube.com/watch?v=x"
        ));
        assert!(playlist_entry_unavailable(
            "",
            "https://www.youtube.com/watch?v=x"
        ));
        assert!(playlist_entry_unavailable(
            "unknown",
            "https://www.youtube.com/watch?v=x"
        ));
        assert!(playlist_entry_unavailable(
            "NA",
            "https://www.youtube.com/watch?v=x"
        ));
        assert!(playlist_entry_unavailable("Real title", ""));
        assert!(!playlist_entry_unavailable(
            "Real title",
            "https://www.youtube.com/watch?v=x"
        ));
    }

    // ── Round 4, item 4: watch-URL playlist selection join ──────────────

    #[cfg(not(target_os = "android"))]
    #[test]
    fn selection_source_joins_watch_url_through_list_param() {
        // Cached playlist wins outright.
        assert_eq!(
            selection_source(true, "https://www.youtube.com/watch?v=a&list=PLx"),
            Ok(SelectionSource::CachedPlaylist)
        );
        // Watch URL (cached info is the single video) + list= → fetch join.
        assert_eq!(
            selection_source(false, "https://www.youtube.com/watch?v=a&list=PLx"),
            Ok(SelectionSource::FetchPlaylist)
        );
        // No playlist anywhere: the honest refusal stays.
        let err = selection_source(false, "https://www.youtube.com/watch?v=a")
            .expect_err("no list= means no join");
        assert!(err.contains("did not resolve to a playlist"), "got: {err}");
        assert_eq!(
            extract_list_param("https://www.youtube.com/watch?v=a&list=PLx").as_deref(),
            Some("PLx")
        );
        assert_eq!(extract_list_param("https://youtu.be/a"), None);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn filter_selected_entries_matches_and_errors_honestly() {
        let entries = vec![
            SelectedEntry {
                index: 1,
                title: "One".into(),
                url: "https://e/1".into(),
                thumbnail_url: None,
            },
            SelectedEntry {
                index: 2,
                title: "Two".into(),
                url: "https://e/2".into(),
                thumbnail_url: None,
            },
            SelectedEntry {
                index: 3,
                title: "Three".into(),
                url: "https://e/3".into(),
                thumbnail_url: None,
            },
        ];
        let chosen = filter_selected_entries(&entries, &[3, 1]).expect("matches");
        let titles: Vec<&str> = chosen.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["One", "Three"], "playlist order is kept");
        let err = filter_selected_entries(&entries, &[9]).expect_err("no match is an error");
        assert!(err.contains("none of the selected items"), "got: {err}");
    }

    // ── Round 4, items 19 + 3: per-entry materialisation ────────────────

    #[cfg(not(target_os = "android"))]
    fn three_entries() -> Vec<SelectedEntry> {
        ["The Idol", "Doja Cat remix", "Moth To A Flame"]
            .iter()
            .enumerate()
            .map(|(i, t)| SelectedEntry {
                index: (i + 1) as u32,
                title: t.to_string(),
                url: format!("https://www.youtube.com/watch?v=e{}", i + 1),
                thumbnail_url: Some(format!("https://i.ytimg.com/vi/e{}/hqdefault.jpg", i + 1)),
            })
            .collect()
    }

    #[cfg(not(target_os = "android"))]
    fn enqueue_entries(
        q: &mut queue::DownloadQueue,
        entries: &[SelectedEntry],
        mode: Option<&str>,
        base: u64,
    ) -> Vec<u64> {
        enqueue_selected_entries(
            q,
            base,
            entries,
            "youtube",
            "/tmp",
            mode.map(str::to_string),
            Some("best".to_string()),
            None,
            Arc::new(crate::platforms::noop::NoopDownloader::new()),
            None,
            None,
            None,
            None,
            None,
            Some("Playlist: yo new".to_string()),
        )
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn playlist_selection_materialises_one_item_per_entry_with_origin() {
        // Item 19 acceptance shape: 3 selected entries, concurrency 2 →
        // 2 named items admitted, 1 named item Queued; a freed slot
        // starts the queued one on its own.
        let mut q = queue::DownloadQueue::new(2);
        let entries = three_entries();
        let ids = enqueue_entries(&mut q, &entries, None, 9_500_000);
        assert_eq!(ids.len(), 3);
        assert_eq!(q.items.len(), 3);
        for (item, entry) in q.items.iter().zip(entries.iter()) {
            assert_eq!(item.title, entry.title);
            assert_eq!(item.url, entry.url);
            assert_eq!(item.origin_label.as_deref(), Some("Playlist: yo new"));
            let info = item.to_info();
            assert_eq!(info.origin_label.as_deref(), Some("Playlist: yo new"));
            assert_eq!(
                info.thumbnail_url.as_deref(),
                entry.thumbnail_url.as_deref()
            );
        }
        // The gate admits exactly max_concurrent, in order.
        assert_eq!(q.next_queued_ids(), vec![ids[0], ids[1]]);
        assert!(q.try_mark_active(ids[0]));
        assert!(q.try_mark_active(ids[1]));
        assert!(!q.try_mark_active(ids[2]), "third waits visibly Queued");
        assert_eq!(q.items[2].status, queue::QueueStatus::Queued);
        // Freeing a slot starts the queued entry.
        q.mark_complete(ids[0], true, None, None, None);
        assert_eq!(q.next_queued_ids(), vec![ids[2]]);
        assert!(q.try_mark_active(ids[2]));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn download_both_halves_carry_the_same_selection() {
        // Item 3: the audio companion is enqueued from the SAME selected
        // entries as the video half — identical URL sets, never the
        // whole 47-entry playlist.
        let mut q = queue::DownloadQueue::new(4);
        let entries = three_entries();
        let video_ids = enqueue_entries(&mut q, &entries, None, 9_510_000);
        let audio_ids = enqueue_entries(&mut q, &entries, Some("audio"), 9_520_000);
        assert_eq!(video_ids.len(), 3);
        assert_eq!(audio_ids.len(), 3, "audio half honours the selection");
        let urls_of = |ids: &[u64]| -> Vec<String> {
            ids.iter()
                .map(|id| q.items.iter().find(|i| i.id == *id).unwrap().url.clone())
                .collect()
        };
        assert_eq!(urls_of(&video_ids), urls_of(&audio_ids));
        assert!(q
            .items
            .iter()
            .filter(|i| audio_ids.contains(&i.id))
            .all(|i| i.download_mode.as_deref() == Some("audio")));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn recent_selection_round_trips_for_the_audio_companion() {
        record_recent_selection(
            "https://www.youtube.com/playlist?list=PLt",
            "/tmp/out",
            &[2, 5],
        );
        assert_eq!(
            recent_selection("https://www.youtube.com/playlist?list=PLt", "/tmp/out"),
            Some(vec![2, 5])
        );
        assert_eq!(
            recent_selection("https://www.youtube.com/playlist?list=OTHER", "/tmp/out"),
            None
        );
    }

    // ── Round 4, item 8: delete preview enumeration ─────────────────────

    #[test]
    fn enumerate_single_file_and_missing_path() {
        let dir = unique_temp_dir("enum-single");
        let f = dir.join("one.mp4");
        std::fs::write(&f, b"12345").expect("write");
        let p = enumerate_produced_files(&f);
        assert!(!p.is_folder);
        assert_eq!(p.file_count, 1);
        assert_eq!(p.total_size_bytes, 5);
        assert_eq!(p.files.len(), 1);
        let missing = enumerate_produced_files(&dir.join("nope.mp4"));
        assert_eq!(missing.file_count, 0);
        assert_eq!(missing.total_size_bytes, 0);
        assert!(missing.files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enumerate_folder_recursively_and_delete_takes_only_enumerated() {
        let dir = unique_temp_dir("enum-folder");
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).expect("mkdir");
        std::fs::write(dir.join("a.mp4"), b"aa").expect("write");
        std::fs::write(sub.join("b.opus"), b"bbb").expect("write");
        let preview = enumerate_produced_files(&dir);
        assert!(preview.is_folder);
        assert_eq!(preview.file_count, 2);
        assert_eq!(preview.total_size_bytes, 5);
        // A foreign file dropped into the folder AFTER the preview is
        // not in the enumeration and must survive the delete.
        std::fs::write(dir.join("foreign.txt"), b"keep me").expect("write");
        delete_enumerated_files(&preview);
        assert!(!dir.join("a.mp4").exists());
        assert!(!sub.join("b.opus").exists());
        assert!(
            dir.join("foreign.txt").exists(),
            "foreign file is never taken"
        );
        assert!(dir.exists(), "folder with surviving content stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── Round 4, item 18: one concurrency truth (queue level) ───────────

    #[cfg(not(target_os = "android"))]
    #[test]
    fn concurrency_raise_admits_and_lower_never_kills() {
        assert_eq!(clamp_max_concurrent(0), 1);
        assert_eq!(clamp_max_concurrent(99), 10);
        assert_eq!(clamp_max_concurrent(4), 4);
        // Limit 1, 3 queued: only the first is admitted.
        let mut q = queue::DownloadQueue::new(1);
        let entries = three_entries();
        let ids = enqueue_entries(&mut q, &entries, None, 9_530_000);
        assert_eq!(q.next_queued_ids(), vec![ids[0]]);
        assert!(q.try_mark_active(ids[0]));
        // Raise via the same assignment the command performs → the rest
        // are admitted at once.
        q.max_concurrent = clamp_max_concurrent(3);
        assert_eq!(q.next_queued_ids(), vec![ids[1], ids[2]]);
        assert!(q.try_mark_active(ids[1]));
        assert!(q.try_mark_active(ids[2]));
        assert_eq!(q.active_count(), 3);
        // Lower below the active count → actives untouched, gate shut.
        q.max_concurrent = clamp_max_concurrent(1);
        assert_eq!(q.active_count(), 3);
        assert!(q
            .items
            .iter()
            .all(|i| i.status == queue::QueueStatus::Active));
        assert!(q.next_queued_ids().is_empty());
    }
}
