#![allow(clippy::all)]
#![allow(warnings)]

use super::dispatcher::{self, DownloadResult, StageResult, StageStatus};
use super::{
    libreget_nami_dir, nami_load_app_settings, nami_load_profiles, update_profile_last_pulled,
    Profile,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PullResult {
    pub success: bool,
    pub profile_url: String,
    pub platform: String,
    pub username: Option<String>,
    pub files_downloaded: u32,
    pub message: String,
    pub early_exited: bool,
    /// Per-stage breakdown for the guided second-run UI.
    #[serde(default)]
    pub stages: Vec<StageResult>,
    /// True when the pull finished but at least one stage is partial.
    #[serde(default)]
    pub partial: bool,
    /// True when any stage is partial — the UI offers a resume button
    /// that simply re-invokes the pull (the archives make it continue).
    #[serde(default)]
    pub resume_recommended: bool,
    #[serde(default)]
    pub failed_ids: Vec<String>,
    /// Round 9: finished but total unverified — success with note.
    #[serde(default)]
    pub total_unverified: bool,
    /// Round 10 final accounting: true skipped/failed totals, so
    /// the card never keeps a throttled live value (50 vs 56).
    #[serde(default)]
    pub files_skipped: u32,
    #[serde(default)]
    pub files_failed: u32,
    // ── Round 11 frontend contract (camelCase, additive) ─────
    /// "verified" | "failed" | "skipped_fast_recheck" |
    /// "running" | "not_run". Counting-cut wording is allowed
    /// ONLY when this is "failed".
    #[serde(default = "dispatcher::counting_not_run", rename = "countingState")]
    pub counting_state: String,
    #[serde(default, rename = "postsTotal")]
    pub posts_total: Option<u32>,
    #[serde(default, rename = "filesTotal")]
    pub files_total: Option<u32>,
    /// Fast recheck: newest posts actually looked at.
    #[serde(default, rename = "checkedNewest")]
    pub checked_newest: Option<u32>,
    #[serde(default, rename = "stoppedEarly")]
    pub stopped_early: bool,
    /// Media files on disk for this profile after the pull.
    #[serde(default, rename = "totalOnDisk")]
    pub total_on_disk: Option<u32>,
    #[serde(default, rename = "filesDownloaded")]
    pub files_downloaded_camel: u32,
    #[serde(default, rename = "filesSkipped")]
    pub files_skipped_camel: u32,
    #[serde(default, rename = "filesFailed")]
    pub files_failed_camel: u32,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PullBatchProgress {
    pub current_index: usize,
    pub total: usize,
    pub profile_url: String,
    pub platform: String,
    pub username: Option<String>,
    pub files_downloaded: u32,
    pub status: String,
    /// Round 7: the per-profile download id, so the frontend can
    /// listen to this profile's live progress and show the pull in
    /// Downloads like every other download. Previously pull-all
    /// generated ids the frontend never learned — invisible work.
    #[serde(default)]
    pub download_id: String,
    /// Files this profile's pull delivered (set on the finishing emit).
    #[serde(default)]
    pub profile_files_downloaded: u32,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PullBatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub total_downloaded: u32,
    pub results: Vec<PullResult>,
    /// Profiles whose pull finished partially (subset of `failed` today,
    /// since partial pulls report success=false).
    #[serde(default)]
    pub partial_count: usize,
}

pub async fn pull_single_creator(
    app: AppHandle,
    profile_url: String,
    platform: String,
    content_type: Option<String>,
    early_exit_threshold: Option<u32>,
    download_id: Option<String>,
    full_check: bool,
) -> Result<PullResult, String> {
    let settings = nami_load_app_settings()?;
    let output_dir = settings.output_directory.ok_or_else(|| {
        "Please configure an output directory in Nami Settings before pulling creator updates"
            .to_string()
    })?;

    // Full profile pulls must NOT use an early-exit abort threshold.
    // The old default of 5 became gallery-dl `--abort 5` (and yt-dlp
    // `--break-on-existing`): on a re-pull, the newest already-archived
    // items are hit first, so the engine stopped after 5 consecutive
    // skips — exit code 0, judged a success — before ever reaching older
    // un-downloaded items further down the profile. That is a
    // self-locking wall, so the parameter is kept only for API
    // compatibility and deliberately ignored here; the download archives
    // already make re-pulls skip known items without stopping.
    let _ = early_exit_threshold;
    let ctype = content_type.unwrap_or_else(|| "all".to_string());
    let id = download_id.unwrap_or_else(|| {
        format!(
            "pull_{}_{}",
            Utc::now().timestamp_millis(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0) % 1_000_000
        )
    });

    let app_dir = libreget_nami_dir()?;
    let username = dispatcher::extract_username_generic(&profile_url);

    let dl_result = dispatcher::execute_download_workflow(
        app.clone(),
        profile_url.clone(),
        output_dir,
        settings.cookies_file,
        ctype,
        id,
        app_dir,
        Some(true), // skip replies
        None,       // never abort profile pulls early (see above)
        full_check,
    )
    .await?;

    let now = Utc::now().timestamp();
    if dl_result.success {
        let _ = update_profile_last_pulled(&platform, &profile_url, now);
    }

    let early_exited = dl_result
        .stages
        .iter()
        .any(|s| s.partial_reason.as_deref() == Some("aborted-early"));
    let resume_recommended = dl_result
        .stages
        .iter()
        .any(|s| s.status == StageStatus::Partial);

    Ok(PullResult {
        success: dl_result.success,
        profile_url,
        platform,
        username,
        files_downloaded: dl_result.files_count,
        message: dl_result.message,
        early_exited,
        stages: dl_result.stages.clone(),
        partial: dl_result.partial,
        resume_recommended,
        failed_ids: dl_result.failed_ids.clone(),
        total_unverified: dl_result.total_unverified,
        files_skipped: dl_result
            .stages
            .iter()
            .filter_map(|s| s.skipped_count)
            .sum(),
        files_failed: dl_result.failed_count,
        counting_state: dl_result.counting_state.clone(),
        posts_total: dl_result.posts_total,
        files_total: dl_result.files_total,
        checked_newest: dl_result.checked_newest,
        stopped_early: dl_result.stopped_early,
        total_on_disk: dl_result.total_on_disk,
        files_downloaded_camel: dl_result.files_count,
        files_skipped_camel: dl_result.skipped_count.unwrap_or(0),
        files_failed_camel: dl_result.failed_count,
    })
}

pub async fn pull_all_creators(
    app: AppHandle,
    platform: Option<String>,
    content_type: Option<String>,
    early_exit_threshold: Option<u32>,
) -> Result<PullBatchSummary, String> {
    let target_platforms = if let Some(p) = platform {
        vec![p]
    } else {
        vec![
            "instagram".to_string(),
            "tiktok".to_string(),
            "facebook".to_string(),
            "x".to_string(),
        ]
    };

    let mut all_profiles: Vec<Profile> = Vec::new();
    for p in target_platforms {
        if let Ok(profs) = nami_load_profiles(p) {
            all_profiles.extend(profs);
        }
    }

    let total = all_profiles.len();
    let mut results: Vec<PullResult> = Vec::with_capacity(total);
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut partial_count = 0usize;
    let mut total_downloaded = 0u32;

    for (idx, prof) in all_profiles.into_iter().enumerate() {
        let download_id = format!(
            "pull_{}_{}",
            Utc::now().timestamp_millis(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0) % 1_000_000
        );
        let _ = app.emit(
            "nami_pull_batch_progress",
            PullBatchProgress {
                current_index: idx + 1,
                total,
                profile_url: prof.url.clone(),
                platform: prof.platform.clone(),
                username: prof.username.clone(),
                files_downloaded: total_downloaded,
                status: "syncing".to_string(),
                download_id: download_id.clone(),
                profile_files_downloaded: 0,
            },
        );

        let pull_outcome = pull_single_creator(
            app.clone(),
            prof.url.clone(),
            prof.platform.clone(),
            content_type.clone(),
            early_exit_threshold,
            Some(download_id.clone()),
            false,
        )
        .await;

        // Finishing emit for this profile, so its Downloads card can
        // land in Completed/Failed when IT finishes, not at batch end.
        let (finish_status, profile_files) = match &pull_outcome {
            Ok(res) if res.success => ("done", res.files_downloaded),
            Ok(res) if res.partial => ("partial", res.files_downloaded),
            Ok(res) => ("failed", res.files_downloaded),
            Err(_) => ("failed", 0),
        };
        let _ = app.emit(
            "nami_pull_batch_progress",
            PullBatchProgress {
                current_index: idx + 1,
                total,
                profile_url: prof.url.clone(),
                platform: prof.platform.clone(),
                username: prof.username.clone(),
                files_downloaded: total_downloaded + profile_files,
                status: finish_status.to_string(),
                download_id,
                profile_files_downloaded: profile_files,
            },
        );

        match pull_outcome {
            Ok(res) => {
                if res.success {
                    succeeded += 1;
                } else {
                    failed += 1;
                }
                if res.partial {
                    partial_count += 1;
                }
                total_downloaded += res.files_downloaded;
                results.push(res);
            }
            Err(e) => {
                failed += 1;
                results.push(PullResult {
                    success: false,
                    profile_url: prof.url,
                    platform: prof.platform,
                    username: prof.username,
                    files_downloaded: 0,
                    message: e,
                    early_exited: false,
                    stages: Vec::new(),
                    partial: false,
                    resume_recommended: false,
                    failed_ids: Vec::new(),
                    total_unverified: false,
                    files_skipped: 0,
                    files_failed: 0,
                    counting_state: dispatcher::counting_not_run(),
                    posts_total: None,
                    files_total: None,
                    checked_newest: None,
                    stopped_early: false,
                    total_on_disk: None,
                    files_downloaded_camel: 0,
                    files_skipped_camel: 0,
                    files_failed_camel: 0,
                });
            }
        }

        if idx + 1 < total {
            let jitter_ms = 1500 + (Utc::now().timestamp_millis() % 1000) as u64;
            tokio::time::sleep(Duration::from_millis(jitter_ms)).await;
        }
    }

    Ok(PullBatchSummary {
        total,
        succeeded,
        failed,
        total_downloaded,
        results,
        partial_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_result(success: bool, files: u32, partial: bool) -> PullResult {
        PullResult {
            success,
            profile_url: "https://instagram.com/creator".to_string(),
            platform: "instagram".to_string(),
            username: Some("creator".to_string()),
            files_downloaded: files,
            message: "msg".to_string(),
            early_exited: false,
            stages: Vec::new(),
            partial,
            resume_recommended: partial,
            failed_ids: Vec::new(),
            total_unverified: false,
            files_skipped: 0,
            files_failed: 0,
            counting_state: dispatcher::counting_not_run(),
            posts_total: None,
            files_total: None,
            checked_newest: None,
            stopped_early: false,
            total_on_disk: None,
            files_downloaded_camel: 0,
            files_skipped_camel: 0,
            files_failed_camel: 0,
        }
    }

    #[test]
    fn test_pull_result_structure() {
        let res = make_result(true, 3, false);
        assert!(res.success);
        assert_eq!(res.files_downloaded, 3);
        assert!(!res.early_exited);
        assert!(!res.partial);
        assert!(!res.resume_recommended);
    }

    #[test]
    fn test_pull_result_serializes_stage_guidance() {
        let mut res = make_result(false, 2, true);
        res.stages = vec![StageResult {
            stage: "videos".to_string(),
            status: StageStatus::Partial,
            files_downloaded: 2,
            skipped_count: Some(5),
            partial_reason: Some("rate-limit".to_string()),
            output_folder: "/dl/Nami/TikTok/creator/videos".to_string(),
            resume_recommended: true,
            posts_total: Some(190),
            files_total: Some(190),
            failed_count: 2,
            failed_ids: vec!["111".to_string(), "222".to_string()],
            total_unverified: false,
        }];
        let json = serde_json::to_value(&res).unwrap();
        assert_eq!(json["partial"], true);
        assert_eq!(json["resume_recommended"], true);
        assert_eq!(json["stages"][0]["stage"], "videos");
        assert_eq!(json["stages"][0]["status"], "partial");
        assert_eq!(json["stages"][0]["skipped_count"], 5);
        assert_eq!(json["stages"][0]["partial_reason"], "rate-limit");
        assert_eq!(
            json["stages"][0]["output_folder"],
            "/dl/Nami/TikTok/creator/videos"
        );
    }

    #[test]
    fn test_pull_batch_summary_aggregation() {
        let items = vec![make_result(true, 4, false), make_result(false, 0, true)];

        let summary = PullBatchSummary {
            total: items.len(),
            succeeded: items.iter().filter(|i| i.success).count(),
            failed: items.iter().filter(|i| !i.success).count(),
            total_downloaded: items.iter().map(|i| i.files_downloaded).sum(),
            partial_count: items.iter().filter(|i| i.partial).count(),
            results: items,
        };

        assert_eq!(summary.total, 2);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.total_downloaded, 4);
        assert_eq!(summary.partial_count, 1);
    }
}
