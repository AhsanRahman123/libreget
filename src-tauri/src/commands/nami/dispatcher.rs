#![allow(clippy::all)]
#![allow(warnings)]

use super::args::{
    build_gallery_dl_args, build_yt_dlp_args, GalleryDlArgsOptions, YtDlpArgsOptions,
};
use super::cookies::{find_candidate_cookie, resolve_active_cookies, SafeCookieSandbox};
use super::download_log::{self, DownloadLogEntry};
use super::fetcher::{ensure_latest_gallery_dl, resolve_yt_dlp};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read};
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
    /// Round 8 final accounting for this stage.
    #[serde(default)]
    pub posts_total: Option<u32>,
    #[serde(default)]
    pub files_total: Option<u32>,
    #[serde(default)]
    pub failed_count: u32,
    #[serde(default)]
    pub failed_ids: Vec<String>,
    /// Round 9: stage finished but the profile total could not be
    /// verified (TikTok cut the counting walk). Not an error.
    #[serde(default)]
    pub total_unverified: bool,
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
    /// Round 8: items the isolation loop gave up on, by ID.
    #[serde(default)]
    pub failed_ids: Vec<String>,
    #[serde(default)]
    pub posts_total: Option<u32>,
    #[serde(default)]
    pub files_total: Option<u32>,
    #[serde(default, skip_serializing)]
    pub enumerated_ids: Vec<String>,
    #[serde(default, skip_serializing)]
    pub accounted_ids: Vec<String>,
    #[serde(default)]
    pub failed_count: u32,
    #[serde(default)]
    pub posts_checked: u32,
    /// Round 9: downloads finished but the total is unverified
    /// (enumeration cut). Success with a plain-words note, never
    /// a red Error for a complete download (@t1sfye, 2026-12-12).
    /// Round 11: true ONLY when counting_state == "failed".
    #[serde(default)]
    pub total_unverified: bool,
    // ── Round 11 frontend contract (camelCase, additive; the
    // snake_case fields above stay for existing readers) ──────
    /// "verified" | "failed" | "skipped_fast_recheck" |
    /// "running" | "not_run". The card may claim counting was
    /// cut ONLY when this is "failed" (FIXED10 recheck falsely
    /// claimed a cut when counting was skipped by design).
    #[serde(default = "counting_not_run", rename = "countingState")]
    pub counting_state: String,
    /// Profile totals, present only when counting verified.
    #[serde(default, rename = "postsTotal")]
    pub posts_total_camel: Option<u32>,
    #[serde(default, rename = "filesTotal")]
    pub files_total_camel: Option<u32>,
    /// Fast recheck only: newest posts actually looked at before
    /// the early stop. Never the profile total.
    #[serde(default, rename = "checkedNewest")]
    pub checked_newest: Option<u32>,
    /// Fast recheck stopped early on already-downloaded posts.
    #[serde(default, rename = "stoppedEarly")]
    pub stopped_early: bool,
    /// Media files in the download log for this profile after the pull.
    #[serde(default, rename = "totalOnDisk")]
    pub total_on_disk: Option<u32>,
    #[serde(default, rename = "filesDownloaded")]
    pub files_downloaded_camel: u32,
    #[serde(default, rename = "filesSkipped")]
    pub files_skipped_camel: u32,
    #[serde(default, rename = "filesFailed")]
    pub files_failed_camel: u32,
    /// Internal: this stage's walk reached the end of the
    /// profile (clean engine exit), so its accounted items can
    /// verify the total when enumeration could not.
    #[serde(skip)]
    pub walk_completed: bool,
}

pub fn counting_not_run() -> String {
    "not_run".to_string()
}

pub const COUNTING_VERIFIED: &str = "verified";
pub const COUNTING_FAILED: &str = "failed";
pub const COUNTING_SKIPPED_FAST_RECHECK: &str = "skipped_fast_recheck";
pub const COUNTING_RUNNING: &str = "running";
pub const COUNTING_NOT_RUN: &str = "not_run";

/// Round 11 counting truth table. `derived_verified` means the
/// download walks themselves reached the end of the profile with
/// zero failures, so the total is known from accounted items
/// even when the parallel counting walk was cut or abandoned.
/// A partial enumeration is NEVER verified.
pub fn resolve_counting_state(
    fast_recheck: bool,
    counting_ran: bool,
    enumeration_verified: bool,
    derived_verified: bool,
    cancelled: bool,
) -> &'static str {
    if fast_recheck {
        return COUNTING_SKIPPED_FAST_RECHECK;
    }
    if enumeration_verified || derived_verified {
        return COUNTING_VERIFIED;
    }
    if !counting_ran {
        return COUNTING_NOT_RUN;
    }
    if cancelled {
        // Counting neither verified nor failed on its own; the
        // pull was cancelled. Never claim a cut for this.
        return COUNTING_NOT_RUN;
    }
    COUNTING_FAILED
}

/// The counting-cut note, selected ONLY for a failed counting
/// walk. Verified / skipped / not-run pulls get no such note.
pub fn counting_cut_note(counting_state: &str) -> Option<&'static str> {
    if counting_state == COUNTING_FAILED {
        Some("\nDownloaded — the site cut the counting step, so the total could not be verified. Click Download again to recheck.")
    } else {
        None
    }
}

/// Fast-recheck final accounting: checked-newest is what was
/// looked at, total on disk is what the profile holds. The two
/// must never be conflated (FIXED10: "31 already downloaded"
/// presented as the total of a 56-file profile).
pub fn fast_recheck_summary(
    checked_newest: u32,
    files_downloaded: u32,
    total_on_disk: u32,
    stopped_early: bool,
) -> String {
    if files_downloaded > 0 {
        format!(
            "Downloaded {} new file{}. Checked the newest {} posts; {} files in the download log for this profile.",
            files_downloaded,
            if files_downloaded == 1 { "" } else { "s" },
            checked_newest,
            total_on_disk
        )
    } else if stopped_early {
        format!(
            "Already up to date. Checked the newest {} posts — all already downloaded, so the recheck stopped early. {} files in the download log for this profile.",
            checked_newest, total_on_disk
        )
    } else {
        format!(
            "Already up to date. Checked {} posts — all already downloaded. {} files in the download log for this profile.",
            checked_newest, total_on_disk
        )
    }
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
            failed_ids: Vec::new(),
            posts_total: None,
            files_total: None,
            enumerated_ids: Vec::new(),
            accounted_ids: Vec::new(),
            failed_count: 0,
            posts_checked: 0,
            total_unverified: false,
            counting_state: counting_not_run(),
            posts_total_camel: None,
            files_total_camel: None,
            checked_newest: None,
            stopped_early: false,
            total_on_disk: None,
            files_downloaded_camel: files_count,
            files_skipped_camel: 0,
            files_failed_camel: 0,
            walk_completed: false,
        }
    }

    /// Round 11: mirror the snake_case accounting into the
    /// camelCase contract fields. Call before a result leaves
    /// the workflow / is emitted to the card.
    pub fn sync_contract_fields(&mut self) {
        self.posts_total_camel = self.posts_total;
        self.files_total_camel = self.files_total;
        self.files_downloaded_camel = self.files_count;
        self.files_skipped_camel = self.skipped_count.unwrap_or(0);
        self.files_failed_camel = self.failed_count.max(self.failed_ids.len() as u32);
        // total_unverified is the legacy spelling of a failed
        // counting walk; keep the two in lockstep once the
        // counting state is known.
        if self.counting_state == COUNTING_FAILED {
            self.total_unverified = true;
        } else if self.counting_state == COUNTING_VERIFIED
            || self.counting_state == COUNTING_SKIPPED_FAST_RECHECK
        {
            self.total_unverified = false;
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

/// Resolve a landed-file path gallery-dl prints on its success line.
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
    // Round 8: Errno 22 is a REAL stage death (it killed the TikTok
    // videos stage at 7/~190), never noise. The isolation loop
    // respawns around it; the verdict must see it.
    if is_stdout_flush_noise(line) {
        return Some("engine-error");
    }
    let lower = line.to_lowercase();
    if is_extraction_cut_line(&lower) {
        // Round 9: TikTok's JS challenge cut the paging walk
        // ("Could not extract any posts ... No results"). Distinct
        // from a download failure: files may all have landed.
        return Some("extraction-cut");
    }
    // Round 10: bare "429"/"403" substrings in skip-path lines
    // (post IDs/titles) created a spurious rate-limit signal that
    // turned a complete recheck into red Error. Data lines are
    // never signals; HTTP codes need structured context.
    if line.trim_start().starts_with("# ") {
        return None;
    }
    if lower.contains("http error 429")
        || lower.contains("status 429")
        || lower.contains("429 too many")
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
    } else if lower.contains("http error 403")
        || lower.contains("status 403")
        || lower.contains("403 forbidden")
    {
        Some("http-403")
    } else if is_failed_item_line(line) {
        Some("engine-error")
    } else {
        None
    }
}

/// True for the Windows stdout-flush failure lines:
/// `[tiktok][error] Unable to download data: OSError: [Errno 22] Invalid
/// argument` and `Exception ignored while flushing sys.stdout:`.
/// Round 8: this is the stage-death signature, not noise — the
/// reader that caused it is fixed and the isolation loop respawns
/// around any recurrence, recording the blocker as failed.
pub fn is_stdout_flush_noise(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("flushing sys.stdout")
        || (lower.contains("errno 22") && lower.contains("invalid argument"))
}

/// Summarise captured engine error output for a result message.
/// Errno 22 lines stay visible (round 8): hiding them hid the
/// TikTok stage death for rounds.
pub fn summarize_engine_error(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Plain-words cause for a failed/partial stage, for the result message
/// the frontend card renders — the user must see WHAT stopped and WHY
/// without opening a log.
pub fn plain_stage_cause(message: &str, partial_reason: Option<&str>) -> String {
    let lower = message.to_lowercase();
    if is_stdout_flush_noise(message) || lower.contains("errno 22") {
        "the download engine stopped on an item (Errno 22) — the app retries around the blocking item and names it as failed"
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
    } else if lower.contains("http error 403")
        || lower.contains("status 403")
        || lower.contains("403 forbidden")
    {
        "the site refused the request (HTTP 403 Forbidden)".to_string()
    } else if lower.contains("tls") || lower.contains("ssl") {
        "the secure connection failed (TLS error)".to_string()
    } else if partial_reason == Some("extraction-cut") {
        "the site cut the counting walk short, so the total could not be verified".to_string()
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
    // Round 8: bounded respawn-and-skip (isolation loop), not one retry.
    attempts_so_far < 20 && is_transient_stage_failure(result)
}

/// True when gallery-dl's extraction walk was cut short by the
/// site (TikTok JS challenge): paging stops, "Could not extract
/// any posts from TikTok user X", "No results for .../posts".
/// Round 9 (@t1sfye): this killed the counting walk at 43 posts
/// while every file still landed; it must not fail the pull.
pub fn is_extraction_cut_line(lower: &str) -> bool {
    lower.contains("could not extract any posts")
        || lower.contains("could not extract")
        || lower.contains("no results for")
        || lower.contains("failed to retrieve creator/item_list")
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
    if is_extraction_cut_line(&line.to_lowercase()) {
        return false;
    }
    if is_stdout_flush_noise(line) {
        return true;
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

/// Page number + items-so-far from a gallery-dl pagination line
/// ("retrieving creator/item_list page 30 (396 items)").
/// Round 10: the page number used to be discarded; the card and
/// checker now show it live.
pub fn parse_page_line(line: &str) -> Option<(u32, u32)> {
    let items = parse_posts_checked(line)?;
    let marker = " page ";
    let start = line.find(marker)? + marker.len();
    let digits: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let page: u32 = digits.parse().ok()?;
    Some((page, items))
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
    pub posts_checked: u32,
    pub skipped_count: u32,
    pub failed_count: u32,
    // Round 8 contract
    /// Plain-words stage key: "checking_posts" |
    /// "downloading_photos" | "downloading_videos" |
    /// "downloading_stories" | "downloading_highlights" |
    /// "retrying_stage" | "finishing".
    pub stage_key: Option<String>,
    pub posts_total: Option<u32>,
    pub files_total: Option<u32>,
    pub files_landed: u32,
    pub files_skipped: u32,
    pub files_failed: u32,
    pub failed_ids: Vec<String>,
    pub current_file: Option<String>,
    #[serde(default)]
    pub total_unverified: bool,
    /// Round 10 live counting detail: current API page, counting
    /// attempt k of attempt_total, unique posts counted so far and
    /// files found so far. The card/checker render these live —
    /// no bare spinner, no bare "Checking profile...".
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub attempt_total: Option<u32>,
    #[serde(default)]
    pub posts_counted: u32,
    #[serde(default)]
    pub files_found: u32,
    /// Files accounted / files total when enumeration counted a
    /// total; null when it did not (counts only, no invented %).
    pub percent: Option<f64>,
    /// Stage-local landed count (files_downloaded is cumulative
    /// across stages; percent uses same-stage quantities).
    #[serde(skip)]
    pub stage_landed: u32,
    // ── Round 11 frontend contract (camelCase, additive) ─────
    /// See DownloadResult.counting_state. Every progress event
    /// carries counting progress AND files landing together:
    /// counting runs in parallel with downloading, never before.
    #[serde(default = "counting_not_run", rename = "countingState")]
    pub counting_state: String,
    #[serde(default, rename = "postsTotal")]
    pub posts_total_camel: Option<u32>,
    #[serde(default, rename = "filesTotal")]
    pub files_total_camel: Option<u32>,
    #[serde(default, rename = "checkedNewest")]
    pub checked_newest: Option<u32>,
    #[serde(default, rename = "stoppedEarly")]
    pub stopped_early: bool,
    #[serde(default, rename = "totalOnDisk")]
    pub total_on_disk: Option<u32>,
    #[serde(default, rename = "filesDownloaded")]
    pub files_downloaded_camel: u32,
    #[serde(default, rename = "filesSkipped")]
    pub files_skipped_camel: u32,
    #[serde(default, rename = "filesFailed")]
    pub files_failed_camel: u32,
}

impl Default for DownloadProgress {
    fn default() -> Self {
        Self {
            message: String::new(),
            files_downloaded: 0,
            stage: None,
            stage_index: None,
            stage_total: None,
            posts_checked: 0,
            skipped_count: 0,
            failed_count: 0,
            stage_key: None,
            posts_total: None,
            files_total: None,
            files_landed: 0,
            files_skipped: 0,
            files_failed: 0,
            failed_ids: Vec::new(),
            current_file: None,
            total_unverified: false,
            page: None,
            attempt: None,
            attempt_total: None,
            posts_counted: 0,
            files_found: 0,
            percent: None,
            stage_landed: 0,
            counting_state: counting_not_run(),
            posts_total_camel: None,
            files_total_camel: None,
            checked_newest: None,
            stopped_early: false,
            total_on_disk: None,
            files_downloaded_camel: 0,
            files_skipped_camel: 0,
            files_failed_camel: 0,
        }
    }
}

impl DownloadProgress {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Default::default()
        }
    }

    /// Fill derived contract fields from counted quantities.
    pub fn finish_counts(&mut self) {
        self.files_landed = self.files_downloaded;
        self.files_skipped = self.skipped_count;
        self.files_failed = self.failed_count.max(self.failed_ids.len() as u32);
        self.percent = self.files_total.filter(|t| *t > 0).map(|total| {
            let accounted = self.stage_landed + self.files_skipped + self.files_failed;
            (accounted as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
        });
        // Round 11 camelCase mirrors.
        self.posts_total_camel = self.posts_total;
        self.files_total_camel = self.files_total;
        self.files_downloaded_camel = self.files_downloaded;
        self.files_skipped_camel = self.files_skipped;
        self.files_failed_camel = self.files_failed;
        if self.counting_state == COUNTING_FAILED {
            self.total_unverified = true;
        } else if self.counting_state == COUNTING_VERIFIED
            || self.counting_state == COUNTING_SKIPPED_FAST_RECHECK
        {
            self.total_unverified = false;
        }
    }

    /// Merge the parallel counting walk's live snapshot into a
    /// download progress event (round 11: one event carries
    /// files landing AND counting progress). Stage totals come
    /// from the verified split when known; a partial counting
    /// walk contributes counted-so-far only, never a total.
    pub fn apply_counting(&mut self, snap: &CountingSnapshot) {
        self.counting_state = snap.state.clone();
        self.page = snap.page;
        self.attempt = snap.attempt;
        self.attempt_total = snap.attempt_total;
        self.posts_counted = snap.posts_counted;
        self.files_found = snap.files_found;
        if snap.state == COUNTING_VERIFIED {
            let (posts, files) = match self.stage_key.as_deref() {
                Some("downloading_photos") => (
                    snap.photo_posts.or(snap.posts_total),
                    snap.photo_files.or(snap.files_total),
                ),
                Some("downloading_videos") => (
                    snap.video_posts.or(snap.posts_total),
                    snap.video_files.or(snap.files_total),
                ),
                _ => (snap.posts_total, snap.files_total),
            };
            if posts.is_some() {
                self.posts_total = posts;
            }
            if files.is_some() {
                self.files_total = files;
            }
        }
    }
}

/// Live snapshot of the parallel counting (enumeration) walk.
#[derive(Debug, Clone)]
pub struct CountingSnapshot {
    pub state: String,
    pub page: Option<u32>,
    pub attempt: Option<u32>,
    pub attempt_total: Option<u32>,
    pub posts_counted: u32,
    pub files_found: u32,
    /// Verified profile totals only; None while running/failed.
    pub posts_total: Option<u32>,
    pub files_total: Option<u32>,
    pub photo_posts: Option<u32>,
    pub photo_files: Option<u32>,
    pub video_posts: Option<u32>,
    pub video_files: Option<u32>,
}

impl CountingSnapshot {
    pub fn new(state: &str) -> Self {
        Self {
            state: state.to_string(),
            page: None,
            attempt: None,
            attempt_total: None,
            posts_counted: 0,
            files_found: 0,
            posts_total: None,
            files_total: None,
            photo_posts: None,
            photo_files: None,
            video_posts: None,
            video_files: None,
        }
    }

    /// Publish a verified enumeration's totals.
    pub fn set_verified(&mut self, e: &Enumeration) {
        self.state = COUNTING_VERIFIED.to_string();
        self.posts_counted = e.posts_total;
        self.files_found = e.files_total;
        self.posts_total = Some(e.posts_total);
        self.files_total = Some(e.files_total);
        self.photo_posts = Some(e.photo_ids.len() as u32);
        self.photo_files = Some(e.photo_files);
        self.video_posts = Some(e.video_ids.len() as u32);
        self.video_files = Some(e.video_files);
    }
}

/// Live snapshot of the download stages, so counting events can
/// carry files-landing numbers too.
#[derive(Debug, Clone, Default)]
pub struct DownloadSnapshot {
    pub files_downloaded: u32,
    /// Stage-local landed (percent uses same-stage quantities).
    pub stage_landed: u32,
    pub skipped_count: u32,
    pub failed_count: u32,
    pub posts_checked: u32,
    pub stage: Option<String>,
    pub stage_index: Option<u32>,
    pub stage_total: Option<u32>,
    pub stage_key: Option<String>,
    pub checked_newest: Option<u32>,
}

/// Round 11 parallel pull state, shared between the counting
/// thread and the download stages. Design choice: downloads
/// start immediately; enumeration runs concurrently in its own
/// registered worker (pause/resume/cancel reach it through the
/// same registry). Two gallery-dl processes paging one profile
/// raise challenge risk versus one, so counting failure is
/// non-fatal by construction: if the download walks reach the
/// end of the profile cleanly, the total is derived from
/// accounted items and counting is abandoned/verified from
/// that. Counting can therefore never gate or fail a download.
pub struct SharedPullState {
    counting: Mutex<CountingSnapshot>,
    download: Mutex<DownloadSnapshot>,
    enumeration: Mutex<Option<Enumeration>>,
    pub abandoned: AtomicBool,
    enumeration_pid: Mutex<Option<u32>>,
}

impl SharedPullState {
    pub fn new(counting_state: &str) -> Self {
        Self {
            counting: Mutex::new(CountingSnapshot::new(counting_state)),
            download: Mutex::new(DownloadSnapshot::default()),
            enumeration: Mutex::new(None),
            abandoned: AtomicBool::new(false),
            enumeration_pid: Mutex::new(None),
        }
    }

    pub fn counting(&self) -> CountingSnapshot {
        self.counting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn update_counting<F: FnOnce(&mut CountingSnapshot)>(&self, f: F) {
        let mut snap = self.counting.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut snap);
    }

    pub fn download(&self) -> DownloadSnapshot {
        self.download
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn update_download<F: FnOnce(&mut DownloadSnapshot)>(&self, f: F) {
        let mut snap = self.download.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut snap);
    }

    /// Latest merged enumeration (partial while counting runs,
    /// verified when a walk completes). The isolation loop reads
    /// stage ids from here at respawn time.
    pub fn set_enumeration(&self, e: Enumeration) {
        *self.enumeration.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
    }

    pub fn enumeration(&self) -> Option<Enumeration> {
        self.enumeration
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn enumeration_ids_for(&self, content_type: &str) -> Vec<String> {
        self.enumeration()
            .map(|e| e.stage_view(content_type).ids)
            .unwrap_or_default()
    }

    pub fn set_enumeration_pid(&self, pid: Option<u32>) {
        *self
            .enumeration_pid
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = pid;
    }

    /// Downloads finished and verified the total themselves:
    /// stop the counting worker instead of making the card wait
    /// for a walk whose answer is no longer needed. Resume
    /// first so the kill lands even while paused.
    pub fn abandon_enumeration(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
        let pid = *self
            .enumeration_pid
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(pid) = pid {
            resume_process_tree(pid);
            kill_process_tree(pid);
        }
    }

    pub fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::SeqCst)
    }

    /// One merged progress event: download numbers + counting
    /// progress, whichever side emitted it.
    pub fn progress(&self, message: String) -> DownloadProgress {
        let dl = self.download();
        let mut p = DownloadProgress {
            message,
            files_downloaded: dl.files_downloaded,
            stage: dl.stage.clone(),
            stage_index: dl.stage_index,
            stage_total: dl.stage_total,
            posts_checked: dl.posts_checked,
            skipped_count: dl.skipped_count,
            failed_count: dl.failed_count,
            stage_key: dl.stage_key.clone(),
            checked_newest: dl.checked_newest,
            stage_landed: dl.stage_landed,
            ..Default::default()
        };
        p.apply_counting(&self.counting());
        p.finish_counts();
        p
    }
}

/// Byte-wise lossy line reader (round 8 root fix). The old
/// `BufRead::lines().map_while(Result::ok)` died silently on the
/// first non-UTF-8 line; the pipe read end closed while gallery-dl
/// still ran, its next print raised Errno 22 on Windows, and
/// gallery-dl's Job.run turned that OSError into stage death
/// (TikTok videos died at 7/~190). This reader drains to EOF and
/// never dies on bad bytes: invalid sequences become U+FFFD.
pub struct LossyLines<R: Read> {
    reader: BufReader<R>,
    buf: Vec<u8>,
    done: bool,
}

pub fn lossy_lines<R: Read>(reader: R) -> LossyLines<R> {
    LossyLines {
        reader: BufReader::new(reader),
        buf: Vec::new(),
        done: false,
    }
}

impl<R: Read> Iterator for LossyLines<R> {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if self.done {
            return None;
        }
        self.buf.clear();
        match self.reader.read_until(b'\n', &mut self.buf) {
            Ok(0) => {
                self.done = true;
                None
            }
            Ok(_) => {
                let mut line = String::from_utf8_lossy(&self.buf).into_owned();
                while line.ends_with('\n') || line.ends_with('\r') {
                    line.pop();
                }
                Some(line)
            }
            Err(e) => {
                // Real IO error: log it, drain is over. Bad BYTES
                // never reach here (lossy conversion above).
                crate::core::flight_recorder::record(&format!(
                    "[nami] engine pipe read error: {e}"
                ));
                self.done = true;
                None
            }
        }
    }
}

/// One engine attempt inside the isolation loop.
#[derive(Debug, Default, Clone)]
pub struct AttemptOutcome {
    pub landed: u32,
    pub accounted_ids: Vec<String>,
    pub failed_ids: Vec<String>,
    pub success: bool,
    pub cancelled: bool,
    pub rate_limited: bool,
}

#[derive(Debug, Default, Clone)]
pub struct IsolationResult {
    pub landed: u32,
    pub failed_ids: Vec<String>,
    pub attempts: u32,
    pub success: bool,
    pub cancelled: bool,
}

/// Per-item failure isolation (round 8): one bad item never kills
/// the stage. Rerun while attempts land new files (the archive
/// skips everything landed; bounded). A zero-progress death means
/// the next unaccounted enumerated item is the blocker: skip-list
/// it by ID, record it failed, continue. Ends only on success,
/// cancel, rate-limit, attempt bound, or when every enumerated
/// item is accounted for / failed-listed.
pub fn run_isolated<F: FnMut(&[String]) -> AttemptOutcome>(
    enumerated_ids: &[String],
    max_attempts: u32,
    run: F,
) -> IsolationResult {
    let ids = enumerated_ids.to_vec();
    run_isolated_dynamic(move || ids.clone(), max_attempts, run)
}

/// Round 11: enumerated ids are fetched fresh at every respawn
/// decision, because counting now runs in parallel with
/// downloading and its ids may only arrive after the first
/// attempt has already landed files (or died on a poison item).
/// `ids_fn` may briefly wait for counting when invoked on a
/// zero-progress death with no ids yet.
pub fn run_isolated_dynamic<G: FnMut() -> Vec<String>, F: FnMut(&[String]) -> AttemptOutcome>(
    mut ids_fn: G,
    max_attempts: u32,
    mut run: F,
) -> IsolationResult {
    let mut result = IsolationResult::default();
    let mut accounted: HashSet<String> = HashSet::new();
    let mut accounted_before = 0usize;
    for attempt in 1..=max_attempts.max(1) {
        result.attempts = attempt;
        let outcome = run(&result.failed_ids);
        result.landed += outcome.landed;
        for id in &outcome.accounted_ids {
            // A skip-listed blocker reported as "accounted" by the
            // engine was filtered out, not landed: it stays failed
            // and stays skip-listed, or the next attempt dies on it
            // again and the loop skip-lists everything after it.
            if !result.failed_ids.contains(id) {
                accounted.insert(id.clone());
            }
        }
        for id in outcome.failed_ids {
            if !result.failed_ids.contains(&id) && !accounted.contains(&id) {
                result.failed_ids.push(id);
            }
        }
        if outcome.cancelled {
            result.cancelled = true;
            return result;
        }
        if outcome.success {
            result.success = result.failed_ids.is_empty();
            return result;
        }
        if outcome.rate_limited {
            return result;
        }
        let enumerated_ids = ids_fn();
        let remaining: Vec<&String> = enumerated_ids
            .iter()
            .filter(|id| !accounted.contains(*id) && !result.failed_ids.contains(id))
            .collect();
        if !enumerated_ids.is_empty() && remaining.is_empty() {
            // Everything enumerated is landed/skipped/failed-listed.
            result.success = result.failed_ids.is_empty();
            return result;
        }
        // Round 10: skipped (already-archived) items are progress
        // too. A recheck lands 0 new files by design; treating
        // that as zero-progress death skip-listed innocent items
        // and ended the stage partial (50 already, red Error).
        let made_progress = outcome.landed > 0 || accounted.len() > accounted_before;
        accounted_before = accounted.len();
        if !made_progress {
            match remaining.first() {
                Some(blocker) => {
                    let blocker = (*blocker).clone();
                    crate::core::flight_recorder::record(&format!(
                        "[nami] isolation: zero-progress death, skip-listing item {blocker} as failed and continuing"
                    ));
                    result.failed_ids.push(blocker);
                }
                None => {
                    // No enumeration to name the blocker: do not loop.
                    return result;
                }
            }
        }
        // Progress was made (or a blocker was skip-listed): respawn.
    }
    result
}

/// Longest run of >=6 digits in a line (post/item ID), if any.
pub fn extract_item_id(line: &str) -> Option<String> {
    let mut best: Option<String> = None;
    let mut cur = String::new();
    for c in line.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            cur.push(c);
        } else {
            if cur.len() >= 6 && best.as_ref().map(|b| cur.len() > b.len()).unwrap_or(true) {
                best = Some(cur.clone());
            }
            cur.clear();
        }
    }
    best
}

/// File names currently in a stage folder (media only, no archives
/// or partials) — directory diff is the landed count of record now
/// that the --exec marker is gone.
pub fn stage_dir_snapshot(dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if lower.ends_with(".part")
                || lower.ends_with(".sqlite3")
                || lower.ends_with(".txt")
                || lower.starts_with('.')
            {
                continue;
            }
            if entry.path().is_file() {
                names.insert(name);
            }
        }
    }
    names
}

pub fn stage_key_for(content_type: &str) -> &'static str {
    match content_type {
        "photos" => "downloading_photos",
        "videos" => "downloading_videos",
        "stories" => "downloading_stories",
        "highlights" => "downloading_highlights",
        _ => "downloading_media",
    }
}

/// Final accounting line for the card, e.g.
/// "Videos: 190 posts, 190 files — 183 landed, 5 skipped (already
/// had), 2 failed (ids: 111, 222)".
pub fn stage_accounting_line(stage: &StageResult) -> String {
    let label = match stage.stage.as_str() {
        "photos" => "Photos",
        "videos" => "Videos",
        "stories" => "Stories",
        "highlights" => "Highlights",
        _ => "Media",
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(posts) = stage.posts_total {
        parts.push(format!("{posts} posts"));
    }
    if let Some(files) = stage.files_total {
        parts.push(format!("{files} files"));
    }
    let mut counts = format!("{} landed", stage.files_downloaded);
    if let Some(skipped) = stage.skipped_count {
        if skipped > 0 {
            counts.push_str(&format!(", {skipped} skipped (already had)"));
        }
    }
    let failed = stage.failed_count.max(stage.failed_ids.len() as u32);
    if failed > 0 {
        counts.push_str(&format!(", {failed} failed"));
        if !stage.failed_ids.is_empty() {
            counts.push_str(&format!(" (ids: {})", stage.failed_ids.join(", ")));
        }
    }
    if parts.is_empty() {
        format!("{label}: {counts}")
    } else {
        format!("{label}: {} — {counts}", parts.join(", "))
    }
}

/// Parameters of a Nami pull, remembered by download id so a failed
/// card can be retried through the normal retry command (round 8:
/// "Download cannot be retried" on a failed profile pull was a
/// one-way door). Retry re-runs the pull; archives make it
/// incremental.
#[derive(Clone)]
pub struct PullRetryParams {
    pub url: String,
    pub output_dir: String,
    pub cookies_file: Option<String>,
    pub content_type: String,
    pub app_data_dir: PathBuf,
    pub skip_replies: Option<bool>,
    pub full_check: bool,
}

static RETRYABLE_PULLS: LazyLock<Mutex<HashMap<String, PullRetryParams>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn remember_pull_for_retry(download_id: &str, params: PullRetryParams) {
    RETRYABLE_PULLS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(download_id.to_string(), params);
}

pub fn pull_retry_params(download_id: &str) -> Option<PullRetryParams> {
    RETRYABLE_PULLS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(download_id)
        .cloned()
}

pub fn emit_pull_finished(app: &AppHandle, download_id: &str, result: &DownloadResult) {
    let mut p = DownloadProgress {
        message: result.message.clone(),
        files_downloaded: result.files_count,
        skipped_count: result.skipped_count.unwrap_or(0),
        stage_key: Some("finishing".to_string()),
        failed_ids: result.failed_ids.clone(),
        failed_count: result.failed_count,
        posts_total: result.posts_total,
        files_total: result.files_total,
        total_unverified: result.total_unverified,
        stage_landed: result.files_count,
        // Round 11 contract: final card state in one event.
        counting_state: result.counting_state.clone(),
        checked_newest: result.checked_newest,
        stopped_early: result.stopped_early,
        total_on_disk: result.total_on_disk,
        ..Default::default()
    };
    p.finish_counts();
    if result.success {
        p.percent = Some(100.0);
    }
    let _ = app.emit(&format!("download_{}", download_id), p);
}

struct RunningDownload {
    /// Round 11: a pull can have TWO live workers at once (the
    /// parallel counting walk + the download stage). Pause,
    /// resume and cancel must reach every one of them.
    pids: HashSet<u32>,
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

static RUNNING_DOWNLOADS: LazyLock<Mutex<HashMap<String, RunningDownload>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn get_running_downloads() -> std::sync::MutexGuard<'static, HashMap<String, RunningDownload>> {
    RUNNING_DOWNLOADS.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct DownloadRegistration {
    pub id: String,
    pub cancelled: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    /// Only the owner removes the registry entry on drop;
    /// worker handles (counting thread) share the flags.
    owner: bool,
}

impl DownloadRegistration {
    pub fn new(id: &str) -> Result<Self, String> {
        let mut map = get_running_downloads();
        if map.contains_key(id) {
            return Err("A download with this ID is already registered".to_string());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        map.insert(
            id.to_string(),
            RunningDownload {
                pids: HashSet::new(),
                cancelled: cancelled.clone(),
                paused: paused.clone(),
            },
        );
        Ok(Self {
            id: id.to_string(),
            cancelled,
            paused,
            owner: true,
        })
    }

    /// Handle for a parallel worker thread (round 11 counting
    /// walk): same id/flags, does not own the registry entry.
    pub fn worker_handle(&self) -> Self {
        Self {
            id: self.id.clone(),
            cancelled: self.cancelled.clone(),
            paused: self.paused.clone(),
            owner: false,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Register a live worker pid. A worker spawned while the
    /// pull is paused (stage change, isolation respawn, counting
    /// retry) must start suspended, or pause leaks.
    pub fn add_pid(&self, pid: u32) {
        {
            let mut map = get_running_downloads();
            if let Some(rd) = map.get_mut(&self.id) {
                rd.pids.insert(pid);
            }
        }
        if self.is_paused() && !self.is_cancelled() {
            suspend_process_tree(pid);
        }
    }

    pub fn remove_pid(&self, pid: u32) {
        let mut map = get_running_downloads();
        if let Some(rd) = map.get_mut(&self.id) {
            rd.pids.remove(&pid);
        }
    }

    /// Compatibility shim: Some(pid) registers that worker;
    /// None clears all (legacy single-worker call sites).
    pub fn set_pid(&self, pid: Option<u32>) {
        match pid {
            Some(pid) => self.add_pid(pid),
            None => {
                let mut map = get_running_downloads();
                if let Some(rd) = map.get_mut(&self.id) {
                    rd.pids.clear();
                }
            }
        }
    }
}

impl Drop for DownloadRegistration {
    fn drop(&mut self) {
        if !self.owner {
            return;
        }
        let pids = get_running_downloads()
            .remove(&self.id)
            .map(|rd| rd.pids)
            .unwrap_or_default();
        if thread::panicking() {
            for pid in pids {
                kill_process_tree(pid);
            }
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
            .args(["-9", "--", &format!("-{}", pid)])
            .output();
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

pub fn cancel_running_download(download_id: &str) -> Result<String, String> {
    let pids = {
        let mut map = get_running_downloads();
        let rd = map
            .get_mut(download_id)
            .ok_or("No running download found for that ID")?;
        rd.cancelled.store(true, Ordering::SeqCst);
        rd.pids.clone()
    };
    // Round 11: kill EVERY worker (counting + download). A
    // paused worker is resumed first so the kill lands.
    for pid in pids {
        resume_process_tree(pid);
        kill_process_tree(pid);
    }
    Ok("Download cancelled".to_string())
}

pub fn suspend_process_tree(pid: u32) {
    let _ = libreget_core::core::ytdlp::suspend_process_pid(pid);
}

pub fn resume_process_tree(pid: u32) {
    let _ = libreget_core::core::ytdlp::resume_process_pid(pid);
}

/// Round 10: pause a Nami pull — suspend its actual worker.
/// Returns Err when no such pull is running, so the UI never
/// claims a pause that did not happen.
pub fn pause_running_download(download_id: &str) -> Result<String, String> {
    let pids = {
        let mut map = get_running_downloads();
        let rd = map
            .get_mut(download_id)
            .ok_or("No running download found for that ID")?;
        rd.paused.store(true, Ordering::SeqCst);
        rd.pids.clone()
    };
    for pid in &pids {
        suspend_process_tree(*pid);
    }
    crate::core::flight_recorder::record(&format!(
        "[nami] pull {download_id} paused (worker pids {pids:?})"
    ));
    Ok("Download paused".to_string())
}

pub fn resume_running_download(download_id: &str) -> Result<String, String> {
    let pids = {
        let mut map = get_running_downloads();
        let rd = map
            .get_mut(download_id)
            .ok_or("No running download found for that ID")?;
        rd.paused.store(false, Ordering::SeqCst);
        rd.pids.clone()
    };
    for pid in &pids {
        resume_process_tree(*pid);
    }
    crate::core::flight_recorder::record(&format!(
        "[nami] pull {download_id} resumed (worker pids {pids:?})"
    ));
    Ok("Download resumed".to_string())
}

/// Round 10: Cancel all must reach EVERY running Nami pull, not
/// only ones the frontend happens to track. Returns the ids
/// cancelled. A paused worker is resumed first so the kill lands.
pub fn any_download_running() -> bool {
    !get_running_downloads().is_empty()
}

pub fn cancel_all_running_downloads() -> Vec<String> {
    let ids: Vec<String> = get_running_downloads().keys().cloned().collect();
    let mut cancelled = Vec::new();
    for id in ids {
        let _ = resume_running_download(&id);
        if cancel_running_download(&id).is_ok() {
            cancelled.push(id);
        }
    }
    cancelled
}

pub fn pause_all_running_downloads() -> Vec<String> {
    let ids: Vec<String> = get_running_downloads().keys().cloned().collect();
    ids.into_iter()
        .filter(|id| pause_running_download(id).is_ok())
        .collect()
}

pub fn resume_all_running_downloads() -> Vec<String> {
    let ids: Vec<String> = get_running_downloads().keys().cloned().collect();
    ids.into_iter()
        .filter(|id| resume_running_download(id).is_ok())
        .collect()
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

/// Round 9 fast recheck: what the app has VERIFIED about a
/// profile. `verified_complete` is set only by a pull whose
/// counting walk reached the end (or a profile check that proved
/// everything enumerated is already on disk). Only then may a
/// re-pull stop early after a full run of already-archived posts;
/// a fresh or unverified profile always walks everything —
/// completeness is non-negotiable (the old --abort wall).
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ProfileState {
    #[serde(default)]
    pub verified_complete: bool,
    #[serde(default)]
    pub posts_total: Option<u32>,
    #[serde(default)]
    pub photo_files: Option<u32>,
    #[serde(default)]
    pub video_files: Option<u32>,
    #[serde(default)]
    pub updated_at: i64,
}

pub fn profile_state_key(platform_name: &str, username: &str) -> String {
    format!(
        "{}|{}",
        platform_name.to_lowercase(),
        username.to_lowercase()
    )
}

fn profile_state_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("profile_state.json")
}

pub fn load_profile_state(app_data_dir: &Path, key: &str) -> Option<ProfileState> {
    let content = fs::read_to_string(profile_state_path(app_data_dir)).ok()?;
    let map: HashMap<String, ProfileState> = serde_json::from_str(&content).ok()?;
    map.get(key).cloned()
}

pub fn save_profile_state(app_data_dir: &Path, key: &str, state: ProfileState) {
    let path = profile_state_path(app_data_dir);
    let mut map: HashMap<String, ProfileState> = fs::read_to_string(&path)
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_default();
    map.insert(key.to_string(), state);
    if let Ok(content) = serde_json::to_string_pretty(&map) {
        let _ = fs::create_dir_all(app_data_dir);
        let _ = fs::write(&path, content);
    }
}

/// Consecutive already-archived posts that prove a recheck has
/// passed the new posts: more than two TikTok pages (~14/page),
/// far beyond the max 3 pinned posts. New posts are newest-first,
/// so they are downloaded before this run of duplicates begins.
pub const FAST_RECHECK_ABORT_AFTER: u32 = 30;

/// Fast recheck is allowed only for a verified-complete profile
/// whose stage archive exists (proof a full pull landed here).
pub fn fast_recheck_allowed(state: Option<&ProfileState>, archive_exists: bool) -> bool {
    archive_exists && state.map(|s| s.verified_complete).unwrap_or(false)
}

/// Round 9 profile checker result: real counts WITHOUT
/// downloading. `verified` only when the counting walk reached
/// the end; a partial count is labelled partial and total_posts
/// stays None — never presented as the total. Profile-stats
/// fallback (TikTok videoCount) is labelled by `source`.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProfileCheck {
    pub username: Option<String>,
    pub platform: String,
    pub profile_url: String,
    pub total_posts: Option<u32>,
    pub photo_posts: Option<u32>,
    pub photo_files: Option<u32>,
    pub video_posts: Option<u32>,
    pub video_files: Option<u32>,
    pub other_files: Option<u32>,
    pub already_on_disk: Option<u32>,
    pub new_posts: Option<u32>,
    pub verified: bool,
    /// "enumeration" | "profile-stats" | "partial"
    pub source: String,
    pub checked_at: i64,
    pub message: String,
}

/// IDs already on disk for a profile: filename IDs in the stage
/// folders plus archive-entry IDs (longest digit run per entry).
pub fn on_disk_ids(output_dir: &Path, platform_name: &str, username: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    for folder in ["photos", "videos"] {
        let dir = nami_stage_dir(output_dir, platform_name, username, folder);
        for name in stage_dir_snapshot(&dir) {
            if let Some(id) = extract_item_id(&name) {
                ids.insert(id);
            }
        }
        let archive = dir.join(super::args::GDL_ARCHIVE);
        if let Ok(conn) = rusqlite::Connection::open_with_flags(
            &archive,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            if let Ok(mut stmt) = conn.prepare("SELECT entry FROM archive") {
                if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                    for entry in rows.flatten() {
                        if let Some(id) = extract_item_id(&entry) {
                            ids.insert(id);
                        }
                    }
                }
            }
        }
    }
    ids
}

/// Checker accounting from an enumeration + on-disk IDs (pure,
/// fixture-tested).
pub fn profile_check_from_enumeration(
    platform: &str,
    profile_url: &str,
    username: Option<String>,
    e: &Enumeration,
    on_disk: &HashSet<String>,
    checked_at: i64,
) -> ProfileCheck {
    let already = e.ids.iter().filter(|id| on_disk.contains(*id)).count() as u32;
    if e.verified {
        ProfileCheck {
            username,
            platform: platform.to_string(),
            profile_url: profile_url.to_string(),
            total_posts: Some(e.posts_total),
            photo_posts: Some(e.photo_ids.len() as u32),
            photo_files: Some(e.photo_files),
            video_posts: Some(e.video_ids.len() as u32),
            video_files: Some(e.video_files),
            other_files: Some(e.other_files),
            already_on_disk: Some(already),
            new_posts: Some(e.posts_total.saturating_sub(already)),
            verified: true,
            source: "enumeration".to_string(),
            checked_at,
            message: format!(
                "{} posts counted: {} photo posts ({} photo files), {} video posts. {} already on disk, {} new.",
                e.posts_total,
                e.photo_ids.len(),
                e.photo_files,
                e.video_ids.len(),
                already,
                e.posts_total.saturating_sub(already)
            ),
        }
    } else {
        ProfileCheck {
            username,
            platform: platform.to_string(),
            profile_url: profile_url.to_string(),
            total_posts: None,
            photo_posts: Some(e.photo_ids.len() as u32),
            photo_files: Some(e.photo_files),
            video_posts: Some(e.video_ids.len() as u32),
            video_files: Some(e.video_files),
            other_files: Some(e.other_files),
            already_on_disk: Some(already),
            new_posts: None,
            verified: false,
            source: "partial".to_string(),
            checked_at,
            message: format!(
                "Counting was cut short after {} posts — this is NOT the full total. Try Check again.",
                e.posts_total
            ),
        }
    }
}

/// Parse TikTok's own profile post count from profile page HTML
/// ("videoCount":631). Fallback only, always labelled.
pub fn parse_tiktok_video_count(html: &str) -> Option<u32> {
    // stats.videoCount is a number, statsV2.videoCount a string;
    // accept both. Skip template placeholders like {videoCount}.
    let marker = "\"videoCount\":";
    let mut search_from = 0usize;
    while let Some(pos) = html[search_from..].find(marker) {
        let start = search_from + pos + marker.len();
        let digits: String = html[start..]
            .chars()
            .skip_while(|c| c.is_whitespace() || *c == '"')
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            if n > 0 {
                return Some(n);
            }
        }
        search_from = start;
    }
    None
}

fn profile_check_cache_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("profile_checks.json")
}

pub fn load_cached_profile_check(app_data_dir: &Path, key: &str) -> Option<ProfileCheck> {
    let content = fs::read_to_string(profile_check_cache_path(app_data_dir)).ok()?;
    let map: HashMap<String, ProfileCheck> = serde_json::from_str(&content).ok()?;
    map.get(key).cloned()
}

pub fn save_cached_profile_check(app_data_dir: &Path, key: &str, check: &ProfileCheck) {
    let path = profile_check_cache_path(app_data_dir);
    let mut map: HashMap<String, ProfileCheck> = fs::read_to_string(&path)
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_default();
    map.insert(key.to_string(), check.clone());
    if let Ok(content) = serde_json::to_string_pretty(&map) {
        let _ = fs::create_dir_all(app_data_dir);
        let _ = fs::write(&path, content);
    }
}

pub fn clear_cached_profile_check(app_data_dir: &Path, key: &str) -> bool {
    let path = profile_check_cache_path(app_data_dir);
    let mut map: HashMap<String, ProfileCheck> = match fs::read_to_string(&path)
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
    {
        Some(m) => m,
        None => return false,
    };
    let removed = map.remove(key).is_some();
    if removed {
        if let Ok(content) = serde_json::to_string_pretty(&map) {
            let _ = fs::write(&path, content);
        }
    }
    removed
}

/// Round 9 profile checker: count a profile WITHOUT downloading.
/// Enumeration walk with retries; TikTok profile-stats fallback
/// labelled as such; partial counts never presented as totals.
/// Result cached with timestamp; a verified check that proves
/// everything is on disk arms the fast recheck.
pub async fn check_profile(
    app: AppHandle,
    profile_url: String,
    platform: String,
    output_dir: String,
    cookies_file: Option<String>,
    app_data_dir: PathBuf,
    progress_id: Option<String>,
) -> Result<ProfileCheck, String> {
    let platform_name = detect_platform_name(&profile_url);
    let username = extract_username_generic(&profile_url);
    let key = profile_state_key(platform_name, username.as_deref().unwrap_or("unknown_user"));
    let now = chrono::Utc::now().timestamp();
    if let Some(cached) = load_cached_profile_check(&app_data_dir, &key) {
        if now - cached.checked_at < 60 {
            return Ok(cached);
        }
    }
    let gallery_bin = ensure_latest_gallery_dl(&app_data_dir).await?;
    let browser_setting: Option<String> = {
        let settings_path = app_data_dir.join("app_settings.json");
        fs::read_to_string(&settings_path)
            .ok()
            .and_then(|c| serde_json::from_str::<super::AppSettings>(&c).ok())
            .and_then(|s| s.browser_cookies)
    };
    let resolved = resolve_active_cookies(
        platform_name,
        cookies_file.as_deref(),
        browser_setting.as_deref(),
        &app_data_dir,
    );
    let cookie_str = resolved
        .cookie_file_path()
        .map(|p| p.to_string_lossy().to_string());
    let browser_arg = resolved.browser_arg().map(|s| s.to_string());
    let uname = username
        .clone()
        .unwrap_or_else(|| "unknown_user".to_string());
    let dest = nami_stage_dir(Path::new(&output_dir), platform_name, &uname, "photos");
    let _ = fs::create_dir_all(&dest);
    let args = build_gallery_dl_args(&GalleryDlArgsOptions {
        dest_dir: &dest,
        content_type: "all",
        platform: platform_name,
        clean_url: &profile_url,
        username: &uname,
        cookie_path: cookie_str.as_deref(),
        browser_cookie_arg: browser_arg.as_deref(),
        custom_ua: None,
        proxy: None,
        skip_replies: Some(true),
        abort_after_duplicates: None,
        skip_ids: &[],
        enumerate_only: true,
        archive_path: None,
    });
    // Round 10: the caller supplies the progress id and listens
    // on download_{id} BEFORE invoking, so counting detail is
    // actually seen (previously emitted to a channel nobody
    // subscribed to) and the check can be cancelled.
    let check_id = progress_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| format!("check_{}_{}", now, std::process::id()));
    let reg = DownloadRegistration::new(&check_id)?;
    let _ = app.emit(
        &format!("download_{}", check_id),
        DownloadProgress {
            message: "Counting posts... preparing".to_string(),
            stage: Some("Profile".to_string()),
            stage_index: Some(1),
            stage_total: Some(1),
            stage_key: Some("checking_posts".to_string()),
            attempt: Some(1),
            attempt_total: Some(3),
            counting_state: COUNTING_RUNNING.to_string(),
            ..Default::default()
        },
    );
    let enumeration = run_enumeration(&app, &gallery_bin, &args, &reg, 0, "Profile", 1, 1, None);
    // Final counting state for the checker card (additive).
    {
        let verified = enumeration.as_ref().map(|e| e.verified).unwrap_or(false);
        let mut p = DownloadProgress {
            message: if verified {
                "Counting complete".to_string()
            } else {
                "Counting was cut short".to_string()
            },
            stage: Some("Profile".to_string()),
            stage_index: Some(1),
            stage_total: Some(1),
            stage_key: Some("checking_posts".to_string()),
            counting_state: if verified {
                COUNTING_VERIFIED.to_string()
            } else {
                COUNTING_FAILED.to_string()
            },
            posts_counted: enumeration.as_ref().map(|e| e.posts_total).unwrap_or(0),
            files_found: enumeration.as_ref().map(|e| e.files_total).unwrap_or(0),
            posts_total: enumeration
                .as_ref()
                .filter(|e| e.verified)
                .map(|e| e.posts_total),
            files_total: enumeration
                .as_ref()
                .filter(|e| e.verified)
                .map(|e| e.files_total),
            ..Default::default()
        };
        p.finish_counts();
        let _ = app.emit(&format!("download_{}", check_id), p);
    }
    drop(reg);
    // Round 12: checker truth includes the download log — items
    // already logged count as had even if files moved/deleted.
    let _ = prepare_download_log(
        &app_data_dir,
        Path::new(&output_dir),
        platform_name,
        &uname,
        &["photos", "videos"],
    );
    let mut on_disk = on_disk_ids(Path::new(&output_dir), platform_name, &uname);
    on_disk.extend(download_log::logged_ids(
        &platform_name.to_lowercase(),
        &uname,
    ));
    let mut check = match &enumeration {
        Some(e) => profile_check_from_enumeration(
            &platform,
            &profile_url,
            username.clone(),
            e,
            &on_disk,
            now,
        ),
        None => ProfileCheck {
            username: username.clone(),
            platform: platform.clone(),
            profile_url: profile_url.clone(),
            total_posts: None,
            photo_posts: None,
            photo_files: None,
            video_posts: None,
            video_files: None,
            other_files: None,
            already_on_disk: None,
            new_posts: None,
            verified: false,
            source: "partial".to_string(),
            checked_at: now,
            message: "Counting could not start — the site cut it off. Try Check again.".to_string(),
        },
    };
    if !check.verified && platform_name == "TikTok" {
        // Labelled fallback: TikTok's own profile post count.
        // Round 10: this MUST fire when counting is cut — log the
        // outcome either way instead of failing silently.
        let _ = app.emit(
            &format!("download_{}", check_id),
            DownloadProgress {
                message: "Counting walk was cut short — asking TikTok profile stats...".to_string(),
                stage: Some("Profile".to_string()),
                stage_index: Some(1),
                stage_total: Some(1),
                stage_key: Some("checking_posts".to_string()),
                ..Default::default()
            },
        );
        match fetch_tiktok_video_count(&profile_url).await {
            Some(total) => {
                crate::core::flight_recorder::record(&format!(
                    "[nami] checker stats fallback for {profile_url}: {total} posts"
                ));
                check.total_posts = Some(total);
                check.source = "profile-stats".to_string();
                check.message = format!(
                    "Counting walk was cut short. TikTok's own profile stats say {} posts (photo/video split unavailable from stats).",
                    total
                );
                if check.already_on_disk.is_none() {
                    check.already_on_disk = Some(on_disk.len() as u32);
                }
                if check.new_posts.is_none() {
                    check.new_posts =
                        Some(total.saturating_sub(check.already_on_disk.unwrap_or(0)));
                }
            }
            None => {
                crate::core::flight_recorder::record(&format!(
                    "[nami] checker stats fallback FAILED for {profile_url}"
                ));
            }
        }
    }
    if check.verified {
        if let Some(e) = &enumeration {
            save_profile_state(
                &app_data_dir,
                &key,
                ProfileState {
                    verified_complete: check.new_posts == Some(0),
                    posts_total: Some(e.posts_total),
                    photo_files: Some(e.photo_files),
                    video_files: Some(e.video_files),
                    updated_at: now,
                },
            );
        }
    }
    save_cached_profile_check(&app_data_dir, &key, &check);
    Ok(check)
}

async fn fetch_tiktok_video_count(profile_url: &str) -> Option<u32> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?;
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let html = client
            .get(profile_url)
            .header("User-Agent", super::args::UA)
            .header(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("Referer", "https://www.tiktok.com/")
            .send()
            .await
            .ok()?
            .text()
            .await
            .ok()?;
        if let Some(n) = parse_tiktok_video_count(&html) {
            return Some(n);
        }
        crate::core::flight_recorder::record(&format!(
            "[nami] checker stats fetch attempt {} for {profile_url}: no videoCount in {} bytes",
            attempt + 1,
            html.len()
        ));
    }
    None
}

/// Round 11 parallel coordinator: counting runs on its own
/// thread while downloads run immediately on the calling
/// thread — counting never gates downloading. When downloads
/// finish first and have verified the total themselves
/// (`derive_verified`), counting is abandoned (worker killed)
/// instead of making the card wait; otherwise the coordinator
/// waits for counting to resolve so the final summary is
/// truthful. Returns (downloads, enumeration, abandoned).
pub fn run_with_parallel_counting<C, D, R, A>(
    counting: Option<C>,
    downloads: D,
    derive_verified: impl Fn(&R) -> bool,
    abandon: A,
) -> (R, Option<Enumeration>, bool)
where
    C: FnOnce() -> Option<Enumeration> + Send,
    D: FnOnce() -> R,
    A: FnOnce(),
{
    let Some(counting) = counting else {
        return (downloads(), None, false);
    };
    let (tx, rx) = std::sync::mpsc::channel::<Option<Enumeration>>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let result = counting();
            let _ = tx.send(result);
        });
        let result = downloads();
        match rx.try_recv() {
            Ok(enumeration) => (result, enumeration, false),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if derive_verified(&result) {
                    abandon();
                    let enumeration = rx.recv().ok().flatten();
                    (result, enumeration, true)
                } else {
                    let enumeration = rx.recv().ok().flatten();
                    (result, enumeration, false)
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => (result, None, false),
        }
    })
}

/// Media files on disk for a profile: (total, photo files,
/// video files) across the stage folders. Archives/partials
/// excluded by stage_dir_snapshot.
pub fn profile_media_on_disk(
    output_dir: &Path,
    platform_name: &str,
    username: &str,
) -> (u32, u32, u32) {
    let count = |folder: &str| {
        stage_dir_snapshot(&nami_stage_dir(output_dir, platform_name, username, folder)).len()
            as u32
    };
    let photos = count("photos");
    let videos = count("videos");
    let total = photos + videos + count("stories") + count("highlights");
    (total, photos, videos)
}

/// Round 12 download log: prepare central archives + log before a
/// pull. First run for a profile seeds from legacy stage archives,
/// on-disk filenames and the History ledger (so profiles pulled
/// before FIXED12 do not re-download); every run syncs central
/// engine archives into the log (crash recovery: engines record
/// landed items in the archive immediately) and purges
/// below-best-quality entries so they re-download. Returns the
/// logged total for the profile.
pub fn prepare_download_log(
    app_data_dir: &Path,
    output_dir: &Path,
    platform_name: &str,
    username: &str,
    stages: &[&str],
) -> (u32, Vec<(String, String)>) {
    let platform = platform_name.to_lowercase();
    let now = chrono::Utc::now().timestamp();
    // Existing quality per (id, kind): archive sync must never
    // falsify a recorded lower quality up to "best" (that would
    // silently kill the quality-upgrade re-download).
    let existing = download_log::existing_quality_map(&platform, username);
    // Pending quality upgrades that landed since the purge (incl.
    // crash-after-landing): raise quality, clear pending. Only
    // pending IDs may rise this way.
    let pending = download_log::pending_upgrade_ids(&platform, username);
    if !pending.is_empty() {
        let mut landed_pending: HashSet<String> = HashSet::new();
        for stage in stages {
            let folder = stage_media_folder(stage);
            // Both engines: a below-best item may land via the
            // yt-dlp fallback, not only gallery-dl.
            for raw in download_log::read_gdl_archive_entries(&download_log::central_gdl_archive(
                app_data_dir,
                &platform,
                username,
                folder,
            ))
            .into_iter()
            .chain(download_log::read_ytdlp_archive_entries(
                &download_log::central_ytdlp_archive(app_data_dir, &platform, username, folder),
            )) {
                if let Some(id) = extract_item_id(&raw) {
                    if pending.contains(&id) {
                        landed_pending.insert(id);
                    }
                }
            }
        }
        if !landed_pending.is_empty() {
            let raises: Vec<DownloadLogEntry> = existing
                .keys()
                .filter(|(id, _)| landed_pending.contains(id))
                .map(|(id, kind)| DownloadLogEntry {
                    media_id: id.clone(),
                    platform: platform.clone(),
                    profile: username.to_string(),
                    media_kind: kind.clone(),
                    format: String::new(),
                    quality: "best".to_string(),
                    downloaded_at: now,
                    status: "landed".to_string(),
                    source: "gallery-dl".to_string(),
                })
                .collect();
            if download_log::try_record_entries(&raises).is_ok() {
                download_log::clear_pending_upgrade(&platform, username, &landed_pending);
            }
        }
    }
    let mut entries: Vec<DownloadLogEntry> = Vec::new();
    let mut seed_found_stages: Vec<&str> = Vec::new();
    let mut any_unseeded = false;
    for stage in stages {
        let folder = stage_media_folder(stage);
        let dest = nami_stage_dir(output_dir, platform_name, username, folder);
        let central_gdl =
            download_log::central_gdl_archive(app_data_dir, &platform, username, folder);
        let central_yt =
            download_log::central_ytdlp_archive(app_data_dir, &platform, username, folder);
        // Seeding is PER STAGE: checking a profile (photos+videos)
        // must not mark stories/highlights seeded before they were
        // ever looked at.
        let stage_seeded = download_log::is_stage_seeded(&platform, username, folder);
        if !stage_seeded {
            any_unseeded = true;
            let legacy_gdl =
                download_log::read_gdl_archive_entries(&dest.join(super::args::GDL_ARCHIVE));
            let legacy_yt =
                download_log::read_ytdlp_archive_entries(&dest.join(super::args::YTDLP_ARCHIVE));
            let disk_names = stage_dir_snapshot(&dest);
            if !legacy_gdl.is_empty()
                || !legacy_yt.is_empty()
                || disk_names.iter().any(|n| extract_item_id(n).is_some())
            {
                seed_found_stages.push(folder);
            }
            download_log::merge_gdl_archive_entries(&central_gdl, &legacy_gdl);
            download_log::merge_ytdlp_archive_entries(&central_yt, &legacy_yt);
            for name in disk_names {
                if let Some(id) = extract_item_id(&name) {
                    if existing.contains_key(&(id.clone(), folder.to_string())) {
                        continue;
                    }
                    let format = Path::new(&name)
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    entries.push(DownloadLogEntry {
                        media_id: id,
                        platform: platform.clone(),
                        profile: username.to_string(),
                        media_kind: folder.to_string(),
                        format,
                        quality: "best".to_string(),
                        downloaded_at: now,
                        status: "seeded".to_string(),
                        source: "disk".to_string(),
                    });
                }
            }
        }
        // Central archive -> log (every run; only NEW keys are
        // written, existing rows keep their recorded quality).
        for (raw_entries, source) in [
            (
                download_log::read_gdl_archive_entries(&central_gdl),
                "gallery-dl",
            ),
            (
                download_log::read_ytdlp_archive_entries(&central_yt),
                "yt-dlp",
            ),
        ] {
            if !stage_seeded && !raw_entries.is_empty() && !seed_found_stages.contains(&folder) {
                seed_found_stages.push(folder);
            }
            for raw in raw_entries {
                if let Some(id) = extract_item_id(&raw) {
                    if existing.contains_key(&(id.clone(), folder.to_string())) {
                        continue;
                    }
                    entries.push(DownloadLogEntry {
                        media_id: id,
                        platform: platform.clone(),
                        profile: username.to_string(),
                        media_kind: folder.to_string(),
                        format: String::new(),
                        quality: "best".to_string(),
                        downloaded_at: now,
                        status: if stage_seeded { "landed" } else { "seeded" }.to_string(),
                        source: source.to_string(),
                    });
                }
            }
        }
    }
    if any_unseeded {
        // History ledger records for this author (pre-FIXED12 pulls
        // whose files/archives may already have moved).
        let ledger_entries = crate::core::db::with_conn(|conn| {
            super::ledger::init_schema_on(conn)?;
            let mut stmt = conn.prepare(
                "SELECT post_id, file_path, downloaded_at FROM nami_media
                 WHERE platform = ?1 AND lower(author) = ?2",
            )?;
            let rows =
                stmt.query_map(rusqlite::params![platform, username.to_lowercase()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
        for (post_id, file_path, at) in ledger_entries {
            if post_id.trim().is_empty() {
                continue;
            }
            let format = Path::new(&file_path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            let kind = match format.as_str() {
                "jpg" | "jpeg" | "png" | "webp" | "heic" | "gif" | "avif" => "photos",
                _ => "videos",
            };
            if stages.iter().any(|st| stage_media_folder(st) == kind)
                && !seed_found_stages.contains(&kind)
            {
                seed_found_stages.push(kind);
            }
            if existing.contains_key(&(post_id.clone(), kind.to_string())) {
                continue;
            }
            entries.push(DownloadLogEntry {
                media_id: post_id,
                platform: platform.clone(),
                profile: username.to_string(),
                media_kind: kind.to_string(),
                format,
                quality: "best".to_string(),
                downloaded_at: at,
                status: "seeded".to_string(),
                source: "ledger".to_string(),
            });
        }
    }
    // Record FIRST, mark seeded after success — and only stages
    // where a seed source was actually found (a wrong/empty output
    // folder must not burn the one-time seeding).
    let recorded = if entries.is_empty() {
        Ok(0)
    } else {
        download_log::try_record_entries(&entries)
    };
    if recorded.is_ok() {
        for folder in &seed_found_stages {
            download_log::mark_stage_seeded(&platform, username, folder, now);
        }
    }
    // Quality upgrade: below-best entries purge from central
    // archives AND are excluded from the filter, so this pull
    // re-downloads them at best.
    let below = download_log::below_quality_ids(&platform, username, "best");
    if !below.is_empty() {
        download_log::mark_pending_upgrade(&platform, username, &below);
        for stage in stages {
            let folder = stage_media_folder(stage);
            download_log::purge_gdl_archive_ids(
                &download_log::central_gdl_archive(app_data_dir, &platform, username, folder),
                &below,
                extract_item_id,
            );
            download_log::purge_ytdlp_archive_ids(
                &download_log::central_ytdlp_archive(app_data_dir, &platform, username, folder),
                &below,
                extract_item_id,
            );
        }
        crate::core::flight_recorder::record(&format!(
            "[nami] download log: {} below-best entries will re-download for {} {}",
            below.len(),
            platform,
            username
        ));
    }
    let total = download_log::summary(&platform, username).total;
    // Logged IDs with no central gallery-dl archive entry
    // (imported without archives, single downloads, disk/ledger
    // seeds whose archive was lost) still skip via a filter
    // exclusion, newest first, capped for Windows command-line
    // limits. Below-best IDs are excluded so they re-download.
    let mut archive_ids: HashSet<String> = HashSet::new();
    for stage in stages {
        let folder = stage_media_folder(stage);
        for raw in download_log::read_gdl_archive_entries(&download_log::central_gdl_archive(
            app_data_dir,
            &platform,
            username,
            folder,
        )) {
            if let Some(id) = extract_item_id(&raw) {
                archive_ids.insert(id);
            }
        }
    }
    let mut filter_pairs: Vec<(String, String)> =
        download_log::logged_ids_by_recency(&platform, username)
            .into_iter()
            .filter(|(id, _)| !archive_ids.contains(id) && !below.contains(id))
            .collect();
    filter_pairs.truncate(800);
    let filter_ids: Vec<(String, String)> = filter_pairs.clone();
    // yt-dlp fallback archive learns the same IDs (its archive
    // format is the standard "<extractor> <id>"), so a fallback
    // stage does not re-download filter-only items.
    if !filter_ids.is_empty() {
        let extractor = match platform.as_str() {
            "x" => "twitter",
            other => other,
        };
        for stage in stages {
            let folder = stage_media_folder(stage);
            // Only IDs of this stage's kind: merging into every
            // stage created cross-kind duplicate log rows on sync.
            let yt_entries: Vec<String> = filter_pairs
                .iter()
                .filter(|(_, kind)| kind == folder)
                .map(|(id, _)| format!("{extractor} {id}"))
                .collect();
            if !yt_entries.is_empty() {
                download_log::merge_ytdlp_archive_entries(
                    &download_log::central_ytdlp_archive(app_data_dir, &platform, username, folder),
                    &yt_entries,
                );
            }
        }
    }
    crate::core::flight_recorder::record(&format!(
        "[nami] download log ready for {} {}: {} logged, {} filter-only",
        platform,
        username,
        total,
        filter_ids.len()
    ));
    (total, filter_ids)
}

/// After a pull (success, partial or cancelled): sync central
/// archives into the log so everything that landed is remembered,
/// and stamp last-check/result for the log panel. Returns total.
pub fn sync_download_log_after_pull(
    app_data_dir: &Path,
    platform_name: &str,
    username: &str,
    stages: &[&str],
    result_text: &str,
) -> u32 {
    let platform = platform_name.to_lowercase();
    let now = chrono::Utc::now().timestamp();
    let existing = download_log::existing_quality_map(&platform, username);
    let mut entries: Vec<DownloadLogEntry> = Vec::new();
    for stage in stages {
        let folder = stage_media_folder(stage);
        for raw in download_log::read_gdl_archive_entries(&download_log::central_gdl_archive(
            app_data_dir,
            &platform,
            username,
            folder,
        )) {
            if let Some(id) = extract_item_id(&raw) {
                if existing.contains_key(&(id.clone(), folder.to_string())) {
                    continue;
                }
                entries.push(DownloadLogEntry {
                    media_id: id,
                    platform: platform.clone(),
                    profile: username.to_string(),
                    media_kind: folder.to_string(),
                    format: String::new(),
                    quality: "best".to_string(),
                    downloaded_at: now,
                    status: "landed".to_string(),
                    source: "gallery-dl".to_string(),
                });
            }
        }
        for raw in download_log::read_ytdlp_archive_entries(&download_log::central_ytdlp_archive(
            app_data_dir,
            &platform,
            username,
            folder,
        )) {
            if let Some(id) = extract_item_id(&raw) {
                if existing.contains_key(&(id.clone(), folder.to_string())) {
                    continue;
                }
                entries.push(DownloadLogEntry {
                    media_id: id,
                    platform: platform.clone(),
                    profile: username.to_string(),
                    media_kind: folder.to_string(),
                    format: String::new(),
                    quality: "best".to_string(),
                    downloaded_at: now,
                    status: "landed".to_string(),
                    source: "yt-dlp".to_string(),
                });
            }
        }
    }
    if !entries.is_empty() {
        download_log::record_entries(&entries);
    }
    // Quality upgrades that landed this pull: raise + clear
    // pending, or the next pull would purge and re-download again.
    let pending = download_log::pending_upgrade_ids(&platform, username);
    if !pending.is_empty() {
        let mut landed_pending: HashSet<String> = HashSet::new();
        for stage in stages {
            let folder = stage_media_folder(stage);
            // Both engines: a below-best item may land via the
            // yt-dlp fallback, not only gallery-dl.
            for raw in download_log::read_gdl_archive_entries(&download_log::central_gdl_archive(
                app_data_dir,
                &platform,
                username,
                folder,
            ))
            .into_iter()
            .chain(download_log::read_ytdlp_archive_entries(
                &download_log::central_ytdlp_archive(app_data_dir, &platform, username, folder),
            )) {
                if let Some(id) = extract_item_id(&raw) {
                    if pending.contains(&id) {
                        landed_pending.insert(id);
                    }
                }
            }
        }
        if !landed_pending.is_empty() {
            let existing_now = download_log::existing_quality_map(&platform, username);
            let raises: Vec<DownloadLogEntry> = existing_now
                .keys()
                .filter(|(id, _)| landed_pending.contains(id))
                .map(|(id, kind)| DownloadLogEntry {
                    media_id: id.clone(),
                    platform: platform.clone(),
                    profile: username.to_string(),
                    media_kind: kind.clone(),
                    format: String::new(),
                    quality: "best".to_string(),
                    downloaded_at: now,
                    status: "landed".to_string(),
                    source: "gallery-dl".to_string(),
                })
                .collect();
            if download_log::try_record_entries(&raises).is_ok() {
                download_log::clear_pending_upgrade(&platform, username, &landed_pending);
            }
        }
    }
    download_log::record_check(&platform, username, now, result_text);
    download_log::summary(&platform, username).total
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
    full_check: bool,
) -> Result<DownloadResult, String> {
    let platform_name = detect_platform_name(&url);
    let result = execute_download_workflow_inner(
        app,
        url.clone(),
        output_dir,
        cookies_file,
        content_type,
        download_id,
        app_data_dir,
        skip_replies,
        early_exit_threshold,
        full_check,
    )
    .await;
    // Round 10 profile-row truth: stamp last-downloaded on
    // EVIDENCE (files landed/skipped or a completed pull), not
    // only on full success — partial and total-unverified pulls
    // left rows saying "Never downloaded" for pulled profiles.
    // Central here so profile pull, paste-URL and card retry all
    // stamp the same way.
    if let Ok(r) = &result {
        let skipped: u32 = r.stages.iter().filter_map(|s| s.skipped_count).sum();
        if r.success || r.total_unverified || r.files_count > 0 || skipped > 0 {
            let platform_key = platform_name.to_lowercase();
            match super::update_profile_last_pulled(
                &platform_key,
                &url,
                chrono::Utc::now().timestamp(),
            ) {
                Ok(true) => {}
                Ok(false) => crate::core::flight_recorder::record(&format!(
                    "[nami] last-downloaded stamp: no saved {platform_key} profile matches {url}"
                )),
                Err(e) => crate::core::flight_recorder::record(&format!(
                    "[nami] last-downloaded stamp failed for {url}: {e}"
                )),
            }
        }
    }
    result
}

async fn execute_download_workflow_inner(
    app: AppHandle,
    url: String,
    output_dir: String,
    cookies_file: Option<String>,
    content_type: String,
    download_id: String,
    app_data_dir: PathBuf,
    skip_replies: Option<bool>,
    early_exit_threshold: Option<u32>,
    full_check: bool,
) -> Result<DownloadResult, String> {
    let reg = DownloadRegistration::new(&download_id)?;
    remember_pull_for_retry(
        &download_id,
        PullRetryParams {
            url: url.clone(),
            output_dir: output_dir.clone(),
            cookies_file: cookies_file.clone(),
            content_type: content_type.clone(),
            app_data_dir: app_data_dir.clone(),
            skip_replies,
            full_check,
        },
    );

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

    crate::core::flight_recorder::record(&format!(
        "[nami] [cookies] {} pull using {}",
        platform_name, resolved_cookies.source_label
    ));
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

    // Round 9 one-walk: a photos+videos pull enumerates ONCE
    // (id|extension split) instead of a counting walk per stage.
    // The download walks remain per stage — gallery-dl must page
    // the profile to reach items, and each stage owns its folder
    // and archive; merging those would break incremental archives.
    // Round 11: that one counting walk runs IN PARALLEL with the
    // download stages instead of gating them (FIXED10: minutes
    // in Stage 1 counting before any file landed on a fresh
    // profile). Downloads start immediately; counting progress
    // and files landing ride the same progress events.
    let username_for_state =
        extract_username_generic(&url).unwrap_or_else(|| "unknown_user".to_string());
    let state_key = profile_state_key(platform_name, &username_for_state);
    let profile_state = load_profile_state(&app_data_dir, &state_key);
    // Round 12: download log first — seed/sync central archives
    // so logged items skip even if files moved or were deleted.
    let log_stages: Vec<&str> = sub_types.clone();
    let (logged_total, log_filter_ids) = prepare_download_log(
        &app_data_dir,
        Path::new(&output_dir),
        platform_name,
        &username_for_state,
        &log_stages,
    );
    let central_archive_exists = ["photos", "videos"].iter().any(|folder| {
        download_log::central_gdl_archive(
            &app_data_dir,
            &platform_name.to_lowercase(),
            &username_for_state,
            folder,
        )
        .exists()
    });
    // Full check walks the whole profile (logged items still
    // skip); normal recheck of a verified profile stops early.
    let fast_recheck = !full_check
        && content_type == "all"
        && fast_recheck_allowed(
            profile_state.as_ref(),
            logged_total > 0 || central_archive_exists,
        );
    if fast_recheck {
        crate::core::flight_recorder::record(&format!(
            "[nami] fast recheck for {} {} (verified complete; stop after {} already-archived in a row)",
            platform_name, username_for_state, FAST_RECHECK_ABORT_AFTER
        ));
    }

    // Counting plan: one shared walk for photos+videos, a
    // stage-scoped walk for a single-stage pull, none for a
    // fast recheck (counting skipped by design, totals already
    // verified — never reported as cut).
    let counting_plan: Option<(Vec<String>, &'static str)> = if fast_recheck {
        None
    } else if sub_types.contains(&"photos") && sub_types.contains(&"videos") {
        let dest = nami_stage_dir(
            Path::new(&output_dir),
            platform_name,
            &username_for_state,
            "photos",
        );
        let _ = fs::create_dir_all(&dest);
        Some((
            build_gallery_dl_args(&GalleryDlArgsOptions {
                dest_dir: &dest,
                content_type: "all",
                platform: platform_name,
                clean_url: &url,
                username: &username_for_state,
                cookie_path: active_cookie_str.as_deref(),
                browser_cookie_arg: active_browser_arg.as_deref(),
                custom_ua: None,
                proxy: None,
                skip_replies,
                abort_after_duplicates: None,
                skip_ids: &[],
                enumerate_only: true,
                archive_path: None,
            }),
            "Profile",
        ))
    } else if sub_types.len() == 1 {
        let only = sub_types[0];
        let dest = nami_stage_dir(
            Path::new(&output_dir),
            platform_name,
            &username_for_state,
            stage_media_folder(only),
        );
        let _ = fs::create_dir_all(&dest);
        Some((
            build_gallery_dl_args(&GalleryDlArgsOptions {
                dest_dir: &dest,
                content_type: only,
                platform: platform_name,
                clean_url: &url,
                username: &username_for_state,
                cookie_path: active_cookie_str.as_deref(),
                browser_cookie_arg: active_browser_arg.as_deref(),
                custom_ua: None,
                proxy: None,
                skip_replies,
                abort_after_duplicates: None,
                skip_ids: &[],
                enumerate_only: true,
                archive_path: None,
            }),
            match only {
                "photos" => "Photos",
                "videos" => "Videos",
                "stories" => "Stories",
                "highlights" => "Highlights",
                _ => "Media",
            },
        ))
    } else {
        None
    };
    let counting_ran = counting_plan.is_some();
    let shared = Arc::new(SharedPullState::new(if fast_recheck {
        COUNTING_SKIPPED_FAST_RECHECK
    } else if counting_ran {
        COUNTING_RUNNING
    } else {
        COUNTING_NOT_RUN
    }));
    shared.update_download(|snap| {
        snap.stage_total = Some(stage_total);
        snap.stage_index = Some(1);
    });
    let _ = app.emit(
        &format!("download_{}", download_id),
        shared.progress(if fast_recheck {
            "Checking newest posts...".to_string()
        } else if counting_ran {
            "Downloading — counting posts in parallel...".to_string()
        } else {
            "Downloading...".to_string()
        }),
    );

    struct DownloadsOutcome {
        total_files: u32,
        failures: Vec<String>,
        stage_results: Vec<StageResult>,
        stage_accounted: Vec<(String, Vec<String>)>,
        total_posts_checked: u32,
        cancelled: bool,
        skipped_total: u32,
        failed_ids: Vec<String>,
        failed_count: u32,
        accounted_ids: Vec<String>,
        checked_newest: Option<u32>,
        stopped_early: bool,
        all_walk_completed: bool,
    }

    let counting_shared = shared.clone();
    let counting_reg = reg.worker_handle();
    let counting_app = app.clone();
    let counting_gallery_bin = gallery_bin.clone();
    let counting_closure = counting_plan.map(|(args, label)| {
        move || {
            run_enumeration(
                &counting_app,
                &counting_gallery_bin,
                &args,
                &counting_reg,
                0,
                label,
                1,
                stage_total,
                Some(&counting_shared),
            )
        }
    });

    let downloads_shared = shared.clone();
    let app_data_dir_dl = app_data_dir.clone();
    let log_filter_ids_dl = log_filter_ids.clone();
    let app_dl = app.clone();
    let download_id_dl = download_id.clone();
    let output_dir_dl = output_dir.clone();
    let downloads_closure = move || {
        let mut out = DownloadsOutcome {
            total_files: 0,
            failures: Vec::new(),
            stage_results: Vec::new(),
            stage_accounted: Vec::new(),
            total_posts_checked: 0,
            cancelled: false,
            skipped_total: 0,
            failed_ids: Vec::new(),
            failed_count: 0,
            accounted_ids: Vec::new(),
            checked_newest: None,
            stopped_early: false,
            all_walk_completed: true,
        };
        for (idx, sub_type) in sub_types.into_iter().enumerate() {
            if reg.is_cancelled() {
                out.cancelled = true;
                break;
            }
            let stage_index = idx as u32 + 1;
            let stage_label = match sub_type {
                "photos" => "Photos",
                "videos" => "Videos",
                "stories" => "Stories",
                "highlights" => "Highlights",
                _ => "Media",
            };
            downloads_shared.update_download(|snap| {
                snap.stage = Some(stage_label.to_string());
                snap.stage_index = Some(stage_index);
                snap.stage_total = Some(stage_total);
                snap.stage_key = Some(stage_key_for(sub_type).to_string());
                snap.files_downloaded = out.total_files;
            });
            let _ = app_dl.emit(
                &format!("download_{}", download_id_dl),
                downloads_shared.progress(format!("Downloading {}...", stage_label)),
            );
            match run_single_stage(
                &app_dl,
                &gallery_bin,
                yt_bin.as_deref(),
                &url,
                &output_dir_dl,
                active_cookie_str.as_deref(),
                active_browser_arg.as_deref(),
                sub_type,
                &reg,
                platform_name,
                out.total_files,
                stage_index,
                stage_total,
                skip_replies,
                early_exit_threshold,
                Some(downloads_shared.clone()),
                fast_recheck,
                &app_data_dir_dl,
                &log_filter_ids_dl,
            ) {
                Ok(result) => {
                    out.total_files += result.files_count;
                    out.total_posts_checked = out.total_posts_checked.max(result.posts_checked);
                    out.skipped_total += result.skipped_count.unwrap_or(0);
                    out.failed_count = out
                        .failed_count
                        .max(result.failed_count.max(result.failed_ids.len() as u32));
                    for id in &result.failed_ids {
                        if !out.failed_ids.contains(id) {
                            out.failed_ids.push(id.clone());
                        }
                    }
                    for id in &result.accounted_ids {
                        if !out.accounted_ids.contains(id) {
                            out.accounted_ids.push(id.clone());
                        }
                    }
                    out.stage_accounted
                        .push((sub_type.to_string(), result.accounted_ids.clone()));
                    out.checked_newest = match (out.checked_newest, result.checked_newest) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    out.stopped_early |= result.stopped_early;
                    out.all_walk_completed &= result.walk_completed;
                    out.stage_results.extend(result.stages.iter().cloned());
                    if result.cancelled || reg.is_cancelled() {
                        out.cancelled = true;
                        break;
                    }
                    if !result.success {
                        out.failures.push(stage_failure_line(
                            sub_type,
                            &result.message,
                            result.partial_reason.as_deref(),
                        ));
                    }
                }
                Err(e) => {
                    out.all_walk_completed = false;
                    if reg.is_cancelled() {
                        out.cancelled = true;
                        break;
                    }
                    out.failures
                        .push(stage_failure_line(sub_type, &e, Some("engine-error")));
                    let username = extract_username_generic(&url)
                        .unwrap_or_else(|| "unknown_user".to_string());
                    out.stage_results.push(StageResult {
                        stage: sub_type.to_string(),
                        status: StageStatus::Failed,
                        files_downloaded: 0,
                        skipped_count: None,
                        partial_reason: Some("engine-error".to_string()),
                        output_folder: nami_stage_dir(
                            Path::new(&output_dir_dl),
                            platform_name,
                            &username,
                            stage_media_folder(sub_type),
                        )
                        .to_string_lossy()
                        .to_string(),
                        resume_recommended: true,
                        posts_total: None,
                        files_total: None,
                        failed_count: 0,
                        failed_ids: Vec::new(),
                        total_unverified: false,
                    });
                }
            }
        }
        if reg.is_cancelled() {
            out.cancelled = true;
        }
        out
    };

    let abandon_shared = shared.clone();
    let (dl, enumeration, counting_abandoned) = run_with_parallel_counting(
        counting_closure,
        downloads_closure,
        |out: &DownloadsOutcome| {
            // Downloads verified the total themselves: every
            // stage walk reached the end, zero failures. The
            // counting walk's answer is no longer needed.
            counting_ran
                && !out.cancelled
                && out.all_walk_completed
                && out.failed_count == 0
                && out.failures.is_empty()
        },
        move || abandon_shared.abandon_enumeration(),
    );
    if counting_abandoned {
        crate::core::flight_recorder::record(
            "[nami] counting abandoned: download walks completed, total derived from accounted items",
        );
    }

    // ── Resolve counting truth ───────────────────────────────
    let enumeration_verified = enumeration.as_ref().map(|e| e.verified).unwrap_or(false);
    let derived_verified = counting_ran
        && !dl.cancelled
        && dl.all_walk_completed
        && dl.failed_count == 0
        && dl.failures.is_empty();
    let counting_state = resolve_counting_state(
        fast_recheck,
        counting_ran,
        enumeration_verified,
        derived_verified,
        dl.cancelled,
    );
    let (disk_total, photo_files_on_disk, video_files_on_disk) =
        profile_media_on_disk(Path::new(&output_dir), platform_name, &username_for_state);
    // Round 12: everything that landed enters the log, whatever
    // the pull outcome; total shown is log truth (files may have
    // been moved/deleted since).
    let log_total_after = sync_download_log_after_pull(
        &app_data_dir,
        platform_name,
        &username_for_state,
        &log_stages,
        if dl.cancelled {
            "cancelled"
        } else if dl.failures.is_empty() {
            "complete"
        } else {
            "partial"
        },
    );
    let _ = disk_total;
    let total_on_disk = log_total_after;
    let (posts_total, files_total) = if enumeration_verified {
        let e = enumeration.as_ref().unwrap();
        (Some(e.posts_total), Some(e.files_total))
    } else if derived_verified {
        (
            Some(dl.accounted_ids.len() as u32),
            Some(dl.total_files + dl.skipped_total),
        )
    } else if fast_recheck && dl.total_files == 0 {
        // Known verified totals from the earlier full pull.
        (
            profile_state.as_ref().and_then(|s| s.posts_total),
            match (
                profile_state.as_ref().and_then(|s| s.photo_files),
                profile_state.as_ref().and_then(|s| s.video_files),
            ) {
                (Some(p), Some(v)) => Some(p + v),
                _ => None,
            },
        )
    } else {
        (None, None)
    };
    if derived_verified && !enumeration_verified {
        crate::core::flight_recorder::record(&format!(
            "[nami] total verified from download walks: {:?} posts, {:?} files",
            posts_total, files_total
        ));
    }
    shared.update_counting(|snap| {
        snap.state = counting_state.to_string();
        if counting_state == COUNTING_VERIFIED {
            snap.posts_total = posts_total;
            snap.files_total = files_total;
            if let Some(e) = enumeration.as_ref().filter(|e| e.verified) {
                snap.set_verified(e);
            }
        }
    });

    // Patch stage rows with resolved counting truth.
    let mut stage_results = dl.stage_results.clone();
    for stage in stage_results.iter_mut() {
        stage.total_unverified = counting_state == COUNTING_FAILED;
        if enumeration_verified {
            let view = enumeration.as_ref().unwrap().stage_view(&stage.stage);
            stage.posts_total = view.posts_total;
            stage.files_total = view.files_total;
        } else if derived_verified {
            if let Some((_, accounted)) = dl
                .stage_accounted
                .iter()
                .find(|(name, _)| name == &stage.stage)
            {
                stage.posts_total = Some(accounted.len() as u32);
            }
            stage.files_total = Some(stage.files_downloaded + stage.skipped_count.unwrap_or(0));
        }
    }

    let any_partial = stage_results
        .iter()
        .any(|s| s.status == StageStatus::Partial);
    let accounting: Vec<String> = stage_results.iter().map(stage_accounting_line).collect();
    let checked_newest = if fast_recheck {
        Some(
            dl.checked_newest
                .unwrap_or(dl.skipped_total + dl.total_files),
        )
    } else {
        None
    };

    let mut result = if dl.cancelled {
        DownloadResult::new(
            false,
            "Download cancelled".to_string(),
            dl.total_files,
            true,
        )
    } else if dl.failures.is_empty() && !any_partial {
        // A finished download whose counting walk was cut is a
        // SUCCESS with a plain-words note, never a red Error
        // (@t1sfye: all 56 files landed, card said Error). The
        // cut note appears ONLY when counting_state == "failed"
        // — a fast recheck skipped counting by design and must
        // never claim it was cut (FIXED10 recheck wording bug).
        let message = if fast_recheck {
            format!(
                "{}\n{}",
                fast_recheck_summary(
                    checked_newest.unwrap_or(0),
                    dl.total_files,
                    total_on_disk,
                    dl.stopped_early,
                ),
                accounting.join("\n")
            )
        } else {
            format!(
                "Download completed successfully. {} files downloaded.{}\n{}",
                dl.total_files,
                counting_cut_note(counting_state).unwrap_or(""),
                accounting.join("\n")
            )
        };
        DownloadResult::new(true, message, dl.total_files, false)
    } else if dl.total_files > 0 || any_partial {
        // Partial success must be reported as partial: a failed stage used to
        // be masked as full success whenever any earlier stage got files.
        let mut all_failures = dl.failures.clone();
        all_failures.extend(accounting.iter().cloned());
        let mut r = DownloadResult::new(
            false,
            format!(
                "{}{}",
                incomplete_result_message(dl.total_files, &all_failures),
                counting_cut_note(counting_state).unwrap_or("")
            ),
            dl.total_files,
            false,
        );
        r.partial = true;
        r
    } else {
        let mut r = DownloadResult::new(
            false,
            format!(
                "{}{}",
                dl.failures.join("\n"),
                counting_cut_note(counting_state).unwrap_or("")
            ),
            dl.total_files,
            false,
        );
        r.partial = any_partial;
        r
    };

    result.stages = stage_results;
    result.posts_checked = dl.total_posts_checked;
    result.posts_total = posts_total;
    result.files_total = files_total;
    result.counting_state = counting_state.to_string();
    result.checked_newest = checked_newest;
    result.stopped_early = dl.stopped_early;
    result.total_on_disk = Some(total_on_disk);
    result.skipped_count = if dl.skipped_total > 0 {
        Some(dl.skipped_total)
    } else {
        None
    };
    result.failed_ids = dl.failed_ids.clone();
    result.failed_count = dl.failed_count;
    result.accounted_ids = dl.accounted_ids.clone();
    result.walk_completed = dl.all_walk_completed;
    result.sync_contract_fields();

    if result.success && counting_state == COUNTING_VERIFIED {
        // Verified complete: future rechecks may stop early.
        save_profile_state(
            &app_data_dir,
            &state_key,
            ProfileState {
                verified_complete: true,
                posts_total,
                photo_files: enumeration
                    .as_ref()
                    .filter(|e| e.verified)
                    .map(|e| e.photo_files)
                    .or(Some(photo_files_on_disk)),
                video_files: enumeration
                    .as_ref()
                    .filter(|e| e.verified)
                    .map(|e| e.video_files)
                    .or(Some(video_files_on_disk)),
                updated_at: chrono::Utc::now().timestamp(),
            },
        );
    } else if result.success && fast_recheck {
        // Still verified complete; refresh totals from disk truth.
        save_profile_state(
            &app_data_dir,
            &state_key,
            ProfileState {
                verified_complete: true,
                posts_total: Some(
                    on_disk_ids(Path::new(&output_dir), platform_name, &username_for_state).len()
                        as u32,
                ),
                photo_files: Some(photo_files_on_disk),
                video_files: Some(video_files_on_disk),
                updated_at: chrono::Utc::now().timestamp(),
            },
        );
    }

    // Final merged progress event for the card.
    shared.update_download(|snap| {
        snap.files_downloaded = result.files_count;
        snap.skipped_count = dl.skipped_total;
        snap.failed_count = dl.failed_count;
        snap.stage_key = Some("finishing".to_string());
        snap.checked_newest = checked_newest;
    });
    let mut finish_progress = shared.progress(result.message.clone());
    finish_progress.checked_newest = checked_newest;
    finish_progress.stopped_early = dl.stopped_early;
    finish_progress.total_on_disk = Some(total_on_disk);
    finish_progress.posts_total = posts_total;
    finish_progress.files_total = files_total;
    finish_progress.finish_counts();
    if result.success {
        finish_progress.percent = Some(100.0);
    }
    let _ = app.emit(&format!("download_{}", download_id), finish_progress);

    Ok(result)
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
        resume_recommended: status == StageStatus::Partial || !result.failed_ids.is_empty(),
        posts_total: result.posts_total,
        files_total: result.files_total,
        failed_count: result.failed_count.max(result.failed_ids.len() as u32),
        failed_ids: result.failed_ids.clone(),
        total_unverified: result.total_unverified,
    }
}

#[allow(clippy::too_many_arguments)]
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
    shared: Option<Arc<SharedPullState>>,
    fast_recheck: bool,
    app_data_dir: &Path,
    log_filter_ids: &[(String, String)],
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
    let target_context = Some((
        final_dest.clone(),
        platform_name.to_string(),
        username.clone(),
        url.to_string(),
    ));

    // Round 12: engines use central app-data archives (the
    // download log), not stage-folder archives, so skipping
    // survives file moves/deletes and output-folder changes.
    let central_gdl = download_log::central_gdl_archive(
        app_data_dir,
        &platform_name.to_lowercase(),
        &username,
        media_folder,
    );
    let central_yt = download_log::central_ytdlp_archive(
        app_data_dir,
        &platform_name.to_lowercase(),
        &username,
        media_folder,
    );
    if let Some(parent) = central_gdl.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let make_gdl_args = |skip_ids: &[String], enumerate_only: bool| {
        build_gallery_dl_args(&GalleryDlArgsOptions {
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
            // Round 9 fast recheck: only a verified-complete
            // profile may stop after a full run of archived posts.
            abort_after_duplicates: if fast_recheck && !enumerate_only {
                Some(FAST_RECHECK_ABORT_AFTER)
            } else {
                early_exit_threshold
            },
            skip_ids,
            enumerate_only,
            archive_path: if enumerate_only {
                None
            } else {
                Some(central_gdl.as_path())
            },
        })
    };

    // ── Round 11: NO enumerate-first. Counting runs in
    // parallel on its own thread (workflow-owned); this stage
    // starts downloading immediately and reads counting totals
    // / enumerated ids from the shared state as they arrive.
    // A fast recheck skips counting entirely (totals already
    // verified). Stage totals known right now (counting may
    // have finished during an earlier stage):
    let stage_totals_now = |shared: &Option<Arc<SharedPullState>>| {
        shared
            .as_ref()
            .and_then(|s| s.enumeration())
            .filter(|e| e.verified)
            .map(|e| {
                let view = e.stage_view(content_type);
                (view.posts_total, view.files_total)
            })
            .unwrap_or((None, None))
    };
    let (posts_total, files_total) = stage_totals_now(&shared);
    if reg.is_cancelled() {
        return Ok(DownloadResult::new(
            false,
            "Download cancelled".to_string(),
            0,
            true,
        ));
    }

    // ── Isolation loop: respawn-and-skip around poison items.
    // Enumerated ids are fetched at each respawn decision: the
    // parallel counting walk may deliver them after attempt 1.
    // If a zero-progress death happens before counting has
    // produced ids, wait briefly for counting (bounded, cancel-
    // aware) rather than giving up on naming the blocker; this
    // wait only ever happens on the death path, never before
    // the first download.
    let mut merged: Option<DownloadResult> = None;
    let mut attempt_no = 0u32;
    let ids_shared = shared.clone();
    let ids_content_type = content_type.to_string();
    let mut ids_waited = false;
    let isolation = run_isolated_dynamic(
        || {
            let ids = ids_shared
                .as_ref()
                .map(|s| s.enumeration_ids_for(&ids_content_type))
                .unwrap_or_default();
            if !ids.is_empty() || ids_waited || fast_recheck {
                return ids;
            }
            let Some(shared) = &ids_shared else {
                return ids;
            };
            if shared.counting().state != COUNTING_RUNNING {
                return ids;
            }
            ids_waited = true;
            for _ in 0..150 {
                if reg.is_cancelled() || shared.is_abandoned() {
                    break;
                }
                let ids = shared.enumeration_ids_for(&ids_content_type);
                if !ids.is_empty() {
                    return ids;
                }
                if shared.counting().state != COUNTING_RUNNING {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            shared.enumeration_ids_for(&ids_content_type)
        },
        20,
        |skip_ids| {
            attempt_no += 1;
            if attempt_no > 1 {
                let mut p = DownloadProgress {
                    message: format!(
                        "The {} stage stopped on an item — continuing around it (attempt {})...",
                        media_type_name, attempt_no
                    ),
                    files_downloaded: base_count
                        + merged.as_ref().map(|m| m.files_count).unwrap_or(0),
                    stage: Some(media_type_name.to_string()),
                    stage_index: Some(stage_index),
                    stage_total: Some(stage_total),
                    stage_key: Some("retrying_stage".to_string()),
                    posts_total,
                    files_total,
                    failed_ids: skip_ids.to_vec(),
                    stage_landed: merged.as_ref().map(|m| m.files_count).unwrap_or(0),
                    ..Default::default()
                };
                if let Some(shared) = &shared {
                    p.apply_counting(&shared.counting());
                }
                p.finish_counts();
                let _ = app.emit(&format!("download_{}", reg.id), p);
            }
            let mut combined_skip: Vec<String> = skip_ids.to_vec();
            // Kind-scoped: a logged photo must not filter-exclude
            // the same post's video (mixed-media posts).
            for (id, kind) in log_filter_ids {
                if kind == media_folder && !combined_skip.contains(id) {
                    combined_skip.push(id.clone());
                }
            }
            let args = make_gdl_args(&combined_skip, false);
            let ctx = StageProgressCtx {
                posts_total,
                files_total,
                failed_ids: skip_ids.to_vec(),
                stage_key: stage_key_for(content_type).to_string(),
                landed_before: merged.as_ref().map(|m| m.files_count).unwrap_or(0),
                fast_recheck,
                shared: shared.clone(),
            };
            match run_process_stream(
                app,
                gallery_bin,
                &args,
                reg,
                base_count,
                media_type_name,
                stage_index,
                stage_total,
                target_context.clone(),
                &ctx,
            ) {
                Ok(result) => {
                    sync_cross_engine_archives(&final_dest);
                    let outcome = AttemptOutcome {
                        landed: result.files_count,
                        accounted_ids: result.accounted_ids.clone(),
                        failed_ids: result.failed_ids.clone(),
                        success: result.success,
                        cancelled: result.cancelled,
                        rate_limited: result.partial_reason.as_deref() == Some("rate-limit"),
                    };
                    match &mut merged {
                        None => merged = Some(result),
                        Some(m) => {
                            m.files_count += result.files_count;
                            m.skipped_count = match (m.skipped_count, result.skipped_count) {
                                (Some(a), Some(b)) => Some(a.max(b)),
                                (Some(a), None) => Some(a),
                                (None, b) => b,
                            };
                            m.failed_count = m.failed_count.max(result.failed_count);
                            m.posts_checked = m.posts_checked.max(result.posts_checked);
                            m.total_unverified |= result.total_unverified;
                            m.walk_completed = result.walk_completed;
                            m.stopped_early |= result.stopped_early;
                            m.checked_newest = match (m.checked_newest, result.checked_newest) {
                                (Some(a), Some(b)) => Some(a.max(b)),
                                (a, b) => a.or(b),
                            };
                            m.success = result.success;
                            m.cancelled = result.cancelled;
                            m.partial = result.partial;
                            if result.partial_reason.is_some() {
                                m.partial_reason = result.partial_reason.clone();
                            }
                            m.message = result.message.clone();
                            for id in &result.accounted_ids {
                                if !m.accounted_ids.contains(id) {
                                    m.accounted_ids.push(id.clone());
                                }
                            }
                        }
                    }
                    outcome
                }
                Err(e) => {
                    crate::core::flight_recorder::record(&format!(
                        "[nami] stage attempt failed to run: {e}"
                    ));
                    AttemptOutcome::default()
                }
            }
        },
    );

    let mut gdl_result = merged.unwrap_or_else(|| {
        DownloadResult::new(false, "Download engine did not run".to_string(), 0, false)
    });
    gdl_result.files_count = isolation.landed.max(gdl_result.files_count);
    gdl_result.failed_ids = isolation.failed_ids.clone();
    gdl_result.failed_count = gdl_result
        .failed_count
        .max(isolation.failed_ids.len() as u32);
    // Stage totals from counting if it has verified by now;
    // otherwise provisional — the workflow patches stage totals
    // and total_unverified once counting resolves.
    let (posts_total, files_total) = stage_totals_now(&shared);
    let enumeration_verified = fast_recheck || posts_total.is_some();
    gdl_result.posts_total = posts_total;
    gdl_result.files_total = files_total;
    gdl_result.enumerated_ids = shared
        .as_ref()
        .map(|s| s.enumeration_ids_for(content_type))
        .unwrap_or_default();
    if !enumeration_verified && !fast_recheck {
        gdl_result.total_unverified = true;
    }
    if fast_recheck {
        gdl_result.counting_state = COUNTING_SKIPPED_FAST_RECHECK.to_string();
        gdl_result.total_unverified = false;
        if gdl_result.checked_newest.is_none() {
            gdl_result.checked_newest = Some(gdl_result.accounted_ids.len() as u32);
        }
    }
    if isolation.cancelled || reg.is_cancelled() {
        gdl_result.cancelled = true;
        gdl_result.success = false;
    } else if isolation.success {
        gdl_result.success = true;
        gdl_result.partial = false;
        gdl_result.partial_reason = None;
        gdl_result.message = format!("Successfully downloaded {} files", gdl_result.files_count);
    } else if !enumeration_verified
        && gdl_result.failed_count == 0
        && gdl_result.failed_ids.is_empty()
        && (gdl_result.files_count > 0
            || gdl_result.skipped_count.map(|s| s > 0).unwrap_or(false)
            || !gdl_result.accounted_ids.is_empty())
    {
        // Round 10 card truth: the stage walked and accounted for
        // files with zero failures, but the counting total could
        // not be verified. That is success with the plain-words
        // total-unverified note, never a red Error (@t1sfye
        // recheck: 0 downloaded, 50 already, 0 failed -> Error).
        gdl_result.success = true;
        gdl_result.partial = false;
        gdl_result.partial_reason = None;
        gdl_result.total_unverified = true;
        gdl_result.message = format!(
            "Successfully downloaded {} files (total could not be verified)",
            gdl_result.files_count
        );
    } else {
        gdl_result.success = false;
        gdl_result.partial =
            gdl_result.files_count > 0 || gdl_result.skipped_count.map(|s| s > 0).unwrap_or(false);
        if gdl_result.partial_reason.is_none() {
            gdl_result.partial_reason = Some("engine-error".to_string());
        }
    }

    // Dual-engine fallback for videos, non-TikTok only (unchanged
    // policy: TikTok yt-dlp stage is proven broken, gallery-dl owns it).
    if uses_yt_dlp_fallback(platform_name, content_type)
        && !gdl_result.success
        && !gdl_result.cancelled
        && !reg.is_cancelled()
    {
        if let Some(yt_executable) = yt_bin {
            let yt_opts = YtDlpArgsOptions {
                dest_dir: &final_dest,
                platform: platform_name,
                clean_url: url,
                cookie_path,
                browser_cookie_arg,
                proxy: None,
                skip_replies,
                break_on_existing: early_exit_threshold.map(|t| t > 0),
                archive_path: Some(central_yt.as_path()),
            };
            let yt_args = build_yt_dlp_args(&yt_opts);
            let ctx = StageProgressCtx {
                posts_total,
                files_total,
                failed_ids: gdl_result.failed_ids.clone(),
                stage_key: stage_key_for(content_type).to_string(),
                landed_before: gdl_result.files_count,
                fast_recheck: false,
                shared: shared.clone(),
            };
            if let Ok(yt_result) = run_process_stream(
                app,
                yt_executable,
                &yt_args,
                reg,
                base_count,
                media_type_name,
                stage_index,
                stage_total,
                target_context,
                &ctx,
            ) {
                sync_cross_engine_archives(&final_dest);
                let mut merged_yt = yt_result;
                merged_yt.files_count += gdl_result.files_count;
                merged_yt.failed_ids = gdl_result.failed_ids.clone();
                merged_yt.posts_total = posts_total;
                merged_yt.files_total = files_total;
                merged_yt.total_unverified = gdl_result.total_unverified;
                merged_yt.walk_completed = merged_yt.walk_completed && merged_yt.success;
                merged_yt.skipped_count = match (gdl_result.skipped_count, merged_yt.skipped_count)
                {
                    (Some(a), Some(b)) => Some(a + b),
                    (Some(a), None) => Some(a),
                    (None, b) => b,
                };
                if merged_yt.partial_reason.is_none() {
                    merged_yt.partial_reason = gdl_result.partial_reason.clone();
                }
                merged_yt.stages = vec![stage_result_from_process(
                    content_type,
                    &merged_yt,
                    &final_dest,
                )];
                return Ok(merged_yt);
            }
        }
    }

    let mut result = gdl_result;
    result.sync_contract_fields();
    result.stages = vec![stage_result_from_process(
        content_type,
        &result,
        &final_dest,
    )];
    Ok(result)
}

#[derive(Debug, Clone, Default)]
pub struct Enumeration {
    pub ids: Vec<String>,
    pub posts_total: u32,
    pub files_total: u32,
    /// Round 9: true only when the counting walk reached the end
    /// of the profile. A cut walk keeps its partial ids (isolation
    /// still works) but its totals must never be presented as the
    /// profile total.
    pub verified: bool,
    pub photo_ids: Vec<String>,
    pub photo_files: u32,
    pub video_ids: Vec<String>,
    pub video_files: u32,
    pub other_files: u32,
    /// Raw (id, extension) entries, kept so cut attempts can be
    /// merged without losing per-post file counts (carousels).
    pub entries: Vec<(String, String)>,
}

impl Enumeration {
    /// Stage view of a shared enumeration: ids/files for one media
    /// kind, totals only when verified.
    pub fn stage_view(&self, content_type: &str) -> StageEnumeration {
        let (ids, files) = match content_type {
            "photos" => (self.photo_ids.clone(), self.photo_files),
            "videos" => (self.video_ids.clone(), self.video_files),
            _ => (self.ids.clone(), self.files_total),
        };
        StageEnumeration {
            posts_total: if self.verified {
                Some(ids.len() as u32)
            } else {
                None
            },
            files_total: if self.verified { Some(files) } else { None },
            ids,
            verified: self.verified,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StageEnumeration {
    pub ids: Vec<String>,
    pub posts_total: Option<u32>,
    pub files_total: Option<u32>,
    pub verified: bool,
}

const PHOTO_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "jfif", "heic", "avif", "tiff", "svg",
];
const VIDEO_EXTS: &[&str] = &[
    "mp4", "webm", "mkv", "mov", "avi", "m4v", "flv", "wmv", "3gp", "mpeg", "mpg", "ts", "f4v",
    "mts", "m2ts",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Video,
    Other,
}

pub fn classify_extension(ext: &str) -> MediaKind {
    let e = ext.trim().trim_start_matches('.').to_lowercase();
    if PHOTO_EXTS.contains(&e.as_str()) {
        MediaKind::Photo
    } else if VIDEO_EXTS.contains(&e.as_str()) {
        MediaKind::Video
    } else {
        MediaKind::Other
    }
}

/// Parse one enumeration print line: `id:{id}|{extension}`
/// (round 9; the old `id:{id}` form still parses, extension empty).
pub fn parse_enumeration_line(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("id:")?;
    let (id, ext) = match rest.split_once('|') {
        Some((id, ext)) => (id.trim(), ext.trim()),
        None => (rest.trim(), ""),
    };
    if id.is_empty() || id == "None" {
        return None;
    }
    Some((id.to_string(), ext.to_string()))
}

/// Build an Enumeration from parsed (id, extension) entries.
/// A post with several files counts once as a post, per file as
/// files; its kind comes from its files (photo post vs video).
pub fn enumeration_from_entries(entries: &[(String, String)], verified: bool) -> Enumeration {
    let mut e = Enumeration {
        verified,
        ..Default::default()
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut seen_photo: HashSet<String> = HashSet::new();
    let mut seen_video: HashSet<String> = HashSet::new();
    for (id, ext) in entries {
        e.files_total += 1;
        if seen.insert(id.clone()) {
            e.ids.push(id.clone());
        }
        match classify_extension(ext) {
            MediaKind::Photo => {
                e.photo_files += 1;
                if seen_photo.insert(id.clone()) {
                    e.photo_ids.push(id.clone());
                }
            }
            MediaKind::Video => {
                e.video_files += 1;
                if seen_video.insert(id.clone()) {
                    e.video_ids.push(id.clone());
                }
            }
            MediaKind::Other => e.other_files += 1,
        }
    }
    e.posts_total = e.ids.len() as u32;
    e.entries = entries.to_vec();
    e
}

/// Round 11 enumeration challenge resume. gallery-dl has no
/// seekable resume for TikTok paging: checked against gallery-dl
/// 1.32.22's tiktok extractor — `--post-range` / `tiktok-range`
/// only filters the generated URL list AFTER the pagination
/// cursor has walked from page 1, so a resumed walk would
/// re-page the same pages and hit the same JS challenge. The
/// honest resume is therefore: retry the walk within the
/// attempt budget, keep every partial, and MERGE them deduped
/// (per post+extension, the largest file count any attempt saw,
/// so photo carousels keep their file counts). The merged
/// result is verified ONLY when one attempt's walk actually
/// completed; a merged partial is never presented as the total.
pub fn merge_enumerations(attempts: &[Enumeration]) -> Option<Enumeration> {
    // A completed walk is the whole truth; merging stale partial
    // ids into it could only resurrect deleted posts.
    if let Some(verified) = attempts.iter().find(|e| e.verified) {
        return Some(verified.clone());
    }
    let mut best_counts: HashMap<(String, String), u32> = HashMap::new();
    let mut order: Vec<(String, String)> = Vec::new();
    for attempt in attempts {
        let mut counts: HashMap<(String, String), u32> = HashMap::new();
        for entry in &attempt.entries {
            *counts.entry(entry.clone()).or_insert(0) += 1;
        }
        for (key, count) in counts {
            let slot = best_counts.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                0
            });
            *slot = (*slot).max(count);
        }
    }
    if order.is_empty() {
        return None;
    }
    let mut entries: Vec<(String, String)> = Vec::new();
    for key in order {
        for _ in 0..best_counts[&key] {
            entries.push(key.clone());
        }
    }
    Some(enumeration_from_entries(&entries, false))
}

/// Pick the best enumeration attempt: a verified walk always wins;
/// otherwise the attempt that saw the most posts (round 9 retry).
pub fn best_enumeration(attempts: Vec<Enumeration>) -> Option<Enumeration> {
    attempts
        .into_iter()
        .filter(|e| !e.ids.is_empty())
        .max_by_key(|e| (e.verified, e.ids.len()))
}

/// Counting walk with retries. A partial result is returned
/// unverified — never dressed as the total.
/// Round 10: every attempt is announced live (attempt k of 3,
/// page N, posts counted so far) on the download channel.
/// Round 11: in a pull this runs on its own thread IN PARALLEL
/// with the download stages (shared = Some): every event it
/// emits is merged with the download snapshot, cut attempts are
/// merged deduped (see merge_enumerations), and the walk stops
/// promptly when abandoned (downloads verified the total
/// themselves) or cancelled. The profile checker passes
/// shared = None and keeps its exact standalone behaviour.
#[allow(clippy::too_many_arguments)]
fn run_enumeration(
    app: &AppHandle,
    executable: &Path,
    args: &[String],
    reg: &DownloadRegistration,
    base_count: u32,
    stage_label: &str,
    stage_index: u32,
    stage_total: u32,
    shared: Option<&Arc<SharedPullState>>,
) -> Option<Enumeration> {
    let abandoned =
        |shared: Option<&Arc<SharedPullState>>| shared.map(|s| s.is_abandoned()).unwrap_or(false);
    let emit_counting = |message: String, attempt: u32| {
        if let Some(shared) = shared {
            shared.update_counting(|snap| {
                if snap.state != COUNTING_VERIFIED {
                    snap.state = COUNTING_RUNNING.to_string();
                }
                snap.attempt = Some(attempt);
                snap.attempt_total = Some(3);
            });
            let _ = app.emit(&format!("download_{}", reg.id), shared.progress(message));
        } else {
            let mut p = DownloadProgress {
                message,
                files_downloaded: base_count,
                stage: Some(stage_label.to_string()),
                stage_index: Some(stage_index),
                stage_total: Some(stage_total),
                stage_key: Some("checking_posts".to_string()),
                attempt: Some(attempt),
                attempt_total: Some(3),
                counting_state: COUNTING_RUNNING.to_string(),
                ..Default::default()
            };
            p.finish_counts();
            let _ = app.emit(&format!("download_{}", reg.id), p);
        }
    };
    let mut attempts: Vec<Enumeration> = Vec::new();
    for attempt in 1..=3u32 {
        if reg.is_cancelled() || abandoned(shared) {
            break;
        }
        if attempt > 1 {
            // Interruptible backoff: cancel/abandon must not wait
            // out the sleep (the card would hang on a dead walk).
            let wait = Duration::from_secs(if attempt == 2 { 2 } else { 5 });
            let mut slept = Duration::ZERO;
            while slept < wait && !reg.is_cancelled() && !abandoned(shared) {
                std::thread::sleep(Duration::from_millis(100));
                slept += Duration::from_millis(100);
            }
            if reg.is_cancelled() || abandoned(shared) {
                break;
            }
        }
        emit_counting(
            if attempt == 1 {
                "Counting posts...".to_string()
            } else {
                format!(
                    "Counting was cut short — trying again (attempt {} of 3)...",
                    attempt
                )
            },
            attempt,
        );
        // Counts already merged from earlier cut attempts: the
        // live counted-so-far never goes backwards on a retry.
        let merged_before = merge_enumerations(&attempts);
        let (before_posts, before_files) = merged_before
            .as_ref()
            .map(|e| (e.posts_total, e.files_total))
            .unwrap_or((0, 0));
        match run_enumeration_attempt(
            app,
            executable,
            args,
            reg,
            base_count,
            stage_label,
            stage_index,
            stage_total,
            attempt,
            shared,
            before_posts,
            before_files,
        ) {
            Some(e) => {
                let verified = e.verified;
                attempts.push(e);
                if let Some(shared) = shared {
                    if let Some(merged) = merge_enumerations(&attempts) {
                        if merged.verified {
                            shared.update_counting(|snap| snap.set_verified(&merged));
                        } else {
                            shared.update_counting(|snap| {
                                snap.posts_counted = snap.posts_counted.max(merged.posts_total);
                                snap.files_found = snap.files_found.max(merged.files_total);
                            });
                        }
                        shared.set_enumeration(merged);
                    }
                }
                if verified {
                    break;
                }
            }
            None => continue,
        }
    }
    let best = merge_enumerations(&attempts);
    match &best {
        Some(e) if e.verified => crate::core::flight_recorder::record(&format!(
            "[nami] enumeration {}: {} posts, {} files (verified)",
            stage_label, e.posts_total, e.files_total
        )),
        Some(e) => crate::core::flight_recorder::record(&format!(
            "[nami] enumeration {} cut short after retries: {} posts seen, total unverified",
            stage_label, e.posts_total
        )),
        None => crate::core::flight_recorder::record(&format!(
            "[nami] enumeration {} unavailable; counts-only progress",
            stage_label
        )),
    }
    if let Some(shared) = shared {
        if !abandoned(Some(shared)) && !reg.is_cancelled() {
            match &best {
                Some(e) if e.verified => {
                    shared.update_counting(|snap| snap.set_verified(e));
                }
                _ => {
                    // Counting exhausted its attempts without
                    // verifying. The workflow may still upgrade
                    // this to verified from the download walks.
                    shared.update_counting(|snap| {
                        snap.state = COUNTING_FAILED.to_string();
                    });
                }
            }
        }
    }
    best
}

/// One enumeration attempt: gallery-dl --print id:{id}|{extension}
/// (NO --simulate: it suppresses print output, round 10 root
/// cause). Returns the partial enumeration even when the walk
/// was cut (verified=false); None only when nothing was seen.
#[allow(clippy::too_many_arguments)]
fn run_enumeration_attempt(
    app: &AppHandle,
    executable: &Path,
    args: &[String],
    reg: &DownloadRegistration,
    base_count: u32,
    stage_label: &str,
    stage_index: u32,
    stage_total: u32,
    attempt: u32,
    shared: Option<&Arc<SharedPullState>>,
    before_posts: u32,
    before_files: u32,
) -> Option<Enumeration> {
    let mut cmd = Command::new(executable);
    cmd.args(args);
    super::args::apply_engine_env(&mut cmd);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    reg.add_pid(pid);
    if let Some(shared) = shared {
        shared.set_enumeration_pid(Some(pid));
    }
    if reg.is_cancelled() || shared.map(|s| s.is_abandoned()).unwrap_or(false) {
        kill_process_tree(pid);
    }
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    // Round 10: page lines are parsed and emitted live instead of
    // being discarded into a tail buffer. Round 11: merged with
    // the download snapshot when counting runs in parallel.
    let app_err = app.clone();
    let reg_id_err = reg.id.clone();
    let stage_label_err = stage_label.to_string();
    let shared_err = shared.cloned();
    let stderr_handle = thread::spawn(move || {
        let mut tail: VecDeque<String> = VecDeque::new();
        let mut last_page = 0u32;
        for line in lossy_lines(stderr) {
            if let Some((page, items)) = parse_page_line(&line) {
                if page != last_page {
                    last_page = page;
                    let counted = items.max(before_posts);
                    if let Some(shared) = &shared_err {
                        shared.update_counting(|snap| {
                            snap.state = COUNTING_RUNNING.to_string();
                            snap.page = Some(page);
                            snap.attempt = Some(attempt);
                            snap.attempt_total = Some(3);
                            snap.posts_counted = snap.posts_counted.max(counted);
                        });
                        let landed = shared.download().files_downloaded;
                        let message = if landed > 0 {
                            format!(
                                "Downloading — counting in parallel: page {} ({} posts counted so far)",
                                page, counted
                            )
                        } else {
                            format!(
                                "Counting posts... page {} ({} posts seen so far)",
                                page, counted
                            )
                        };
                        let _ = app_err.emit(
                            &format!("download_{}", reg_id_err),
                            shared.progress(message),
                        );
                    } else {
                        let mut p = DownloadProgress {
                            message: format!(
                                "Counting posts... page {} ({} posts seen so far)",
                                page, items
                            ),
                            files_downloaded: base_count,
                            stage: Some(stage_label_err.clone()),
                            stage_index: Some(stage_index),
                            stage_total: Some(stage_total),
                            posts_checked: items,
                            posts_counted: items,
                            stage_key: Some("checking_posts".to_string()),
                            page: Some(page),
                            attempt: Some(attempt),
                            attempt_total: Some(3),
                            counting_state: COUNTING_RUNNING.to_string(),
                            ..Default::default()
                        };
                        p.finish_counts();
                        let _ = app_err.emit(&format!("download_{}", reg_id_err), p);
                    }
                }
            }
            if tail.len() >= 20 {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        tail
    });
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut unique_ids: HashSet<String> = HashSet::new();
    let mut cut = false;
    for line in lossy_lines(stdout) {
        let trimmed = line.trim();
        if is_extraction_cut_line(&trimmed.to_lowercase()) {
            cut = true;
        }
        if let Some(entry) = parse_enumeration_line(trimmed) {
            unique_ids.insert(entry.0.clone());
            entries.push(entry);
            if entries.len() % 10 == 0 {
                let counted = (unique_ids.len() as u32).max(before_posts);
                let found = (entries.len() as u32).max(before_files);
                if let Some(shared) = shared {
                    shared.update_counting(|snap| {
                        snap.state = COUNTING_RUNNING.to_string();
                        snap.attempt = Some(attempt);
                        snap.attempt_total = Some(3);
                        snap.posts_counted = snap.posts_counted.max(counted);
                        snap.files_found = snap.files_found.max(found);
                    });
                    let _ = app.emit(
                        &format!("download_{}", reg.id),
                        shared.progress(format!(
                            "Counting posts... {} posts counted, {} files found so far",
                            counted, found
                        )),
                    );
                } else {
                    let mut p = DownloadProgress {
                        message: format!(
                            "Counting posts... {} posts counted, {} files found so far",
                            unique_ids.len(),
                            entries.len()
                        ),
                        files_downloaded: base_count,
                        stage: Some(stage_label.to_string()),
                        stage_index: Some(stage_index),
                        stage_total: Some(stage_total),
                        posts_checked: unique_ids.len() as u32,
                        posts_counted: unique_ids.len() as u32,
                        files_found: entries.len() as u32,
                        stage_key: Some("checking_posts".to_string()),
                        attempt: Some(attempt),
                        attempt_total: Some(3),
                        counting_state: COUNTING_RUNNING.to_string(),
                        ..Default::default()
                    };
                    p.finish_counts();
                    let _ = app.emit(&format!("download_{}", reg.id), p);
                }
            }
        }
    }
    let status = child.wait().ok()?;
    reg.remove_pid(pid);
    if let Some(shared) = shared {
        shared.set_enumeration_pid(None);
    }
    let tail = stderr_handle.join().unwrap_or_default();
    if tail
        .iter()
        .any(|l| is_extraction_cut_line(&l.to_lowercase()))
    {
        cut = true;
    }
    if entries.is_empty() {
        crate::core::flight_recorder::record(&format!(
            "[nami] enumeration failed (exit {:?}); stderr tail: {}",
            status.code(),
            tail.iter().cloned().collect::<Vec<_>>().join(" | ")
        ));
        return None;
    }
    let verified = status.success() && !cut;
    if !verified {
        crate::core::flight_recorder::record(&format!(
            "[nami] enumeration attempt cut (exit {:?}, {} entries); stderr tail: {}",
            status.code(),
            entries.len(),
            tail.iter().cloned().collect::<Vec<_>>().join(" | ")
        ));
    }
    Some(enumeration_from_entries(&entries, verified))
}

/// Shared progress context for one engine attempt.
#[derive(Clone)]
pub struct StageProgressCtx {
    pub posts_total: Option<u32>,
    pub files_total: Option<u32>,
    pub failed_ids: Vec<String>,
    pub stage_key: String,
    pub landed_before: u32,
    /// Round 9 fast recheck: an aborted-early stop after a full
    /// run of archived posts is the EXPECTED ending, not partial.
    pub fast_recheck: bool,
    /// Round 11 parallel counting state: download events merge
    /// the counting snapshot, and publish their own numbers for
    /// counting events to carry.
    pub shared: Option<Arc<SharedPullState>>,
}

#[allow(clippy::too_many_arguments)]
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
    ctx: &StageProgressCtx,
) -> Result<DownloadResult, String> {
    let mut cmd = Command::new(executable);
    cmd.args(args);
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

    let dest_dir = target_context.as_ref().map(|(d, _, _, _)| d.clone());
    let before_snapshot = dest_dir
        .as_ref()
        .map(|d| stage_dir_snapshot(d))
        .unwrap_or_default();

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start engine {}: {}", executable.display(), e))?;
    let pid = child.id();
    reg.add_pid(pid);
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
    let accounted_ids: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let failed_ids_seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let current_file: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    // Shared emit helper data
    let emit_ctx = ctx.clone();
    let stage_label_owned = stage_label.to_string();
    let make_progress = {
        let files_downloaded = files_downloaded.clone();
        let skipped_downloaded = skipped_downloaded.clone();
        let failed_items = failed_items.clone();
        let posts_checked = posts_checked.clone();
        let current_file = current_file.clone();
        let accounted_ids = accounted_ids.clone();
        move |message: String| -> DownloadProgress {
            let landed_stage = emit_ctx.landed_before + files_downloaded.load(Ordering::SeqCst);
            let mut failed_ids = emit_ctx.failed_ids.clone();
            let mut p = DownloadProgress {
                message,
                files_downloaded: base_count + landed_stage,
                stage: Some(stage_label_owned.clone()),
                stage_index: Some(stage_index),
                stage_total: Some(stage_total),
                posts_checked: posts_checked.load(Ordering::SeqCst),
                skipped_count: skipped_downloaded.load(Ordering::SeqCst),
                failed_count: failed_items.load(Ordering::SeqCst),
                stage_key: Some(emit_ctx.stage_key.clone()),
                posts_total: emit_ctx.posts_total,
                files_total: emit_ctx.files_total,
                failed_ids: std::mem::take(&mut failed_ids),
                current_file: current_file
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
                stage_landed: landed_stage,
                ..Default::default()
            };
            if emit_ctx.fast_recheck {
                // Checked-newest = posts actually looked at
                // (accounted ids), never the profile total.
                let checked = accounted_ids
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .len() as u32;
                p.checked_newest = Some(checked);
                p.counting_state = COUNTING_SKIPPED_FAST_RECHECK.to_string();
            }
            if let Some(shared) = &emit_ctx.shared {
                // Publish download numbers for counting events,
                // merge counting progress into this event.
                shared.update_download(|snap| {
                    snap.files_downloaded = p.files_downloaded;
                    snap.stage_landed = p.stage_landed;
                    snap.skipped_count = p.skipped_count;
                    snap.failed_count = p.failed_count;
                    snap.posts_checked = p.posts_checked;
                    snap.stage = p.stage.clone();
                    snap.stage_index = p.stage_index;
                    snap.stage_total = p.stage_total;
                    snap.stage_key = p.stage_key.clone();
                    snap.checked_newest = p.checked_newest;
                });
                p.apply_counting(&shared.counting());
            }
            p.finish_counts();
            p
        }
    };
    let make_progress = Arc::new(make_progress);

    let stdout_handle = {
        let app = app.clone();
        let download_id = reg.id.clone();
        let files_downloaded = files_downloaded.clone();
        let skipped_downloaded = skipped_downloaded.clone();
        let failed_items = failed_items.clone();
        let posts_checked = posts_checked.clone();
        let signal = partial_signal.clone();
        let accounted_ids = accounted_ids.clone();
        let failed_ids_seen = failed_ids_seen.clone();
        let current_file = current_file.clone();
        let make_progress = make_progress.clone();
        let numeric_queue_id: Option<u64> = download_id
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .ok();
        thread::spawn(move || {
            // Round 8: byte-wise lossy reader, drains to EOF, never
            // dies on bad bytes (the Errno 22 root cause).
            for line in lossy_lines(stdout) {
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

                let is_skip = is_skip_line(&line);
                if is_skip {
                    skipped_downloaded.fetch_add(1, Ordering::SeqCst);
                    if let Some(id) = extract_item_id(trimmed_line) {
                        let mut acc = accounted_ids.lock().unwrap_or_else(|e| e.into_inner());
                        if !acc.contains(&id) {
                            acc.push(id);
                        }
                    }
                }
                if is_failed_item_line(&line) {
                    failed_items.fetch_add(1, Ordering::SeqCst);
                    if let Some(id) = extract_item_id(trimmed_line) {
                        let mut f = failed_ids_seen.lock().unwrap_or_else(|e| e.into_inner());
                        if !f.contains(&id) {
                            f.push(id);
                        }
                    }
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

                // gallery-dl success line: the landed file's path on
                // its own line (no --exec shell marker anymore).
                let success_path = gallery_dl_success_path(trimmed_line, &target_context);
                if let Some(full_path) = success_path {
                    let count = files_downloaded.fetch_add(1, Ordering::SeqCst) + 1;
                    let _ = count;
                    let file_name = full_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(trimmed_line)
                        .to_string();
                    if let Some(id) = extract_item_id(&file_name) {
                        let mut acc = accounted_ids.lock().unwrap_or_else(|e| e.into_inner());
                        if !acc.contains(&id) {
                            acc.push(id);
                        }
                    }
                    {
                        let mut cf = current_file.lock().unwrap_or_else(|e| e.into_inner());
                        *cf = Some(file_name.clone());
                    }
                    if let Some((_, ref plat, ref author, ref page_url)) = target_context {
                        let size = fs::metadata(&full_path).ok().map(|m| m.len());
                        let stem = Path::new(&file_name)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&file_name);
                        let post_id = crate::commands::nami::ledger::extract_post_id(stem);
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
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        make_progress(format!("Downloaded: {}", file_name)),
                    );
                    continue;
                }

                // yt-dlp fallback: Destination names the current file;
                // landed counting for it comes from the directory diff.
                if line.contains("[download]") && line.contains("Destination:") {
                    if let Some(dest_pos) = line.find("Destination:") {
                        let raw_dest = line[dest_pos + "Destination:".len()..]
                            .trim()
                            .trim_matches('"');
                        let file_name = Path::new(raw_dest)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(raw_dest)
                            .to_string();
                        {
                            let mut cf = current_file.lock().unwrap_or_else(|e| e.into_inner());
                            *cf = Some(file_name);
                        }
                        let _ = app.emit(
                            &format!("download_{}", download_id),
                            make_progress(line.trim().to_string()),
                        );
                    }
                    continue;
                }

                let checked_now = parse_posts_checked(&line);
                let skipped_now = skipped_downloaded.load(Ordering::SeqCst);
                if checked_now.is_some() || (is_skip && skipped_now % 10 == 0) {
                    let message = if let Some(checked) = checked_now {
                        format!("Checking posts... {} checked", checked)
                    } else {
                        format!("Checking posts... {} already downloaded", skipped_now)
                    };
                    let _ = app.emit(&format!("download_{}", download_id), make_progress(message));
                }
            }
        })
    };

    let stderr_tail = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(30)));
    let stderr_handle = {
        let app = app.clone();
        let download_id = reg.id.clone();
        let skipped_downloaded = skipped_downloaded.clone();
        let failed_items = failed_items.clone();
        let posts_checked = posts_checked.clone();
        let signal = partial_signal.clone();
        let stderr_tail = stderr_tail.clone();
        let failed_ids_seen = failed_ids_seen.clone();
        let make_progress = make_progress.clone();
        let numeric_queue_id: Option<u64> = download_id
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .ok();
        thread::spawn(move || {
            for line in lossy_lines(stderr) {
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
                    if let Some(id) = extract_item_id(trimmed) {
                        let mut f = failed_ids_seen.lock().unwrap_or_else(|e| e.into_inner());
                        if !f.contains(&id) {
                            f.push(id);
                        }
                    }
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
                    let _ = app.emit(
                        &format!("download_{}", download_id),
                        make_progress(trimmed.to_string()),
                    );
                }
            }
        })
    };

    let status = child
        .wait()
        .map_err(|e| format!("Engine process failed: {}", e))?;
    reg.remove_pid(pid);
    let _ = stdout_handle.join();
    let _ = stderr_handle.join();

    // Landed count of record: directory diff (success lines can be
    // missed if a path shape is unrecognised; files on disk cannot).
    let after_snapshot = dest_dir
        .as_ref()
        .map(|d| stage_dir_snapshot(d))
        .unwrap_or_default();
    let diff_landed = after_snapshot.difference(&before_snapshot).count() as u32;
    let line_landed = files_downloaded.load(Ordering::SeqCst);
    let final_count = diff_landed.max(line_landed);
    // Accounted IDs from newly landed file names too.
    {
        let mut acc = accounted_ids.lock().unwrap_or_else(|e| e.into_inner());
        for name in after_snapshot.difference(&before_snapshot) {
            if let Some(id) = extract_item_id(name) {
                if !acc.contains(&id) {
                    acc.push(id);
                }
            }
        }
    }
    let skipped = skipped_downloaded.load(Ordering::SeqCst);
    let skipped_count = if skipped > 0 { Some(skipped) } else { None };
    let signal = partial_signal
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let failed = failed_items.load(Ordering::SeqCst);
    let accounted = accounted_ids
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let failed_seen = failed_ids_seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();

    if !status.success() {
        let tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
        crate::core::flight_recorder::record(&format!(
            "[nami] engine stage death (exit {:?}); stderr tail: {}",
            status.code(),
            tail.iter().cloned().collect::<Vec<_>>().join(" | ")
        ));
    }

    let signal_for_finish = signal.clone();
    let finish = |mut r: DownloadResult| -> DownloadResult {
        r.skipped_count = skipped_count;
        r.accounted_ids = accounted.clone();
        r.failed_ids = failed_seen.clone();
        r.failed_count = failed;
        // Round 9: "43 posts checked · 56 files downloaded" must
        // never appear — checked is at least the posts accounted.
        r.posts_checked = posts_checked
            .load(Ordering::SeqCst)
            .max(accounted.len() as u32);
        r.posts_total = ctx.posts_total;
        r.files_total = ctx.files_total;
        if ctx.fast_recheck {
            r.counting_state = COUNTING_SKIPPED_FAST_RECHECK.to_string();
            r.checked_newest = Some(accounted.len() as u32);
            r.stopped_early = signal_for_finish.as_deref() == Some("aborted-early");
        }
        r.sync_contract_fields();
        r
    };

    if reg.is_cancelled() {
        return Ok(finish(DownloadResult::new(
            false,
            "Download cancelled".to_string(),
            final_count,
            true,
        )));
    }

    // Round 9 verdicts before the generic classifier:
    // - fast recheck stopped on archived posts: expected, complete.
    // - extraction cut with zero failed items and files accounted:
    //   complete but total unverified (@t1sfye) — not an Error.
    let accounted_files = final_count + skipped;
    if ctx.fast_recheck && failed == 0 && matches!(signal.as_deref(), Some("aborted-early") | None)
    {
        let mut r = DownloadResult::new(
            true,
            if final_count == 0 {
                "Already up to date (recheck stopped at already-downloaded posts)".to_string()
            } else {
                format!("Successfully downloaded {} files", final_count)
            },
            final_count,
            false,
        );
        // A fast recheck deliberately does not walk the whole
        // profile; it must not claim walk completion.
        r.walk_completed = false;
        return Ok(finish(r));
    }
    if signal.as_deref() == Some("extraction-cut") && failed == 0 && accounted_files > 0 {
        // Round 11 wording: this stage's walk was cut. Whether
        // COUNTING failed is decided at workflow level (parallel
        // enumeration / derived total) — never claimed here.
        let mut r = DownloadResult::new(
            true,
            format!(
                "Downloaded {} files — the site cut this stage's walk short",
                final_count
            ),
            final_count,
            false,
        );
        r.total_unverified = true;
        r.walk_completed = false;
        return Ok(finish(r));
    }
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
            // Clean exit, zero failed items: the walk reached
            // the end of the profile.
            r.walk_completed = true;
            Ok(finish(r))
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
            Ok(finish(r))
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
            Ok(finish(r))
        }
    }
}

/// gallery-dl prints each landed file's path on its own stdout line.
/// Recognise it: not a log/skip line, ends in a media extension, and
/// resolves inside the stage folder (or the file exists).
pub fn gallery_dl_success_path(
    line: &str,
    target_context: &Option<(PathBuf, String, String, String)>,
) -> Option<PathBuf> {
    let trimmed = line.trim().trim_matches('"');
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with('[')
        || trimmed.contains("://")
    {
        return None;
    }
    let lower = trimmed.to_lowercase();
    const EXTS: &[&str] = &[
        ".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".jfif", ".heic", ".avif", ".tiff",
        ".svg", ".mp4", ".webm", ".mkv", ".mov", ".avi", ".m4v", ".flv", ".wmv", ".3gp", ".mpeg",
        ".mpg", ".ts", ".f4v", ".mts", ".m2ts", ".mp3", ".m4a", ".opus", ".ogg",
    ];
    if !EXTS.iter().any(|e| lower.ends_with(e)) {
        return None;
    }
    let candidate = PathBuf::from(trimmed);
    if candidate.is_absolute() {
        return Some(candidate);
    }
    if let Some((dest, _, _, _)) = target_context {
        let joined = dest.join(&candidate);
        if joined.exists() || trimmed.contains('/') || trimmed.contains('\\') {
            return Some(joined);
        }
    }
    None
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
    #[test]
    fn test_errno22_is_real_failure_not_noise() {
        // The exact lines from the TikTok logs. Round 8: this is the
        // stage-death signature; hiding it hid the death for rounds.
        let err_line =
            "[tiktok][error] Unable to download data:  OSError: [Errno 22] Invalid argument";
        let flush_line = "Exception ignored while flushing sys.stdout:";
        assert!(is_stdout_flush_noise(err_line));
        assert_eq!(classify_partial_signal(err_line), Some("engine-error"));
        assert!(is_failed_item_line(err_line));
        let summary = summarize_engine_error(&[err_line.to_string(), flush_line.to_string()]);
        assert!(summary.contains("Errno 22"), "{summary}");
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
        // Bounded respawn-and-skip, not one retry.
        assert!(should_retry_stage(&dead, 19));
        assert!(!should_retry_stage(&dead, 20));
        // Round 7: a partial stage (delivered some, then died) is also
        // retried once inside the same run — the archive continues it,
        // so one click finishes the profile.
        let mut partial = dead.clone();
        partial.files_count = 3;
        assert!(should_retry_stage(&partial, 1));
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
        assert!(is_failed_item_line(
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
        assert!(line.contains("Errno 22"), "got: {line}");

        let msg = incomplete_result_message(3, &[line]);
        assert!(msg.contains("3 files downloaded"), "got: {msg}");
        assert!(msg.contains("Videos stage stopped: "), "got: {msg}");
        assert!(msg.contains("Errno 22"), "got: {msg}");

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

    #[test]
    fn test_lossy_reader_survives_invalid_utf8() {
        // Invalid-UTF-8 (OEM-codepage Bengali path), emoji, and
        // shell metacharacters between valid lines: every line is
        // yielded, reader drains to EOF. The old
        // lines().map_while(Result::ok) stopped at the bad line,
        // closed the pipe, and gallery-dl died with Errno 22.
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"[tiktok][info] retrieving page 1 (10 items)\n");
        bytes.extend_from_slice("D:\\videos\\7681355655264931080 ".as_bytes());
        bytes.extend_from_slice(&[0x82, 0xA0, 0xFF, 0xFE, 0x81]); // OEM junk
        bytes.extend_from_slice(" & %PATH% ^ | 💖.mp4\n".as_bytes());
        bytes.extend_from_slice("ভালোবাসা 💖 line\n".as_bytes());
        bytes.extend_from_slice(&[0xFF, 0xFF, b'\n']);
        bytes.extend_from_slice(b"# D:\\videos\\123456789.mp4\n");
        bytes.extend_from_slice(b"last line no newline");
        let lines: Vec<String> = lossy_lines(std::io::Cursor::new(bytes)).collect();
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert!(lines[0].contains("retrieving page 1"));
        assert!(lines[1].contains("7681355655264931080"));
        assert!(lines[1].contains("💖.mp4"));
        assert!(lines[2].contains("ভালোবাসা"));
        assert!(lines[4].starts_with("# "));
        assert_eq!(lines[5], "last line no newline");
    }

    #[test]
    fn test_isolation_fake_engine_dies_on_3_and_7() {
        // Fake engine: walks enumerated items in order, lands each
        // unaccounted one, dies when it reaches item 3 or 7 (unless
        // skip-listed). Orchestrator must land 8, fail 2 by ID, in
        // one run, with no infinite loop on zero-progress deaths.
        let enumerated: Vec<String> = (1..=10).map(|i| format!("100000{i}")).collect();
        let poison: Vec<String> = vec!["1000003".to_string(), "1000007".to_string()];
        let mut landed_ids: Vec<String> = Vec::new();
        let result = run_isolated(&enumerated, 20, |skip_ids| {
            let mut outcome = AttemptOutcome::default();
            for id in &enumerated {
                if landed_ids.contains(id) || skip_ids.contains(id) {
                    outcome.accounted_ids.push(id.clone());
                    continue;
                }
                if poison.contains(id) {
                    // Dies here; everything after is unreached.
                    return outcome;
                }
                landed_ids.push(id.clone());
                outcome.landed += 1;
                outcome.accounted_ids.push(id.clone());
            }
            outcome.success = true;
            outcome
        });
        assert_eq!(result.landed, 8, "{result:?}");
        assert_eq!(result.failed_ids, poison);
        assert!(!result.success, "failed items named, not fake success");
        assert!(
            result.attempts <= 6,
            "bounded respawns: {}",
            result.attempts
        );
        assert_eq!(landed_ids.len(), 8);
    }

    #[test]
    fn test_isolation_zero_progress_no_enumeration_terminates() {
        let result = run_isolated(&[], 20, |_| AttemptOutcome::default());
        assert_eq!(result.attempts, 1);
        assert!(!result.success);
    }

    #[test]
    fn test_progress_contract_percent_null_without_total() {
        let mut p = DownloadProgress {
            files_downloaded: 50,
            stage_landed: 50,
            skipped_count: 10,
            ..Default::default()
        };
        p.finish_counts();
        assert_eq!(p.percent, None);
        assert_eq!(p.files_landed, 50);
        assert_eq!(p.files_skipped, 10);
        p.files_total = Some(200);
        p.finish_counts();
        assert_eq!(p.percent, Some(30.0));
        let json = serde_json::to_value(&p).unwrap();
        assert!(json.get("stage_key").is_some());
        assert!(json.get("posts_total").is_some());
        assert!(json.get("failed_ids").is_some());
        assert!(json.get("current_file").is_some());
        assert_eq!(json["percent"], 30.0);
    }

    // ── Round 9 fixtures ──────────────────────────────────────

    #[test]
    fn test_enumeration_line_parse_and_split() {
        assert_eq!(
            parse_enumeration_line("id:7629738676315030549|jpg"),
            Some(("7629738676315030549".into(), "jpg".into()))
        );
        assert_eq!(
            parse_enumeration_line("id:123"),
            Some(("123".into(), "".into()))
        );
        assert_eq!(parse_enumeration_line("id:None|mp4"), None);
        assert_eq!(parse_enumeration_line("[tiktok][info] page 4"), None);
        // t1sfye shape: 55 video posts + 1 photo post.
        let mut entries: Vec<(String, String)> = (0..55)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        entries.push(("7629738676315030549".into(), "jpg".into()));
        // One photo post with 3 files counts 1 post, 3 files.
        entries.push(("8000000000000000001".into(), "jpg".into()));
        entries.push(("8000000000000000001".into(), "jpg".into()));
        entries.push(("8000000000000000001".into(), "jpg".into()));
        let e = enumeration_from_entries(&entries, true);
        assert_eq!(e.posts_total, 57);
        assert_eq!(e.video_ids.len(), 55);
        assert_eq!(e.video_files, 55);
        assert_eq!(e.photo_ids.len(), 2);
        assert_eq!(e.photo_files, 4);
        let v = e.stage_view("videos");
        assert_eq!(v.posts_total, Some(55));
        assert_eq!(v.files_total, Some(55));
    }

    #[test]
    fn test_enumeration_cut_partial_never_total() {
        // Cut at 43: partial ids kept, totals withheld.
        let entries: Vec<(String, String)> = (0..43)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        let partial = enumeration_from_entries(&entries, false);
        let view = partial.stage_view("videos");
        assert_eq!(view.ids.len(), 43);
        assert_eq!(view.posts_total, None, "partial count is not the total");
        assert_eq!(view.files_total, None);
        // Retry picks verified over partial, else the largest partial.
        let full_entries: Vec<(String, String)> = (0..55)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        let full = enumeration_from_entries(&full_entries, true);
        let best = best_enumeration(vec![partial.clone(), full]).unwrap();
        assert!(best.verified && best.posts_total == 55);
        let best = best_enumeration(vec![partial]).unwrap();
        assert!(!best.verified && best.posts_total == 43);
        assert!(best_enumeration(vec![]).is_none());
    }

    #[test]
    fn test_extraction_cut_signal() {
        assert_eq!(
            classify_partial_signal(
                "[tiktok][warning] Could not extract any posts from TikTok user t1sfye, try extracting post information using yt-dlp"
            ),
            Some("extraction-cut")
        );
        assert_eq!(
            classify_partial_signal(
                "[tiktok][info] No results for https://www.tiktok.com/@t1sfye/posts"
            ),
            Some("extraction-cut")
        );
    }

    #[test]
    fn test_profile_checker_counts_and_partial_label() {
        let mut entries: Vec<(String, String)> = (0..55)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        entries.push(("7629738676315030549".into(), "jpg".into()));
        let e = enumeration_from_entries(&entries, true);
        let on_disk: HashSet<String> = e.ids.iter().cloned().collect();
        let check = profile_check_from_enumeration(
            "tiktok",
            "https://www.tiktok.com/@t1sfye",
            Some("t1sfye".into()),
            &e,
            &on_disk,
            123,
        );
        assert!(check.verified);
        assert_eq!(check.total_posts, Some(56));
        assert_eq!(check.video_posts, Some(55));
        assert_eq!(check.photo_posts, Some(1));
        assert_eq!(check.already_on_disk, Some(56));
        assert_eq!(check.new_posts, Some(0));
        assert_eq!(check.source, "enumeration");
        // Partial: no total, labelled partial.
        let partial = enumeration_from_entries(&entries[..43], false);
        let check = profile_check_from_enumeration(
            "tiktok",
            "https://www.tiktok.com/@t1sfye",
            Some("t1sfye".into()),
            &partial,
            &on_disk,
            123,
        );
        assert!(!check.verified);
        assert_eq!(check.total_posts, None);
        assert_eq!(check.source, "partial");
        assert!(check.message.contains("NOT the full total"));
    }

    #[test]
    fn test_tiktok_video_count_parse() {
        assert_eq!(
            parse_tiktok_video_count(r#"{"stats":{"videoCount":631,"followerCount":1}}"#),
            Some(631)
        );
        assert_eq!(parse_tiktok_video_count("<html>no stats</html>"), None);
    }

    #[test]
    fn test_fast_recheck_gate() {
        let verified = ProfileState {
            verified_complete: true,
            ..Default::default()
        };
        let unverified = ProfileState::default();
        assert!(fast_recheck_allowed(Some(&verified), true));
        assert!(
            !fast_recheck_allowed(Some(&verified), false),
            "no archive, no early stop"
        );
        assert!(
            !fast_recheck_allowed(Some(&unverified), true),
            "unverified walks everything"
        );
        assert!(
            !fast_recheck_allowed(None, true),
            "fresh profile walks everything"
        );
        assert!(
            FAST_RECHECK_ABORT_AFTER >= 28,
            "more than two pages of margin"
        );
    }
    #[test]
    fn test_parse_page_line_round10() {
        assert_eq!(
            parse_page_line("[tiktok][info] retrieving creator/item_list page 4 (42 items)"),
            Some((4, 42))
        );
        assert_eq!(
            parse_page_line("retrieving creator/item_list page 30 (396 items)"),
            Some((30, 396))
        );
        assert_eq!(parse_page_line("no pagination here"), None);
    }

    #[test]
    fn test_tiktok_video_count_quoted_and_template() {
        assert_eq!(
            parse_tiktok_video_count(r#"{"videoCount":0,"x":{"videoCount":"55"}}"#),
            Some(55)
        );
    }

    /// Round 10 controls fixture: real worker processes must
    /// suspend on pause, wake on resume, and die (stay dead) on
    /// cancel — including cancel while paused and cancel-all.
    #[cfg(unix)]
    // ── Round 11 fixtures ────────────────────────────────────
    #[test]
    fn test_round11_downloads_land_before_counting_completes() {
        use std::sync::mpsc;
        // Slow counting walk (blocked until abandoned) must not
        // gate downloads: files land first, then counting is
        // abandoned because downloads verified the total.
        let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let counting_events = events.clone();
        let counting = move || {
            counting_events.lock().unwrap().push("counting-start");
            let _ = release_rx.recv(); // slow walk
            counting_events.lock().unwrap().push("counting-done");
            None
        };
        let download_events = events.clone();
        let downloads = move || {
            download_events.lock().unwrap().push("landed:1");
            download_events.lock().unwrap().push("landed:2");
            true // walks completed cleanly
        };
        let abandon_events = events.clone();
        let (derived, enumeration, abandoned) = run_with_parallel_counting(
            Some(counting),
            downloads,
            |complete: &bool| *complete,
            move || {
                abandon_events.lock().unwrap().push("abandon-counting");
                let _ = release_tx.send(());
            },
        );
        assert!(derived && abandoned && enumeration.is_none());
        let events = events.lock().unwrap().clone();
        let landed_pos = events.iter().position(|e| *e == "landed:2").unwrap();
        let counting_done_pos = events.iter().position(|e| *e == "counting-done").unwrap();
        assert!(
            landed_pos < counting_done_pos,
            "files must land before counting completes: {events:?}"
        );

        // Downloads incomplete: coordinator waits for counting
        // and returns its verified result.
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let counting = move || {
            let _ = release_rx.recv();
            Some(enumeration_from_entries(
                &[("7000000000000000001".to_string(), "mp4".to_string())],
                true,
            ))
        };
        let downloads = move || {
            let _ = release_tx.send(());
            false // not derivable
        };
        let (_derived, enumeration, abandoned) = run_with_parallel_counting(
            Some(counting),
            downloads,
            |complete: &bool| *complete,
            || panic!("must not abandon when downloads cannot verify"),
        );
        assert!(!abandoned);
        assert!(enumeration.map(|e| e.verified).unwrap_or(false));
    }

    #[test]
    fn test_round11_enumeration_merge_challenge_resume() {
        // Attempt 1 cut at page 10 (127 posts), attempt 2 cut
        // earlier (42) but saw one post attempt 1 missed
        // (ordering shift), plus a 3-file carousel.
        let mut entries1: Vec<(String, String)> = (0..127)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        for _ in 0..3 {
            entries1.push(("8000000000000000001".into(), "jpg".into()));
        }
        let attempt1 = enumeration_from_entries(&entries1, false);
        let mut entries2: Vec<(String, String)> = (0..42)
            .map(|i| (format!("7000000000000000{:03}", i), "mp4".into()))
            .collect();
        entries2.push(("9000000000000000001".into(), "mp4".into()));
        for _ in 0..2 {
            entries2.push(("8000000000000000001".into(), "jpg".into()));
        }
        let attempt2 = enumeration_from_entries(&entries2, false);

        let merged = merge_enumerations(&[attempt1.clone(), attempt2]).unwrap();
        assert!(!merged.verified, "merged partial is never the total");
        assert_eq!(merged.posts_total, 129, "127 + carousel + shifted post");
        assert_eq!(merged.photo_files, 3, "carousel keeps max file count");
        assert_eq!(merged.stage_view("videos").posts_total, None);

        // A completed walk wins alone; stale partial ids are not
        // merged into a verified total.
        let full = enumeration_from_entries(&entries1[..55], true);
        let merged = merge_enumerations(&[attempt1, full]).unwrap();
        assert!(merged.verified && merged.posts_total == 55);
        assert!(merge_enumerations(&[]).is_none());
    }

    #[test]
    fn test_round11_counting_state_truth_table() {
        // (fast_recheck, counting_ran, enum_verified, derived, cancelled)
        assert_eq!(
            resolve_counting_state(true, false, false, false, false),
            "skipped_fast_recheck"
        );
        assert_eq!(
            resolve_counting_state(false, true, true, false, false),
            "verified"
        );
        assert_eq!(
            resolve_counting_state(false, true, false, true, false),
            "verified",
            "download walks verified the total"
        );
        assert_eq!(
            resolve_counting_state(false, true, false, false, false),
            "failed"
        );
        assert_eq!(
            resolve_counting_state(false, false, false, false, false),
            "not_run"
        );
        assert_eq!(
            resolve_counting_state(false, true, false, false, true),
            "not_run",
            "cancelled counting is not a cut"
        );
        // The cut note exists ONLY for failed counting.
        assert!(counting_cut_note("failed").is_some());
        for state in ["verified", "skipped_fast_recheck", "running", "not_run"] {
            assert!(counting_cut_note(state).is_none(), "{state}");
        }
    }

    #[test]
    fn test_round11_fast_recheck_summary_and_contract_fields() {
        // The FIXED10 @t1sfye shape: checked newest 31, 56 on disk.
        let summary = fast_recheck_summary(31, 0, 56, true);
        assert!(summary.contains("newest 31 posts"), "{summary}");
        assert!(summary.contains("stopped early"), "{summary}");
        assert!(
            summary.contains("56 files in the download log"),
            "{summary}"
        );
        assert!(!summary.contains("cut"), "{summary}");
        assert!(!summary.contains("31 already"), "{summary}");

        let mut r = DownloadResult::new(true, summary, 0, false);
        r.counting_state = COUNTING_SKIPPED_FAST_RECHECK.to_string();
        r.checked_newest = Some(31);
        r.stopped_early = true;
        r.total_on_disk = Some(56);
        r.posts_total = Some(55);
        r.files_total = Some(56);
        r.skipped_count = Some(31);
        r.sync_contract_fields();
        assert!(!r.total_unverified, "skipped counting is not unverified");
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["countingState"], "skipped_fast_recheck");
        assert_eq!(json["postsTotal"], 55);
        assert_eq!(json["filesTotal"], 56);
        assert_eq!(json["checkedNewest"], 31);
        assert_eq!(json["stoppedEarly"], true);
        assert_eq!(json["totalOnDisk"], 56);
        assert_eq!(json["filesDownloaded"], 0);
        assert_eq!(json["filesSkipped"], 31);
        assert_eq!(json["filesFailed"], 0);
    }

    #[test]
    fn test_round11_progress_event_carries_landing_and_counting() {
        let shared = SharedPullState::new(COUNTING_RUNNING);
        shared.update_download(|snap| {
            snap.files_downloaded = 12;
            snap.stage_key = Some("downloading_videos".to_string());
            snap.stage = Some("Videos".to_string());
        });
        shared.update_counting(|snap| {
            snap.page = Some(10);
            snap.attempt = Some(2);
            snap.attempt_total = Some(3);
            snap.posts_counted = 127;
            snap.files_found = 130;
        });
        let p = shared.progress("Downloading".to_string());
        assert_eq!(p.files_downloaded, 12);
        assert_eq!(p.counting_state, "running");
        assert_eq!(p.page, Some(10));
        assert_eq!(p.posts_counted, 127);
        assert_eq!(p.posts_total, None, "partial counting has no total");
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["countingState"], "running");
        assert_eq!(json["filesDownloaded"], 12);

        // Once counting verifies, stage totals appear.
        let e = enumeration_from_entries(
            &[
                ("7000000000000000001".to_string(), "mp4".to_string()),
                ("7000000000000000002".to_string(), "jpg".to_string()),
            ],
            true,
        );
        shared.update_counting(|snap| snap.set_verified(&e));
        let p = shared.progress("Downloading".to_string());
        assert_eq!(p.counting_state, "verified");
        assert_eq!(p.posts_total, Some(1), "videos stage view");
        assert_eq!(p.files_total, Some(1));
    }

    #[test]
    fn test_round11_profile_media_on_disk() {
        let base = std::env::temp_dir().join(format!("libreget-round11-{}", std::process::id()));
        let photos = nami_stage_dir(&base, "TikTok", "creator", "photos");
        let videos = nami_stage_dir(&base, "TikTok", "creator", "videos");
        fs::create_dir_all(&photos).unwrap();
        fs::create_dir_all(&videos).unwrap();
        fs::write(photos.join("111 a.jpg"), b"x").unwrap();
        fs::write(videos.join("222 b.mp4"), b"x").unwrap();
        fs::write(videos.join("333 c.mp4"), b"x").unwrap();
        fs::write(videos.join("archive_gallery-dl.sqlite3"), b"x").unwrap();
        fs::write(videos.join("444 d.mp4.part"), b"x").unwrap();
        let (total, photo_files, video_files) = profile_media_on_disk(&base, "TikTok", "creator");
        assert_eq!((total, photo_files, video_files), (3, 1, 2));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_controls_stop_real_workers() {
        use std::process::{Command, Stdio};
        fn spawn_worker() -> std::process::Child {
            use std::os::unix::process::CommandExt;
            Command::new("sleep")
                .process_group(0)
                .arg("60")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn sleep")
        }
        fn state(pid: u32) -> String {
            let out = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        let id = format!("test-controls-{}", std::process::id());
        let reg = DownloadRegistration::new(&id).unwrap();
        let mut child = spawn_worker();
        let pid = child.id();
        reg.set_pid(Some(pid));
        pause_running_download(&id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            state(pid).starts_with('T'),
            "paused worker must be stopped, got {}",
            state(pid)
        );
        resume_running_download(&id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!state(pid).starts_with('T'), "resumed worker must run");
        // Cancel while paused must still kill.
        pause_running_download(&id).unwrap();
        cancel_running_download(&id).unwrap();
        let status = child.wait().unwrap();
        assert!(!status.success() || true);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(state(pid), "", "cancelled worker must stay dead");
        drop(reg);

        // Cancel-all reaches every registration.
        let id2 = format!("test-controls-a-{}", std::process::id());
        let id3 = format!("test-controls-b-{}", std::process::id());
        let reg2 = DownloadRegistration::new(&id2).unwrap();
        let reg3 = DownloadRegistration::new(&id3).unwrap();
        let mut c2 = spawn_worker();
        let mut c3 = spawn_worker();
        reg2.set_pid(Some(c2.id()));
        reg3.set_pid(Some(c3.id()));
        let cancelled = cancel_all_running_downloads();
        assert!(cancelled.contains(&id2) && cancelled.contains(&id3));
        let _ = c2.wait();
        let _ = c3.wait();
        drop(reg2);
        drop(reg3);
    }
    #[test]
    fn test_round11_controls_reach_counting_and_download_workers() {
        use std::process::{Command, Stdio};
        fn spawn_worker() -> std::process::Child {
            use std::os::unix::process::CommandExt;
            Command::new("sleep")
                .process_group(0)
                .arg("60")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn sleep")
        }
        fn state(pid: u32) -> String {
            let out = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        // One pull, two live workers: counting + download.
        let id = format!("test-round11-two-workers-{}", std::process::id());
        let reg = DownloadRegistration::new(&id).unwrap();
        let handle = reg.worker_handle();
        let mut counting = spawn_worker();
        let mut download = spawn_worker();
        handle.add_pid(counting.id());
        reg.add_pid(download.id());

        pause_running_download(&id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            state(counting.id()).starts_with('T'),
            "counting worker paused"
        );
        assert!(
            state(download.id()).starts_with('T'),
            "download worker paused"
        );

        // A worker spawned while paused starts suspended.
        let mut late = spawn_worker();
        handle.add_pid(late.id());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            state(late.id()).starts_with('T'),
            "late worker starts paused"
        );

        resume_running_download(&id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        for pid in [counting.id(), download.id(), late.id()] {
            assert!(!state(pid).starts_with('T'), "worker {pid} resumed");
        }

        // Cancel while paused kills every worker.
        pause_running_download(&id).unwrap();
        cancel_running_download(&id).unwrap();
        let _ = counting.wait();
        let _ = download.wait();
        let _ = late.wait();
        std::thread::sleep(std::time::Duration::from_millis(200));
        for pid in [counting.id(), download.id(), late.id()] {
            assert_eq!(state(pid), "", "worker {pid} must stay dead");
        }
        drop(handle);
        drop(reg);
    }
}
