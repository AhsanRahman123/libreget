import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export interface CachedAvatar {
  file_path: string;
  data_url: string;
}

export interface ResolvedProfileAvatar {
  data_url: string;
  name?: string;
}

export async function resolveFacebookAvatar(url: string): Promise<ResolvedProfileAvatar | null> {
  if (!url || typeof url !== 'string') return null;
  try {
    return await invoke<ResolvedProfileAvatar | null>('nami_resolve_facebook_avatar', { url });
  } catch {
    return null;
  }
}

export async function cacheAvatar(url: string): Promise<string> {
  if (!url || typeof url !== 'string') return '';
  const trimmed = url.trim();
  if (
    trimmed.startsWith('asset://') ||
    trimmed.startsWith('http://asset.localhost') ||
    trimmed.startsWith('data:')
  ) {
    return trimmed;
  }
  try {
    const res = await invoke<CachedAvatar>('nami_cache_avatar', { url: trimmed });
    if (res?.data_url) {
      return res.data_url;
    }
    if (res?.file_path) {
      return convertFileSrc(res.file_path);
    }
  } catch (err) {
    console.warn('[nami] Avatar caching failed, falling back to remote URL:', err);
  }
  return trimmed;
}

export interface Profile {
  url: string;
  username?: string;
  platform: string;
  added_at: number;
  last_pulled_at?: number | null;
}

export type StageStatus = 'complete' | 'partial' | 'failed';

export type PartialReason = 'rate-limit' | 'timeout' | 'aborted-early' | 'engine-error';

export interface StageResult {
  stage: string;
  status: StageStatus;
  files_downloaded: number;
  skipped_count: number | null;
  partial_reason: PartialReason | null;
  output_folder: string;
  resume_recommended: boolean;
}

export interface DownloadResult {
  success: boolean;
  message: string;
  files_count: number;
  cancelled: boolean;
  /** Per-stage breakdown; the backend always sends this (serde default). */
  stages?: StageResult[];
  /** True when the download finished but at least one stage is partial. */
  partial?: boolean;
  /** Round 8 final accounting (defensive: any may be absent). */
  posts_total?: number | null;
  posts_checked?: number | null;
  files_total?: number | null;
  files_landed?: number | null;
  files_skipped?: number | null;
  files_failed?: number | null;
  failed_ids?: readonly (string | number)[] | null;
  /**
   * Round 9: enumeration was cut short (e.g. TikTok JS challenge), so
   * the post/file total could not be verified. With success=true the
   * card is complete with a plain note — never red Error styling.
   */
  total_unverified?: boolean;
  /** FIXED11 counting contract (all optional/defensive). */
  countingState?: string | null;
  counting_state?: string | null;
  postsTotal?: number | null;
  filesTotal?: number | null;
  checkedNewest?: number | null;
  checked_newest?: number | null;
  stoppedEarly?: boolean | null;
  stopped_early?: boolean | null;
  totalOnDisk?: number | null;
  total_on_disk?: number | null;
  filesDownloaded?: number | null;
  filesSkipped?: number | null;
  filesFailed?: number | null;
}

export interface DownloadProgress {
  message: string;
  files_downloaded: number;
  stage?: string | null;
  stage_index?: number | null;
  stage_total?: number | null;
  posts_checked?: number | null;
  skipped_count?: number;
  failed_count?: number;
  /**
   * Round 8 honest-progress contract (all defensive/optional):
   * totals only when truly known, percent null when no true total
   * exists — the card then shows counts, never an invented number.
   */
  posts_total?: number | null;
  files_total?: number | null;
  files_landed?: number | null;
  files_skipped?: number | null;
  files_failed?: number | null;
  failed_ids?: readonly (string | number)[] | null;
  current_file?: string | null;
  percent?: number | null;
  /** Round 9: counting was cut short; totals must not be trusted/shown. */
  total_unverified?: boolean;
  /** Round 10 live counting detail. */
  stage_key?: string | null;
  page?: number | null;
  attempt?: number | null;
  attempt_total?: number | null;
  posts_counted?: number | null;
  files_found?: number | null;
  /** FIXED11 counting contract (all optional/defensive). */
  countingState?: string | null;
  counting_state?: string | null;
  postsTotal?: number | null;
  filesTotal?: number | null;
  checkedNewest?: number | null;
  checked_newest?: number | null;
  stoppedEarly?: boolean | null;
  stopped_early?: boolean | null;
  totalOnDisk?: number | null;
  total_on_disk?: number | null;
  filesDownloaded?: number | null;
  filesSkipped?: number | null;
  filesFailed?: number | null;
}

export interface AppSettings {
  output_directory: string | null;
  cookies_file: string | null;
  browser_cookies?: string | null;
}

export interface DetectedBrowser {
  id: string;
  name: string;
  engine: string;
  profile_dir: string;
  available: boolean;
  is_default: boolean;
}

export interface DependencyStatus {
  ok: boolean;
  message: string;
  gallery_dl_version: string | null;
  yt_dlp_version?: string | null;
  auto_provision_available?: boolean;
}

export async function checkPythonDependencies(): Promise<DependencyStatus> {
  return await invoke<DependencyStatus>('nami_check_python_dependencies');
}

export interface HttpRequestOptions {
  url: string;
  method?: string;
  headers?: Record<string, string>;
  body?: string | null;
  cookie_path?: string | null;
  timeout_ms?: number;
}

export interface HttpResponsePayload {
  status: number;
  ok: boolean;
  headers: Record<string, string>;
  body: string;
}

export async function httpFetch(options: HttpRequestOptions): Promise<HttpResponsePayload> {
  return await invoke<HttpResponsePayload>('nami_http_fetch', { options });
}

export async function ensureBinaries(): Promise<DependencyStatus> {
  return await invoke<DependencyStatus>('nami_ensure_binaries');
}

export async function runGalleryDlDownload(
  url: string,
  outputDir: string,
  cookiesFile: string | null,
  contentType: string,
  downloadId: string,
  skipReplies?: boolean
): Promise<DownloadResult> {
  return await invoke<DownloadResult>('nami_run_gallery_dl_download', {
    url,
    outputDir,
    cookiesFile,
    contentType,
    downloadId,
    skipReplies: skipReplies ?? null
  });
}

export async function cancelDownload(downloadId: string): Promise<string> {
  return await invoke<string>('nami_cancel_download', { downloadId });
}

/** Round 10: pause/resume/cancel-all that reach Nami pull workers. */
export async function pauseNamiDownload(downloadId: string): Promise<string> {
  return await invoke<string>('nami_pause_download', { downloadId });
}

export async function resumeNamiDownload(downloadId: string): Promise<string> {
  return await invoke<string>('nami_resume_download', { downloadId });
}

export async function cancelAllNamiDownloads(): Promise<string[]> {
  return await invoke<string[]>('nami_cancel_all_downloads');
}

export async function pauseAllNamiDownloads(): Promise<string[]> {
  return await invoke<string[]>('nami_pause_all_downloads');
}

export async function resumeAllNamiDownloads(): Promise<string[]> {
  return await invoke<string[]>('nami_resume_all_downloads');
}

/**
 * Round 8 (finding 53): retry a failed/cancelled download from its
 * card. The backend makes this resumable for Nami pulls too — a
 * failed profile pull must never dead-end at "cannot be retried".
 */
export async function retryDownloadCommand(downloadId: number): Promise<void> {
  await invoke('retry_download', { downloadId });
}

export async function listenToDownloadProgress(
  downloadId: string,
  callback: (progress: DownloadProgress) => void
): Promise<UnlistenFn> {
  return await listen<DownloadProgress>(`download_${downloadId}`, (event) => {
    callback(event.payload);
  });
}

export async function saveAppSettings(
  outputDirectory: string | null,
  cookiesFile: string | null,
  browserCookies?: string | null
): Promise<string> {
  return await invoke<string>('nami_save_app_settings', {
    outputDirectory,
    cookiesFile,
    browserCookies: browserCookies ?? null
  });
}

export async function detectBrowsers(): Promise<DetectedBrowser[]> {
  return await invoke<DetectedBrowser[]>('nami_detect_browsers');
}

export async function extractBrowserCookies(
  browserId: string,
  platform: string
): Promise<string | null> {
  return await invoke<string | null>('nami_extract_browser_cookies', {
    browserId,
    platform
  });
}

export async function loadAppSettings(): Promise<AppSettings> {
  return await invoke<AppSettings>('nami_load_app_settings');
}

export async function loadProfiles(platform: string): Promise<Profile[]> {
  return await invoke<Profile[]>('nami_load_profiles', { platform });
}

export async function saveProfile(platform: string, url: string): Promise<string> {
  return await invoke<string>('nami_save_profile', { platform, url });
}

export async function deleteProfile(platform: string, profileUrl: string): Promise<string> {
  return await invoke<string>('nami_delete_profile', { platform, profileUrl });
}

export function generateDownloadId(): string {
  return `dl_${Date.now()}_${Math.random().toString(36).slice(2, 11)}`;
}

export interface NamiMediaRecord {
  id: string;
  platform: string;
  post_id: string;
  author?: string | null;
  url: string;
  file_path: string;
  file_size?: number | null;
  sha256?: string | null;
  downloaded_at: number;
}

export interface ReconcileResult {
  checked: number;
  removed: number;
}

export async function loadNamiHistory(
  platform?: string | null,
  limit = 50,
  offset = 0
): Promise<NamiMediaRecord[]> {
  return await invoke<NamiMediaRecord[]>('nami_get_history', {
    platform: platform ?? null,
    limit,
    offset,
  });
}

export async function reconcileNamiDisk(): Promise<ReconcileResult> {
  return await invoke<ReconcileResult>('nami_reconcile_disk');
}

export async function deleteNamiHistoryRecord(id: string): Promise<boolean> {
  return await invoke<boolean>('nami_delete_history_record', { id });
}

export interface PullResult {
  success: boolean;
  profile_url: string;
  platform: string;
  username?: string | null;
  files_downloaded: number;
  message: string;
  early_exited: boolean;
  /** Per-stage breakdown; the backend always sends this (serde default). */
  stages?: StageResult[];
  /** True when the pull finished but at least one stage is partial. */
  partial?: boolean;
  /** True when a resume (a plain re-pull; archives continue it) is advised. */
  resume_recommended?: boolean;
  /** Round 9: see DownloadResult.total_unverified. */
  total_unverified?: boolean;
  files_skipped?: number;
  files_failed?: number;
  /** FIXED11 counting contract (all optional/defensive). */
  countingState?: string | null;
  counting_state?: string | null;
  postsTotal?: number | null;
  filesTotal?: number | null;
  checkedNewest?: number | null;
  checked_newest?: number | null;
  stoppedEarly?: boolean | null;
  stopped_early?: boolean | null;
  totalOnDisk?: number | null;
  total_on_disk?: number | null;
  filesDownloaded?: number | null;
  filesSkipped?: number | null;
  filesFailed?: number | null;
}

export interface PullBatchProgress {
  current_index: number;
  total: number;
  profile_url: string;
  platform: string;
  username?: string | null;
  files_downloaded: number;
  status: string;
  download_id?: string;
  profile_files_downloaded?: number;
}

export interface PullBatchSummary {
  total: number;
  succeeded: number;
  failed: number;
  total_downloaded: number;
  results: PullResult[];
  /** Profiles whose pull finished partially; the backend always sends this. */
  partial_count?: number;
}

/**
 * Profile pulls ignore the early-exit threshold on the backend (it is kept
 * only for API compatibility), so the frontend no longer defaults it to 5:
 * callers pass nothing and the command receives null.
 */
export async function pullCreator(
  profileUrl: string,
  platform: string,
  contentType = 'all',
  earlyExitThreshold?: number | null,
  downloadId?: string,
  /**
   * FIXED12 full check: ignore the early-stop and walk the whole
   * profile. Items already in the download log still skip — this
   * only finds items the log has never seen (e.g. older posts the
   * early-stop never reached).
   */
  fullCheck?: boolean
): Promise<PullResult> {
  return await invoke<PullResult>('nami_pull_creator', {
    profileUrl,
    platform,
    contentType,
    earlyExitThreshold: earlyExitThreshold ?? null,
    downloadId: downloadId ?? null,
    fullCheck: fullCheck ?? false,
  });
}

export async function pullAllCreators(
  platform?: string | null,
  contentType = 'all',
  earlyExitThreshold?: number | null
): Promise<PullBatchSummary> {
  return await invoke<PullBatchSummary>('nami_pull_all_creators', {
    platform: platform ?? null,
    contentType,
    earlyExitThreshold: earlyExitThreshold ?? null,
  });
}

export async function listenToPullBatchProgress(
  callback: (progress: PullBatchProgress) => void
): Promise<UnlistenFn> {
  return await listen<PullBatchProgress>('nami_pull_batch_progress', (event) => {
    callback(event.payload);
  });
}

export interface NamiMigrationReport {
  old_base: string;
  new_base: string;
  dry_run: boolean;
  profiles_found: number;
  archives_found: number;
  archive_entries_counted: number;
  files_moved: number;
  conflicts: number;
  notes: string[];
}

/**
 * Move Nami profile folders (with their download archives) from an old
 * output base to a new one, merging a legacy doubled `Nami\Nami` layout
 * into the single `Nami` layout. `oldDir === newDir` performs the in-place
 * doubled-layout cleanup. Dry-run by default: nothing is moved unless
 * `dryRun` is explicitly false. Nothing is ever deleted.
 */
export async function migrateOutputDirectory(
  oldDir: string,
  newDir: string,
  dryRun = true
): Promise<NamiMigrationReport> {
  return await invoke<NamiMigrationReport>('nami_migrate_output_directory', {
    oldDir,
    newDir,
    dryRun,
  });
}

/**
 * Round 9 profile checker: count a profile's posts WITHOUT
 * downloading anything, so "how many posts / how many are new" can
 * be verified before (and after) a pull. Null fields mean "not
 * known" — the UI shows that plainly instead of inventing a number.
 * `source` says where the numbers came from:
 *  - 'enumeration': posts were listed one by one (photo/video split known)
 *  - 'profile-stats': the platform's own profile counters (split unknown)
 *  - 'partial': counting was cut short — NOT the full total
 */
export interface ProfileCheck {
  username: string | null;
  platform: string;
  profile_url: string;
  total_posts: number | null;
  photo_posts: number | null;
  photo_files: number | null;
  video_posts: number | null;
  video_files: number | null;
  other_files: number | null;
  already_on_disk: number | null;
  new_posts: number | null;
  verified: boolean;
  source: 'enumeration' | 'profile-stats' | 'partial';
  /** Unix seconds. */
  checked_at: number;
  message: string;
}

export async function checkProfile(
  input: string,
  platform: string,
  progressId?: string
): Promise<ProfileCheck> {
  return await invoke<ProfileCheck>('nami_check_profile', {
    input,
    platform,
    progressId: progressId ?? null
  });
}

/** Forget a stored check result (the Clear door of check/clear). */
export async function clearProfileCheck(input: string, platform: string): Promise<boolean> {
  return await invoke<boolean>('nami_clear_profile_check', { input, platform });
}

/**
 * FIXED12 per-profile download log: the record of what was already
 * downloaded for a profile, kept apart from the files themselves.
 * Re-running a profile downloads only items missing from this log,
 * even if the downloaded files were moved or deleted. Clearing the
 * log never touches files; it only makes the next run treat those
 * items as new again.
 */
export interface DownloadLogSummary {
  platform: string;
  username: string;
  /** Total logged items for this profile. */
  total: number;
  /** Unix seconds of the last check/pull, or null if never checked. */
  lastCheckedAt: number | null;
  /** Plain-words result of the last check, or null if never checked. */
  lastResult: string | null;
}

export interface DownloadLogEntry {
  mediaId: string;
  platform: string;
  profile: string;
  mediaKind: string;
  format: string | null;
  quality: string | null;
  /** Unix seconds when the item was downloaded/logged. */
  downloadedAt: number;
  status: string;
  source: string;
}

export async function downloadLogSummary(
  platform: string,
  username: string
): Promise<DownloadLogSummary> {
  return await invoke<DownloadLogSummary>('nami_download_log_summary', { platform, username });
}

/** Newest first; page with limit/offset. */
export async function downloadLogEntries(
  platform: string,
  username: string,
  limit = 50,
  offset = 0
): Promise<DownloadLogEntry[]> {
  return await invoke<DownloadLogEntry[]>('nami_download_log_entries', {
    platform,
    username,
    limit,
    offset,
  });
}

/**
 * Forget this profile's log entries only — files on disk and every
 * other profile's log stay untouched. Returns how many were removed.
 */
export async function downloadLogClear(platform: string, username: string): Promise<number> {
  return await invoke<number>('nami_download_log_clear', { platform, username });
}

/** Whole download log (all profiles) as a JSON string, for backup/move. */
export async function downloadLogExport(): Promise<string> {
  return await invoke<string>('nami_download_log_export', {});
}

/** Merge an exported log JSON back in. Returns how many entries were imported. */
export async function downloadLogImport(json: string): Promise<number> {
  return await invoke<number>('nami_download_log_import', { json });
}
