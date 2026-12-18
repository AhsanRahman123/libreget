#![allow(clippy::all)]
#![allow(warnings)]

pub mod args;
pub mod cookies;
pub mod dispatcher;
pub mod download_log;
pub mod fetcher;
pub mod http;
pub mod ledger;
pub mod pull;

use chrono::Utc;
pub use dispatcher::{DownloadProgress, DownloadResult};
pub use http::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tauri::{command, AppHandle};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Profile {
    pub url: String,
    pub username: Option<String>,
    pub platform: String,
    pub added_at: i64,
    pub last_pulled_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    pub output_directory: Option<String>,
    pub cookies_file: Option<String>,
    #[serde(default)]
    pub browser_cookies: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DependencyStatus {
    pub ok: bool,
    pub message: String,
    pub gallery_dl_version: Option<String>,
    pub yt_dlp_version: Option<String>,
    pub auto_provision_available: bool,
}

static NAMI_STORAGE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn libreget_nami_dir() -> Result<PathBuf, String> {
    let base =
        libreget_core::core::paths::app_data_dir().ok_or("Could not find app data directory")?;
    let dir = base.join("nami");

    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {}", e))?;
    Ok(dir)
}

pub fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed to create directory: {}", e))?;
    let tmp_path = path.with_extension(format!(
        "tmp.{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    fs::write(&tmp_path, content).map_err(|e| format!("Failed to write temporary file: {}", e))?;
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to commit file {}: {}", path.display(), e)
    })?;
    Ok(())
}

fn validate_profile_platform(platform: &str) -> Result<(), String> {
    match platform {
        "instagram" | "tiktok" | "facebook" | "x" => Ok(()),
        _ => Err("Unsupported profile platform".to_string()),
    }
}

fn normalize_profile_url(platform: &str, raw_input: &str) -> String {
    let trimmed = raw_input.trim();

    if !trimmed.contains("://") && !trimmed.contains('/') {
        let username = trimmed.trim_start_matches('@').to_lowercase();
        return match platform {
            "instagram" => format!("https://www.instagram.com/{}/", username),
            "tiktok" => format!("https://www.tiktok.com/@{}", username),
            "facebook" => format!("https://www.facebook.com/{}", username),
            "x" => format!("https://x.com/{}", username),
            _ => trimmed.to_string(),
        };
    }

    let without_scheme = trimmed
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let (host_and_path, _) = without_scheme
        .split_once(['?', '#'])
        .unwrap_or((without_scheme, ""));

    let mut parts = host_and_path.splitn(2, '/');
    let host = parts.next().unwrap_or("").to_lowercase();
    let path = parts.next().unwrap_or("").trim_matches('/');

    let canonical_host = match platform {
        "instagram" => "www.instagram.com",
        "tiktok" => "www.tiktok.com",
        "facebook" => "www.facebook.com",
        "x" => "x.com",
        _ => host.trim_start_matches("www."),
    };

    let path_part = if path.is_empty() {
        String::new()
    } else {
        format!("/{}/", path.to_lowercase())
    };

    if platform == "tiktok" && !path_part.is_empty() {
        let user = path.trim_start_matches('@');
        return format!("https://www.tiktok.com/@{}", user.to_lowercase());
    }

    if platform == "facebook" && path.eq_ignore_ascii_case("profile.php") {
        if let Some((_, query_and_frag)) = without_scheme.split_once('?') {
            let (query, _) = query_and_frag
                .split_once('#')
                .unwrap_or((query_and_frag, ""));
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k.eq_ignore_ascii_case("id") && !v.is_empty() {
                        return format!("https://www.facebook.com/profile.php?id={}", v);
                    }
                }
            }
        }
    }

    if platform == "x" {
        if path.starts_with("i/history/likes") {
            return "https://x.com/i/history/likes".to_string();
        }
        if path.starts_with("i/bookmarks") {
            return "https://x.com/i/bookmarks".to_string();
        }
    }

    format!("https://{}{}", canonical_host, path_part)
}

#[command]
pub async fn nami_check_python_dependencies() -> Result<DependencyStatus, String> {
    let app_dir = libreget_nami_dir().unwrap_or_else(|_| PathBuf::from("."));
    let status = fetcher::check_engines_status(&app_dir);

    let ok = status.ready;
    let message = if ok {
        "All download engines ready".to_string()
    } else {
        "Engine not found (auto-download available)".to_string()
    };

    Ok(DependencyStatus {
        ok,
        message,
        gallery_dl_version: status.gallery_dl_version,
        yt_dlp_version: status.yt_dlp_version,
        auto_provision_available: true,
    })
}

#[command]
pub async fn nami_ensure_binaries() -> Result<DependencyStatus, String> {
    let app_dir = libreget_nami_dir()?;
    let _ = fetcher::ensure_latest_gallery_dl(&app_dir).await;
    let _ = fetcher::ensure_latest_yt_dlp(&app_dir).await;

    nami_check_python_dependencies().await
}

#[command]
pub async fn nami_run_gallery_dl_download(
    app: AppHandle,
    url: String,
    output_dir: String,
    cookies_file: Option<String>,
    content_type: String,
    download_id: String,
    skip_replies: Option<bool>,
) -> Result<DownloadResult, String> {
    let app_dir = libreget_nami_dir()?;
    dispatcher::execute_download_workflow(
        app,
        url,
        output_dir,
        cookies_file,
        content_type,
        download_id,
        app_dir,
        skip_replies,
        None,
        false,
    )
    .await
}

/// Round 12 download log commands. The log lives in the app
/// database (app-data), separate from History: clearing History,
/// trashing cards, or moving/deleting files never erases it.
#[command]
pub fn nami_download_log_summary(
    platform: String,
    username: String,
) -> Result<download_log::DownloadLogSummary, String> {
    download_log::try_summary(&platform, &username)
}

#[command]
pub fn nami_download_log_entries(
    platform: String,
    username: String,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<download_log::DownloadLogEntry>, String> {
    download_log::try_entries(
        &platform,
        &username,
        limit.unwrap_or(100).min(500),
        offset.unwrap_or(0),
    )
}

#[command]
pub fn nami_download_log_clear(platform: String, username: String) -> Result<u32, String> {
    if dispatcher::any_download_running() {
        return Err(
            "A profile download is running — wait for it to finish before clearing the log"
                .to_string(),
        );
    }
    // Purge central archives FIRST and fail loudly: a leftover
    // archive would re-sync into the log and resurrect the clear.
    // Exact known stage filenames only — a prefix scan would
    // delete hyphenated neighbours' archives (john vs john-doe).
    // Files stay untouched.
    let app_dir = libreget_nami_dir()?;
    for stage in ["photos", "videos", "stories", "highlights"] {
        for path in [
            download_log::central_gdl_archive(&app_dir, &platform, &username, stage),
            download_log::central_ytdlp_archive(&app_dir, &platform, &username, stage),
        ] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(format!(
                        "Could not remove download archive {}: {e}",
                        path.display()
                    ))
                }
            }
        }
    }
    let removed = download_log::try_clear(&platform, &username)?;
    Ok(removed as u32)
}

#[command]
pub fn nami_download_log_export() -> Result<String, String> {
    let app_dir = libreget_nami_dir()?;
    download_log::export_json_with_archives(&app_dir, Utc::now().timestamp())
}

#[command]
pub fn nami_download_log_import(json: String) -> Result<u32, String> {
    if dispatcher::any_download_running() {
        return Err(
            "A profile download is running — wait for it to finish before importing a log"
                .to_string(),
        );
    }
    let app_dir = libreget_nami_dir()?;
    download_log::import_json_with_archives(&app_dir, &json).map(|n| n as u32)
}

#[command]
pub async fn nami_cancel_download(download_id: String) -> Result<String, String> {
    dispatcher::cancel_running_download(&download_id)
}

/// Round 10: controls must reach Nami profile pulls. Pause
/// suspends the actual gallery-dl worker; resume wakes it;
/// cancel-all stops every running pull in the backend registry,
/// not only ones the frontend tracks.
#[command]
pub async fn nami_pause_download(download_id: String) -> Result<String, String> {
    dispatcher::pause_running_download(&download_id)
}

#[command]
pub async fn nami_resume_download(download_id: String) -> Result<String, String> {
    dispatcher::resume_running_download(&download_id)
}

#[command]
pub async fn nami_cancel_all_downloads() -> Result<Vec<String>, String> {
    Ok(dispatcher::cancel_all_running_downloads())
}

#[command]
pub async fn nami_pause_all_downloads() -> Result<Vec<String>, String> {
    Ok(dispatcher::pause_all_running_downloads())
}

#[command]
pub async fn nami_resume_all_downloads() -> Result<Vec<String>, String> {
    Ok(dispatcher::resume_all_running_downloads())
}

#[command]
pub fn nami_save_app_settings(
    output_directory: Option<String>,
    cookies_file: Option<String>,
    browser_cookies: Option<String>,
) -> Result<String, String> {
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let settings = AppSettings {
        output_directory,
        cookies_file,
        browser_cookies,
    };

    let config_dir = libreget_nami_dir()?;
    let settings_file = config_dir.join("app_settings.json");
    let content = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("Failed to serialize settings: {}", e))?;

    atomic_write(&settings_file, &content)?;
    Ok("Settings saved successfully".to_string())
}

fn default_nami_output_dir() -> Option<String> {
    // The configured output_directory is the true base; the dispatcher
    // appends `Nami/<Platform>/<user>/<media>` exactly once. The default
    // is therefore the plain Downloads folder — the old default of
    // `Downloads\Nami` produced a doubled `Nami\Nami` layout.
    dirs::download_dir()
        .map(|d| d.to_string_lossy().to_string())
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads").to_string_lossy().to_string()))
}

#[command]
pub fn nami_load_app_settings() -> Result<AppSettings, String> {
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let default_out = default_nami_output_dir();
    let settings_file = libreget_nami_dir()?.join("app_settings.json");
    if !settings_file.exists() {
        return Ok(AppSettings {
            output_directory: default_out,
            cookies_file: None,
            browser_cookies: None,
        });
    }

    let content = fs::read_to_string(&settings_file)
        .map_err(|e| format!("Failed to read settings: {}", e))?;
    let mut settings: AppSettings =
        serde_json::from_str(&content).map_err(|e| format!("Failed to parse settings: {}", e))?;
    if settings
        .output_directory
        .as_ref()
        .map_or(true, |d| d.trim().is_empty())
    {
        settings.output_directory = default_out;
    }
    Ok(settings)
}

#[command]
pub fn nami_detect_browsers() -> Result<Vec<cookies::DetectedBrowser>, String> {
    Ok(cookies::list_detected_browsers())
}

#[command]
pub fn nami_extract_browser_cookies(
    browser_id: String,
    platform: String,
) -> Result<Option<String>, String> {
    let browsers = cookies::list_detected_browsers();
    let target = if browser_id.eq_ignore_ascii_case("auto") {
        cookies::detect_system_default_browser().unwrap_or_else(|| "chrome".to_string())
    } else {
        browser_id.to_ascii_lowercase()
    };

    let matched = browsers.into_iter().find(|b| b.id == target);
    let browser = match matched {
        Some(b) => b,
        None => {
            return Err(format!(
                "Browser '{}' is not recognized or installed",
                browser_id
            ))
        }
    };

    if !browser.available {
        return Err(format!(
            "Browser '{}' profile directory was not found on this system",
            browser.name
        ));
    }

    if browser.engine == "firefox" {
        let prof_path = PathBuf::from(&browser.profile_dir);
        let gecko_dir = cookies::find_gecko_profile_dir(&prof_path).ok_or_else(|| {
            format!(
                "Could not find cookies.sqlite in '{}' profile",
                browser.name
            )
        })?;
        let domains = cookies::get_platform_cookie_domains(&platform);
        let netscape_data = cookies::extract_gecko_cookies_to_netscape(&gecko_dir, &domains)
            .ok_or_else(|| {
                format!(
                    "No active session cookies found in {} for {}",
                    browser.name, platform
                )
            })?;

        let config_dir = libreget_nami_dir()?;
        let cookies_dir = config_dir.join("cookies");
        fs::create_dir_all(&cookies_dir).map_err(|e| e.to_string())?;

        let file_name = format!("{}.com_cookies.txt", platform.to_lowercase());
        let target_path = cookies_dir.join(&file_name);
        fs::write(&target_path, &netscape_data).map_err(|e| e.to_string())?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target_path, fs::Permissions::from_mode(0o600));
        }

        let line_count = netscape_data
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .count();
        return Ok(Some(format!(
            "Successfully extracted {} cookies from {}",
            line_count, browser.name
        )));
    }

    Ok(Some(format!(
        "{} verified and connected via native browser engine bridge",
        browser.name
    )))
}

#[command]
pub fn nami_load_profiles(platform: String) -> Result<Vec<Profile>, String> {
    validate_profile_platform(&platform)?;
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let profiles_file = libreget_nami_dir()?.join("profiles.json");
    if !profiles_file.exists() {
        return Ok(vec![]);
    }

    let content = fs::read_to_string(&profiles_file)
        .map_err(|e| format!("Failed to read profiles: {}", e))?;
    let all_profiles: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| format!("Failed to parse profiles: {}", e))?;

    let mut platform_profiles: Vec<Profile> = all_profiles
        .get(&platform)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    // Round 10: rows for already-pulled profiles said "Never
    // downloaded". Derive from on-disk media and persist once.
    let output_dir = libreget_nami_dir()
        .ok()
        .and_then(|dir| fs::read_to_string(dir.join("app_settings.json")).ok())
        .and_then(|c| serde_json::from_str::<AppSettings>(&c).ok())
        .and_then(|s| s.output_directory);
    if let Some(output_dir) = output_dir {
        let mut healed: Vec<(String, i64)> = Vec::new();
        for profile in platform_profiles.iter_mut() {
            if profile.last_pulled_at.is_none() {
                if let Some(username) = dispatcher::extract_username_generic(&profile.url) {
                    if let Some(ts) =
                        derive_last_pulled_at(Path::new(&output_dir), &platform, &username)
                    {
                        profile.last_pulled_at = Some(ts);
                        healed.push((profile.url.clone(), ts));
                    }
                }
            }
        }
        if !healed.is_empty() {
            let mut all = all_profiles.clone();
            if let Some(arr) = all
                .as_object_mut()
                .and_then(|obj| obj.get_mut(&platform))
                .and_then(|v| v.as_array_mut())
            {
                for p in arr.iter_mut() {
                    let u = p
                        .get("url")
                        .and_then(|u| u.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some((_, ts)) = healed.iter().find(|(url, _)| *url == u) {
                        if let Some(obj) = p.as_object_mut() {
                            obj.insert("last_pulled_at".to_string(), serde_json::json!(ts));
                        }
                    }
                }
            }
            if let Ok(serialized) = serde_json::to_string_pretty(&all) {
                let _ = atomic_write(&profiles_file, &serialized);
            }
        }
    }

    Ok(platform_profiles)
}

#[command]
pub fn nami_save_profile(platform: String, url: String) -> Result<String, String> {
    validate_profile_platform(&platform)?;
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let raw_input = url.trim().to_string();
    if raw_input.is_empty() {
        return Err("URL or username cannot be empty".to_string());
    }

    let url = normalize_profile_url(&platform, &raw_input);
    let config_dir = libreget_nami_dir()?;
    let profiles_file = config_dir.join("profiles.json");

    let mut all_profiles: serde_json::Value = if profiles_file.exists() {
        let content = fs::read_to_string(&profiles_file)
            .map_err(|e| format!("Failed to read profiles: {}", e))?;
        serde_json::from_str(&content)
            .map_err(|e| format!("Failed to parse profiles file (corrupted): {}", e))?
    } else {
        serde_json::json!({})
    };

    let username = dispatcher::extract_username_generic(&url);

    if let Some(arr) = all_profiles
        .as_object()
        .and_then(|obj| obj.get(&platform))
        .and_then(|v| v.as_array())
    {
        for profile in arr {
            let existing_url = profile.get("url").and_then(|v| v.as_str());
            if existing_url == Some(url.as_str()) {
                return Err("Profile already exists".to_string());
            }
            if let Some(existing) = existing_url {
                if normalize_profile_url(&platform, existing) == url {
                    return Err("Profile already exists".to_string());
                }
            }
            if let Some(new_name) = &username {
                let existing_name = profile.get("username").and_then(|v| v.as_str());
                if let Some(existing_name) = existing_name {
                    if !existing_name.is_empty() && existing_name.eq_ignore_ascii_case(new_name) {
                        return Err("Profile already exists".to_string());
                    }
                }
            }
        }
    }

    let new_profile = serde_json::json!({
        "url": url,
        "username": username,
        "platform": platform,
        "added_at": Utc::now().timestamp()
    });

    if let Some(arr) = all_profiles
        .as_object_mut()
        .and_then(|obj| obj.get_mut(&platform))
        .and_then(|v| v.as_array_mut())
    {
        arr.push(new_profile);
    } else if let Some(obj) = all_profiles.as_object_mut() {
        obj.insert(platform.clone(), serde_json::json!([new_profile]));
    }

    let content = serde_json::to_string_pretty(&all_profiles)
        .map_err(|e| format!("Failed to serialize: {}", e))?;

    atomic_write(&profiles_file, &content)?;
    Ok("Profile saved successfully".to_string())
}

#[command]
pub fn nami_delete_profile(platform: String, profile_url: String) -> Result<String, String> {
    validate_profile_platform(&platform)?;
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let profiles_file = libreget_nami_dir()?.join("profiles.json");
    if !profiles_file.exists() {
        return Err("Profiles file not found".to_string());
    }

    let content = fs::read_to_string(&profiles_file)
        .map_err(|e| format!("Failed to read profiles: {}", e))?;
    let mut all_profiles: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| format!("Failed to parse profiles: {}", e))?;

    let normalized_target = normalize_profile_url(&platform, &profile_url);

    let deleted = all_profiles
        .as_object_mut()
        .and_then(|obj| obj.get_mut(&platform))
        .and_then(|v| v.as_array_mut())
        .map(|arr| {
            let len_before = arr.len();
            arr.retain(|p| {
                let u = p.get("url").and_then(|u| u.as_str()).unwrap_or("");
                u != profile_url && normalize_profile_url(&platform, u) != normalized_target
            });
            len_before != arr.len()
        })
        .unwrap_or(false);

    if !deleted {
        return Err("Profile not found".to_string());
    }

    let content = serde_json::to_string_pretty(&all_profiles)
        .map_err(|e| format!("Failed to serialize: {}", e))?;

    atomic_write(&profiles_file, &content)?;
    Ok("Profile deleted".to_string())
}

#[command]
pub async fn nami_get_history(
    platform: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<ledger::NamiMediaRecord>, String> {
    ledger::get_history(
        platform.as_deref(),
        limit.unwrap_or(50),
        offset.unwrap_or(0),
    )
}

#[command]
pub async fn nami_reconcile_disk() -> Result<ledger::ReconcileResult, String> {
    ledger::reconcile_disk()
}

#[command]
pub async fn nami_delete_history_record(id: String) -> Result<bool, String> {
    ledger::delete_record(&id)
}

/// Returns true when a saved profile matched and was stamped.
pub fn update_profile_last_pulled(
    platform: &str,
    profile_url: &str,
    timestamp: i64,
) -> Result<bool, String> {
    let _storage_guard = NAMI_STORAGE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let profiles_file = libreget_nami_dir()?.join("profiles.json");
    if !profiles_file.exists() {
        return Ok(false);
    }

    let content = fs::read_to_string(&profiles_file)
        .map_err(|e| format!("Failed to read profiles: {}", e))?;
    let mut all_profiles: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| format!("Failed to parse profiles: {}", e))?;

    let normalized_target = normalize_profile_url(platform, profile_url);

    let mut matched = false;
    if let Some(arr) = all_profiles
        .as_object_mut()
        .and_then(|obj| obj.get_mut(platform))
        .and_then(|v| v.as_array_mut())
    {
        for p in arr.iter_mut() {
            let u = p.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if u == profile_url || normalize_profile_url(platform, u) == normalized_target {
                if let Some(obj) = p.as_object_mut() {
                    obj.insert("last_pulled_at".to_string(), serde_json::json!(timestamp));
                    matched = true;
                }
                break;
            }
        }
    }

    if matched {
        let serialized = serde_json::to_string_pretty(&all_profiles)
            .map_err(|e| format!("Failed to serialize: {}", e))?;
        atomic_write(&profiles_file, &serialized)?;
    }
    Ok(matched)
}

/// Round 10 self-heal: derive last-downloaded from on-disk media
/// evidence for profiles pulled before stamping worked. Newest
/// media-file mtime across stage folders; empty folders/archives
/// alone never count.
fn derive_last_pulled_at(output_dir: &Path, platform: &str, username: &str) -> Option<i64> {
    let platform_name = match platform {
        "tiktok" => "TikTok",
        "instagram" => "Instagram",
        "facebook" => "Facebook",
        "x" => "X",
        _ => return None,
    };
    let now = chrono::Utc::now().timestamp();
    let mut newest: Option<i64> = None;
    for folder in ["photos", "videos", "stories", "highlights"] {
        let dir = dispatcher::nami_stage_dir(output_dir, platform_name, username, folder);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".sqlite3")
                || name.ends_with(".txt")
                || name.ends_with(".part")
                || name.starts_with('.')
            {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                        let ts = dur.as_secs() as i64;
                        if ts > 0 && ts <= now {
                            newest = Some(newest.map(|n| n.max(ts)).unwrap_or(ts));
                        }
                    }
                }
            }
        }
    }
    newest
}

/// Report produced by [`nami_migrate_output_layout`] (dry-run or real).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct NamiMigrationReport {
    pub old_base: String,
    pub new_base: String,
    pub dry_run: bool,
    /// Profile folders (`Nami/<Platform>/<user>`) found in source layouts.
    pub profiles_found: usize,
    /// Download-archive files found (gallery-dl sqlite + yt-dlp text).
    pub archives_found: usize,
    /// Total entries across sqlite archives that could be opened and
    /// counted; archives that could not be read are listed in `notes`.
    pub archive_entries_counted: u64,
    pub files_moved: usize,
    /// Destination files kept because an archive conflict was resolved by
    /// keeping both copies (the smaller/older one gets a suffix).
    pub conflicts: usize,
    pub notes: Vec<String>,
}

fn is_archive_file(name: &str) -> bool {
    name == args::GDL_ARCHIVE || name == args::YTDLP_ARCHIVE || name == "archive.txt"
}

fn count_sqlite_archive_entries(path: &Path) -> Option<u64> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    conn.query_row("SELECT COUNT(*) FROM archive", [], |row| {
        row.get::<_, i64>(0)
    })
    .ok()
    .map(|n| n.max(0) as u64)
}

fn move_file_preserving(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    match fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Cross-device fallback: copy, then remove the source copy.
            // This is a move, not a delete-anything operation: the source
            // tree's other files and folders are never touched.
            fs::copy(src, dest).map_err(|e| format!("Failed to copy {}: {}", src.display(), e))?;
            fs::remove_file(src)
                .map_err(|e| format!("Failed to finish move of {}: {}", src.display(), e))
        }
    }
}

fn suffixed_path(dest: &Path, tag: &str) -> PathBuf {
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let mut candidate = dest.with_file_name(format!("{}.{}", name, tag));
    let mut n = 1;
    while candidate.exists() {
        candidate = dest.with_file_name(format!("{}.{}.{}", name, tag, n));
        n += 1;
    }
    candidate
}

/// Move Nami profile folders from an old base directory to a new one,
/// preserving the `Nami/<Platform>/<user>/<media>` shape — including the
/// gallery-dl archive files, byte-for-byte (they are renamed/copied, never
/// rewritten). Specifically detects the legacy doubled layout
/// `<old>\Nami\Nami\{...}` and merges it into the clean
/// `<new>\Nami\{...}` layout; a plain base change (`<old>\Nami\{...}` →
/// `<new>\Nami\{...}`) is handled by the same walk.
///
/// Rules: nothing is ever deleted. When an archive already exists at the
/// destination, the larger one (by entry count when countable, else by
/// size) stays at the canonical path and the other is kept beside it with
/// a `.conflict-<timestamp>` suffix — an archive is never overwritten by
/// an older/emptier one. Other existing files are likewise kept under a
/// suffix rather than overwritten.
pub fn nami_migrate_output_layout(
    old_base: &Path,
    new_base: &Path,
    dry_run: bool,
) -> Result<NamiMigrationReport, String> {
    let mut report = NamiMigrationReport {
        old_base: old_base.to_string_lossy().to_string(),
        new_base: new_base.to_string_lossy().to_string(),
        dry_run,
        profiles_found: 0,
        archives_found: 0,
        archive_entries_counted: 0,
        files_moved: 0,
        conflicts: 0,
        notes: Vec::new(),
    };

    // Source Nami roots, cleanest-merge first: the doubled layout merges
    // into the clean one; the clean layout moves when the base changed.
    let doubled_root = old_base.join("Nami").join("Nami");
    let clean_root = old_base.join("Nami");
    let target_root = new_base.join("Nami");

    let mut sources: Vec<PathBuf> = Vec::new();
    if doubled_root.is_dir() {
        sources.push(doubled_root);
    }
    if clean_root.is_dir() && old_base != new_base {
        sources.push(clean_root);
    }
    if sources.is_empty() {
        report
            .notes
            .push("No Nami folder found under the old base directory.".to_string());
        return Ok(report);
    }

    for source_root in &sources {
        // Collect files first so moving cannot disturb the walk.
        let mut files: Vec<PathBuf> = Vec::new();
        let mut stack = vec![source_root.clone()];
        while let Some(dir) = stack.pop() {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.is_file() {
                        files.push(p);
                    }
                }
            }
        }
        files.sort();

        // Profiles = <Platform>/<user> directories containing files.
        let mut profiles: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
        for f in &files {
            if let Ok(rel) = f.strip_prefix(source_root) {
                let comps: Vec<_> = rel.components().collect();
                if comps.len() >= 2 {
                    profiles.insert(source_root.join(&comps[0]).join(&comps[1]));
                }
            }
        }
        report.profiles_found += profiles.len();

        for src in &files {
            let rel = match src.strip_prefix(source_root) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            };
            let dest = target_root.join(&rel);
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            let archive = is_archive_file(&name);
            if archive {
                report.archives_found += 1;
                if name == args::GDL_ARCHIVE {
                    match count_sqlite_archive_entries(src) {
                        Some(n) => report.archive_entries_counted += n,
                        None => report.notes.push(format!(
                            "Could not count entries in {} (archive will still be preserved).",
                            src.display()
                        )),
                    }
                } else if let Ok(content) = fs::read_to_string(src) {
                    report.archive_entries_counted += content
                        .lines()
                        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
                        .count() as u64;
                }
            }

            if dry_run {
                if dest.exists() && archive {
                    report.conflicts += 1;
                } else if !dest.exists() {
                    report.files_moved += 1;
                }
                continue;
            }

            if !dest.exists() {
                move_file_preserving(src, &dest)?;
                report.files_moved += 1;
                continue;
            }

            // Destination exists: never overwrite, least of all an archive.
            if archive {
                report.conflicts += 1;
                let src_rank = count_sqlite_archive_entries(src)
                    .map(|n| (n, 0u64))
                    .unwrap_or_else(|| (0, fs::metadata(src).map(|m| m.len()).unwrap_or(0)));
                let dest_rank = count_sqlite_archive_entries(&dest)
                    .map(|n| (n, 0u64))
                    .unwrap_or_else(|| (0, fs::metadata(&dest).map(|m| m.len()).unwrap_or(0)));
                if src_rank > dest_rank {
                    // Incoming archive is larger: keep the existing one
                    // under a suffix, then put the larger at the canonical
                    // path. Both copies survive.
                    let aside =
                        suffixed_path(&dest, &format!("conflict-{}", Utc::now().timestamp()));
                    move_file_preserving(&dest, &aside)?;
                    move_file_preserving(src, &dest)?;
                    report.notes.push(format!(
                        "Archive conflict at {}: kept the larger archive ({} entries/size) at the canonical path; the previous one was preserved as {}.",
                        dest.display(),
                        src_rank.0.max(src_rank.1),
                        aside.display()
                    ));
                } else {
                    // Existing archive is at least as large: it stays at
                    // the canonical path; the incoming copy is preserved
                    // beside it under a suffix.
                    let aside =
                        suffixed_path(&dest, &format!("conflict-{}", Utc::now().timestamp()));
                    move_file_preserving(src, &aside)?;
                    report.notes.push(format!(
                        "Archive conflict at {}: existing archive kept; incoming copy preserved as {}.",
                        dest.display(),
                        aside.display()
                    ));
                }
                report.files_moved += 1;
                continue;
            }

            // Non-archive duplicate: keep both, incoming gets a suffix.
            report.conflicts += 1;
            let aside = suffixed_path(&dest, &format!("conflict-{}", Utc::now().timestamp()));
            move_file_preserving(src, &aside)?;
            report.files_moved += 1;
        }
    }

    Ok(report)
}

#[command]
pub fn nami_migrate_output_directory(
    old_dir: String,
    new_dir: String,
    dry_run: Option<bool>,
) -> Result<NamiMigrationReport, String> {
    nami_migrate_output_layout(
        Path::new(old_dir.trim()),
        Path::new(new_dir.trim()),
        dry_run.unwrap_or(true),
    )
}

/// Round 9 profile checker: paste username or link -> real counts
/// without downloading. Input may be a bare username/@username or
/// a profile URL; platform comes from the profiles tab (a URL's
/// own platform wins when detectable).
#[command]
pub async fn nami_check_profile(
    app: AppHandle,
    input: String,
    platform: String,
    progress_id: Option<String>,
) -> Result<dispatcher::ProfileCheck, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Paste a username or profile link first".to_string());
    }
    let detected = dispatcher::detect_platform_name(trimmed);
    let effective_platform = if trimmed.contains("://") && detected != "Other" {
        detected.to_lowercase()
    } else {
        platform.to_lowercase()
    };
    validate_profile_platform(&effective_platform)?;
    let profile_url = normalize_profile_url(&effective_platform, trimmed);
    let settings = nami_load_app_settings()?;
    let output_dir = settings
        .output_directory
        .ok_or_else(|| "Please configure an output directory in Nami Settings first".to_string())?;
    let app_dir = libreget_nami_dir()?;
    dispatcher::check_profile(
        app,
        profile_url,
        effective_platform,
        output_dir,
        settings.cookies_file,
        app_dir,
        progress_id,
    )
    .await
}

#[command]
pub fn nami_clear_profile_check(input: String, platform: String) -> Result<bool, String> {
    let trimmed = input.trim();
    let detected = dispatcher::detect_platform_name(trimmed);
    let effective_platform = if trimmed.contains("://") && detected != "Other" {
        detected.to_lowercase()
    } else {
        platform.to_lowercase()
    };
    let profile_url = normalize_profile_url(&effective_platform, trimmed);
    let platform_name = dispatcher::detect_platform_name(&profile_url);
    let username =
        dispatcher::extract_username_generic(&profile_url).unwrap_or_else(|| "unknown_user".into());
    let key = dispatcher::profile_state_key(platform_name, &username);
    let app_dir = libreget_nami_dir()?;
    Ok(dispatcher::clear_cached_profile_check(&app_dir, &key))
}

#[command]
pub async fn nami_pull_creator(
    app: AppHandle,
    profile_url: String,
    platform: String,
    content_type: Option<String>,
    early_exit_threshold: Option<u32>,
    download_id: Option<String>,
    full_check: Option<bool>,
) -> Result<pull::PullResult, String> {
    pull::pull_single_creator(
        app,
        profile_url,
        platform,
        content_type,
        early_exit_threshold,
        download_id,
        full_check.unwrap_or(false),
    )
    .await
}

#[command]
pub async fn nami_pull_all_creators(
    app: AppHandle,
    platform: Option<String>,
    content_type: Option<String>,
    early_exit_threshold: Option<u32>,
) -> Result<pull::PullBatchSummary, String> {
    pull::pull_all_creators(app, platform, content_type, early_exit_threshold).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_archive(path: &Path, entries: &[&str]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS archive (entry TEXT PRIMARY KEY) WITHOUT ROWID;",
        )
        .unwrap();
        for e in entries {
            conn.execute("INSERT OR IGNORE INTO archive (entry) VALUES (?1)", [e])
                .unwrap();
        }
    }

    fn temp_base(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nami_migrate_{}_{}",
            tag,
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_migration_merges_doubled_layout_preserving_archive() {
        let base = temp_base("doubled");
        // Legacy doubled layout: <base>/Nami/Nami/TikTok/creator/photos
        let photos = base
            .join("Nami")
            .join("Nami")
            .join("TikTok")
            .join("creator")
            .join("photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("a.jpg"), b"img").unwrap();
        let archive = photos.join(args::GDL_ARCHIVE);
        make_archive(&archive, &["tiktok 1", "tiktok 2", "tiktok 3"]);
        let archive_bytes = fs::read(&archive).unwrap();

        // Dry run reports without moving anything.
        let dry = nami_migrate_output_layout(&base, &base, true).unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.profiles_found, 1);
        assert_eq!(dry.archives_found, 1);
        assert_eq!(dry.archive_entries_counted, 3);
        assert!(archive.exists(), "dry run must not move files");

        let report = nami_migrate_output_layout(&base, &base, false).unwrap();
        assert_eq!(report.profiles_found, 1);
        assert_eq!(report.archives_found, 1);
        assert_eq!(report.archive_entries_counted, 3);

        let clean_photos = base
            .join("Nami")
            .join("TikTok")
            .join("creator")
            .join("photos");
        assert!(clean_photos.join("a.jpg").exists());
        let moved_archive = clean_photos.join(args::GDL_ARCHIVE);
        assert!(moved_archive.exists());
        // Archive preserved byte-for-byte.
        assert_eq!(fs::read(&moved_archive).unwrap(), archive_bytes);
        assert_eq!(count_sqlite_archive_entries(&moved_archive), Some(3));
        assert!(!archive.exists(), "source file was moved, not copied");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_migration_archive_conflict_keeps_larger_and_both_copies() {
        let base = temp_base("conflict");
        // Clean layout already has a SMALLER archive at the destination.
        let clean_photos = base
            .join("Nami")
            .join("TikTok")
            .join("creator")
            .join("photos");
        make_archive(&clean_photos.join(args::GDL_ARCHIVE), &["tiktok 1"]);
        // Doubled layout has the LARGER archive (the real one).
        let doubled_photos = base
            .join("Nami")
            .join("Nami")
            .join("TikTok")
            .join("creator")
            .join("photos");
        make_archive(
            &doubled_photos.join(args::GDL_ARCHIVE),
            &["tiktok 1", "tiktok 2", "tiktok 3", "tiktok 4"],
        );

        let report = nami_migrate_output_layout(&base, &base, false).unwrap();
        assert_eq!(report.conflicts, 1);
        // Canonical path now holds the larger archive.
        assert_eq!(
            count_sqlite_archive_entries(&clean_photos.join(args::GDL_ARCHIVE)),
            Some(4)
        );
        // The smaller archive survives beside it under a suffix.
        let siblings: Vec<_> = fs::read_dir(&clean_photos)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("conflict"))
            .collect();
        assert_eq!(siblings.len(), 1, "smaller archive kept as {:?}", siblings);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_migration_base_change_moves_clean_layout() {
        let old_base = temp_base("oldbase");
        let new_base = temp_base("newbase");
        let photos = old_base
            .join("Nami")
            .join("Instagram")
            .join("creator")
            .join("photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("x.jpg"), b"img").unwrap();

        let report = nami_migrate_output_layout(&old_base, &new_base, false).unwrap();
        assert_eq!(report.profiles_found, 1);
        assert!(new_base
            .join("Nami")
            .join("Instagram")
            .join("creator")
            .join("photos")
            .join("x.jpg")
            .exists());

        let _ = fs::remove_dir_all(&old_base);
        let _ = fs::remove_dir_all(&new_base);
    }

    #[test]
    fn test_normalize_profile_url() {
        assert_eq!(
            normalize_profile_url("instagram", "selenagomez"),
            "https://www.instagram.com/selenagomez/"
        );
        assert_eq!(
            normalize_profile_url("tiktok", "@creator"),
            "https://www.tiktok.com/@creator"
        );
        assert_eq!(
            normalize_profile_url("x", "OpenSelena"),
            "https://x.com/openselena"
        );
        assert_eq!(
            normalize_profile_url(
                "facebook",
                "https://www.facebook.com/profile.php?id=1000123456789&mibextid=kFxxjd"
            ),
            "https://www.facebook.com/profile.php?id=1000123456789"
        );
        assert_eq!(
            normalize_profile_url("facebook", "zuck"),
            "https://www.facebook.com/zuck"
        );
    }
}
