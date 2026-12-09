use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::core::queue::{self, emit_queue_state_from_state};
use crate::platforms::Platform;
use crate::storage::config;
use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalUrlEvent {
    pub url: String,
    pub source: String,
    pub action: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueUrlOutcome {
    Queued,
    AlreadyQueued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalUrlAction {
    Queued,
    Prefill,
    AlreadyQueued,
}

impl ExternalUrlAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Prefill => "prefill",
            Self::AlreadyQueued => "already-queued",
        }
    }
}

pub fn is_external_url(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }

    let normalized = normalize_external_url(trimmed);
    let target: &str = normalized.as_deref().unwrap_or(trimmed);

    if target.starts_with("magnet:") || target.starts_with("p2p:") {
        return true;
    }

    url::Url::parse(target)
        .map(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or(false)
}

/// Returns true when the request originated from the `libreget://` protocol
/// handler — either via the deep-link event or because the raw URL still
/// carries the scheme prefix when handed to the second-instance callback.
///
/// Scheme arrival alone used to be treated as the user's explicit intent
/// to see the window. That assumption is wrong for the browser extension:
/// when its bridge send fails, the extension itself falls back to the
/// scheme automatically, with no user intent involved (issue #245). The
/// extension therefore encodes the user's "Open app" choice in the scheme
/// URL (see `scheme_open_app_flag`); scheme arrival only implies intent
/// when no explicit choice was carried.
pub fn arrived_via_scheme(raw_url: &str, source: &str) -> bool {
    let t = raw_url.trim_start();
    t.starts_with("libreget:") || source == "deep-link"
}

/// The extension's scheme fallback encodes the "Open app when downloading"
/// choice as a marker segment right after the scheme:
/// `libreget://lgopen0/<url>` (keep the app in the background) or
/// `libreget://lgopen1/<url>` (bring it to the front). Returns the encoded
/// choice, or None when the URL carries no marker.
pub fn scheme_open_app_flag(raw_url: &str) -> Option<bool> {
    let t = raw_url.trim_start();
    let rest = t
        .strip_prefix("libreget://")
        .or_else(|| t.strip_prefix("libreget:"))?
        .trim_start_matches('/');
    if rest.starts_with("lgopen0/") {
        Some(false)
    } else if rest.starts_with("lgopen1/") {
        Some(true)
    } else {
        None
    }
}

/// Whether an external-URL arrival may raise the main window. An explicit
/// extension "Open app" choice always wins — in particular OFF suppresses
/// the raise on every path, including the prefill branch and scheme
/// arrivals (issue #245). With no explicit choice, only a scheme arrival
/// (a user clicking a libreget:// link) counts as intent to see the app.
pub fn should_show_window(open_app_flag: Option<bool>, scheme_arrival: bool) -> bool {
    match open_app_flag {
        Some(choice) => choice,
        None => scheme_arrival,
    }
}

pub fn normalize_external_url(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let rest = trimmed
        .strip_prefix("libreget://")
        .or_else(|| trimmed.strip_prefix("libreget:"))?;
    let rest = rest.trim_start_matches('/');
    // Strip the extension's Open-app marker segment, if present (#245).
    let rest = rest
        .strip_prefix("lgopen0/")
        .or_else(|| rest.strip_prefix("lgopen1/"))
        .unwrap_or(rest);
    if rest.is_empty() {
        return None;
    }
    if rest.starts_with("magnet:") || rest.starts_with("p2p:") {
        return Some(rest.to_string());
    }
    if rest.starts_with("http://") || rest.starts_with("https://") {
        return Some(rest.to_string());
    }
    Some(format!("https://{}", rest))
}

/// One queue item to create for an external send (round 3, item E).
pub struct ExternalDownloadPlan {
    /// Queue download mode: None = video, Some("audio") = audio only.
    pub mode: Option<String>,
    /// Quality string in the app's own picker values ("best" | "1080p" | …).
    pub quality: Option<String>,
    /// Per-download audio format override (queue-level values: opus/m4a/mp3).
    pub audio_format: Option<String>,
}

/// Translate the extension metadata's download choice into enqueue plans.
/// No choice (every pre-round-3 sender, hotkey, scheme) → exactly one plan
/// carrying the caller's mode, i.e. the historical behaviour. "both" → a
/// video plan plus an audio plan for the same URL. The extension's audio
/// quality has no engine parameter (same limit as the in-app panel), so it
/// is accepted in the payload but not mapped here.
pub fn external_download_plans(
    ext_meta: Option<&crate::extension_storage::ExtensionMetadata>,
    caller_mode: Option<String>,
) -> Vec<ExternalDownloadPlan> {
    let choice = match ext_meta.and_then(|m| m.download.as_ref()) {
        Some(choice) => choice,
        None => {
            return vec![ExternalDownloadPlan {
                mode: caller_mode,
                quality: None,
                audio_format: None,
            }]
        }
    };
    let video_plan = ExternalDownloadPlan {
        mode: None,
        quality: choice.quality.clone().filter(|q| !q.is_empty()),
        audio_format: None,
    };
    let audio_plan = ExternalDownloadPlan {
        mode: Some("audio".to_string()),
        quality: None,
        audio_format: Some(match choice.audio_format.as_deref() {
            Some("aac") => "m4a".to_string(),
            Some("mp3") => "mp3".to_string(),
            // The menu's default (and its explicit choice) is Opus.
            _ => "opus".to_string(),
        }),
    };
    match choice.mode.as_deref() {
        Some("audio") => vec![audio_plan],
        Some("both") => vec![video_plan, audio_plan],
        _ => vec![video_plan],
    }
}

pub async fn queue_url_with_defaults(
    app: &AppHandle,
    url: String,
    from_hotkey: bool,
    download_mode: Option<String>,
) -> Result<QueueUrlOutcome, String> {
    let state = app.state::<AppState>();
    let settings = config::load_settings(app);
    let download_queue = state.download_queue.clone();

    // Round 3 (item E): the extension's floating-button menu can attach a
    // download choice (video quality / audio format / "both") to a send.
    // It travels in the bridge-written extension metadata, keyed by URL —
    // read it before the dedupe check so "both" is judged per half.
    let ext_meta = crate::extension_storage::read_extension_metadata(&url);
    let plans = external_download_plans(ext_meta.as_ref(), download_mode);

    {
        let mut q = download_queue.lock().await;
        q.max_concurrent = settings.advanced.max_concurrent_downloads.max(1);
        q.stagger_delay_ms = settings.advanced.stagger_delay_ms;
        if plans
            .iter()
            .all(|plan| q.has_url_with_mode(&url, plan.mode.as_deref()))
        {
            return Ok(QueueUrlOutcome::AlreadyQueued);
        }
    }

    let platform = Platform::from_url(&url);

    if matches!(platform, Some(Platform::Hotmart) | Some(Platform::Udemy)) {
        return Err("Course platforms can't be downloaded from a URL. Open the Courses page (requires the Courses plugin and a logged-in account).".to_string());
    }

    let resolved = crate::core::url_resolver::resolve_downloader(&state.registry, &url)
        .await
        .ok_or_else(|| "No downloader available for this URL".to_string())?;
    let downloader = resolved.downloader;
    let platform_name = resolved.platform_name;

    let mut download_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let ytdlp_path = crate::core::ytdlp::find_ytdlp_cached().await;

    let has_ext_media = ext_meta
        .as_ref()
        .and_then(|m| m.media_type.as_deref())
        .is_some();

    if !has_ext_media && (platform_name == "youtube" || platform_name == "generic") {
        let url_clone = url.clone();
        let downloader_clone = downloader.clone();
        let platform_clone = platform_name.clone();
        let ytdlp_clone = ytdlp_path.clone();
        tokio::spawn(async move {
            queue::prefetch_info(
                &url_clone,
                &*downloader_clone,
                &platform_clone,
                ytdlp_clone.as_deref(),
            )
            .await;
        });
    }

    let output_dir = settings
        .download
        .default_output_dir
        .to_string_lossy()
        .to_string();
    let ext_referer = ext_meta.as_ref().and_then(|m| m.referer.clone());
    let ext_headers = ext_meta.as_ref().and_then(|m| m.headers.clone());
    let ext_page_url = ext_meta.as_ref().and_then(|m| m.page_url.clone());
    let ext_user_agent = ext_meta.as_ref().and_then(|m| m.user_agent.clone());

    let ext_media_info = ext_meta.as_ref().and_then(|m| {
        let mt = m.media_type.as_deref()?;
        let ct = m.content_type.as_deref().unwrap_or("");
        let format = if mt == "hls" || ct.contains("mpegurl") {
            "hls"
        } else if mt == "video" || ct.contains("video/") {
            "direct_video"
        } else if mt == "audio" || ct.contains("audio/") {
            "direct_audio"
        } else {
            return None;
        };
        let title = m
            .title
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| sanitize_filename::sanitize(s))
            .or_else(|| {
                url::Url::parse(&url).ok().and_then(|u| {
                    let path = u.path();
                    let last = path.rsplit('/').next()?;
                    if last.is_empty() {
                        return None;
                    }
                    Some(sanitize_filename::sanitize(
                        &urlencoding::decode(last)
                            .unwrap_or_else(|_| last.into())
                            .to_string(),
                    ))
                })
            })
            .unwrap_or_else(|| "download".to_string());

        Some(crate::models::media::MediaInfo {
            title,
            author: String::new(),
            platform: "generic".to_string(),
            duration_seconds: None,
            thumbnail_url: m.thumbnail.clone(),
            available_qualities: vec![crate::models::media::VideoQuality {
                label: "original".to_string(),
                width: 0,
                height: 0,
                url: url.clone(),
                format: format.to_string(),
            }],
            media_type: if format == "direct_audio" {
                crate::models::media::MediaType::Audio
            } else {
                crate::models::media::MediaType::Video
            },
            file_size_bytes: None,
        })
    });

    let ext_title = ext_meta
        .as_ref()
        .and_then(|m| m.title.as_deref())
        .filter(|s| !s.is_empty())
        .map(String::from);
    let ext_thumbnail = ext_meta.as_ref().and_then(|m| m.thumbnail.clone());

    let preview_media_info = ext_media_info.or_else(|| {
        if ext_title.is_none() && ext_thumbnail.is_none() {
            return None;
        }
        Some(crate::models::media::MediaInfo {
            title: ext_title.clone().unwrap_or_else(|| url.clone()),
            author: String::new(),
            platform: "generic".to_string(),
            duration_seconds: None,
            thumbnail_url: ext_thumbnail.clone(),
            available_qualities: Vec::new(),
            media_type: crate::models::media::MediaType::Video,
            file_size_bytes: None,
        })
    });

    let queue_title = ext_title.clone().unwrap_or_else(|| url.clone());

    // One queue item per plan: a plain send is one plan; the floating
    // button's "Download both" is two (video half + audio half).
    let mut new_ids: Vec<u64> = Vec::new();
    let mut audio_overrides: Vec<(u64, String)> = Vec::new();
    {
        let mut q = download_queue.lock().await;
        for (idx, plan) in plans.iter().enumerate() {
            download_id = q.next_available_id(download_id + idx as u64);
            q.enqueue(
                download_id,
                url.clone(),
                platform_name.clone(),
                queue_title.clone(),
                output_dir.clone(),
                plan.mode.clone(),
                plan.quality.clone(),
                None,
                ext_referer.clone(),
                ext_headers.clone(),
                ext_page_url.clone(),
                ext_user_agent.clone(),
                if idx == 0 {
                    preview_media_info.clone()
                } else {
                    None
                },
                None,
                None,
                downloader.clone(),
                ytdlp_path.clone(),
                from_hotkey,
                None,
                None,
                None,
                None,
                None,
                None,
            );
            // External origin: the "Download started" notification and the
            // history treatment key off this flag (round 3, item F).
            q.set_external(download_id);
            new_ids.push(download_id);
            if let Some(fmt) = &plan.audio_format {
                audio_overrides.push((download_id, fmt.clone()));
            }
        }

        let next_ids = q.next_queued_ids();
        for nid in &next_ids {
            q.mark_active(*nid);
        }
        let state = q.get_state();
        drop(q);
        emit_queue_state_from_state(app, state);
    }
    for (id, fmt) in audio_overrides {
        queue::set_audio_format_override(id, Some(fmt));
    }

    let q_clone = download_queue.clone();
    let app_clone = app.clone();
    tokio::spawn(async move {
        let ids_to_start = {
            let q = q_clone.lock().await;
            q.items
                .iter()
                .filter(|i| i.status == queue::QueueStatus::Active)
                .filter(|i| new_ids.contains(&i.id))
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
            let app_handle = app_clone.clone();
            let queue_handle = q_clone.clone();
            tokio::spawn(async move {
                queue::spawn_download(app_handle, queue_handle, nid).await;
            });
        }
    });

    Ok(QueueUrlOutcome::Queued)
}

pub async fn handle_external_url(
    app: &AppHandle,
    url: String,
    source: &str,
) -> Result<ExternalUrlAction, String> {
    let scheme_arrival = arrived_via_scheme(&url, source);
    // The extension's scheme fallback carries the Open-app choice inside
    // the URL itself; read it before normalisation strips the marker.
    let scheme_flag = scheme_open_app_flag(&url);
    let url = normalize_external_url(&url).unwrap_or(url);
    if !is_external_url(&url) {
        return Err("Invalid external URL".to_string());
    }

    let settings = config::load_settings(app);
    let can_queue_directly = (!settings.download.always_ask_path
        || settings.download.auto_download_on_paste)
        && has_valid_output_dir(&settings.download.default_output_dir);

    // The bridge-written metadata flag takes precedence; the scheme-carried
    // flag is the fallback transport's equivalent.
    let open_app_flag = crate::extension_storage::peek_extension_open_app(&url).or(scheme_flag);
    let show_window = should_show_window(open_app_flag, scheme_arrival);

    let action = if can_queue_directly {
        let outcome = queue_url_with_defaults(app, url.clone(), false, None).await?;
        if show_window {
            crate::tray::show_window(app);
        }
        match outcome {
            QueueUrlOutcome::Queued => ExternalUrlAction::Queued,
            QueueUrlOutcome::AlreadyQueued => ExternalUrlAction::AlreadyQueued,
        }
    } else {
        // Prefill used to raise the window unconditionally, ignoring the
        // extension's Open-app OFF setting entirely (issue #245). The
        // prefill event is still delivered below, so with OFF the URL
        // waits inside the app until the user opens it themselves.
        if show_window {
            crate::tray::show_window(app);
        }
        ExternalUrlAction::Prefill
    };

    if action != ExternalUrlAction::AlreadyQueued {
        push_or_emit_event(
            app,
            ExternalUrlEvent {
                url,
                source: source.to_string(),
                action: action.as_str().to_string(),
            },
        )
        .await;
    }

    Ok(action)
}

pub async fn register_frontend(app: &AppHandle) -> Vec<ExternalUrlEvent> {
    let state = app.state::<AppState>();

    {
        let mut ready = state.frontend_ready.lock().await;
        *ready = true;
    }

    let mut pending = state.pending_external_events.lock().await;
    std::mem::take(&mut *pending)
}

pub fn find_external_url_arg<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    // Return the raw argument (preserving any `libreget://` prefix). The caller
    // forwards this string to `handle_external_url`, which normalises it after
    // recording whether the request arrived through the scheme — preserving
    // the prefix is what lets that detection work on Linux's single-instance
    // path, where the OS hands us the libreget:// URL as a plain CLI argument.
    args.into_iter()
        .map(|arg| arg.as_ref().trim().to_string())
        .find(|arg| is_external_url(arg))
}

async fn push_or_emit_event(app: &AppHandle, event: ExternalUrlEvent) {
    let state = app.state::<AppState>();
    let ready = {
        let ready_guard = state.frontend_ready.lock().await;
        *ready_guard
    };

    if ready {
        let _ = app.emit("external-url", &event);
    } else {
        let mut pending = state.pending_external_events.lock().await;
        pending.push(event);
    }
}

fn has_valid_output_dir(path: &PathBuf) -> bool {
    !path.as_os_str().is_empty() && path.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_libreget_prefix_and_adds_https() {
        assert_eq!(
            normalize_external_url("libreget://www.youtube.com/watch?v=abc"),
            Some("https://www.youtube.com/watch?v=abc".to_string())
        );
    }

    #[test]
    fn normalize_preserves_explicit_http_inside_scheme_payload() {
        assert_eq!(
            normalize_external_url("libreget://https://example.com/v"),
            Some("https://example.com/v".to_string())
        );
    }

    #[test]
    fn normalize_preserves_magnet_payload() {
        assert_eq!(
            normalize_external_url("libreget:magnet:?xt=urn:btih:abc"),
            Some("magnet:?xt=urn:btih:abc".to_string())
        );
    }

    #[test]
    fn normalize_returns_none_for_non_scheme_input() {
        assert_eq!(normalize_external_url("https://example.com/v"), None);
        assert_eq!(normalize_external_url(""), None);
    }

    #[test]
    fn arrived_via_scheme_detects_prefix() {
        assert!(arrived_via_scheme(
            "libreget://www.youtube.com/watch?v=abc",
            "command-line"
        ));
        assert!(arrived_via_scheme(
            "  libreget://example.com/v",
            "command-line"
        ));
        assert!(arrived_via_scheme(
            "libreget:magnet:?xt=foo",
            "command-line"
        ));
    }

    #[test]
    fn arrived_via_scheme_detects_deep_link_source() {
        assert!(arrived_via_scheme(
            "https://www.youtube.com/watch?v=abc",
            "deep-link"
        ));
    }

    #[test]
    fn arrived_via_scheme_returns_false_for_plain_cli() {
        assert!(!arrived_via_scheme(
            "https://www.youtube.com/watch?v=abc",
            "command-line"
        ));
    }

    #[test]
    fn normalize_strips_open_app_marker() {
        assert_eq!(
            normalize_external_url("libreget://lgopen0/www.youtube.com/watch?v=abc"),
            Some("https://www.youtube.com/watch?v=abc".to_string())
        );
        assert_eq!(
            normalize_external_url("libreget://lgopen1/http://example.com/v"),
            Some("http://example.com/v".to_string())
        );
    }

    #[test]
    fn scheme_open_app_flag_parses_marker() {
        assert_eq!(
            scheme_open_app_flag("libreget://lgopen0/www.youtube.com/watch?v=abc"),
            Some(false)
        );
        assert_eq!(
            scheme_open_app_flag("libreget://lgopen1/www.youtube.com/watch?v=abc"),
            Some(true)
        );
        assert_eq!(
            scheme_open_app_flag("libreget://www.youtube.com/watch?v=abc"),
            None
        );
        assert_eq!(scheme_open_app_flag("https://example.com/v"), None);
    }

    #[test]
    fn should_show_window_explicit_off_always_wins() {
        // Issue #245: OFF suppresses the raise on every arrival path.
        assert!(!should_show_window(Some(false), true));
        assert!(!should_show_window(Some(false), false));
        assert!(should_show_window(Some(true), false));
        assert!(should_show_window(Some(true), true));
        // No explicit choice: only a scheme arrival implies user intent.
        assert!(should_show_window(None, true));
        assert!(!should_show_window(None, false));
    }

    #[test]
    fn find_external_url_arg_preserves_libreget_prefix() {
        // The single-instance / cold-start callbacks rely on this so the
        // downstream `arrived_via_scheme` check can still detect the scheme.
        let args = vec!["--flag", "libreget://www.youtube.com/watch?v=abc"];
        assert_eq!(
            find_external_url_arg(args.iter().copied()),
            Some("libreget://www.youtube.com/watch?v=abc".to_string())
        );
    }

    #[test]
    fn find_external_url_arg_returns_https_url_unchanged() {
        let args = vec!["https://example.com/video"];
        assert_eq!(
            find_external_url_arg(args.iter().copied()),
            Some("https://example.com/video".to_string())
        );
    }

    #[test]
    fn find_external_url_arg_skips_irrelevant_args() {
        let args = vec!["--start-hidden", "--config=/etc/foo"];
        assert_eq!(find_external_url_arg(args.iter().copied()), None);
    }
}
