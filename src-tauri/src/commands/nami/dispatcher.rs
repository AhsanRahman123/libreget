#![allow(clippy::all)]
#![allow(warnings)]

use super::args::{
    build_gallery_dl_args, build_yt_dlp_args, GalleryDlArgsOptions, YtDlpArgsOptions,
};
use super::cookies::{find_candidate_cookie, resolve_active_cookies, SafeCookieSandbox};
use super::fetcher::{ensure_latest_gallery_dl, resolve_yt_dlp};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StageStatus {
    Complete,
    Partial,
    Failed,
}

/// Per-stage outcome of a download workflow, for the guided "second run"
/// UI: the frontend renders one row per stage and offers a resume button
/// (a plain re-pull; the download archives make it continue where it
/// stopped) whenever `resume_recommended` is true.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StageResult {
    /// Stage key: "photos" | "videos" | "stories" | "highlights".
    pub stage: String,
    pub status: StageStatus,
    #[serde(default)]
    pub files_downloaded: u32,
    /// Files the engine reported as already present/archived, when the
    /// engine emits a countable signal; None when it does not.
    #[serde(default)]
    pub skipped_count: Option<u32>,
    /// Machine-readable reason when status is Partial:
    /// "rate-limit" | "timeout" | "aborted-early" | "engine-error".
    #[serde(default)]
    pub partial_reason: Option<String>,
    /// Folder this stage downloaded into.
    #[serde(default)]
    pub output_folder: String,
    #[serde(default)]
    pub resume_recommended: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DownloadResult {
    pub success: bool,
    pub message: String,
    pub files_count: u32,
    pub cancelled: bool,
    /// Per-stage breakdown (empty for results built outside the workflow).
    #[serde(default)]
    pub stages: Vec<StageResult>,
    /// True when the workflow finished but at least one stage is partial.
    #[serde(default)]
    pub partial: bool,
    /// Internal aggregation aid: reason the (last) engine run was partial.
    #[serde(default)]
    pub partial_reason: Option<String>,
    /// Internal aggregation aid: skipped files counted during the run.
    #[serde(default)]
    pub skipped_count: Option<u32>,
}

impl DownloadResult {
    pub fn new(success: bool, message: String, files_count: u32, cancelled: bool) -> Self {
        Self {
            success,
            message,
            files_count,
            cancelled,
            stages: Vec::new(),
            partial: false,
            partial_reason: None,
            skipped_count: None,
        }
    }
}

/// Build the on-disk folder for one Nami stage. The configured
/// output_directory is the true base; the `Nami/<Platform>/<user>/<media>`
/// structure is appended exactly once. (The old default output_directory
/// was itself `Downloads\Nami`, which produced a doubled `Nami\Nami`.)
pub fn nami_stage_dir(
    output_dir: &Path,
    platform_name: &str,
    username: &str,
    media_folder: &str,
) -> PathBuf {
    output_dir
        .join("Nami")
        .join(sanitize_path_component(platform_name))
        .join(sanitize_path_component(username))
        .join(media_folder)
}

/// Resolve the path gallery-dl's `--exec echo FILE_OK:{_path}` reports.
/// On Windows the echoed path can arrive wrapped in double quotes
/// (`"C:\...photos\file.jpg"`); feeding that to PathBuf::join made it a
/// relative path and produced corrupted entries like
/// `...photos\"C:\...photos\file.jpg` (a full path appended to the stage
/// folder). Strip surrounding quotes first, then treat absolute paths as
/// absolute.
pub fn resolve_exec_output_path(raw_target: &str, dest_dir: &Path) -> PathBuf {
    let cleaned = raw_target.trim().trim_matches('"').trim();
    let candidate = PathBuf::from(cleaned);
    if candidate.is_absolute() {
        candidate
    } else {
        dest_dir.join(candidate)
    }
}

/// Classify engine output lines for honest partial reporting.
/// Returns Some(reason) for the first recognised interruption signal.
pub fn classify_partial_signal(line: &str) -> Option<&'static str> {
    // Stdout-flush noise is never an interruption signal.
    if is_stdout_flush_noise(line) {
        return None;
    }
    let lower = line.to_lowercase();
    if lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("rate-limit")
        || lower.contains("too many requests")
    {
        Some("rate-limit")
    } else if lower.contains("timed out") || lower.contains("timeout") {
        Some("timeout")
    } else if lower.contains("break-on-existing")
        || lower.contains("stopextraction")
        || lower.contains("extraction aborted")
    {
        Some("aborted-early")
    } else if lower.contains("403") || lower.contains("forbidden") {
        Some("http-403")
    } else if is_failed_item_line(line) {
        Some("engine-error")
    } else {
        None
    }
}

/// True for the Windows stdout-flush failure lines:
/// `[tiktok][error] Unable to download data: OSError: [Errno 22] Invalid
/// argument` and `Exception ignored while flushing sys.stdout:`. This is
/// console noise from the child's stdio, NOT a verdict on the stage —
/// the stage is judged by the files it delivered/skipped. (With
/// PYTHONUTF8 forced on spawn this should stop occurring; the
/// classification is the safety net so one such line can never again be
/// read as "the stage failed".)
pub fn is_stdout_flush_noise(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("flushing sys.stdout")
        || (lower.contains("errno 22") && lower.contains("invalid argument"))
}

/// Summarise captured engine error output for a result message: drop
/// stdout-flush noise lines entirely; if nothing else remains, name the
/// flush failure itself in plain words.
pub fn summarize_engine_error(lines: &[String]) -> String {
    let kept: Vec<&str> = lines
        .iter()
        .map(|l| l.as_str())
        .filter(|l| !is_stdout_flush_noise(l))
        .collect();
    if !kept.is_empty() {
        return kept.join("\n");
    }
    if !lines.is_empty() {
        return "the download engine stopped after a Windows console output error (Errno 22 while flushing stdout)".to_string();
    }
    String::new()
}

/// Plain-words cause for a failed/partial stage, for the result message
/// the frontend card renders — the user must see WHAT stopped and WHY
/// without opening a log.
pub fn plain_stage_cause(message: &str, partial_reason: Option<&str>) -> String {
    let lower = message.to_lowercase();
    if is_stdout_flush_noise(message) || lower.contains("errno 22") {
        "the download engine hit a Windows console output error — a title with special characters broke its output"
            .to_string()
    } else if partial_reason == Some("rate-limit")
        || lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
    {
        "the site rate-limited the app".to_string()
    } else if partial_reason == Some("timeout")
        || lower.contains("timed out")
        || lower.contains("timeout")
    {
        "the connection timed out".to_string()
    } else if lower.contains("403") || lower.contains("forbidden") {
        "the site refused the request (HTTP 403 Forbidden)".to_string()
    } else if lower.contains("tls") || lower.contains("ssl") {
        "the secure connection failed (TLS error)".to_string()
    } else if partial_reason == Some("aborted-early") {
        "the run stopped early".to_string()
    } else {
        "the download engine reported an error".to_string()
    }
}

/// One card-ready line naming the failed stage and its cause, e.g.
/// "Videos stage stopped: the site rate-limited the app".
pub fn stage_failure_line(stage: &str, message: &str, partial_reason: Option<&str>) -> String {
    let label = match stage {
        "photos" => "Photos",
        "videos" => "Videos",
        "stories" => "Stories",
        "highlights" => "Highlights",
        _ => "Media",
    };
    format!(
        "{} stage stopped: {}",
        label,
        plain_stage_cause(message, partial_reason)
    )
}

/// The honest partial-completion message shown on the download card.
pub fn incomplete_result_message(total_files: u32, failures: &[String]) -> String {
    if failures.is_empty() {
        format!(
            "Download completed with errors. {} files downloaded, but some stages did not complete.",
            total_files
        )
    } else {
        format!(
            "Download completed with errors. {} files downloaded, but some stages did not complete:\n{}",
            total_files,
            failures.join("\n")
        )
    }
}

/// Engines that may run for one stage, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageEngine {
    GalleryDl,
    YtDlpFallback,
}

/// Whether the yt-dlp fallback stage may run after gallery-dl for this
/// platform/stage. TikTok is a hard NO, proven by the 2026-12-09 pull of
/// @mumtahinaaaaa: gallery-dl enumerated all 396 items perfectly while
/// the yt-dlp fallback died on page 2 (curl (35) TLS error), got HTTP
/// 403 for most webpage fetches, and its only 3 "downloads" were one
/// duplicate of an already-archived video plus two photo-post audio
/// tracks — zero new videos. gallery-dl owns TikTok pulls end-to-end
/// (with the one stage retry below), so the two engines can also never
/// race each other into duplicate files on this path again.
pub fn uses_yt_dlp_fallback(platform: &str, content_type: &str) -> bool {
    content_type == "videos" && !platform.eq_ignore_ascii_case("tiktok")
}

/// The engine plan for one stage of a pull.
pub fn plan_stage_engines(platform: &str, content_type: &str) -> Vec<StageEngine> {
    let mut plan = vec![StageEngine::GalleryDl];
    if uses_yt_dlp_fallback(platform, content_type) {
        plan.push(StageEngine::YtDlpFallback);
    }
    plan
}

/// A stage failure looks transient when the engine died on a
/// momentary-looking error (console flush failure, TLS/connection
/// trouble, timeout, generic engine error) rather than a definitive
/// answer from the site.
pub fn is_transient_stage_failure(result: &DownloadResult) -> bool {
    if result.success || result.cancelled {
        return false;
    }
    // Round 7: a rate-limit verdict is the one failure a retry must not
    // hammer; everything else (engine error, 403, timeout, partial
    // death) earns exactly one in-run retry, archive-continued.
    if result.partial_reason.as_deref() == Some("rate-limit") {
        return false;
    }
    if matches!(
        result.partial_reason.as_deref(),
        Some("engine-error") | Some("timeout") | Some("http-403")
    ) {
        return true;
    }
    let lower = result.message.to_lowercase();
    [
        "errno 22",
        "flushing sys.stdout",
        "tls",
        "ssl",
        "connection reset",
        "connection aborted",
        "temporarily",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

/// One stage-level retry is allowed when a stage failed or ended
/// partial with a transient-looking error — including partial death
/// after delivering some files. The download archive makes attempt 2
/// continue where attempt 1 stopped, so one click still finishes the
/// whole profile in one run. `attempts_so_far` counts runs already
/// made (1 = first run done).
pub fn should_retry_stage(result: &DownloadResult, attempts_so_far: u32) -> bool {
    attempts_so_far < 2 && is_transient_stage_failure(result)
}

/// yt-dlp announces skipped files with these phrases; gallery-dl gives no
/// equally reliable per-file skip line, so skips are only counted here.
pub fn is_skip_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("already been downloaded")
        || lower.contains("already been recorded in the download archive")
        // gallery-dl prints "# <path>" for every archive-skipped file.
        || line.trim_start().starts_with("# ")
}

/// One engine line that means an item (or the extraction itself)
/// failed. Round 7: these were invisible to the stage verdict —
/// gallery-dl exits 4 when per-item downloads fail, and the old code
/// read exit 4 as "already up to date", so a videos stage where every
/// video failed reported Complete with zero new files (TikTok,
/// 2026-12-10: photos +8, videos stuck at 13, no error anywhere).
pub fn is_failed_item_line(line: &str) -> bool {
    if is_stdout_flush_noise(line) {
        return false;
    }
    let lower = line.to_lowercase();
    lower.contains("[error]")
        || lower.contains("failed to download")
        || lower.contains("failed to extract")
        || lower.contains("http error 4")
        || lower.contains("http error 5")
        || lower.trim_start().starts_with("error:")
}

/// Posts checked so far, parsed from gallery-dl enumeration lines
/// ("retrieving creator/item_list page 30 (396 items)").
pub fn parse_posts_checked(line: &str) -> Option<u32> {
    let start = line.rfind('(')?;
    let rest = &line[start + 1..];
    let end = rest.find(" items)")?;
    rest[..end].trim().parse::<u32>().ok()
}

/// The stage verdict, round 7. gallery-dl's exit code is a bitwise OR
/// of error classes (4 = extraction/http error) — it is NEVER an
/// "up to date" signal. A stage is Complete only on a clean exit with
/// zero failed items; anything else is Partial (files delivered) or
/// Failed (none), with the cause named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineVerdict {
    Complete,
    Partial,
    Failed,
}

pub fn classify_engine_result(
    exit_success: bool,
    failed_items: u32,
    signal: Option<&str>,
    files_count: u32,
) -> EngineVerdict {
    if signal == Some("aborted-early") {
        return if files_count > 0 {
            EngineVerdict::Partial
        } else {
            EngineVerdict::Failed
        };
    }
    if exit_success && failed_items == 0 && signal.is_none() {
        return EngineVerdict::Complete;
    }
    if files_count > 0 {
        EngineVerdict::Partial
    } else {
        EngineVerdict::Failed
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DownloadProgress {
    pub message: String,
    pub files_downloaded: u32,
    pub stage: Option<String>,
    pub stage_index: Option<u32>,
    pub stage_total: Option<u32>,
    /// Round 7 live showing: posts the engine has checked/enumerated so
    /// far in this stage, files skipped as already-downloaded, and
    /// items that failed — so the app can show real progress during
    /// the long checking phase instead of a blank line.
    pub posts_checked: Option<u32>,
    pub skipped_count: u32,
    pub failed_count: u32,
}

struct RunningDownload {
    pid: Option<u32>,
    cancelled: Arc<AtomicBool>,
}

static RUNNING_DOWNLOADS: LazyLock<Mutex<HashMap<String, RunningDownload>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn get_running_downloads() -> std::sync::MutexGuard<'static, HashMap<String, RunningDownload>> {
    RUNNING_DOWNLOADS.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct DownloadRegistration {
    pub id: String,
    pub cancelled: Arc<AtomicBool>,
}

impl DownloadRegistration {
    pub fn new(id: &str) -> Result<Self, String> {
        let mut map = get_running_downloads();
        if map.contains_key(id) {
            return Err("A download with this ID is already registered".to_string());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        map.insert(
            id.to_string(),
            RunningDownload {
                pid: None,
                cancelled: cancelled.clone(),
            },
        );
        Ok(Self {
            id: id.to_string(),
            cancelled,
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn set_pid(&self, pid: Option<u32>) {
        let mut map = get_running_downloads();
        if let Some(rd) = map.get_mut(&self.id) {
            rd.pid = pid;
        }
    }
}

impl Drop for DownloadRegistration {
    fn drop(&mut self) {
        let pid = get_running_downloads()
            .remove(&self.id)
            .and_then(|rd| rd.pid);
        if let (Some(pid), true) = (pid, thread::panicking()) {
            kill_process_tree(pid);
        }
    }
}

pub fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut kill_cmd = Command::new("taskkill");
        kill_cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
        kill_cmd.creation_flags(0x08000000);
        let _ = kill_cmd.output();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("kill")
            .args(["-9", &format!("-{}", pid)])
            .output();
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

pub fn cancel_running_download(download_id: &str) -> Result<String, String> {
    let pid = {
        let mut map = get_running_downloads();
        let rd = map
            .get_mut(download_id)
            .ok_or("No running download found for that ID")?;
        rd.cancelled.store(true, Ordering::SeqCst);
        rd.pid
    };
    if let Some(pid) = pid {
        kill_process_tree(pid);
    }
    Ok("Download cancelled".to_string())
}

pub fn detect_platform_name(url: &str) -> &'static str {
    let low = url.to_lowercase();
    let host = if let Some(after_scheme) = low.split("://").nth(1) {
        after_scheme.split('/').next().unwrap_or("")
    } else {
        low.split('/').next().unwrap_or("")
    };
    let host = host.split(':').next().unwrap_or("");

    if host == "instagram.com" || host.ends_with(".instagram.com") {
        "Instagram"
    } else if host == "tiktok.com" || host.ends_with(".tiktok.com") {
        "TikTok"
    } else if host == "facebook.com" || host.ends_with(".facebook.com") {
        "Facebook"
    } else if host == "x.com"
        || host.ends_with(".x.com")
        || host == "twitter.com"
        || host.ends_with(".twitter.com")
    {
        "X"
    } else {
        "Other"
    }
}

pub fn sanitize_path_component(input: &str) -> String {
    let mut cleaned: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '.' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    while cleaned.starts_with('.') || cleaned.starts_with('-') || cleaned.starts_with(' ') {
        cleaned.remove(0);
    }
    while cleaned.ends_with('.') || cleaned.ends_with(' ') {
        cleaned.pop();
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "_");
    }
    let trimmed = cleaned.trim().trim_matches('_');
    let lower = trimmed.to_ascii_lowercase();
    const RESERVED: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    if trimmed.is_empty() || RESERVED.contains(&lower.as_str()) {
        return "unknown_user".to_string();
    }
    trimmed.chars().take(120).collect()
}

pub fn sync_cross_engine_archives(dest_dir: &Path) {
    let ytdlp_path = dest_dir.join(super::args::YTDLP_ARCHIVE);
    let text_path = dest_dir.join("archive.txt");

    let mut ids = std::collections::BTreeSet::new();

    if let Ok(content) = fs::read_to_string(&ytdlp_path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                if let Some(id) = trimmed.split_whitespace().last() {
                    ids.insert(id.to_string());
                }
            }
        }
    }

    if let Ok(content) = fs::read_to_string(&text_path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                if let Some(id) = trimmed.split_whitespace().last() {
                    ids.insert(id.to_string());
                }
            }
        }
    }

    if !ids.is_empty() {
        let synced = ids
            .into_iter()
            .map(|id| format!("{}\n", id))
            .collect::<String>();
        let _ = fs::write(&ytdlp_path, &synced);
        let _ = fs::write(&text_path, &synced);
    }
}

pub fn extract_username_generic(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.contains("/i/history/likes") {
        return Some("i_history_likes".to_string());
    }
    if trimmed.contains("/i/bookmarks") {
        return Some("i_bookmarks".to_string());
    }

    let candidate = if trimmed.contains("://") {
        let after_scheme = trimmed.split("://").nth(1).unwrap_or(trimmed);
        let mut parts = after_scheme.split('/');
        parts.next()?;
        parts.next()?
    } else {
        trimmed
    };

    let cleaned = candidate.split(['?', '#']).next()?;
    let cleaned = cleaned.trim_start_matches('@');
    if cleaned.is_empty() || ["p", "reel", "tv", "stories", "highlights"].contains(&cleaned) {
        return None;
    }

    Some(sanitize_path_component(cleaned))
}

pub async fn execute_download_workflow(
    app: AppHandle,
    url: String,
    output_dir: String,
    cookies_file: Option<String>,
    content_type: String,
    download_id: String,
    app_data_dir: PathBuf,
    skip_replies: Option<bool>,
    early_exit_threshold: Option<u32>,
) -> Result<DownloadResult, String> {
    let reg = DownloadRegistration::new(&download_id)?;

    // 1. Ensure the primary engine binary exists AND is fresh
    // (round 7: a stale gallery-dl silently failing every TikTok
    // video is exactly the failure being fixed; refresh is attempted
    // at most weekly and never blocks a pull an existing binary
    // could serve).
    let gallery_bin = ensure_latest_gallery_dl(&app_data_dir).await?;
    if let Some(version) = super::fetcher::get_binary_version(&gallery_bin) {
        crate::core::flight_recorder::record(&format!(
            "[nami] gallery-dl {} at {}",
            version,
            gallery_bin.display()
        ));
    }

    let yt_bin = resolve_yt_dlp(&app_data_dir);

    // 2. Discover and create ephemeral cookie sandbox if cookies exist
    let platform_name = detect_platform_name(&url);

    let browser_setting: Option<String> = {
        let settings_path = app_data_dir.join("app_settings.json");
        fs::read_to_string(&settings_path)
            .ok()
            .and_then(|c| serde_json::from_str::<super::AppSettings>(&c).ok())
            .and_then(|s| s.browser_cookies)
    };

    let resolved_cookies = resolve_active_cookies(
        platform_name,
        cookies_file.as_deref(),
        browser_setting.as_deref(),
        &app_data_dir,
    );

    let active_cookie_str = resolved_cookies
        .cookie_file_path()
        .map(|p| p.to_string_lossy().to_string());
    let active_browser_arg = resolved_cookies.browser_arg().map(|s| s.to_string());

    // 3. Plan stages
    let mut sub_types: Vec<&str> = match content_type.as_str() {
        "photos" => vec!["photos"],
        "videos" => vec!["videos"],
        "stories" => vec!["stories"],
        "highlights" => vec!["highlights"],
        _ => vec!["photos", "videos"],
    };

    if platform_name == "Instagram" && resolved_cookies.has_cookies() && content_type == "all" {
        sub_types.push("stories");
        sub_types.push("highlights");
    }

    let stage_total = sub_types.len() as u32;
    let mut total_files = 0u32;
    let mut failures: Vec<String> = Vec::new();
    let mut stage_results: Vec<StageResult> = Vec::new();

    for (idx, sub_type) in sub_types.into_iter().enumerate() {
        if reg.is_cancelled() {
            let mut r =
                DownloadResult::new(false, "Download cancelled".to_string(), total_files, true);
            r.stages = stage_results;
            return Ok(r);
        }

        let stage_index = idx as u32 + 1;
        let stage_label = match sub_type {
            "photos" => "Photos",
            "videos" => "Videos",
            "stories" => "Stories",
            "highlights" => "Highlights",
            _ => "Media",
        };

        let _ = app.emit(
            &format!("download_{}", download_id),
            DownloadProgress {
                message: format!("Starting {}", stage_label),
                files_downloaded: total_files,
                stage: Some(stage_label.to_string()),
                stage_index: Some(stage_index),
                stage_total: Some(stage_total),
                posts_checked: None,
                skipped_count: 0,
                failed_count: 0,
            },
        );

        match run_single_stage(
            &app,
            &gallery_bin,
            yt_bin.as_deref(),
            &url,
            &output_dir,
            active_cookie_str.as_deref(),
            active_browser_arg.as_deref(),
            sub_type,
            &reg,
            platform_name,
            total_files,
            stage_index,
            stage_total,
            skip_replies,
            early_exit_threshold,
        ) {
            Ok(result) => {
                total_files += result.files_count;
                stage_results.extend(result.stages.iter().cloned());
                if result.cancelled || reg.is_cancelled() {
                    let mut r = DownloadResult::new(
                        false,
                        "Download cancelled".to_string(),
                        total_files,
                        true,
                    );
                    r.stages = stage_results;
                    return Ok(r);
                }
                if !result.success {
                    failures.push(stage_failure_line(
                        sub_type,
                        &result.message,
                        result.partial_reason.as_deref(),
                    ));
                }
            }
            Err(e) => {
                if reg.is_cancelled() {
                    let mut r = DownloadResult::new(
                        false,
                        "Download cancelled".to_string(),
                        total_files,
                        true,
                    );
                    r.stages = stage_results;
                    return Ok(r);
                }
                failures.push(stage_failure_line(sub_type, &e, Some("engine-error")));
                let username =
                    extract_username_generic(&url).unwrap_or_else(|| "unknown_user".to_string());
                stage_results.push(StageResult {
                    stage: sub_type.to_string(),
                    status: StageStatus::Failed,
                    files_downloaded: 0,
                    skipped_count: None,
                    partial_reason: Some("engine-error".to_string()),
                    output_folder: nami_stage_dir(
                        Path::new(&output_dir),
                        platform_name,
                        &username,
                        stage_media_folder(sub_type),
                    )
                    .to_string_lossy()
                    .to_string(),
                    resume_recommended: true,
                });
            }
        }
    }

    if reg.is_cancelled() {
        let mut r = DownloadResult::new(false, "Download cancelled".to_string(), total_files, true);
        r.stages = stage_results;
        return Ok(r);
    }

    let any_partial = stage_results
        .iter()
        .any(|s| s.status == StageStatus::Partial);
    if failures.is_empty() && !any_partial {
        let mut r = DownloadResult::new(
            true,
            format!(
                "Download completed successfully. {} files downloaded.",
                total_files
            ),
            total_files,
            false,
        );
        r.stages = stage_results;
        Ok(r)
    } else if total_files > 0 || any_partial {
        // Partial success must be reported as partial: a failed stage used to
        // be masked as full success whenever any earlier stage got files.
        let mut r = DownloadResult::new(
            false,
            incomplete_result_message(total_files, &failures),
            total_files,
            false,
        );
        r.partial = true;
        r.stages = stage_results;
        Ok(r)
    } else {
        let mut r = DownloadResult::new(false, failures.join("\n"), total_files, false);
        r.partial = any_partial;
        r.stages = stage_results;
        Ok(r)
    }
}

pub fn stage_media_folder(content_type: &str) -> &'static str {
    match content_type {
        "photos" => "photos",
        "videos" => "videos",
        "stories" => "stories",
        "highlights" => "highlights",
        _ => "all",
    }
}

fn stage_result_from_process(
    content_type: &str,
    result: &DownloadResult,
    output_folder: &Path,
) -> StageResult {
    let reason = result
        .partial_reason
        .clone()
        .unwrap_or_else(|| "engine-error".to_string());
    // A stage is Partial when it delivered files but did not finish, or
    // when an interruption signal (rate limit / timeout / early abort)
    // stopped it; a bare engine error with nothing delivered is Failed.
    let interrupted = matches!(reason.as_str(), "rate-limit" | "timeout" | "aborted-early");
    let (status, reason) = if result.success {
        (StageStatus::Complete, None)
    } else if result.files_count > 0 || interrupted {
        (StageStatus::Partial, Some(reason))
    } else {
        (StageStatus::Failed, Some(reason))
    };
    StageResult {
        stage: content_type.to_string(),
        status: status.clone(),
        files_downloaded: result.files_count,
        skipped_count: result.skipped_count,
        partial_reason: reason,
        output_folder: output_folder.to_string_lossy().to_string(),
        resume_recommended: status == StageStatus::Partial,
    }
}

fn run_single_stage(
    app: &AppHandle,
    gallery_bin: &Path,
    yt_bin: Option<&Path>,
    url: &str,
    output_dir: &str,
    cookie_path: Option<&str>,
    browser_cookie_arg: Option<&str>,
    content_type: &str,
    reg: &DownloadRegistration,
    platform_name: &str,
    base_count: u32,
    stage_index: u32,
    stage_total: u32,
    skip_replies: Option<bool>,
    early_exit_threshold: Option<u32>,
) -> Result<DownloadResult, String> {
    if reg.is_cancelled() {
        return Ok(DownloadResult::new(
            false,
            "Download cancelled".to_string(),
            0,
            true,
        ));
    }

    let username = extract_username_generic(url).unwrap_or_else(|| "unknown_user".to_string());
    let media_folder = stage_media_folder(content_type);

    let final_dest = nami_stage_dir(
        Path::new(output_dir),
        platform_name,
        &username,
        media_folder,
    );

    fs::create_dir_all(&final_dest).map_err(|e| {
        format!(
            "Failed to create output folder {}: {}",
            final_dest.display(),
            e
        )
    })?;

    let media_type_name = match content_type {
        "photos" => "Photos",
        "videos" => "Videos",
        "stories" => "Stories",
        "highlights" => "Highlights",
        _ => "Media",
    };

    // Primary execution via gallery-dl
    let gdl_opts = GalleryDlArgsOptions {
        dest_dir: &final_dest,
        content_type,
        platform: platform_name,
        clean_url: url,
        username: &username,
        cookie_path,
        browser_cookie_arg,
        custom_ua: None,
        proxy: None,
        skip_replies,
        abort_after_duplicates: early_exit_threshold,
    };
    let gdl_args = build_gallery_dl_args(&gdl_opts);

    let target_context = Some((
        final_dest.clone(),
        platform_name.to_string(),
        username.clone(),
        url.to_string(),
    ));

    let mut gdl_result = run_process_stream(
        app,
        gallery_bin,
        &gdl_args,
        reg,
        base_count,
        media_type_name,
        stage_index,
        stage_total,
        target_context.clone(),
    )?;

    sync_cross_engine_archives(&final_dest);

    // One stage-level retry: if gallery-dl failed or ended partial with
    // a transient-looking error, run the stage once more inside the
    // same pull instead of ending it. The download archive makes the
    // retry continue from the same place (already-downloaded files are
    // skipped), and counts merge across both attempts.
    if should_retry_stage(&gdl_result, 1) && !reg.is_cancelled() {
        let _ = app.emit(
            &format!("download_{}", reg.id),
            DownloadProgress {
                message: format!(
                    "The {} stage stopped early (temporary error) — retrying this stage once to finish the profile...",
                    media_type_name
                ),
                files_downloaded: base_count,
                stage: Some(media_type_name.to_string()),
                stage_index: Some(stage_index),
                stage_total: Some(stage_total),
            posts_checked: None,
            skipped_count: 0,
            failed_count: 0,
            },
        );
        let retry_result = run_process_stream(
            app,
            gallery_bin,
            &gdl_args,
            reg,
            base_count,
            media_type_name,
            stage_index,
            stage_total,
            target_context.clone(),
        )?;
        sync_cross_engine_archives(&final_dest);
        let mut merged = retry_result;
        merged.files_count += gdl_result.files_count;
        merged.skipped_count = match (gdl_result.skipped_count, merged.skipped_count) {
            (Some(a), Some(b)) => Some(a + b),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };
        if merged.partial_reason.is_none() {
            merged.partial_reason = gdl_result.partial_reason.clone();
        }
        gdl_result = merged;
    }

    // Dual-Engine Fallback for Videos — non-TikTok platforms only.
    // Run yt-dlp whenever gallery-dl did not fully succeed — not only when it
    // produced exactly zero files. The old `files_count == 0` condition let a
    // partial gallery-dl run (e.g. a handful of videos out of a whole profile)
    // suppress the fallback and report success (issue #247). The download
    // archives are cross-synced above and yt-dlp runs with --no-overwrites,
    // so files gallery-dl already fetched are not downloaded again.
    // TikTok never takes this path (see uses_yt_dlp_fallback): its yt-dlp
    // stage is broken against TikTok (TLS death, HTTP 403s) and produced
    // cross-engine duplicates; gallery-dl owns TikTok end-to-end.
    if uses_yt_dlp_fallback(platform_name, content_type)
        && !gdl_result.success
        && !reg.is_cancelled()
    {
        if let Some(yt_executable) = yt_bin {
            let _ = app.emit(
                &format!("download_{}", reg.id),
                DownloadProgress {
                    message: "Switching to secondary video engine (yt-dlp)...".to_string(),
                    files_downloaded: base_count,
                    stage: Some(media_type_name.to_string()),
                    stage_index: Some(stage_index),
                    stage_total: Some(stage_total),
                    posts_checked: None,
                    skipped_count: 0,
                    failed_count: 0,
                },
            );

            let yt_opts = YtDlpArgsOptions {
                dest_dir: &final_dest,
                platform: platform_name,
                clean_url: url,
                cookie_path,
                browser_cookie_arg,
                proxy: None,
                skip_replies,
                break_on_existing: early_exit_threshold.map(|t| t > 0),
            };
            let yt_args = build_yt_dlp_args(&yt_opts);

            let yt_result = run_process_stream(
                app,
                yt_executable,
                &yt_args,
                reg,
                base_count,
                media_type_name,
                stage_index,
                stage_total,
                target_context,
            )?;
            sync_cross_engine_archives(&final_dest);
            // Merge both engines' counts: the stage result must reflect every
            // file on disk, not only the fallback engine's share.
            let mut merged = yt_result;
            if gdl_result.files_count > 0 {
                if !merged.success {
                    merged.message = format!(
                        "{} (note: gallery-dl had already delivered {} files before the fallback ran)",
                        merged.message, gdl_result.files_count
                    );
                }
                merged.files_count += gdl_result.files_count;
            }
            merged.skipped_count = match (gdl_result.skipped_count, merged.skipped_count) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) => Some(a),
                (None, b) => b,
            };
            if merged.partial_reason.is_none() {
                merged.partial_reason = gdl_result.partial_reason.clone();
            }
            merged.stages = vec![stage_result_from_process(
                content_type,
                &merged,
                &final_dest,
            )];
            return Ok(merged);
        }
    }

    let mut result = gdl_result;
    result.stages = vec![stage_result_from_process(
        content_type,
        &result,
        &final_dest,
    )];
    Ok(result)
}

fn run_process_stream(
    app: &AppHandle,
    executable: &Path,
    args: &[String],
    reg: &DownloadRegistration,
    base_count: u32,
    stage_label: &str,
    stage_index: u32,
    stage_total: u32,
    target_context: Option<(PathBuf, String, String, String)>,
) -> Result<DownloadResult, String> {
    let mut cmd = Command::new(executable);
    cmd.args(args);
    // Force UTF-8 stdio on the Python engine child: on Windows the
    // default locale encoding kills gallery-dl with Errno 22
    // ("flushing sys.stdout") when a title carries emoji/special
    // characters — the death that ended the 2026-12-09 TikTok pull.
    super::args::apply_engine_env(&mut cmd);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start engine {}: {}", executable.display(), e))?;

    let pid = child.id();
    reg.set_pid(Some(pid));

    if reg.is_cancelled() {
        kill_process_tree(pid);
    }

    let stdout = child.stdout.take().ok_or("Failed to capture stdout")?;
    let stderr = child.stderr.take().ok_or("Failed to capture stderr")?;
    let files_downloaded = Arc::new(AtomicU32::new(0));
    let skipped_downloaded = Arc::new(AtomicU32::new(0));
    let failed_items = Arc::new(AtomicU32::new(0));
    let posts_checked = Arc::new(AtomicU32::new(0));
    let partial_signal: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let stdout_handle = {
        let app = app.clone();
        let download_id = reg.id.clone();
        let files_downloaded = files_downloaded.clone();
        let skipped_downloaded = skipped_downloaded.clone();
        let failed_items = failed_items.clone();
        let posts_checked = posts_checked.clone();
        let signal = partial_signal.clone();
        let stage_label = stage_label.to_string();
        let numeric_queue_id: Option<u64> = download_id
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .ok();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed_line = line.trim();
                if !trimmed_line.is_empty() {
                    crate::core::flight_recorder::record(trimmed_line);
                    if let Some(qid) = numeric_queue_id {
                        let should_emit = crate::core::download_log::push_line(qid, trimmed_line);
                        if should_emit {
                            let _ = tauri::Emitter::emit(
                                &app,
                                "download-log-update",
                                serde_json::json!({ "id": qid, "line": trimmed_line }),
                            );
                        }
                    }
                }

                if is_skip_line(&line) {
                    skipped_downloaded.fetch_add(1, Ordering::SeqCst);
                }
                if is_failed_item_line(&line) {
                    failed_items.fetch_add(1, Ordering::SeqCst);
                }
                if let Some(checked) = parse_posts_checked(&line) {
                    posts_checked.store(checked, Ordering::SeqCst);
                }
                if let Some(reason) = classify_partial_signal(&line) {
                    let mut slot = signal.lock().unwrap_or_else(|p| p.into_inner());
                    if slot.is_none() {
                        *slot = Some(reason.to_string());
                    }
                }

                // Round 7 live showing: the checking phase must be
                // visible while it happens — enumeration and archive
                // skips emit progress with real counts (throttled to
                // every 10 skips so a 1,277-photo re-check stays calm).
                let checked_now = parse_posts_checked(&line);
                let skipped_now = skipped_downloaded.load(Ordering::SeqCst);
                if checked_now.is_some() || (is_skip_line(&line) && skipped_now % 10 == 0) {
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        DownloadProgress {
                            message: if let Some(checked) = checked_now {
                                format!("Checking posts... {} checked", checked)
                            } else {
                                format!("Checking posts... {} already downloaded", skipped_now)
                            },
                            files_downloaded: base_count + files_downloaded.load(Ordering::SeqCst),
                            stage: Some(stage_label.clone()),
                            stage_index: Some(stage_index),
                            stage_total: Some(stage_total),
                            posts_checked: Some(posts_checked.load(Ordering::SeqCst)),
                            skipped_count: skipped_now,
                            failed_count: failed_items.load(Ordering::SeqCst),
                        },
                    );
                }

                if let Some(pos) = line.find("FILE_OK:") {
                    let raw_target = line[pos + "FILE_OK:".len()..].trim();
                    let count = files_downloaded.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Some((ref dest, ref plat, ref author, ref page_url)) = target_context {
                        let full_path = resolve_exec_output_path(raw_target, dest);
                        let file_name = full_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(raw_target);
                        let size = fs::metadata(&full_path).ok().map(|m| m.len());
                        let stem = Path::new(file_name)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(file_name);
                        let post_id = crate::commands::nami::ledger::extract_post_id(stem);
                        // file_path below is the path gallery-dl itself
                        // reported via --exec — recorded verbatim, never
                        // reconstructed from the title/ID.
                        let record = crate::commands::nami::ledger::NamiMediaRecord {
                            id: format!("{}_{}", plat.to_lowercase(), stem),
                            platform: plat.to_lowercase(),
                            post_id,
                            author: Some(author.clone()),
                            url: page_url.clone(),
                            file_path: full_path.to_string_lossy().to_string(),
                            file_size: size,
                            sha256: None,
                            downloaded_at: chrono::Utc::now().timestamp(),
                        };
                        let _ = crate::commands::nami::ledger::record_media(&record);
                    }
                    let cleaned_target = raw_target.trim().trim_matches('"').trim();
                    let short_name = Path::new(cleaned_target)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(cleaned_target);
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        DownloadProgress {
                            message: format!("Downloaded: {}", short_name),
                            files_downloaded: base_count + count,
                            stage: Some(stage_label.clone()),
                            stage_index: Some(stage_index),
                            stage_total: Some(stage_total),
                            posts_checked: Some(posts_checked.load(Ordering::SeqCst)),
                            skipped_count: skipped_downloaded.load(Ordering::SeqCst),
                            failed_count: failed_items.load(Ordering::SeqCst),
                        },
                    );
                } else if line.contains("[download]") && line.contains("Destination:") {
                    let count = files_downloaded.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Some(dest_pos) = line.find("Destination:") {
                        let raw_dest = line[dest_pos + "Destination:".len()..].trim();
                        let raw_dest = raw_dest.trim_matches('"');
                        let full_path = PathBuf::from(raw_dest);
                        let filename = full_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(raw_dest);
                        let size = fs::metadata(&full_path).ok().map(|m| m.len());
                        let stem = Path::new(filename)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(filename);
                        let post_id = crate::commands::nami::ledger::extract_post_id(stem);
                        if let Some((_, ref plat, ref author, ref page_url)) = target_context {
                            let record = crate::commands::nami::ledger::NamiMediaRecord {
                                id: format!("{}_{}", plat.to_lowercase(), stem),
                                platform: plat.to_lowercase(),
                                post_id,
                                author: Some(author.clone()),
                                url: page_url.clone(),
                                file_path: full_path.to_string_lossy().to_string(),
                                file_size: size,
                                sha256: None,
                                downloaded_at: chrono::Utc::now().timestamp(),
                            };
                            let _ = crate::commands::nami::ledger::record_media(&record);
                        }
                    }
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        DownloadProgress {
                            message: line.trim().to_string(),
                            files_downloaded: base_count + count,
                            stage: Some(stage_label.clone()),
                            stage_index: Some(stage_index),
                            stage_total: Some(stage_total),
                            posts_checked: Some(posts_checked.load(Ordering::SeqCst)),
                            skipped_count: skipped_downloaded.load(Ordering::SeqCst),
                            failed_count: failed_items.load(Ordering::SeqCst),
                        },
                    );
                }
            }
        })
    };

    let stderr_tail = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(30)));
    let stderr_handle = {
        let app = app.clone();
        let download_id = reg.id.clone();
        let files_downloaded = files_downloaded.clone();
        let skipped_downloaded = skipped_downloaded.clone();
        let failed_items = failed_items.clone();
        let posts_checked = posts_checked.clone();
        let signal = partial_signal.clone();
        let stderr_tail = stderr_tail.clone();
        let stage_label = stage_label.to_string();
        let numeric_queue_id: Option<u64> = download_id
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .ok();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                crate::core::flight_recorder::record(trimmed);
                if is_skip_line(trimmed) {
                    skipped_downloaded.fetch_add(1, Ordering::SeqCst);
                }
                if is_failed_item_line(trimmed) {
                    failed_items.fetch_add(1, Ordering::SeqCst);
                }
                if let Some(checked) = parse_posts_checked(trimmed) {
                    posts_checked.store(checked, Ordering::SeqCst);
                }
                if let Some(reason) = classify_partial_signal(trimmed) {
                    let mut slot = signal.lock().unwrap_or_else(|p| p.into_inner());
                    if slot.is_none() {
                        *slot = Some(reason.to_string());
                    }
                }
                if let Some(qid) = numeric_queue_id {
                    let should_emit = crate::core::download_log::push_line(qid, trimmed);
                    if should_emit {
                        let _ = tauri::Emitter::emit(
                            &app,
                            "download-log-update",
                            serde_json::json!({ "id": qid, "line": trimmed }),
                        );
                    }
                }
                {
                    let mut tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
                    if tail.len() >= 30 {
                        tail.pop_front();
                    }
                    tail.push_back(line.clone());
                }

                let lower = trimmed.to_lowercase();
                if !lower.starts_with("[debug]") && !lower.contains("sleeping") {
                    let count = files_downloaded.load(Ordering::SeqCst);
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        DownloadProgress {
                            message: trimmed.to_string(),
                            files_downloaded: base_count + count,
                            stage: Some(stage_label.clone()),
                            stage_index: Some(stage_index),
                            stage_total: Some(stage_total),
                            posts_checked: Some(posts_checked.load(Ordering::SeqCst)),
                            skipped_count: skipped_downloaded.load(Ordering::SeqCst),
                            failed_count: failed_items.load(Ordering::SeqCst),
                        },
                    );
                }
            }
        })
    };

    let status = child
        .wait()
        .map_err(|e| format!("Engine process failed: {}", e))?;

    reg.set_pid(None);
    let _ = stdout_handle.join();
    let _ = stderr_handle.join();

    let final_count = files_downloaded.load(Ordering::SeqCst);
    let skipped = skipped_downloaded.load(Ordering::SeqCst);
    let skipped_count = if skipped > 0 { Some(skipped) } else { None };
    let signal = partial_signal
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();

    if reg.is_cancelled() {
        let mut r = DownloadResult::new(false, "Download cancelled".to_string(), final_count, true);
        r.skipped_count = skipped_count;
        return Ok(r);
    }

    // Round 7 verdict: gallery-dl's exit code is a bitwise OR of error
    // classes (4 = extraction/http error) — the old code read exit 4 as
    // "already up to date", so a stage where every item failed reported
    // Complete. Complete now requires a clean exit AND zero failed
    // items AND no interruption signal.
    let failed = failed_items.load(Ordering::SeqCst);
    let verdict = classify_engine_result(status.success(), failed, signal.as_deref(), final_count);
    let err_tail_text = || {
        let err_tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
        summarize_engine_error(&err_tail.iter().cloned().collect::<Vec<_>>())
    };

    match verdict {
        EngineVerdict::Complete => {
            let mut r = DownloadResult::new(
                true,
                if final_count == 0 {
                    "Already up to date (no new files)".to_string()
                } else {
                    format!("Successfully downloaded {} files", final_count)
                },
                final_count,
                false,
            );
            r.skipped_count = skipped_count;
            Ok(r)
        }
        EngineVerdict::Partial => {
            let err_msg = err_tail_text();
            let cause = if signal.as_deref() == Some("aborted-early") {
                "the engine stopped early (already-archived items triggered an early abort); the rest of the profile was not reached".to_string()
            } else if failed > 0 {
                format!("{} item(s) failed to download", failed)
            } else {
                "the engine exited with an error".to_string()
            };
            let mut r = DownloadResult::new(
                false,
                if !err_msg.is_empty() {
                    format!(
                        "Downloaded {} files, but {}. Last output:\n{}",
                        final_count, cause, err_msg
                    )
                } else {
                    format!("Downloaded {} files, but {}", final_count, cause)
                },
                final_count,
                false,
            );
            r.partial = true;
            r.partial_reason = Some(signal.unwrap_or_else(|| "engine-error".to_string()));
            r.skipped_count = skipped_count;
            Ok(r)
        }
        EngineVerdict::Failed => {
            let err_msg = err_tail_text();
            let mut r = DownloadResult::new(
                false,
                if !err_msg.is_empty() {
                    err_msg
                } else if failed > 0 {
                    format!(
                        "{} item(s) failed to download; no new files arrived",
                        failed
                    )
                } else {
                    "Download engine exited with error".to_string()
                },
                final_count,
                false,
            );
            r.partial_reason = Some(signal.unwrap_or_else(|| "engine-error".to_string()));
            r.skipped_count = skipped_count;
            Ok(r)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nami_stage_dir_single_nami_for_default_and_custom_bases() {
        // Default base is the plain Downloads folder.
        let default_base = PathBuf::from("/home/user/Downloads");
        let p = nami_stage_dir(&default_base, "TikTok", "creator", "videos");
        assert_eq!(
            p,
            PathBuf::from("/home/user/Downloads/Nami/TikTok/creator/videos")
        );
        assert_eq!(
            p.components().filter(|c| c.as_os_str() == "Nami").count(),
            1,
            "structure must contain exactly one Nami component"
        );

        // Custom base: same single-Nami shape under it.
        let custom_base = PathBuf::from("/data/media");
        let p2 = nami_stage_dir(&custom_base, "Instagram", "some.user", "photos");
        assert_eq!(
            p2,
            PathBuf::from("/data/media/Nami/Instagram/some.user/photos")
        );
    }

    #[test]
    fn test_resolve_exec_output_path_strips_quotes() {
        let dest = PathBuf::from("/dl/Nami/TikTok/creator/photos");
        // Quoted absolute path (the corruption source — on Windows it
        // arrives as "C:\...photos\a.jpg"): the quotes must be stripped so
        // the path stays absolute instead of being joined onto the stage
        // folder, which produced `...photos\"C:\...photos\a.jpg`.
        let quoted = resolve_exec_output_path("\"/dl/Nami/TikTok/creator/photos/a.jpg\"", &dest);
        assert_eq!(
            quoted,
            PathBuf::from("/dl/Nami/TikTok/creator/photos/a.jpg")
        );
        #[cfg(windows)]
        {
            let win =
                resolve_exec_output_path("\"C:\\dl\\Nami\\TikTok\\creator\\photos\\a.jpg\"", &dest);
            assert_eq!(
                win,
                PathBuf::from("C:\\dl\\Nami\\TikTok\\creator\\photos\\a.jpg")
            );
        }
        // Plain absolute path passes through.
        let abs = resolve_exec_output_path("/dl/Nami/TikTok/creator/photos/a.jpg", &dest);
        assert_eq!(abs, PathBuf::from("/dl/Nami/TikTok/creator/photos/a.jpg"));
        // Relative path resolves against the stage folder.
        let rel = resolve_exec_output_path("a.jpg", &dest);
        assert_eq!(rel, dest.join("a.jpg"));
    }

    #[test]
    fn test_partial_signal_classification() {
        assert_eq!(
            classify_partial_signal("HTTP Error 429: Too Many Requests"),
            Some("rate-limit")
        );
        assert_eq!(
            classify_partial_signal("Connection timed out, retrying"),
            Some("timeout")
        );
        assert_eq!(
            classify_partial_signal("[download] Encountered a file that is already recorded in the archive, stopping due to --break-on-existing"),
            Some("aborted-early")
        );
        assert_eq!(classify_partial_signal("Downloaded: a.jpg"), None);
        assert!(is_skip_line("[download] a.mp4 has already been downloaded"));
        assert!(!is_skip_line("[download] Destination: a.mp4"));
    }

    #[test]
    fn test_stdout_flush_noise_is_non_fatal() {
        // The exact lines from the 2026-12-09 TikTok log.
        let err_line =
            "[tiktok][error] Unable to download data:  OSError: [Errno 22] Invalid argument";
        let flush_line = "Exception ignored while flushing sys.stdout:";
        assert!(is_stdout_flush_noise(err_line));
        assert!(is_stdout_flush_noise(flush_line));
        assert!(is_stdout_flush_noise(
            "OSError: [Errno 22] Invalid argument"
        ));
        assert!(!is_stdout_flush_noise(
            "[tiktok][error] HTTP Error 403: Forbidden"
        ));
        // Flush noise is never an interruption/partial signal.
        assert_eq!(classify_partial_signal(err_line), None);
        assert_eq!(classify_partial_signal(flush_line), None);
        // And it is stripped from error summaries; when it is ALL the
        // output, the summary names the console failure in plain words.
        let only_noise = summarize_engine_error(&[
            err_line.to_string(),
            flush_line.to_string(),
            "OSError: [Errno 22] Invalid argument".to_string(),
        ]);
        assert!(only_noise.contains("console output error"));
        assert!(!only_noise.contains("flushing sys.stdout"));
        let mixed = summarize_engine_error(&[
            flush_line.to_string(),
            "HTTP Error 403: Forbidden".to_string(),
        ]);
        assert_eq!(mixed, "HTTP Error 403: Forbidden");
    }

    #[test]
    fn test_tiktok_pull_plan_has_no_yt_dlp_stage() {
        // TikTok: gallery-dl owns the pull end-to-end — no yt-dlp stage
        // in the plan, for videos or anything else.
        assert_eq!(
            plan_stage_engines("TikTok", "videos"),
            vec![StageEngine::GalleryDl]
        );
        assert_eq!(
            plan_stage_engines("tiktok", "videos"),
            vec![StageEngine::GalleryDl]
        );
        assert!(!uses_yt_dlp_fallback("TikTok", "videos"));
        assert!(!uses_yt_dlp_fallback("TikTok", "photos"));
        // Other platforms keep the existing fallback behaviour.
        assert_eq!(
            plan_stage_engines("Instagram", "videos"),
            vec![StageEngine::GalleryDl, StageEngine::YtDlpFallback]
        );
        assert!(uses_yt_dlp_fallback("Instagram", "videos"));
        assert!(!uses_yt_dlp_fallback("Instagram", "photos"));
    }

    #[test]
    fn test_stage_retry_for_transient_deaths_including_partial() {
        // The proven death shape: stage failed, zero new files, the
        // Errno 22 flush error as the message.
        let mut dead = DownloadResult::new(
            false,
            "[tiktok][error] Unable to download data: OSError: [Errno 22] Invalid argument\nException ignored while flushing sys.stdout:".to_string(),
            0,
            false,
        );
        dead.partial_reason = Some("engine-error".to_string());
        assert!(should_retry_stage(&dead, 1));
        // Only ONE retry.
        assert!(!should_retry_stage(&dead, 2));
        // Round 7: a partial stage (delivered some, then died) is also
        // retried once inside the same run — the archive continues it,
        // so one click finishes the profile.
        let mut partial = dead.clone();
        partial.files_count = 3;
        assert!(should_retry_stage(&partial, 1));
        assert!(!should_retry_stage(&partial, 2));
        // Successes and cancellations are never retried.
        let ok = DownloadResult::new(true, "ok".to_string(), 0, false);
        assert!(!should_retry_stage(&ok, 1));
        let cancelled = DownloadResult::new(false, "Download cancelled".to_string(), 0, true);
        assert!(!should_retry_stage(&cancelled, 1));
        // A rate-limit verdict is not retried immediately.
        let mut limited = DownloadResult::new(false, "HTTP 429".to_string(), 0, false);
        limited.partial_reason = Some("rate-limit".to_string());
        assert!(!should_retry_stage(&limited, 1));
    }

    #[test]
    fn test_engine_verdict_exit4_is_never_up_to_date() {
        // The 2026-12-10 TikTok shape: gallery-dl exits 4 (per-item
        // failures), zero new videos. Old code read 4 as success.
        assert_eq!(
            classify_engine_result(false, 177, Some("http-403"), 0),
            EngineVerdict::Failed
        );
        // Clean exit but failed items seen in output: partial/failed,
        // never Complete.
        assert_eq!(
            classify_engine_result(true, 5, Some("engine-error"), 10),
            EngineVerdict::Partial
        );
        assert_eq!(
            classify_engine_result(true, 5, Some("engine-error"), 0),
            EngineVerdict::Failed
        );
        // Truly clean: complete (including the already-up-to-date case).
        assert_eq!(
            classify_engine_result(true, 0, None, 0),
            EngineVerdict::Complete
        );
        assert_eq!(
            classify_engine_result(true, 0, None, 42),
            EngineVerdict::Complete
        );
        // Nonzero exit, no failed lines counted: still not complete.
        assert_eq!(
            classify_engine_result(false, 0, None, 3),
            EngineVerdict::Partial
        );
    }

    #[test]
    fn test_failed_item_and_skip_and_checked_lines() {
        assert!(is_failed_item_line(
            "[tiktok][error] https://www.tiktok.com/@x/video/1: Failed to download"
        ));
        assert!(is_failed_item_line(
            "ERROR: Unable to download webpage: HTTP Error 403"
        ));
        assert!(!is_failed_item_line(
            "[tiktok][error] Unable to download data: OSError: [Errno 22] Invalid argument"
        ));
        assert!(!is_failed_item_line("[tiktok][info] retrieving page 3"));
        // gallery-dl archive skips + enumeration counts (live showing).
        assert!(is_skip_line("# D:\\Nami\\TikTok\\x\\videos\\123.mp4"));
        assert_eq!(
            parse_posts_checked(
                "[tiktok][info] https://www.tiktok.com/@x: retrieving creator/item_list page 30 (396 items)"
            ),
            Some(396)
        );
        assert_eq!(parse_posts_checked("[tiktok][info] done"), None);
        assert_eq!(
            classify_partial_signal("HTTP Error 403: Forbidden"),
            Some("http-403")
        );
    }

    #[test]
    fn test_incomplete_message_names_stage_and_cause() {
        // The card text itself must say which stage stopped and why —
        // no log-diving. Built exactly the way the workflow builds it.
        let line = stage_failure_line(
            "videos",
            "[tiktok][error] Unable to download data: OSError: [Errno 22] Invalid argument",
            Some("engine-error"),
        );
        assert!(line.starts_with("Videos stage stopped: "), "got: {line}");
        assert!(line.contains("console output error"), "got: {line}");

        let msg = incomplete_result_message(3, &[line]);
        assert!(msg.contains("3 files downloaded"), "got: {msg}");
        assert!(msg.contains("Videos stage stopped: "), "got: {msg}");
        assert!(msg.contains("console output error"), "got: {msg}");

        // Other causes read plainly too.
        assert_eq!(
            stage_failure_line("videos", "HTTP Error 403: Forbidden", Some("engine-error")),
            "Videos stage stopped: the site refused the request (HTTP 403 Forbidden)"
        );
        assert_eq!(
            stage_failure_line("photos", "boom", Some("rate-limit")),
            "Photos stage stopped: the site rate-limited the app"
        );
        assert_eq!(
            stage_failure_line(
                "videos",
                "curl: (35) TLS connect error",
                Some("engine-error")
            ),
            "Videos stage stopped: the secure connection failed (TLS error)"
        );
    }

    #[test]
    fn test_stage_result_partial_classification() {
        let folder = PathBuf::from("/dl/Nami/TikTok/creator/videos");
        let mut r = DownloadResult::new(false, "boom".to_string(), 3, false);
        r.partial_reason = Some("rate-limit".to_string());
        let s = stage_result_from_process("videos", &r, &folder);
        assert_eq!(s.status, StageStatus::Partial);
        assert!(s.resume_recommended);
        assert_eq!(s.partial_reason.as_deref(), Some("rate-limit"));
        assert_eq!(s.output_folder, folder.to_string_lossy().to_string());

        let failed = DownloadResult::new(false, "boom".to_string(), 0, false);
        let s2 = stage_result_from_process("videos", &failed, &folder);
        assert_eq!(s2.status, StageStatus::Failed);
        assert!(!s2.resume_recommended);

        let ok = DownloadResult::new(true, "ok".to_string(), 5, false);
        let s3 = stage_result_from_process("videos", &ok, &folder);
        assert_eq!(s3.status, StageStatus::Complete);
    }
}
